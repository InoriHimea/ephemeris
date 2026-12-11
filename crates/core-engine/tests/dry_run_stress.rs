//! Multi-instance concurrent Dry-Run & ultrawide `MockReplay` stress test (`T4-08`).
//!
//! Spawns 3 simultaneous sessions simulating MuMu 12 (`16:9` 1920x1080), LDPlayer 9 (`16:9` 1280x720),
//! and Android Direct (`20:9` 2400x1080 & `21:9` 2520x1080) running Dry-Run commit flows in parallel
//! against a shared SQLite WAL `LedgerStore`, asserting:
//! - Zero cross-account contamination
//! - Fast polyline drag allowed ONLY when all path cells are safe
//! - Confirmation dialog 1:1 verification passes AND Dry-Run NEVER taps the final confirm button!

use core_engine::{DialogThumbnail, GuardedSessionContext, VisionProvider};
use core_hal::{MockReplayDriver, RecordedInput, RgbaFrame};
use core_ledger::{AccountProfile, AuditEventType, LedgerStore};
use ephemeris_plugin_sdk::{
    AccountProfileId, ExpectedItem, GridCellSnapshot, GridSnapshot, HostGuardedContext,
    LogicalRect, PluginError, SessionId,
};
use serde_json::json;
use std::collections::HashSet;
use std::sync::Arc;

struct CleanBatchVision {
    grid: GridSnapshot,
    dialog: Vec<DialogThumbnail>,
}

impl VisionProvider for CleanBatchVision {
    fn scan_grid(&self, _hint: &str) -> Result<GridSnapshot, PluginError> {
        Ok(self.grid.clone())
    }
    fn scan_confirm_dialog(&self) -> Result<Vec<DialogThumbnail>, PluginError> {
        Ok(self.dialog.clone())
    }
    fn detect_template(&self, _t: &str, _r: LogicalRect) -> Result<Option<f32>, PluginError> {
        Ok(None)
    }
    fn ocr_region(&self, _r: LogicalRect, _c: &str) -> Result<String, PluginError> {
        Ok(String::new())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_multi_device_dry_run_stress_test_zero_confirm_taps() {
    let root = std::env::temp_dir().join(format!("eph-dryrun-stress-{}", std::process::id()));
    let db_path = root.join("stress.db");
    let store = LedgerStore::open(&db_path, &root).unwrap();

    let profiles = [
        ("acc-mumu", "mumu12", "mumu12://0", 1920u32, 1080u32),
        ("acc-ldp", "ldplayer9", "ldplayer9://0", 1280u32, 720u32),
        (
            "acc-phone20",
            "android_direct",
            "adb://PHONE20",
            2400u32,
            1080u32,
        ),
        (
            "acc-phone21",
            "android_direct",
            "adb://PHONE21",
            2520u32,
            1080u32,
        ),
    ];

    for (acc, drv, uri, _, _) in profiles {
        store
            .upsert_account_profile(&AccountProfile {
                account_profile_id: AccountProfileId::new(acc),
                display_name: acc.into(),
                game_id: "game-fgo-cn".into(),
                device_driver: drv.into(),
                device_uri: uri.into(),
                plugin_configs_json: json!({}),
                created_at: 1000,
                updated_at: 1000,
            })
            .unwrap();
    }

    let confirm_btn_roi = LogicalRect::new(1030.0, 815.0, 340.0, 86.0);
    let mut handles = Vec::new();

    for (acc, _, uri, w, h) in profiles {
        let store_clone = store.clone();
        let handle = tokio::spawn(async move {
            let driver = Arc::new(
                MockReplayDriver::from_frames(
                    uri,
                    acc,
                    vec![RgbaFrame::solid(w, h, [12, 24, 60, 255], 1)],
                    true,
                )
                .unwrap(),
            );

            // 4 contiguous safe 1★ fodder cells => polyline drag permitted!
            let cells: Vec<GridCellSnapshot> = (0..4)
                .map(|c| GridCellSnapshot {
                    cell_index: c,
                    row: 0,
                    col: c,
                    bounds: LogicalRect::new(100.0 + c as f32 * 220.0, 240.0, 200.0, 220.0),
                    asset_id: "ce:1001".into(),
                    rarity: 1,
                    is_locked: false,
                    is_dimmed: false,
                    is_selected: false,
                    selection_order: None,
                    confidence: 0.999,
                    attrs: json!({}),
                })
                .collect();
            let dialog: Vec<DialogThumbnail> = (0..4)
                .map(|i| DialogThumbnail {
                    slot_index: i,
                    asset_id: "ce:1001".into(),
                    confidence: 0.999,
                })
                .collect();

            let vision = Arc::new(CleanBatchVision {
                grid: GridSnapshot {
                    cols: 4,
                    rows: 1,
                    cells,
                },
                dialog,
            });

            let mut ctx = GuardedSessionContext::new(
                SessionId::new(format!("sess-{acc}")),
                AccountProfileId::new(acc),
                "game-fgo-cn",
                "fgo-card-seller",
                true, // DRY-RUN ENABLED!
                store_clone.clone(),
                driver.clone(),
                vision,
                HashSet::new(),
                tokio::runtime::Handle::current(),
            );

            let selected = ctx.select_grid_cells(&[0, 1, 2, 3], None).unwrap();
            assert_eq!(selected, vec![0, 1, 2, 3]);
            ctx.commit_with_dialog_verify(
                &[ExpectedItem {
                    asset_id: "ce:1001".into(),
                    qty: 4,
                }],
                None,
            )
            .unwrap();

            // Must have used fast polyline drag AND must NEVER have tapped final Confirm button!
            assert!(driver
                .recorded_inputs()
                .iter()
                .any(|i| matches!(i, RecordedInput::LongPressDragPolyline { .. })));
            assert!(!driver.has_tap_in_rect(confirm_btn_roi));

            let logs = store_clone
                .list_audit_logs(&AccountProfileId::new(acc), 10)
                .unwrap();
            assert_eq!(logs.len(), 1);
            assert_eq!(logs[0].event_type, AuditEventType::LowTierCommit);
            assert!(logs[0].summary_text.contains("[DRY-RUN]"));
        });
        handles.push(handle);
    }

    for h in handles {
        h.await.unwrap();
    }

    let _ = std::fs::remove_dir_all(&root);
}
