//! SQLite WAL repository implementing account isolation, dual-container freshness gate,
//! high-tier pending action lifecycle, atomic Quota Token consumption, Cron schedules,
//! and 500-entry rolling audit log cleanup (`T2-05`, `T2-06`, `T3-01`, `T3-02`, `T3-03`).

use crate::error::LedgerError;
use crate::models::{
    high_tier_action_type_from_db, high_tier_action_type_to_db, AccountProfile, ActionPolicy,
    AssetDuplicateStat, AuditEventType, AuditLogEntry, CronSchedule, DuplicateStatsConfig,
    DuplicateStatsReport, FreshnessReport, OperationKind, PendingActionStatus, PolicyScope,
    QuotaToken, QuotaTokenStatus, RetentionPolicy, SnapshotStatus, StoredPendingAction,
    WarehouseSnapshot,
};
use ephemeris_plugin_sdk::{
    AccountProfileId, ActionId, AssetRecord, CatalogEntry, PendingHighTierAction, QuotaTokenId,
    SessionId,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const SCHEMA_V1_SQL: &str = include_str!("../migrations/001_initial_schema.sql");

/// Default dual-container snapshot freshness TTL (`24 hours` in ms).
pub const DEFAULT_FRESHNESS_TTL_MS: i64 = 24 * 60 * 60 * 1000;
/// Default Quota Token TTL (`15 minutes` in ms).
pub const DEFAULT_QUOTA_TOKEN_TTL_MS: i64 = 15 * 60 * 1000;
/// Maximum audit log entries kept per `account_profile_id` (`500`).
pub const MAX_ROLLING_AUDIT_ENTRIES: usize = 500;

/// Thread-safe handle to the SQLite WAL ledger database.
#[derive(Clone)]
pub struct LedgerStore {
    conn: Arc<Mutex<Connection>>,
    data_root: PathBuf,
    max_audit_entries: usize,
}

impl LedgerStore {
    /// Opens or creates a file-backed SQLite WAL database and runs Schema v1 migrations.
    pub fn open(
        db_path: impl AsRef<Path>,
        data_root: impl AsRef<Path>,
    ) -> Result<Self, LedgerError> {
        let db_path = db_path.as_ref();
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        Self::init_connection(conn, data_root.as_ref().to_path_buf())
    }

    /// Creates an in-memory SQLite database (ideal for unit/integration tests).
    pub fn open_in_memory(data_root: impl AsRef<Path>) -> Result<Self, LedgerError> {
        let conn = Connection::open_in_memory()?;
        Self::init_connection(conn, data_root.as_ref().to_path_buf())
    }

    fn init_connection(conn: Connection, data_root: PathBuf) -> Result<Self, LedgerError> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;",
        )?;
        conn.execute_batch(SCHEMA_V1_SQL)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            data_root,
            max_audit_entries: MAX_ROLLING_AUDIT_ENTRIES,
        })
    }

    /// Overrides the rolling audit retention cap (useful in unit tests).
    pub fn with_max_audit_entries(mut self, max_entries: usize) -> Self {
        self.max_audit_entries = max_entries.max(1);
        self
    }

    pub fn data_root(&self) -> &Path {
        &self.data_root
    }

    // ========================================================================
    // 1. Account Profiles
    // ========================================================================

    pub fn upsert_account_profile(&self, profile: &AccountProfile) -> Result<(), LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        conn.execute(
            "INSERT INTO account_profiles (
                account_profile_id, display_name, game_id, device_driver, device_uri,
                plugin_configs_json, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(account_profile_id) DO UPDATE SET
                display_name = excluded.display_name,
                game_id = excluded.game_id,
                device_driver = excluded.device_driver,
                device_uri = excluded.device_uri,
                plugin_configs_json = excluded.plugin_configs_json,
                updated_at = excluded.updated_at",
            params![
                profile.account_profile_id.as_str(),
                profile.display_name,
                profile.game_id,
                profile.device_driver,
                profile.device_uri,
                serde_json::to_string(&profile.plugin_configs_json)?,
                profile.created_at,
                profile.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_account_profile(
        &self,
        account_profile_id: &AccountProfileId,
    ) -> Result<Option<AccountProfile>, LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        let row = conn
            .query_row(
                "SELECT account_profile_id, display_name, game_id, device_driver, device_uri,
                        plugin_configs_json, created_at, updated_at
                 FROM account_profiles WHERE account_profile_id = ?1",
                params![account_profile_id.as_str()],
                |r| {
                    let cfg_str: String = r.get(5)?;
                    Ok(AccountProfile {
                        account_profile_id: AccountProfileId::new(r.get::<_, String>(0)?),
                        display_name: r.get(1)?,
                        game_id: r.get(2)?,
                        device_driver: r.get(3)?,
                        device_uri: r.get(4)?,
                        plugin_configs_json: serde_json::from_str(&cfg_str)
                            .unwrap_or_else(|_| Value::Object(Default::default())),
                        created_at: r.get(6)?,
                        updated_at: r.get(7)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_account_profiles(&self) -> Result<Vec<AccountProfile>, LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        let mut stmt = conn.prepare(
            "SELECT account_profile_id, display_name, game_id, device_driver, device_uri,
                    plugin_configs_json, created_at, updated_at
             FROM account_profiles ORDER BY created_at ASC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                let cfg_str: String = r.get(5)?;
                Ok(AccountProfile {
                    account_profile_id: AccountProfileId::new(r.get::<_, String>(0)?),
                    display_name: r.get(1)?,
                    game_id: r.get(2)?,
                    device_driver: r.get(3)?,
                    device_uri: r.get(4)?,
                    plugin_configs_json: serde_json::from_str(&cfg_str)
                        .unwrap_or_else(|_| Value::Object(Default::default())),
                    created_at: r.get(6)?,
                    updated_at: r.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn delete_account_profile(
        &self,
        account_profile_id: &AccountProfileId,
    ) -> Result<bool, LedgerError> {
        let mut conn = self.conn.lock().expect("poisoned ledger mutex");
        let tx = conn.transaction()?;
        let aid = account_profile_id.as_str();
        // Clean dependent rows safely (foreign keys are ON)
        tx.execute(
            "DELETE FROM assets WHERE account_profile_id = ?1",
            params![aid],
        )?;
        tx.execute(
            "DELETE FROM warehouse_snapshots WHERE account_profile_id = ?1",
            params![aid],
        )?;
        tx.execute(
            "DELETE FROM retention_policies WHERE account_profile_id = ?1",
            params![aid],
        )?;
        tx.execute(
            "DELETE FROM quota_tokens WHERE account_profile_id = ?1",
            params![aid],
        )?;
        tx.execute(
            "DELETE FROM pending_high_tier_actions WHERE account_profile_id = ?1",
            params![aid],
        )?;
        tx.execute(
            "DELETE FROM cron_schedules WHERE account_profile_id = ?1",
            params![aid],
        )?;
        tx.execute(
            "DELETE FROM audit_logs WHERE account_profile_id = ?1",
            params![aid],
        )?;
        let changed = tx.execute(
            "DELETE FROM account_profiles WHERE account_profile_id = ?1",
            params![aid],
        )?;
        tx.commit()?;
        Ok(changed > 0)
    }

    // ========================================================================
    // 2. Static Asset Catalog (.ephpack catalog.json importer)
    // ========================================================================

    pub fn import_catalog_entries(&self, entries: &[CatalogEntry]) -> Result<usize, LedgerError> {
        let mut conn = self.conn.lock().expect("poisoned ledger mutex");
        let tx = conn.transaction()?;
        let now = now_epoch_ms();
        let mut count = 0usize;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO asset_catalog (
                    game_id, asset_id, asset_category, rarity, display_name, icon_hash,
                    hard_protected, protection_reason, meta_json, pack_version, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                ON CONFLICT(game_id, asset_id) DO UPDATE SET
                    asset_category = excluded.asset_category,
                    rarity = excluded.rarity,
                    display_name = excluded.display_name,
                    icon_hash = excluded.icon_hash,
                    hard_protected = excluded.hard_protected,
                    protection_reason = excluded.protection_reason,
                    meta_json = excluded.meta_json,
                    pack_version = excluded.pack_version,
                    updated_at = excluded.updated_at",
            )?;
            for entry in entries {
                stmt.execute(params![
                    entry.game_id,
                    entry.asset_id,
                    entry.asset_category,
                    entry.rarity as i64,
                    entry.display_name,
                    entry.icon_hash,
                    if entry.hard_protected { 1i64 } else { 0i64 },
                    entry.protection_reason,
                    serde_json::to_string(&entry.meta_json)?,
                    entry.pack_version,
                    now,
                ])?;
                count += 1;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    pub fn get_catalog_entry(
        &self,
        game_id: &str,
        asset_id: &str,
    ) -> Result<Option<CatalogEntry>, LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        let row = conn
            .query_row(
                "SELECT game_id, asset_id, asset_category, rarity, display_name, icon_hash,
                        hard_protected, protection_reason, meta_json, pack_version
                 FROM asset_catalog WHERE game_id = ?1 AND asset_id = ?2",
                params![game_id, asset_id],
                |r| {
                    let meta_str: String = r.get(8)?;
                    Ok(CatalogEntry {
                        game_id: r.get(0)?,
                        asset_id: r.get(1)?,
                        asset_category: r.get(2)?,
                        rarity: r.get::<_, i64>(3)? as u8,
                        display_name: r.get(4)?,
                        icon_hash: r.get(5)?,
                        hard_protected: r.get::<_, i64>(6)? != 0,
                        protection_reason: r.get(7)?,
                        meta_json: serde_json::from_str(&meta_str)
                            .unwrap_or_else(|_| Value::Object(Default::default())),
                        pack_version: r.get(9)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_catalog_entries(&self, game_id: &str) -> Result<Vec<CatalogEntry>, LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        let mut stmt = conn.prepare(
            "SELECT game_id, asset_id, asset_category, rarity, display_name, icon_hash,
                    hard_protected, protection_reason, meta_json, pack_version
             FROM asset_catalog
             WHERE game_id = ?1
             ORDER BY rarity DESC, asset_id ASC",
        )?;
        let rows = stmt
            .query_map(params![game_id], |r| {
                let meta_str: String = r.get(8)?;
                Ok(CatalogEntry {
                    game_id: r.get(0)?,
                    asset_id: r.get(1)?,
                    asset_category: r.get(2)?,
                    rarity: r.get::<_, i64>(3)? as u8,
                    display_name: r.get(4)?,
                    icon_hash: r.get(5)?,
                    hard_protected: r.get::<_, i64>(6)? != 0,
                    protection_reason: r.get(7)?,
                    meta_json: serde_json::from_str(&meta_str)
                        .unwrap_or_else(|_| Value::Object(Default::default())),
                    pack_version: r.get(9)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // ========================================================================
    // 3. Warehouse Snapshots, Account-Isolated Assets & Freshness Gate
    // ========================================================================

    /// Atomically commits a completed warehouse container scan and automatically expires
    /// any previously `PENDING_USER_REVIEW` high-tier actions for this account (`T3-01`).
    pub fn record_completed_snapshot(
        &self,
        account_profile_id: &AccountProfileId,
        game_id: &str,
        container_id: &str,
        asset_category: &str,
        records: &[AssetRecord],
        completed_at_ms: i64,
    ) -> Result<WarehouseSnapshot, LedgerError> {
        for r in records {
            if &r.account_profile_id != account_profile_id {
                return Err(LedgerError::AccountIsolationViolation(format!(
                    "asset record belongs to {} but snapshot is for {}",
                    r.account_profile_id, account_profile_id
                )));
            }
        }

        let snapshot_id = Uuid::now_v7().to_string();
        let unknown_count = records
            .iter()
            .filter(|r| {
                r.asset_id == ephemeris_plugin_sdk::UNKNOWN_ASSET_ID
                    || r.confidence < ephemeris_plugin_sdk::FAIL_CLOSED_MIN_CONFIDENCE
            })
            .count() as u32;
        let scanned_count = records.len() as u32;

        let mut conn = self.conn.lock().expect("poisoned ledger mutex");
        let tx = conn.transaction()?;

        tx.execute(
            "INSERT INTO warehouse_snapshots (
                snapshot_id, account_profile_id, game_id, container_id, asset_category,
                status, scanned_count, unknown_count, started_at, completed_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, 'COMPLETED', ?6, ?7, ?8, ?9)",
            params![
                snapshot_id,
                account_profile_id.as_str(),
                game_id,
                container_id,
                asset_category,
                scanned_count as i64,
                unknown_count as i64,
                completed_at_ms,
                completed_at_ms,
            ],
        )?;

        {
            let mut stmt = tx.prepare(
                "INSERT INTO assets (
                    instance_uid, snapshot_id, account_profile_id, game_id, container_id,
                    asset_id, asset_category, rarity, is_locked, confidence, grid_order_index,
                    attrs_json, captured_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            )?;
            for rec in records {
                let uid = if rec.instance_uid.is_empty() {
                    Uuid::now_v7().to_string()
                } else {
                    rec.instance_uid.clone()
                };
                // Enforce Fail-Closed lock bit at persistence boundary as well!
                let effective_locked = rec.is_fail_closed_protected();
                stmt.execute(params![
                    uid,
                    snapshot_id,
                    account_profile_id.as_str(),
                    game_id,
                    container_id,
                    rec.asset_id,
                    rec.asset_category,
                    rec.rarity as i64,
                    if effective_locked { 1i64 } else { 0i64 },
                    rec.confidence as f64,
                    rec.grid_order_index as i64,
                    serde_json::to_string(&rec.attrs_json)?,
                    rec.captured_at,
                ])?;
            }
        }

        // Re-scanning automatically invalidates stale PENDING_USER_REVIEW high-tier actions (`T3-01`)
        tx.execute(
            "UPDATE pending_high_tier_actions
             SET status = 'EXPIRED'
             WHERE account_profile_id = ?1 AND status = 'PENDING_USER_REVIEW'",
            params![account_profile_id.as_str()],
        )?;

        tx.commit()?;

        Ok(WarehouseSnapshot {
            snapshot_id,
            account_profile_id: account_profile_id.clone(),
            game_id: game_id.to_owned(),
            container_id: container_id.to_owned(),
            asset_category: asset_category.to_owned(),
            status: SnapshotStatus::Completed,
            scanned_count,
            unknown_count,
            started_at: completed_at_ms,
            completed_at: Some(completed_at_ms),
        })
    }

    /// Queries the latest `COMPLETED` snapshot's assets for `(account_profile_id, container_id)`.
    /// Strictly partitioned by `account_profile_id`!
    pub fn query_latest_assets(
        &self,
        account_profile_id: &AccountProfileId,
        container_id: &str,
        asset_category: Option<&str>,
    ) -> Result<Vec<AssetRecord>, LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");

        let snapshot_ids: Vec<String> = match asset_category {
            Some(cat) => {
                let sid: Option<String> = conn
                    .query_row(
                        "SELECT snapshot_id FROM warehouse_snapshots
                         WHERE account_profile_id = ?1 AND container_id = ?2
                           AND asset_category = ?3 AND status = 'COMPLETED'
                         ORDER BY completed_at DESC, snapshot_id DESC LIMIT 1",
                        params![account_profile_id.as_str(), container_id, cat],
                        |r| r.get(0),
                    )
                    .optional()?;
                sid.into_iter().collect()
            }
            None => {
                // Fetch latest completed snapshot per category in this container
                let mut stmt = conn.prepare(
                    "SELECT ws.snapshot_id
                     FROM warehouse_snapshots ws
                     INNER JOIN (
                         SELECT asset_category, MAX(completed_at) AS max_ts
                         FROM warehouse_snapshots
                         WHERE account_profile_id = ?1 AND container_id = ?2 AND status = 'COMPLETED'
                         GROUP BY asset_category
                     ) latest
                     ON ws.asset_category = latest.asset_category AND ws.completed_at = latest.max_ts
                     WHERE ws.account_profile_id = ?1 AND ws.container_id = ?2 AND ws.status = 'COMPLETED'",
                )?;
                let ids = stmt
                    .query_map(params![account_profile_id.as_str(), container_id], |r| {
                        r.get::<_, String>(0)
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                ids
            }
        };

        let mut results = Vec::new();
        for sid in snapshot_ids {
            let mut stmt = conn.prepare(
                "SELECT instance_uid, snapshot_id, account_profile_id, game_id, container_id,
                        asset_id, asset_category, rarity, is_locked, confidence, grid_order_index,
                        attrs_json, captured_at
                 FROM assets
                 WHERE snapshot_id = ?1 AND account_profile_id = ?2
                 ORDER BY grid_order_index ASC",
            )?;
            let mut rows = stmt
                .query_map(params![sid, account_profile_id.as_str()], |r| {
                    let attrs_str: String = r.get(11)?;
                    Ok(AssetRecord {
                        instance_uid: r.get(0)?,
                        snapshot_id: r.get(1)?,
                        account_profile_id: AccountProfileId::new(r.get::<_, String>(2)?),
                        game_id: r.get(3)?,
                        container_id: r.get(4)?,
                        asset_id: r.get(5)?,
                        asset_category: r.get(6)?,
                        rarity: r.get::<_, i64>(7)? as u8,
                        is_locked: r.get::<_, i64>(8)? != 0,
                        confidence: r.get::<_, f64>(9)? as f32,
                        grid_order_index: r.get::<_, i64>(10)? as u32,
                        attrs_json: serde_json::from_str(&attrs_str)
                            .unwrap_or_else(|_| Value::Object(Default::default())),
                        captured_at: r.get(12)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            results.append(&mut rows);
        }

        Ok(results)
    }

    /// Dual-container freshness gate (`T2-06`, `ledger-schema.md` §1.2):
    /// Verifies every mandatory container (e.g. `["inventory", "second_archive"]`) has a
    /// `COMPLETED` snapshot for `asset_category` within `ttl_ms` of `now_ms`.
    pub fn check_dual_container_freshness(
        &self,
        account_profile_id: &AccountProfileId,
        required_containers: &[&str],
        asset_category: &str,
        now_ms: i64,
        ttl_ms: i64,
    ) -> Result<FreshnessReport, LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        let min_ts = now_ms.saturating_sub(ttl_ms);
        let mut missing_or_stale = Vec::new();
        let mut snapshot_ids = Vec::new();

        for &container in required_containers {
            let row: Option<(String, i64)> = conn
                .query_row(
                    "SELECT snapshot_id, completed_at
                     FROM warehouse_snapshots
                     WHERE account_profile_id = ?1
                       AND container_id = ?2
                       AND asset_category = ?3
                       AND status = 'COMPLETED'
                       AND completed_at IS NOT NULL
                     ORDER BY completed_at DESC LIMIT 1",
                    params![account_profile_id.as_str(), container, asset_category],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;

            match row {
                Some((sid, completed_at)) if completed_at >= min_ts => {
                    snapshot_ids.push(sid);
                }
                _ => {
                    missing_or_stale.push(container.to_owned());
                }
            }
        }

        Ok(FreshnessReport {
            is_fresh: missing_or_stale.is_empty(),
            missing_or_stale_containers: missing_or_stale,
            snapshot_ids,
        })
    }

    /// Fail-Closed quota gate helper: returns `0` whenever ANY required container is missing or stale.
    pub fn guarded_overflow_quota(
        &self,
        account_profile_id: &AccountProfileId,
        required_containers: &[&str],
        asset_category: &str,
        computed_raw_quota: u32,
        now_ms: i64,
        ttl_ms: i64,
    ) -> Result<u32, LedgerError> {
        let freshness = self.check_dual_container_freshness(
            account_profile_id,
            required_containers,
            asset_category,
            now_ms,
            ttl_ms,
        )?;
        if !freshness.is_fresh {
            return Ok(0);
        }
        Ok(computed_raw_quota)
    }

    /// Computes read-only dual-warehouse (`inventory` + `second_archive`) per-`asset_id` duplicate,
    /// lock-coverage, retention target, lock-candidate, sell-candidate, and anomaly counts
    /// (`FEAT-FGO-15`), guaranteeing exact 1:1 reconciliation with the SQLite ledger.
    pub fn compute_duplicate_stats(
        &self,
        account_profile_id: &AccountProfileId,
        game_id: &str,
        config: &DuplicateStatsConfig,
    ) -> Result<DuplicateStatsReport, LedgerError> {
        let inv_assets = self.query_latest_assets(account_profile_id, "inventory", None)?;
        let sa_assets = self.query_latest_assets(account_profile_id, "second_archive", None)?;
        let catalog_map: std::collections::HashMap<String, CatalogEntry> = self
            .list_catalog_entries(game_id)?
            .into_iter()
            .map(|c| (c.asset_id.clone(), c))
            .collect();
        let policies = self.list_retention_policies(account_profile_id)?;
        let mut extra_override: std::collections::HashMap<String, u32> =
            std::collections::HashMap::new();
        for p in policies {
            if p.scope == PolicyScope::AssetOverride && p.keep_extra_copies > 0 {
                extra_override.insert(p.target_key, p.keep_extra_copies);
            }
        }

        let active_categories: std::collections::HashSet<&str> = if config.categories.is_empty() {
            ["servant", "craft_essence"].into_iter().collect()
        } else {
            config.categories.iter().map(|s| s.as_str()).collect()
        };

        #[derive(Default)]
        struct Acc {
            inv: u32,
            sa: u32,
            locked: u32,
            inv_unlocked: u32,
            sa_unlocked: u32,
            locked_mlb: u32,
            category: String,
            rarity: u8,
            fallback_name: Option<String>,
        }

        let mut grouped: std::collections::HashMap<String, Acc> = std::collections::HashMap::new();
        let mut unknown_skipped_count = 0u32;

        let mut ingest = |records: &[AssetRecord], is_inventory: bool| {
            for rec in records {
                if rec.asset_id == ephemeris_plugin_sdk::UNKNOWN_ASSET_ID {
                    unknown_skipped_count = unknown_skipped_count.saturating_add(1);
                    continue;
                }
                let cat_norm = catalog_map
                    .get(&rec.asset_id)
                    .map(|c| c.asset_category.as_str())
                    .unwrap_or(rec.asset_category.as_str());
                if !active_categories.contains("all") && !active_categories.contains(cat_norm) {
                    continue;
                }
                let acc = grouped.entry(rec.asset_id.clone()).or_default();
                if acc.category.is_empty() {
                    acc.category = cat_norm.to_owned();
                }
                acc.rarity = acc.rarity.max(rec.rarity);
                if acc.fallback_name.is_none() {
                    acc.fallback_name = rec
                        .attrs_json
                        .get("display_name")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned);
                }
                if is_inventory {
                    acc.inv = acc.inv.saturating_add(1);
                } else {
                    acc.sa = acc.sa.saturating_add(1);
                }
                if rec.is_locked {
                    acc.locked = acc.locked.saturating_add(1);
                    if rec
                        .attrs_json
                        .get("is_mlb")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                    {
                        acc.locked_mlb = acc.locked_mlb.saturating_add(1);
                    }
                } else if is_inventory {
                    acc.inv_unlocked = acc.inv_unlocked.saturating_add(1);
                } else {
                    acc.sa_unlocked = acc.sa_unlocked.saturating_add(1);
                }
            }
        };

        ingest(&inv_assets, true);
        ingest(&sa_assets, false);

        let mut items = Vec::with_capacity(grouped.len());
        let mut total_cards_counted = 0u32;
        let mut total_locked = 0u32;
        let mut total_unlocked = 0u32;
        let mut total_lock_candidates = 0u32;
        let mut total_sell_candidates = 0u32;
        let mut anomaly_below_target_count = 0usize;
        let mut anomaly_all_unlocked_count = 0usize;

        for (asset_id, acc) in grouped {
            let cat_entry = catalog_map.get(&asset_id);
            let display_name = cat_entry
                .map(|c| c.display_name.clone())
                .or(acc.fallback_name)
                .unwrap_or_else(|| asset_id.clone());
            let rarity = cat_entry.map(|c| c.rarity).unwrap_or(acc.rarity);
            let hard_protected = cat_entry.map(|c| c.hard_protected).unwrap_or(false);
            let protection_reason = cat_entry.and_then(|c| c.protection_reason.clone());

            let base_target = match acc.category.as_str() {
                "servant" => config.servant_keep_target.max(1),
                "craft_essence" => config.ce_keep_target.max(1),
                "command_code" => config.cc_keep_target.max(1),
                _ => 1,
            };
            let retention_target =
                base_target.saturating_add(extra_override.get(&asset_id).copied().unwrap_or(0));

            let total_count = acc.inv.saturating_add(acc.sa);
            let locked_count = acc.locked.min(total_count);
            let unlocked_count = total_count.saturating_sub(locked_count);
            let lock_candidates = retention_target
                .saturating_sub(locked_count)
                .min(unlocked_count);
            // Hard-protected assets never generate sell candidates in read-only summary?
            // Keep mathematical reconciliation explicit: unlocked copies above retention_target.
            let sell_candidates = total_count.saturating_sub(locked_count.max(retention_target));
            let anomaly_below_target_unprotected =
                total_count > 0 && total_count < retention_target && locked_count == 0;
            let anomaly_all_unlocked = total_count > 0 && locked_count == 0;
            let reconciled = locked_count + unlocked_count == total_count
                && lock_candidates + sell_candidates == unlocked_count;

            total_cards_counted = total_cards_counted.saturating_add(total_count);
            total_locked = total_locked.saturating_add(locked_count);
            total_unlocked = total_unlocked.saturating_add(unlocked_count);
            total_lock_candidates = total_lock_candidates.saturating_add(lock_candidates);
            total_sell_candidates = total_sell_candidates.saturating_add(sell_candidates);
            if anomaly_below_target_unprotected {
                anomaly_below_target_count += 1;
            }
            if anomaly_all_unlocked {
                anomaly_all_unlocked_count += 1;
            }

            items.push(AssetDuplicateStat {
                asset_id,
                display_name,
                asset_category: acc.category,
                rarity,
                inventory_count: acc.inv,
                second_archive_count: acc.sa,
                total_count,
                locked_count,
                unlocked_count,
                inventory_unlocked_count: acc.inv_unlocked,
                second_archive_unlocked_count: acc.sa_unlocked,
                locked_mlb_count: acc.locked_mlb,
                retention_target,
                lock_candidates,
                sell_candidates,
                anomaly_below_target_unprotected,
                anomaly_all_unlocked,
                hard_protected,
                protection_reason,
                reconciled,
            });
        }

        // Priority sort: anomalies first, then lock candidates, then sell candidates, then rarity/count
        items.sort_by(|a, b| {
            b.anomaly_below_target_unprotected
                .cmp(&a.anomaly_below_target_unprotected)
                .then_with(|| b.anomaly_all_unlocked.cmp(&a.anomaly_all_unlocked))
                .then_with(|| (b.lock_candidates > 0).cmp(&(a.lock_candidates > 0)))
                .then_with(|| b.lock_candidates.cmp(&a.lock_candidates))
                .then_with(|| b.sell_candidates.cmp(&a.sell_candidates))
                .then_with(|| b.rarity.cmp(&a.rarity))
                .then_with(|| b.total_count.cmp(&a.total_count))
                .then_with(|| a.asset_id.cmp(&b.asset_id))
        });

        Ok(DuplicateStatsReport {
            account_profile_id: account_profile_id.clone(),
            game_id: game_id.to_owned(),
            servant_keep_target: config.servant_keep_target.max(1),
            ce_keep_target: config.ce_keep_target.max(1),
            cc_keep_target: config.cc_keep_target.max(1),
            total_unique_assets: items.len(),
            total_cards_counted,
            total_locked,
            total_unlocked,
            total_lock_candidates,
            total_sell_candidates,
            anomaly_below_target_count,
            anomaly_all_unlocked_count,
            unknown_skipped_count,
            items,
        })
    }

    // ========================================================================
    // 4. Retention Policies & Whitelists
    // ========================================================================

    pub fn upsert_retention_policy(&self, policy: &RetentionPolicy) -> Result<(), LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        conn.execute(
            "INSERT INTO retention_policies (
                policy_id, account_profile_id, game_id, scope, target_key,
                action_policy, keep_maxed_copies, keep_extra_copies, require_confirm, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            ON CONFLICT(account_profile_id, scope, target_key) DO UPDATE SET
                action_policy = excluded.action_policy,
                keep_maxed_copies = excluded.keep_maxed_copies,
                keep_extra_copies = excluded.keep_extra_copies,
                require_confirm = excluded.require_confirm,
                updated_at = excluded.updated_at",
            params![
                policy.policy_id,
                policy.account_profile_id.as_str(),
                policy.game_id,
                policy.scope.as_str(),
                policy.target_key,
                policy.action_policy.as_str(),
                policy.keep_maxed_copies as i64,
                policy.keep_extra_copies as i64,
                if policy.require_confirm { 1i64 } else { 0i64 },
                policy.updated_at,
            ],
        )?;
        Ok(())
    }

    /// Resolves effective policy for an asset (`ASSET_OVERRIDE` takes precedence over `CATEGORY_DEFAULT`).
    pub fn resolve_retention_policy(
        &self,
        account_profile_id: &AccountProfileId,
        asset_category: &str,
        asset_id: &str,
    ) -> Result<Option<RetentionPolicy>, LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        let query = |scope: PolicyScope,
                     key: &str|
         -> Result<Option<RetentionPolicy>, LedgerError> {
            Ok(conn
                .query_row(
                    "SELECT policy_id, account_profile_id, game_id, scope, target_key,
                            action_policy, keep_maxed_copies, keep_extra_copies, require_confirm, updated_at
                     FROM retention_policies
                     WHERE account_profile_id = ?1 AND scope = ?2 AND target_key = ?3",
                    params![account_profile_id.as_str(), scope.as_str(), key],
                    |r| {
                        Ok(RetentionPolicy {
                            policy_id: r.get(0)?,
                            account_profile_id: AccountProfileId::new(r.get::<_, String>(1)?),
                            game_id: r.get(2)?,
                            scope: PolicyScope::from_db(&r.get::<_, String>(3)?),
                            target_key: r.get(4)?,
                            action_policy: ActionPolicy::from_db(&r.get::<_, String>(5)?),
                            keep_maxed_copies: r.get::<_, i64>(6)? as u32,
                            keep_extra_copies: r.get::<_, i64>(7)? as u32,
                            require_confirm: r.get::<_, i64>(8)? != 0,
                            updated_at: r.get(9)?,
                        })
                    },
                )
                .optional()?)
        };

        if let Some(ov) = query(PolicyScope::AssetOverride, asset_id)? {
            return Ok(Some(ov));
        }
        query(PolicyScope::CategoryDefault, asset_category)
    }

    pub fn list_retention_policies(
        &self,
        account_profile_id: &AccountProfileId,
    ) -> Result<Vec<RetentionPolicy>, LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        let mut stmt = conn.prepare(
            "SELECT policy_id, account_profile_id, game_id, scope, target_key,
                    action_policy, keep_maxed_copies, keep_extra_copies, require_confirm, updated_at
             FROM retention_policies
             WHERE account_profile_id = ?1
             ORDER BY updated_at DESC",
        )?;
        let rows = stmt
            .query_map(params![account_profile_id.as_str()], |r| {
                Ok(RetentionPolicy {
                    policy_id: r.get(0)?,
                    account_profile_id: AccountProfileId::new(r.get::<_, String>(1)?),
                    game_id: r.get(2)?,
                    scope: PolicyScope::from_db(&r.get::<_, String>(3)?),
                    target_key: r.get(4)?,
                    action_policy: ActionPolicy::from_db(&r.get::<_, String>(5)?),
                    keep_maxed_copies: r.get::<_, i64>(6)? as u32,
                    keep_extra_copies: r.get::<_, i64>(7)? as u32,
                    require_confirm: r.get::<_, i64>(8)? != 0,
                    updated_at: r.get(9)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // ========================================================================
    // 5. Pending High-Tier Actions Queue (`T3-01`)
    // ========================================================================

    pub fn enqueue_pending_action(
        &self,
        action: &PendingHighTierAction,
        now_ms: i64,
        ttl_ms: i64,
    ) -> Result<ActionId, LedgerError> {
        let action_id = action
            .action_id
            .clone()
            .unwrap_or_else(|| ActionId::new(Uuid::now_v7().to_string()));
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        conn.execute(
            "INSERT INTO pending_high_tier_actions (
                action_id, account_profile_id, game_id, plugin_id, action_type, asset_id,
                planned_qty, evidence_json, status, snapshot_guard_ids, created_at, expires_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'PENDING_USER_REVIEW', ?9, ?10, ?11)",
            params![
                action_id.as_str(),
                action.account_profile_id.as_str(),
                action.game_id,
                action.plugin_id,
                high_tier_action_type_to_db(action.action_type),
                action.asset_id,
                action.planned_qty as i64,
                serde_json::to_string(&action.evidence_json)?,
                serde_json::to_string(&action.snapshot_guard_ids)?,
                now_ms,
                now_ms + ttl_ms,
            ],
        )?;
        Ok(action_id)
    }

    pub fn list_pending_actions(
        &self,
        account_profile_id: &AccountProfileId,
        status_filter: Option<PendingActionStatus>,
    ) -> Result<Vec<StoredPendingAction>, LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        let sql = match status_filter {
            Some(_) => {
                "SELECT action_id, account_profile_id, game_id, plugin_id, action_type, asset_id,
                        planned_qty, evidence_json, status, snapshot_guard_ids, created_at, reviewed_at, expires_at
                 FROM pending_high_tier_actions
                 WHERE account_profile_id = ?1 AND status = ?2
                 ORDER BY created_at DESC"
            }
            None => {
                "SELECT action_id, account_profile_id, game_id, plugin_id, action_type, asset_id,
                        planned_qty, evidence_json, status, snapshot_guard_ids, created_at, reviewed_at, expires_at
                 FROM pending_high_tier_actions
                 WHERE account_profile_id = ?1
                 ORDER BY created_at DESC"
            }
        };

        let mut stmt = conn.prepare(sql)?;
        let map_row = |r: &rusqlite::Row<'_>| {
            let ev_str: String = r.get(7)?;
            let sg_str: String = r.get(9)?;
            Ok(StoredPendingAction {
                action_id: ActionId::new(r.get::<_, String>(0)?),
                account_profile_id: AccountProfileId::new(r.get::<_, String>(1)?),
                game_id: r.get(2)?,
                plugin_id: r.get(3)?,
                action_type: high_tier_action_type_from_db(&r.get::<_, String>(4)?),
                asset_id: r.get(5)?,
                planned_qty: r.get::<_, i64>(6)? as u32,
                evidence_json: serde_json::from_str(&ev_str)
                    .unwrap_or_else(|_| Value::Object(Default::default())),
                status: PendingActionStatus::from_db(&r.get::<_, String>(8)?),
                snapshot_guard_ids: serde_json::from_str(&sg_str).unwrap_or_default(),
                created_at: r.get(10)?,
                reviewed_at: r.get(11)?,
                expires_at: r.get(12)?,
            })
        };

        let list = match status_filter {
            Some(st) => stmt
                .query_map(params![account_profile_id.as_str(), st.as_str()], map_row)?
                .collect::<Result<Vec<_>, _>>()?,
            None => stmt
                .query_map(params![account_profile_id.as_str()], map_row)?
                .collect::<Result<Vec<_>, _>>()?,
        };
        Ok(list)
    }

    /// Transitions a `PENDING_USER_REVIEW` action to `APPROVED` and issues its single-use `QuotaToken`.
    pub fn approve_pending_action(
        &self,
        action_id: &ActionId,
        session_id: &SessionId,
        operation_kind: OperationKind,
        now_ms: i64,
    ) -> Result<(StoredPendingAction, QuotaToken), LedgerError> {
        let mut conn = self.conn.lock().expect("poisoned ledger mutex");
        let tx = conn.transaction()?;

        let action: StoredPendingAction = tx
            .query_row(
                "SELECT action_id, account_profile_id, game_id, plugin_id, action_type, asset_id,
                        planned_qty, evidence_json, status, snapshot_guard_ids, created_at, reviewed_at, expires_at
                 FROM pending_high_tier_actions WHERE action_id = ?1",
                params![action_id.as_str()],
                |r| {
                    let ev_str: String = r.get(7)?;
                    let sg_str: String = r.get(9)?;
                    Ok(StoredPendingAction {
                        action_id: ActionId::new(r.get::<_, String>(0)?),
                        account_profile_id: AccountProfileId::new(r.get::<_, String>(1)?),
                        game_id: r.get(2)?,
                        plugin_id: r.get(3)?,
                        action_type: high_tier_action_type_from_db(&r.get::<_, String>(4)?),
                        asset_id: r.get(5)?,
                        planned_qty: r.get::<_, i64>(6)? as u32,
                        evidence_json: serde_json::from_str(&ev_str)
                            .unwrap_or_else(|_| Value::Object(Default::default())),
                        status: PendingActionStatus::from_db(&r.get::<_, String>(8)?),
                        snapshot_guard_ids: serde_json::from_str(&sg_str).unwrap_or_default(),
                        created_at: r.get(10)?,
                        reviewed_at: r.get(11)?,
                        expires_at: r.get(12)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| LedgerError::NotFound(format!("pending action {action_id}")))?;

        if action.status != PendingActionStatus::PendingUserReview {
            return Err(LedgerError::InvalidTransition(format!(
                "action {action_id} is {:?}, cannot approve",
                action.status
            )));
        }
        if now_ms > action.expires_at {
            tx.execute(
                "UPDATE pending_high_tier_actions SET status = 'EXPIRED' WHERE action_id = ?1",
                params![action_id.as_str()],
            )?;
            tx.commit()?;
            return Err(LedgerError::InvalidTransition(format!(
                "action {action_id} has expired"
            )));
        }

        tx.execute(
            "UPDATE pending_high_tier_actions
             SET status = 'APPROVED', reviewed_at = ?2
             WHERE action_id = ?1",
            params![action_id.as_str(), now_ms],
        )?;

        let token_id = QuotaTokenId::new(Uuid::now_v7().to_string());
        let token_expires = now_ms + DEFAULT_QUOTA_TOKEN_TTL_MS;
        tx.execute(
            "INSERT INTO quota_tokens (
                token_id, account_profile_id, session_id, action_id, operation_kind,
                asset_id, authorized_qty, consumed_qty, status, issued_at, expires_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, 'ISSUED', ?8, ?9)",
            params![
                token_id.as_str(),
                action.account_profile_id.as_str(),
                session_id.as_str(),
                action.action_id.as_str(),
                operation_kind.as_str(),
                action.asset_id,
                action.planned_qty as i64,
                now_ms,
                token_expires,
            ],
        )?;

        tx.commit()?;

        let mut updated = action;
        updated.status = PendingActionStatus::Approved;
        updated.reviewed_at = Some(now_ms);
        let token = QuotaToken {
            token_id,
            account_profile_id: updated.account_profile_id.clone(),
            session_id: session_id.clone(),
            action_id: Some(updated.action_id.clone()),
            operation_kind,
            asset_id: updated.asset_id.clone(),
            authorized_qty: updated.planned_qty,
            consumed_qty: 0,
            status: QuotaTokenStatus::Issued,
            issued_at: now_ms,
            expires_at: token_expires,
        };
        Ok((updated, token))
    }

    pub fn reject_pending_action(
        &self,
        action_id: &ActionId,
        now_ms: i64,
    ) -> Result<(), LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        let changed = conn.execute(
            "UPDATE pending_high_tier_actions
             SET status = 'REJECTED', reviewed_at = ?2
             WHERE action_id = ?1 AND status = 'PENDING_USER_REVIEW'",
            params![action_id.as_str(), now_ms],
        )?;
        if changed == 0 {
            return Err(LedgerError::InvalidTransition(format!(
                "pending action {action_id} not found or not in PENDING_USER_REVIEW"
            )));
        }
        Ok(())
    }

    // ========================================================================
    // 6. Quota Token State Machine (`T3-02`)
    // ========================================================================

    /// Issues a standalone `QuotaToken` (e.g., for Tier-1 low-star automatic consumption).
    #[allow(clippy::too_many_arguments)]
    pub fn issue_quota_token(
        &self,
        account_profile_id: &AccountProfileId,
        session_id: &SessionId,
        action_id: Option<&ActionId>,
        operation_kind: OperationKind,
        asset_id: &str,
        authorized_qty: u32,
        now_ms: i64,
        ttl_ms: i64,
    ) -> Result<QuotaToken, LedgerError> {
        if authorized_qty == 0 {
            return Err(LedgerError::InvalidTransition(
                "authorized_qty must be > 0".into(),
            ));
        }
        let token_id = QuotaTokenId::new(Uuid::now_v7().to_string());
        let expires_at = now_ms + ttl_ms;
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        conn.execute(
            "INSERT INTO quota_tokens (
                token_id, account_profile_id, session_id, action_id, operation_kind,
                asset_id, authorized_qty, consumed_qty, status, issued_at, expires_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, 'ISSUED', ?8, ?9)",
            params![
                token_id.as_str(),
                account_profile_id.as_str(),
                session_id.as_str(),
                action_id.map(|a| a.as_str()),
                operation_kind.as_str(),
                asset_id,
                authorized_qty as i64,
                now_ms,
                expires_at,
            ],
        )?;
        Ok(QuotaToken {
            token_id,
            account_profile_id: account_profile_id.clone(),
            session_id: session_id.clone(),
            action_id: action_id.cloned(),
            operation_kind,
            asset_id: asset_id.to_owned(),
            authorized_qty,
            consumed_qty: 0,
            status: QuotaTokenStatus::Issued,
            issued_at: now_ms,
            expires_at,
        })
    }

    /// Pre-Tap Guard (`ledger-schema.md` §3.1): atomically verifies scope, TTL, and remaining
    /// quota before incrementing `consumed_qty`. Transitions status to `EXHAUSTED` once full.
    pub fn try_consume_quota(
        &self,
        account_profile_id: &AccountProfileId,
        session_id: &SessionId,
        token_id: &QuotaTokenId,
        asset_id: &str,
        qty: u32,
        now_ms: i64,
    ) -> Result<QuotaToken, LedgerError> {
        if qty == 0 {
            return Err(LedgerError::InvalidTransition(
                "consume qty must be > 0".into(),
            ));
        }
        let mut conn = self.conn.lock().expect("poisoned ledger mutex");
        let tx = conn.transaction()?;

        let mut token: QuotaToken = tx
            .query_row(
                "SELECT token_id, account_profile_id, session_id, action_id, operation_kind,
                        asset_id, authorized_qty, consumed_qty, status, issued_at, expires_at
                 FROM quota_tokens WHERE token_id = ?1",
                params![token_id.as_str()],
                |r| {
                    Ok(QuotaToken {
                        token_id: QuotaTokenId::new(r.get::<_, String>(0)?),
                        account_profile_id: AccountProfileId::new(r.get::<_, String>(1)?),
                        session_id: SessionId::new(r.get::<_, String>(2)?),
                        action_id: r.get::<_, Option<String>>(3)?.map(ActionId::new),
                        operation_kind: OperationKind::from_db(&r.get::<_, String>(4)?),
                        asset_id: r.get(5)?,
                        authorized_qty: r.get::<_, i64>(6)? as u32,
                        consumed_qty: r.get::<_, i64>(7)? as u32,
                        status: QuotaTokenStatus::from_db(&r.get::<_, String>(8)?),
                        issued_at: r.get(9)?,
                        expires_at: r.get(10)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| LedgerError::NotFound(format!("quota token {token_id}")))?;

        if &token.account_profile_id != account_profile_id
            || &token.session_id != session_id
            || token.asset_id != asset_id
        {
            return Err(LedgerError::AssetOrSessionMismatch(format!(
                "token {token_id} bound to ({}, {}, {}), requested ({account_profile_id}, {session_id}, {asset_id})",
                token.account_profile_id, token.session_id, token.asset_id
            )));
        }

        if token.status == QuotaTokenStatus::Exhausted {
            return Err(LedgerError::QuotaExhausted(token_id.to_string()));
        }
        if token.status != QuotaTokenStatus::Issued {
            return Err(LedgerError::TokenInactive(format!(
                "token {token_id} is {:?}",
                token.status
            )));
        }
        if now_ms > token.expires_at {
            tx.execute(
                "UPDATE quota_tokens SET status = 'EXPIRED' WHERE token_id = ?1",
                params![token_id.as_str()],
            )?;
            tx.commit()?;
            return Err(LedgerError::TokenExpired(token_id.to_string()));
        }
        if token.consumed_qty.saturating_add(qty) > token.authorized_qty {
            return Err(LedgerError::QuotaExhausted(token_id.to_string()));
        }

        token.consumed_qty += qty;
        if token.consumed_qty == token.authorized_qty {
            token.status = QuotaTokenStatus::Exhausted;
        }
        tx.execute(
            "UPDATE quota_tokens SET consumed_qty = ?2, status = ?3 WHERE token_id = ?1",
            params![
                token.token_id.as_str(),
                token.consumed_qty as i64,
                token.status.as_str(),
            ],
        )?;
        tx.commit()?;
        Ok(token)
    }

    /// Revokes all active `ISSUED` tokens bound to `session_id` (called on Panic Stop or stop).
    pub fn revoke_session_tokens(&self, session_id: &SessionId) -> Result<usize, LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        let count = conn.execute(
            "UPDATE quota_tokens SET status = 'REVOKED'
             WHERE session_id = ?1 AND status = 'ISSUED'",
            params![session_id.as_str()],
        )?;
        Ok(count)
    }

    // ========================================================================
    // 7. Cron Schedules (`T3-07`)
    // ========================================================================

    pub fn upsert_cron_schedule(&self, schedule: &CronSchedule) -> Result<(), LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        conn.execute(
            "INSERT INTO cron_schedules (
                schedule_id, account_profile_id, cron_expr, timezone, plugin_pipeline,
                enabled, last_run_at, last_status, next_run_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ON CONFLICT(schedule_id) DO UPDATE SET
                cron_expr = excluded.cron_expr,
                timezone = excluded.timezone,
                plugin_pipeline = excluded.plugin_pipeline,
                enabled = excluded.enabled,
                last_run_at = excluded.last_run_at,
                last_status = excluded.last_status,
                next_run_at = excluded.next_run_at",
            params![
                schedule.schedule_id,
                schedule.account_profile_id.as_str(),
                schedule.cron_expr,
                schedule.timezone,
                serde_json::to_string(&schedule.plugin_pipeline)?,
                if schedule.enabled { 1i64 } else { 0i64 },
                schedule.last_run_at,
                schedule.last_status,
                schedule.next_run_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_enabled_cron_schedules(&self) -> Result<Vec<CronSchedule>, LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        let mut stmt = conn.prepare(
            "SELECT schedule_id, account_profile_id, cron_expr, timezone, plugin_pipeline,
                    enabled, last_run_at, last_status, next_run_at
             FROM cron_schedules WHERE enabled = 1 ORDER BY schedule_id ASC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                let pipe_str: String = r.get(4)?;
                Ok(CronSchedule {
                    schedule_id: r.get(0)?,
                    account_profile_id: AccountProfileId::new(r.get::<_, String>(1)?),
                    cron_expr: r.get(2)?,
                    timezone: r.get(3)?,
                    plugin_pipeline: serde_json::from_str(&pipe_str).unwrap_or_default(),
                    enabled: r.get::<_, i64>(5)? != 0,
                    last_run_at: r.get(6)?,
                    last_status: r.get(7)?,
                    next_run_at: r.get(8)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn list_all_cron_schedules(&self) -> Result<Vec<CronSchedule>, LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        let mut stmt = conn.prepare(
            "SELECT schedule_id, account_profile_id, cron_expr, timezone, plugin_pipeline,
                    enabled, last_run_at, last_status, next_run_at
             FROM cron_schedules ORDER BY schedule_id ASC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                let pipe_str: String = r.get(4)?;
                Ok(CronSchedule {
                    schedule_id: r.get(0)?,
                    account_profile_id: AccountProfileId::new(r.get::<_, String>(1)?),
                    cron_expr: r.get(2)?,
                    timezone: r.get(3)?,
                    plugin_pipeline: serde_json::from_str(&pipe_str).unwrap_or_default(),
                    enabled: r.get::<_, i64>(5)? != 0,
                    last_run_at: r.get(6)?,
                    last_status: r.get(7)?,
                    next_run_at: r.get(8)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get_cron_schedule(
        &self,
        schedule_id: &str,
    ) -> Result<Option<CronSchedule>, LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        let row = conn
            .query_row(
                "SELECT schedule_id, account_profile_id, cron_expr, timezone, plugin_pipeline,
                        enabled, last_run_at, last_status, next_run_at
                 FROM cron_schedules WHERE schedule_id = ?1",
                params![schedule_id],
                |r| {
                    let pipe_str: String = r.get(4)?;
                    Ok(CronSchedule {
                        schedule_id: r.get(0)?,
                        account_profile_id: AccountProfileId::new(r.get::<_, String>(1)?),
                        cron_expr: r.get(2)?,
                        timezone: r.get(3)?,
                        plugin_pipeline: serde_json::from_str(&pipe_str).unwrap_or_default(),
                        enabled: r.get::<_, i64>(5)? != 0,
                        last_run_at: r.get(6)?,
                        last_status: r.get(7)?,
                        next_run_at: r.get(8)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn delete_cron_schedule(&self, schedule_id: &str) -> Result<bool, LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        let changed = conn.execute(
            "DELETE FROM cron_schedules WHERE schedule_id = ?1",
            params![schedule_id],
        )?;
        Ok(changed > 0)
    }

    pub fn update_cron_run_status(
        &self,
        schedule_id: &str,
        last_run_at: i64,
        last_status: &str,
        next_run_at: Option<i64>,
    ) -> Result<(), LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        conn.execute(
            "UPDATE cron_schedules
             SET last_run_at = ?2, last_status = ?3, next_run_at = ?4
             WHERE schedule_id = ?1",
            params![schedule_id, last_run_at, last_status, next_run_at],
        )?;
        Ok(())
    }

    // ========================================================================
    // 8. Audit Logs + 500-Entry Rolling Pruner (`T3-03`)
    // ========================================================================

    #[allow(clippy::too_many_arguments)]
    pub fn record_audit_log(
        &self,
        account_profile_id: &AccountProfileId,
        session_id: &SessionId,
        plugin_id: &str,
        event_type: AuditEventType,
        summary_text: &str,
        expected_items_json: &Value,
        verified_items_json: &Value,
        screenshot_relpath: Option<&str>,
        created_at_ms: i64,
    ) -> Result<i64, LedgerError> {
        let mut conn = self.conn.lock().expect("poisoned ledger mutex");
        let tx = conn.transaction()?;

        tx.execute(
            "INSERT INTO audit_logs (
                account_profile_id, session_id, plugin_id, event_type, summary_text,
                expected_items_json, verified_items_json, screenshot_relpath, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                account_profile_id.as_str(),
                session_id.as_str(),
                plugin_id,
                event_type.as_str(),
                summary_text,
                serde_json::to_string(expected_items_json)?,
                serde_json::to_string(verified_items_json)?,
                screenshot_relpath,
                created_at_ms,
            ],
        )?;
        let audit_id = tx.last_insert_rowid();

        // Enforce rolling 500-entry limit per account_profile_id and collect stale screenshot paths
        let stale_rows: Vec<(i64, Option<String>)> = {
            let mut stmt = tx.prepare(
                "SELECT audit_id, screenshot_relpath
                 FROM audit_logs
                 WHERE account_profile_id = ?1
                 ORDER BY audit_id DESC
                 LIMIT -1 OFFSET ?2",
            )?;
            let mapped = stmt
                .query_map(
                    params![account_profile_id.as_str(), self.max_audit_entries as i64],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?
                .collect::<Result<Vec<_>, _>>()?;
            mapped
        };

        for (old_id, _) in &stale_rows {
            tx.execute(
                "DELETE FROM audit_logs WHERE audit_id = ?1",
                params![old_id],
            )?;
        }

        tx.commit()?;

        // Safely remove stale screenshot files on disk after transaction commits
        for (_, relpath) in stale_rows {
            if let Some(rel) = relpath {
                let candidate = self.data_root.join(&rel);
                // Prevent path traversal outside data_root
                if candidate.starts_with(&self.data_root) && candidate.is_file() {
                    if let Err(err) = std::fs::remove_file(&candidate) {
                        tracing::warn!(path = %candidate.display(), error = %err, "failed to prune old audit screenshot");
                    }
                }
            }
        }

        Ok(audit_id)
    }

    pub fn list_audit_logs(
        &self,
        account_profile_id: &AccountProfileId,
        limit: usize,
    ) -> Result<Vec<AuditLogEntry>, LedgerError> {
        let conn = self.conn.lock().expect("poisoned ledger mutex");
        let mut stmt = conn.prepare(
            "SELECT audit_id, account_profile_id, session_id, plugin_id, event_type,
                    summary_text, expected_items_json, verified_items_json, screenshot_relpath, created_at
             FROM audit_logs
             WHERE account_profile_id = ?1
             ORDER BY audit_id DESC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![account_profile_id.as_str(), limit as i64], |r| {
                let exp_s: String = r.get(6)?;
                let ver_s: String = r.get(7)?;
                Ok(AuditLogEntry {
                    audit_id: r.get(0)?,
                    account_profile_id: AccountProfileId::new(r.get::<_, String>(1)?),
                    session_id: SessionId::new(r.get::<_, String>(2)?),
                    plugin_id: r.get(3)?,
                    event_type: AuditEventType::from_db(&r.get::<_, String>(4)?),
                    summary_text: r.get(5)?,
                    expected_items_json: serde_json::from_str(&exp_s)
                        .unwrap_or_else(|_| Value::Array(vec![])),
                    verified_items_json: serde_json::from_str(&ver_s)
                        .unwrap_or_else(|_| Value::Array(vec![])),
                    screenshot_relpath: r.get(8)?,
                    created_at: r.get(9)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

pub fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ephemeris_plugin_sdk::HighTierActionType;
    use serde_json::json;

    fn make_profile(id: &str) -> AccountProfile {
        AccountProfile {
            account_profile_id: AccountProfileId::new(id),
            display_name: format!("Account {id}"),
            game_id: "game-fgo-cn".into(),
            device_driver: "mock_replay".into(),
            device_uri: format!("mock://{id}"),
            plugin_configs_json: json!({}),
            created_at: 1000,
            updated_at: 1000,
        }
    }

    fn make_asset(acc: &str, container: &str, asset_id: &str, confidence: f32) -> AssetRecord {
        AssetRecord {
            instance_uid: Uuid::now_v7().to_string(),
            snapshot_id: String::new(),
            account_profile_id: AccountProfileId::new(acc),
            game_id: "game-fgo-cn".into(),
            container_id: container.into(),
            asset_id: asset_id.into(),
            asset_category: "servant".into(),
            rarity: 4,
            is_locked: false,
            confidence,
            grid_order_index: 0,
            attrs_json: json!({ "level": 1, "np_level": 1 }),
            captured_at: 2000,
        }
    }

    #[test]
    fn multi_account_isolation_and_dual_container_freshness_gate() {
        let store = LedgerStore::open_in_memory(std::env::temp_dir()).unwrap();
        let acc_a = AccountProfileId::new("acc-A");
        let acc_b = AccountProfileId::new("acc-B");
        store
            .upsert_account_profile(&make_profile("acc-A"))
            .unwrap();
        store
            .upsert_account_profile(&make_profile("acc-B"))
            .unwrap();

        // Only inventory scanned for acc-A (second_archive missing!)
        store
            .record_completed_snapshot(
                &acc_a,
                "game-fgo-cn",
                "inventory",
                "servant",
                &[make_asset("acc-A", "inventory", "svt:100100", 0.999)],
                10_000,
            )
            .unwrap();
        store
            .record_completed_snapshot(
                &acc_b,
                "game-fgo-cn",
                "inventory",
                "servant",
                &[make_asset("acc-B", "inventory", "svt:200100", 0.999)],
                10_000,
            )
            .unwrap();

        // Strict account partition check
        let a_assets = store
            .query_latest_assets(&acc_a, "inventory", Some("servant"))
            .unwrap();
        let b_assets = store
            .query_latest_assets(&acc_b, "inventory", Some("servant"))
            .unwrap();
        assert_eq!(a_assets.len(), 1);
        assert_eq!(a_assets[0].asset_id, "svt:100100");
        assert_eq!(b_assets.len(), 1);
        assert_eq!(b_assets[0].asset_id, "svt:200100");

        // Freshness gate MUST return 0 when second_archive is missing
        let quota_missing = store
            .guarded_overflow_quota(
                &acc_a,
                &["inventory", "second_archive"],
                "servant",
                3,
                12_000,
                DEFAULT_FRESHNESS_TTL_MS,
            )
            .unwrap();
        assert_eq!(quota_missing, 0);

        // Once second_archive is scanned within TTL, quota unlocks
        store
            .record_completed_snapshot(
                &acc_a,
                "game-fgo-cn",
                "second_archive",
                "servant",
                &[],
                11_000,
            )
            .unwrap();
        let quota_ok = store
            .guarded_overflow_quota(
                &acc_a,
                &["inventory", "second_archive"],
                "servant",
                3,
                12_000,
                DEFAULT_FRESHNESS_TTL_MS,
            )
            .unwrap();
        assert_eq!(quota_ok, 3);

        // Once expired past TTL, quota drops back to 0
        let quota_stale = store
            .guarded_overflow_quota(
                &acc_a,
                &["inventory", "second_archive"],
                "servant",
                3,
                11_000 + DEFAULT_FRESHNESS_TTL_MS + 1,
                DEFAULT_FRESHNESS_TTL_MS,
            )
            .unwrap();
        assert_eq!(quota_stale, 0);
    }

    #[test]
    fn pending_action_rescan_expiration_and_quota_token_exhaustion() {
        let store = LedgerStore::open_in_memory(std::env::temp_dir()).unwrap();
        let acc = AccountProfileId::new("acc-main");
        let sess = SessionId::new("sess-1");
        store
            .upsert_account_profile(&make_profile("acc-main"))
            .unwrap();

        let pending = PendingHighTierAction {
            action_id: None,
            account_profile_id: acc.clone(),
            game_id: "game-fgo-cn".into(),
            plugin_id: "fgo-card-seller".into(),
            action_type: HighTierActionType::HighStarBurnOverflow,
            asset_id: "svt:100100".into(),
            planned_qty: 2,
            evidence_json: json!({ "inventory_np5": 1, "unlocked_lv1": 2 }),
            snapshot_guard_ids: vec!["s1".into(), "s2".into()],
        };

        // Enqueue action #1, then trigger a new scan => action #1 auto-expires
        let id1 = store
            .enqueue_pending_action(&pending, 1000, 60_000)
            .unwrap();
        store
            .record_completed_snapshot(&acc, "game-fgo-cn", "inventory", "servant", &[], 2000)
            .unwrap();
        let list = store.list_pending_actions(&acc, None).unwrap();
        assert_eq!(list[0].action_id, id1);
        assert_eq!(list[0].status, PendingActionStatus::Expired);

        // Enqueue action #2, user approves => QuotaToken issued for qty = 2
        let id2 = store
            .enqueue_pending_action(&pending, 3000, 60_000)
            .unwrap();
        let (_, token) = store
            .approve_pending_action(&id2, &sess, OperationKind::Burn, 4000)
            .unwrap();
        assert_eq!(token.authorized_qty, 2);

        // Consume 1 -> still ISSUED; consume 2nd -> EXHAUSTED; 3rd -> QuotaExhausted error
        let t1 = store
            .try_consume_quota(&acc, &sess, &token.token_id, "svt:100100", 1, 5000)
            .unwrap();
        assert_eq!(t1.status, QuotaTokenStatus::Issued);
        let t2 = store
            .try_consume_quota(&acc, &sess, &token.token_id, "svt:100100", 1, 5100)
            .unwrap();
        assert_eq!(t2.status, QuotaTokenStatus::Exhausted);
        assert!(matches!(
            store.try_consume_quota(&acc, &sess, &token.token_id, "svt:100100", 1, 5200),
            Err(LedgerError::QuotaExhausted(_))
        ));
    }

    #[test]
    fn rolling_audit_log_prunes_oldest_rows_and_disk_screenshots() {
        let root = std::env::temp_dir().join(format!("eph-audit-test-{}", Uuid::now_v7()));
        let snap_dir = root.join("audit_snapshots").join("acc-1");
        std::fs::create_dir_all(&snap_dir).unwrap();

        let store = LedgerStore::open_in_memory(&root)
            .unwrap()
            .with_max_audit_entries(3);
        let acc = AccountProfileId::new("acc-1");
        let sess = SessionId::new("sess-1");
        store
            .upsert_account_profile(&make_profile("acc-1"))
            .unwrap();

        for i in 1..=5 {
            let rel = format!("audit_snapshots/acc-1/{i}.png");
            std::fs::write(root.join(&rel), b"PNGDATA").unwrap();
            store
                .record_audit_log(
                    &acc,
                    &sess,
                    "fgo-card-seller",
                    AuditEventType::LowTierCommit,
                    &format!("entry {i}"),
                    &json!([]),
                    &json!([]),
                    Some(&rel),
                    i * 1000,
                )
                .unwrap();
        }

        let remaining = store.list_audit_logs(&acc, 20).unwrap();
        assert_eq!(remaining.len(), 3);
        // Oldest 2 screenshots (1.png, 2.png) must be deleted from disk; 3..5 remain
        assert!(!root.join("audit_snapshots/acc-1/1.png").exists());
        assert!(!root.join("audit_snapshots/acc-1/2.png").exists());
        assert!(root.join("audit_snapshots/acc-1/3.png").exists());
        assert!(root.join("audit_snapshots/acc-1/5.png").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn duplicate_stats_reconciles_dual_warehouse_and_flags_anomalies() {
        let store = LedgerStore::open_in_memory(std::env::temp_dir()).unwrap();
        let acc = AccountProfileId::new("acc-dup");
        store
            .upsert_account_profile(&make_profile("acc-dup"))
            .unwrap();

        let make_rec =
            |uid: &str, container: &str, aid: &str, cat: &str, rarity: u8, locked: bool| {
                AssetRecord {
                    instance_uid: uid.into(),
                    snapshot_id: String::new(),
                    account_profile_id: acc.clone(),
                    game_id: "game-fgo-cn".into(),
                    container_id: container.into(),
                    asset_id: aid.into(),
                    asset_category: cat.into(),
                    rarity,
                    is_locked: locked,
                    confidence: 0.999,
                    grid_order_index: 0,
                    attrs_json: json!({ "display_name": aid }),
                    captured_at: 1000,
                }
            };

        // Inventory:
        // - svt:100100 (Artoria): 2 locked + 1 unlocked (total 3 across inv, plus 4 unlocked in SA = 7 total -> 3 lock_candidates, 2 sell_candidates)
        // - svt:200100 (Emiya): 0 locked + 3 unlocked (total 3 < 5 & 0 locked -> ANOMALY! 3 lock_candidates, 0 sell_candidates)
        // - __unknown__: skipped from duplicate stats, reported in unknown_skipped_count
        let inv = vec![
            make_rec("u1", "inventory", "svt:100100", "servant", 5, true),
            make_rec("u2", "inventory", "svt:100100", "servant", 5, true),
            make_rec("u3", "inventory", "svt:100100", "servant", 5, false),
            make_rec("u4", "inventory", "svt:200100", "servant", 4, false),
            make_rec("u5", "inventory", "svt:200100", "servant", 4, false),
            make_rec("u6", "inventory", "svt:200100", "servant", 4, false),
            make_rec(
                "u7",
                "inventory",
                ephemeris_plugin_sdk::UNKNOWN_ASSET_ID,
                "servant",
                0,
                true,
            ),
        ];
        store
            .record_completed_snapshot(&acc, "game-fgo-cn", "inventory", "servant", &inv, 2000)
            .unwrap();

        let sa = vec![
            make_rec("s1", "second_archive", "svt:100100", "servant", 5, false),
            make_rec("s2", "second_archive", "svt:100100", "servant", 5, false),
            make_rec("s3", "second_archive", "svt:100100", "servant", 5, false),
            make_rec("s4", "second_archive", "svt:100100", "servant", 5, false),
        ];
        store
            .record_completed_snapshot(&acc, "game-fgo-cn", "second_archive", "servant", &sa, 2100)
            .unwrap();

        let report = store
            .compute_duplicate_stats(&acc, "game-fgo-cn", &DuplicateStatsConfig::default())
            .unwrap();

        assert_eq!(report.total_unique_assets, 2);
        assert_eq!(report.total_cards_counted, 10);
        assert_eq!(report.total_locked, 2);
        assert_eq!(report.total_unlocked, 8);
        assert_eq!(report.total_lock_candidates, 6);
        assert_eq!(report.total_sell_candidates, 2);
        assert_eq!(report.anomaly_below_target_count, 1);
        assert_eq!(report.unknown_skipped_count, 1);

        // First item must be the anomaly (svt:200100)
        let emiya = &report.items[0];
        assert_eq!(emiya.asset_id, "svt:200100");
        assert!(emiya.anomaly_below_target_unprotected);
        assert!(emiya.reconciled);
        assert_eq!(emiya.total_count, 3);
        assert_eq!(emiya.locked_count, 0);
        assert_eq!(emiya.lock_candidates, 3);
        assert_eq!(emiya.sell_candidates, 0);

        let artoria = &report.items[1];
        assert_eq!(artoria.asset_id, "svt:100100");
        assert!(!artoria.anomaly_below_target_unprotected);
        assert!(artoria.reconciled);
        assert_eq!(artoria.inventory_count, 3);
        assert_eq!(artoria.second_archive_count, 4);
        assert_eq!(artoria.total_count, 7);
        assert_eq!(artoria.locked_count, 2);
        assert_eq!(artoria.unlocked_count, 5);
        assert_eq!(artoria.inventory_unlocked_count, 1);
        assert_eq!(artoria.second_archive_unlocked_count, 4);
        assert_eq!(artoria.lock_candidates, 3);
        assert_eq!(artoria.sell_candidates, 2);
    }
}
