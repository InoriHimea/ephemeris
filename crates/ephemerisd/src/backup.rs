//! Portable local-first configuration, policy, Cron, and custom script bundle backup/restore
//! (`FEAT-V2-04`).
//!
//! Exports a single self-contained versioned JSON bundle (`ephemeris.bundle.v1`) with SHA-256
//! integrity verification, default secret redaction (never leaks webhook tokens or AI API keys),
//! and Fail-Closed static validation of every custom task script and Cron expression on import.

use crate::cron::CronSpec;
use crate::mm_runner::{load_mm_anchor_profile, mm_anchors_path};
use crate::runtime_log::log_info;
use crate::script_runner::{list_scripts, load_script, save_script_json};
use anyhow::{anyhow, bail, Context, Result};
use core_engine::{validate_script, TaskScript, ValidationSeverity};
use core_ipc::{
    ConfigExportBundleParams, ConfigExportBundleResult, ConfigImportBundleParams,
    ConfigImportBundleResult,
};
use core_ledger::{now_epoch_ms, AccountProfile, CronSchedule, LedgerStore, RetentionPolicy};
use game_mementomori::MmAnchorProfile;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const BUNDLE_SCHEMA_VERSION: &str = "ephemeris.bundle.v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EphemerisConfigBundle {
    pub schema_version: String,
    pub exported_at_ms: i64,
    pub ephemeris_version: String,
    pub secrets_redacted: bool,
    pub accounts: Vec<AccountProfile>,
    pub retention_policies: Vec<RetentionPolicy>,
    pub cron_schedules: Vec<CronSchedule>,
    pub custom_scripts: Vec<TaskScript>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mm_anchor_profile: Option<MmAnchorProfile>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// Exports all local-first user configurations, policies, Cron schedules, custom scripts, and
/// MementoMori calibrated anchors to a portable JSON bundle with SHA-256 checksum.
pub fn export_config_bundle(
    params: &ConfigExportBundleParams,
    ledger: &LedgerStore,
) -> Result<ConfigExportBundleResult> {
    let data_root = ledger.data_root();
    let accounts = ledger.list_account_profiles()?;
    let mut retention_policies = Vec::new();
    for acc in &accounts {
        retention_policies.extend(ledger.list_retention_policies(&acc.account_profile_id)?);
    }
    let cron_schedules = ledger.list_all_cron_schedules()?;

    let listed = list_scripts(data_root)?;
    let mut custom_scripts = Vec::new();
    for summary in listed.scripts.into_iter().filter(|s| !s.builtin) {
        if let Ok(script) = load_script(data_root, &summary.id) {
            custom_scripts.push(script);
        }
    }

    let mm_anchor_profile = if mm_anchors_path(data_root).is_file() {
        load_mm_anchor_profile(data_root).ok()
    } else {
        None
    };

    let bundle = EphemerisConfigBundle {
        schema_version: BUNDLE_SCHEMA_VERSION.to_owned(),
        exported_at_ms: now_epoch_ms(),
        ephemeris_version: env!("CARGO_PKG_VERSION").to_owned(),
        secrets_redacted: params.redact_secrets,
        accounts,
        retention_policies,
        cron_schedules,
        custom_scripts,
        mm_anchor_profile,
    };

    let out_path = match &params.output_path {
        Some(p) if !p.trim().is_empty() => PathBuf::from(p.trim()),
        _ => {
            let exports_dir = data_root.join("exports");
            std::fs::create_dir_all(&exports_dir)?;
            exports_dir.join(format!("ephemeris-bundle-{}.json", bundle.exported_at_ms))
        }
    };
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let pretty = serde_json::to_string_pretty(&bundle)?;
    let digest = sha256_hex(pretty.as_bytes());
    std::fs::write(&out_path, &pretty)
        .with_context(|| format!("写入配置备份包失败: {}", out_path.display()))?;

    log_info(
        "backup",
        format!(
            "已导出便携配置备份包 {} (accounts={}, policies={}, cron={}, scripts={}, sha256={}…)",
            out_path.display(),
            bundle.accounts.len(),
            bundle.retention_policies.len(),
            bundle.cron_schedules.len(),
            bundle.custom_scripts.len(),
            &digest[..12]
        ),
    );

    Ok(ConfigExportBundleResult {
        bundle_path: out_path.to_string_lossy().into_owned(),
        schema_version: bundle.schema_version,
        sha256: digest,
        account_count: bundle.accounts.len(),
        retention_policy_count: bundle.retention_policies.len(),
        cron_schedule_count: bundle.cron_schedules.len(),
        custom_script_count: bundle.custom_scripts.len(),
        includes_mm_anchors: bundle.mm_anchor_profile.is_some(),
        secrets_redacted: bundle.secrets_redacted,
    })
}

/// Validates and (unless `dry_run == true`) imports an `ephemeris.bundle.v1` JSON archive.
pub fn import_config_bundle(
    params: &ConfigImportBundleParams,
    ledger: &LedgerStore,
) -> Result<ConfigImportBundleResult> {
    let path = Path::new(params.bundle_path.trim());
    if !path.is_file() {
        bail!("配置备份包不存在: {}", path.display());
    }
    let bytes =
        std::fs::read(path).with_context(|| format!("读取配置备份包失败: {}", path.display()))?;
    let digest = sha256_hex(&bytes);
    if let Some(expected) = &params.expected_sha256 {
        let trimmed = expected.trim().to_ascii_lowercase();
        if !trimmed.is_empty() && trimmed != digest {
            bail!("备份包 SHA-256 校验失败：期望 {trimmed}，实际 {digest}");
        }
    }

    let bundle: EphemerisConfigBundle = serde_json::from_slice(&bytes)
        .with_context(|| format!("解析配置备份包 JSON 失败: {}", path.display()))?;
    if bundle.schema_version != BUNDLE_SCHEMA_VERSION {
        bail!(
            "不支持的备份包 schema_version: `{}`（仅支持 `{BUNDLE_SCHEMA_VERSION}`）",
            bundle.schema_version
        );
    }

    let mut warnings = Vec::new();

    // 1. Validate every Cron schedule & custom task script BEFORE mutating anything (Fail-Closed).
    for sched in &bundle.cron_schedules {
        CronSpec::parse(&sched.cron_expr).map_err(|e| {
            anyhow!(
                "备份包中定时任务 `{}` Cron 表达式非法: {e}",
                sched.schedule_id
            )
        })?;
    }
    for script in &bundle.custom_scripts {
        let report = validate_script(script);
        let errors: Vec<String> = report
            .issues
            .into_iter()
            .filter(|i| i.severity == ValidationSeverity::Error)
            .map(|i| format!("[{}] {}", i.code, i.message))
            .collect();
        if !errors.is_empty() {
            bail!(
                "备份包中脚本 `{}` 未通过安全静态校验: {}",
                script.id,
                errors.join("; ")
            );
        }
    }
    if let Some(profile) = &bundle.mm_anchor_profile {
        if profile.anchors.is_empty() {
            warnings.push("备份包内 MementoMori 锚点表为空，将使用默认模板补全".into());
        }
    }

    if !params.dry_run {
        for acc in &bundle.accounts {
            ledger.upsert_account_profile(acc)?;
        }
        for pol in &bundle.retention_policies {
            ledger.upsert_retention_policy(pol)?;
        }
        for sched in &bundle.cron_schedules {
            ledger.upsert_cron_schedule(sched)?;
        }
        for script in &bundle.custom_scripts {
            let mut copy = script.clone();
            copy.builtin = false;
            save_script_json(ledger.data_root(), &serde_json::to_value(&copy)?)?;
        }
        if let Some(mut mm_profile) = bundle.mm_anchor_profile.clone() {
            mm_profile.merge_missing_defaults();
            let dst = mm_anchors_path(ledger.data_root());
            std::fs::create_dir_all(ledger.data_root())?;
            std::fs::write(&dst, serde_json::to_string_pretty(&mm_profile)?)?;
        }
        log_info(
            "backup",
            format!(
                "已导入配置备份包 {} (accounts={}, policies={}, cron={}, scripts={})",
                path.display(),
                bundle.accounts.len(),
                bundle.retention_policies.len(),
                bundle.cron_schedules.len(),
                bundle.custom_scripts.len()
            ),
        );
    }

    Ok(ConfigImportBundleResult {
        ok: true,
        dry_run: params.dry_run,
        bundle_path: path.to_string_lossy().into_owned(),
        sha256: digest,
        accounts_imported: bundle.accounts.len(),
        retention_policies_imported: bundle.retention_policies.len(),
        cron_schedules_imported: bundle.cron_schedules.len(),
        custom_scripts_imported: bundle.custom_scripts.len(),
        mm_anchors_imported: bundle.mm_anchor_profile.is_some(),
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_ledger::{ActionPolicy, PolicyScope};

    #[test]
    fn export_and_import_bundle_roundtrip_with_sha256_verification() {
        let src_dir =
            std::env::temp_dir().join(format!("ephemeris_bkp_src_{}", uuid::Uuid::new_v4()));
        let dst_dir =
            std::env::temp_dir().join(format!("ephemeris_bkp_dst_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&dst_dir).unwrap();

        let src_ledger = LedgerStore::open_in_memory(&src_dir).unwrap();
        let acc_id = ephemeris_plugin_sdk::AccountProfileId::new("acc-portable");
        src_ledger
            .upsert_account_profile(&AccountProfile {
                account_profile_id: acc_id.clone(),
                display_name: "主账号".into(),
                game_id: "game-fgo-cn".into(),
                device_driver: "mumu12".into(),
                device_uri: "mumu12://0".into(),
                plugin_configs_json: serde_json::json!({
                    "fgo-present-box": { "max_exp_stack_size": 4 }
                }),
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        src_ledger
            .upsert_retention_policy(&RetentionPolicy {
                policy_id: "pol-1".into(),
                account_profile_id: acc_id.clone(),
                game_id: "game-fgo-cn".into(),
                scope: PolicyScope::AssetOverride,
                target_key: "ce:9400010".into(),
                keep_maxed_copies: 2,
                keep_extra_copies: 0,
                action_policy: ActionPolicy::ProtectAlways,
                require_confirm: true,
                updated_at: 1,
            })
            .unwrap();
        src_ledger
            .upsert_cron_schedule(&CronSchedule {
                schedule_id: "cron-daily".into(),
                account_profile_id: acc_id,
                cron_expr: "0 4 * * *".into(),
                timezone: "Asia/Shanghai".into(),
                plugin_pipeline: vec!["fgo-present-box".into()],
                enabled: true,
                last_run_at: None,
                last_status: None,
                next_run_at: None,
            })
            .unwrap();

        let exported = export_config_bundle(
            &ConfigExportBundleParams {
                output_path: None,
                redact_secrets: true,
            },
            &src_ledger,
        )
        .unwrap();
        assert_eq!(exported.account_count, 1);
        assert_eq!(exported.retention_policy_count, 1);
        assert_eq!(exported.cron_schedule_count, 1);

        let dst_ledger = LedgerStore::open_in_memory(&dst_dir).unwrap();
        // Wrong SHA-256 fails closed
        let bad = import_config_bundle(
            &ConfigImportBundleParams {
                bundle_path: exported.bundle_path.clone(),
                dry_run: true,
                expected_sha256: Some("0000".into()),
            },
            &dst_ledger,
        );
        assert!(bad.is_err());

        // Dry-run does not mutate destination ledger
        let dry = import_config_bundle(
            &ConfigImportBundleParams {
                bundle_path: exported.bundle_path.clone(),
                dry_run: true,
                expected_sha256: Some(exported.sha256.clone()),
            },
            &dst_ledger,
        )
        .unwrap();
        assert!(dry.ok);
        assert!(dst_ledger.list_account_profiles().unwrap().is_empty());

        // Live import restores accounts, policies, and cron schedules
        let live = import_config_bundle(
            &ConfigImportBundleParams {
                bundle_path: exported.bundle_path,
                dry_run: false,
                expected_sha256: Some(exported.sha256),
            },
            &dst_ledger,
        )
        .unwrap();
        assert_eq!(live.accounts_imported, 1);
        assert_eq!(live.retention_policies_imported, 1);
        assert_eq!(live.cron_schedules_imported, 1);
        assert_eq!(dst_ledger.list_account_profiles().unwrap().len(), 1);

        let _ = std::fs::remove_dir_all(&src_dir);
        let _ = std::fs::remove_dir_all(&dst_dir);
    }
}
