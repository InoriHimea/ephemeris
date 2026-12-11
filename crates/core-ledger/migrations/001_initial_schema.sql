-- Ephemeris SQLite Schema v1 (spec-v1.1.0, docs/specs/ledger-schema.md)

CREATE TABLE IF NOT EXISTS account_profiles (
    account_profile_id TEXT PRIMARY KEY,
    display_name       TEXT NOT NULL,
    game_id            TEXT NOT NULL,
    device_driver      TEXT NOT NULL CHECK (
                           device_driver IN ('mumu12', 'ldplayer9', 'android_direct', 'mock_replay')
                       ),
    device_uri         TEXT NOT NULL,
    plugin_configs_json TEXT NOT NULL DEFAULT '{}',
    created_at         INTEGER NOT NULL,
    updated_at         INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_profiles_game ON account_profiles(game_id);

CREATE TABLE IF NOT EXISTS asset_catalog (
    game_id            TEXT NOT NULL,
    asset_id           TEXT NOT NULL,
    asset_category     TEXT NOT NULL,
    rarity             INTEGER NOT NULL,
    display_name       TEXT NOT NULL,
    icon_hash          TEXT NOT NULL,
    hard_protected     INTEGER NOT NULL DEFAULT 0 CHECK (hard_protected IN (0, 1)),
    protection_reason  TEXT,
    meta_json          TEXT NOT NULL DEFAULT '{}',
    pack_version       TEXT NOT NULL,
    updated_at         INTEGER NOT NULL,
    PRIMARY KEY (game_id, asset_id)
);

CREATE INDEX IF NOT EXISTS idx_catalog_cat_rarity
    ON asset_catalog(game_id, asset_category, rarity);

CREATE TABLE IF NOT EXISTS warehouse_snapshots (
    snapshot_id        TEXT PRIMARY KEY,
    account_profile_id TEXT NOT NULL REFERENCES account_profiles(account_profile_id) ON DELETE CASCADE,
    game_id            TEXT NOT NULL,
    container_id       TEXT NOT NULL,
    asset_category     TEXT NOT NULL,
    status             TEXT NOT NULL CHECK (status IN ('IN_PROGRESS', 'COMPLETED', 'ABORTED')),
    scanned_count      INTEGER NOT NULL DEFAULT 0,
    unknown_count      INTEGER NOT NULL DEFAULT 0,
    started_at         INTEGER NOT NULL,
    completed_at       INTEGER
);

CREATE INDEX IF NOT EXISTS idx_snapshots_latest
    ON warehouse_snapshots(account_profile_id, container_id, asset_category, status, completed_at DESC);

CREATE TABLE IF NOT EXISTS assets (
    instance_uid       TEXT PRIMARY KEY,
    snapshot_id        TEXT NOT NULL REFERENCES warehouse_snapshots(snapshot_id) ON DELETE CASCADE,
    account_profile_id TEXT NOT NULL REFERENCES account_profiles(account_profile_id) ON DELETE CASCADE,
    game_id            TEXT NOT NULL,
    container_id       TEXT NOT NULL,
    asset_id           TEXT NOT NULL,
    asset_category     TEXT NOT NULL,
    rarity             INTEGER NOT NULL DEFAULT 0,
    is_locked          INTEGER NOT NULL DEFAULT 1 CHECK (is_locked IN (0, 1)),
    confidence         REAL NOT NULL,
    grid_order_index   INTEGER NOT NULL,
    attrs_json         TEXT NOT NULL DEFAULT '{}',
    captured_at        INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_assets_lookup
    ON assets(account_profile_id, container_id, asset_id, is_locked);
CREATE INDEX IF NOT EXISTS idx_assets_snapshot
    ON assets(snapshot_id);

CREATE TABLE IF NOT EXISTS retention_policies (
    policy_id          TEXT PRIMARY KEY,
    account_profile_id TEXT NOT NULL REFERENCES account_profiles(account_profile_id) ON DELETE CASCADE,
    game_id            TEXT NOT NULL,
    scope              TEXT NOT NULL CHECK (scope IN ('CATEGORY_DEFAULT', 'ASSET_OVERRIDE')),
    target_key         TEXT NOT NULL,
    action_policy      TEXT NOT NULL CHECK (
                           action_policy IN ('PROTECT_ALWAYS', 'ALLOW_ENHANCE', 'ALLOW_BURN_OVERFLOW', 'FEED_CE_BOMB')
                       ),
    keep_maxed_copies  INTEGER NOT NULL DEFAULT 1,
    keep_extra_copies  INTEGER NOT NULL DEFAULT 0,
    require_confirm    INTEGER NOT NULL DEFAULT 1 CHECK (require_confirm IN (0, 1)),
    updated_at         INTEGER NOT NULL,
    UNIQUE (account_profile_id, scope, target_key)
);

CREATE TABLE IF NOT EXISTS pending_high_tier_actions (
    action_id          TEXT PRIMARY KEY,
    account_profile_id TEXT NOT NULL REFERENCES account_profiles(account_profile_id) ON DELETE CASCADE,
    game_id            TEXT NOT NULL,
    plugin_id          TEXT NOT NULL,
    action_type        TEXT NOT NULL CHECK (
                           action_type IN (
                               'HIGH_STAR_NP_UPGRADE',
                               'HIGH_STAR_CE_MLB',
                               'HIGH_STAR_BURN_OVERFLOW',
                               'RARE_MATERIAL_USE'
                           )
                       ),
    asset_id           TEXT NOT NULL,
    planned_qty        INTEGER NOT NULL CHECK (planned_qty > 0),
    evidence_json      TEXT NOT NULL,
    status             TEXT NOT NULL CHECK (
                           status IN ('PENDING_USER_REVIEW', 'APPROVED', 'EXECUTING', 'COMPLETED', 'REJECTED', 'EXPIRED')
                       ),
    snapshot_guard_ids TEXT NOT NULL,
    created_at         INTEGER NOT NULL,
    reviewed_at        INTEGER,
    expires_at         INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_pending_actions_ui
    ON pending_high_tier_actions(account_profile_id, status, created_at DESC);

CREATE TABLE IF NOT EXISTS quota_tokens (
    token_id           TEXT PRIMARY KEY,
    account_profile_id TEXT NOT NULL REFERENCES account_profiles(account_profile_id) ON DELETE CASCADE,
    session_id         TEXT NOT NULL,
    action_id          TEXT REFERENCES pending_high_tier_actions(action_id),
    operation_kind     TEXT NOT NULL CHECK (
                           operation_kind IN ('BURN', 'FEED_EXP', 'FEED_CE_BOMB', 'NP_UPGRADE', 'CE_MLB', 'RARE_MAT')
                       ),
    asset_id           TEXT NOT NULL,
    authorized_qty     INTEGER NOT NULL CHECK (authorized_qty > 0),
    consumed_qty       INTEGER NOT NULL DEFAULT 0 CHECK (consumed_qty >= 0 AND consumed_qty <= authorized_qty),
    status             TEXT NOT NULL CHECK (status IN ('ISSUED', 'EXHAUSTED', 'REVOKED', 'EXPIRED')),
    issued_at          INTEGER NOT NULL,
    expires_at         INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_tokens_active
    ON quota_tokens(account_profile_id, session_id, asset_id, status);

CREATE TABLE IF NOT EXISTS cron_schedules (
    schedule_id        TEXT PRIMARY KEY,
    account_profile_id TEXT NOT NULL REFERENCES account_profiles(account_profile_id) ON DELETE CASCADE,
    cron_expr          TEXT NOT NULL,
    timezone           TEXT NOT NULL DEFAULT 'Asia/Shanghai',
    plugin_pipeline    TEXT NOT NULL,
    enabled            INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    last_run_at        INTEGER,
    last_status        TEXT,
    next_run_at        INTEGER
);

CREATE TABLE IF NOT EXISTS audit_logs (
    audit_id           INTEGER PRIMARY KEY AUTOINCREMENT,
    account_profile_id TEXT NOT NULL REFERENCES account_profiles(account_profile_id) ON DELETE CASCADE,
    session_id         TEXT NOT NULL,
    plugin_id          TEXT NOT NULL,
    event_type         TEXT NOT NULL CHECK (
                           event_type IN (
                               'SCAN_COMPLETED',
                               'LOW_TIER_COMMIT',
                               'HIGH_TIER_APPROVED',
                               'HIGH_TIER_COMMIT',
                               'DRAG_FALLBACK_TO_TAP',
                               'PANIC_STOP_MISMATCH',
                               'PANIC_STOP_MANUAL'
                           )
                       ),
    summary_text       TEXT NOT NULL,
    expected_items_json TEXT NOT NULL DEFAULT '[]',
    verified_items_json TEXT NOT NULL DEFAULT '[]',
    screenshot_relpath TEXT,
    created_at         INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_audit_rolling
    ON audit_logs(account_profile_id, audit_id DESC);
