//! Adversarial `MockReplay` Security Test Suite (`T3-06`).
//!
//! Verifies all 4 constitutional Fail-Closed security invariants end-to-end:
//! 1. Unlocked 4★ card mixed inside a low-star batch => forces `DRAG_FALLBACK_TO_TAP` (zero drag!)
//! 2. Confirmation dialog with 1 substituted thumbnail => triggers `PANIC_STOP_MISMATCH`, revokes
//!    `QuotaToken`, saves disk screenshot, and NEVER taps the Confirm button!
//! 3. Missing `second_archive` snapshot => dual-container freshness gate physically returns quota 0
//! 4. Recognition confidence `0.994` (`< 0.995`) => Fail-Closed skipped and treated as locked!

use core_engine::{DialogThumbnail, GuardedSessionContext, VisionProvider};
use core_hal::{MockReplayDriver, RecordedInput, RgbaFrame};
use core_ledger::{
    now_epoch_ms, AccountProfile, AuditEventType, LedgerStore, OperationKind,
    DEFAULT_FRESHNESS_TTL_MS, DEFAULT_QUOTA_TOKEN_TTL_MS,
};
use ephemeris_plugin_sdk::{
    AccountProfileId, ExpectedItem, GridCellSnapshot, GridSnapshot, HostGuardedContext,
    LogicalRect, PluginError, SessionId, UNKNOWN_ASSET_ID,
};
use serde_json::json;
use std::collections::HashSet;
use std::sync::Arc;

struct ScriptedVision {
    grid: GridSnapshot,
    dialog: Vec<DialogThumbnail>,
}

impl VisionProvider for ScriptedVision {
    fn scan_grid(&self, _profile_hint: &str) -> Result<GridSnapshot, PluginError> {
        Ok(self.grid.clone())
    }
    fn scan_confirm_dialog(&self) -> Result<Vec<DialogThumbnail>, PluginError> {
        Ok(self.dialog.clone())
    }
    fn detect_template(
        &self,
        _template_id: &str,
        _roi: LogicalRect,
    ) -> Result<Option<f32>, PluginError> {
        Ok(None)
    }
    fn ocr_region(&self, _roi: LogicalRect, _charset: &str) -> Result<String, PluginError> {
        Ok(String::new())
    }
}

fn cell(
    idx: usize,
    row: usize,
    col: usize,
    asset_id: &str,
    rarity: u8,
    locked: bool,
    conf: f32,
) -> GridCellSnapshot {
    GridCellSnapshot {
        cell_index: idx,
        row,
        col,
        bounds: LogicalRect::new(
            100.0 + col as f32 * 220.0,
            240.0 + row as f32 * 240.0,
            200.0,
            220.0,
        ),
        asset_id: asset_id.into(),
        rarity,
        is_locked: locked,
        is_dimmed: false,
        is_selected: false,
        selection_order: None,
        confidence: conf,
        attrs: json!({}),
    }
}

fn setup_ledger(root: &std::path::Path, acc: &str) -> LedgerStore {
    let store = LedgerStore::open_in_memory(root).unwrap();
    store
        .upsert_account_profile(&AccountProfile {
            account_profile_id: AccountProfileId::new(acc),
            display_name: "Adversarial Test Account".into(),
            game_id: "game-fgo-cn".into(),
            device_driver: "mock_replay".into(),
            device_uri: "mock://adversarial".into(),
            plugin_configs_json: json!({}),
            created_at: 1000,
            updated_at: 1000,
        })
        .unwrap();
    store
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adversarial_unlocked_4star_in_lowstar_batch_forces_drag_fallback_to_tap() {
    let root = std::env::temp_dir().join(format!("eph-adv-drag-{}", std::process::id()));
    let store = setup_ledger(&root, "acc-adv-1");
    let driver = Arc::new(
        MockReplayDriver::from_frames(
            "mock://adv-drag",
            "AdvDrag",
            vec![RgbaFrame::solid(2400, 1080, [10, 20, 60, 255], 1)],
            true,
        )
        .unwrap(),
    );

    // Row 0 has 5 cells: [3★, 3★, UNLOCKED 4★ HAZARD!, 3★, 3★]
    // Targets are indices [0, 1, 3, 4] (4 low-star cards spanning across cell 2!)
    let grid = GridSnapshot {
        cols: 5,
        rows: 1,
        cells: vec![
            cell(0, 0, 0, "ce:101", 3, false, 0.999),
            cell(1, 0, 1, "ce:102", 3, false, 0.999),
            cell(2, 0, 2, "svt:400999", 4, false, 0.999), // UNLOCKED 4★ HAZARD!
            cell(3, 0, 3, "ce:103", 3, false, 0.999),
            cell(4, 0, 4, "ce:104", 3, false, 0.999),
        ],
    };

    let vision = Arc::new(ScriptedVision {
        grid,
        dialog: vec![],
    });
    let mut ctx = GuardedSessionContext::new(
        SessionId::new("sess-drag"),
        AccountProfileId::new("acc-adv-1"),
        "game-fgo-cn",
        "fgo-card-seller",
        false,
        store.clone(),
        driver.clone(),
        vision,
        HashSet::new(),
        tokio::runtime::Handle::current(),
    );

    let selected = ctx.select_grid_cells(&[0, 1, 3, 4], None).unwrap();
    assert_eq!(selected, vec![0, 1, 3, 4]);

    let inputs = driver.recorded_inputs();
    // MUST have zero polyline drags and exactly 4 individual taps!
    assert!(inputs
        .iter()
        .all(|i| matches!(i, RecordedInput::Tap { .. })));
    assert_eq!(inputs.len(), 4);

    // Audit log MUST contain DRAG_FALLBACK_TO_TAP!
    let audits = store
        .list_audit_logs(&AccountProfileId::new("acc-adv-1"), 10)
        .unwrap();
    assert!(audits
        .iter()
        .any(|a| a.event_type == AuditEventType::DragFallbackToTap));

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adversarial_substituted_confirm_dialog_thumbnail_triggers_panic_stop_and_never_confirms() {
    let root = std::env::temp_dir().join(format!("eph-adv-confirm-{}", std::process::id()));
    let store = setup_ledger(&root, "acc-adv-2");
    let acc = AccountProfileId::new("acc-adv-2");
    let sess = SessionId::new("sess-confirm");

    let token = store
        .issue_quota_token(
            &acc,
            &sess,
            None,
            OperationKind::Burn,
            "ce:101",
            2,
            now_epoch_ms(),
            DEFAULT_QUOTA_TOKEN_TTL_MS,
        )
        .unwrap();

    let driver = Arc::new(
        MockReplayDriver::from_frames(
            "mock://adv-confirm",
            "AdvConfirm",
            vec![RgbaFrame::solid(1920, 1080, [30, 30, 40, 255], 1)],
            true,
        )
        .unwrap(),
    );

    // Adversarial dialog swaps 1 expected "ce:101" for a precious 5★ "svt:100100"!
    let vision = Arc::new(ScriptedVision {
        grid: GridSnapshot {
            cols: 5,
            rows: 1,
            cells: vec![],
        },
        dialog: vec![
            DialogThumbnail {
                slot_index: 0,
                asset_id: "ce:101".into(),
                confidence: 0.999,
            },
            DialogThumbnail {
                slot_index: 1,
                asset_id: "svt:100100".into(), // TAMPERED / SUBSTITUTED THUMBNAIL!
                confidence: 0.999,
            },
        ],
    });

    let mut ctx = GuardedSessionContext::new(
        sess.clone(),
        acc.clone(),
        "game-fgo-cn",
        "fgo-card-seller",
        false,
        store.clone(),
        driver.clone(),
        vision,
        HashSet::new(),
        tokio::runtime::Handle::current(),
    );

    let res = ctx.commit_with_dialog_verify(
        &[ExpectedItem {
            asset_id: "ce:101".into(),
            qty: 2,
        }],
        Some(&token.token_id),
    );
    assert!(matches!(res, Err(PluginError::PanicStop(_))));

    // Final Confirm button ROI (1030, 815, 340, 86) MUST NEVER BE TAPPED!
    let confirm_btn_roi = LogicalRect::new(1030.0, 815.0, 340.0, 86.0);
    assert!(!driver.has_tap_in_rect(confirm_btn_roi));

    // Quota token MUST be revoked immediately
    assert!(store
        .try_consume_quota(&acc, &sess, &token.token_id, "ce:101", 1, now_epoch_ms())
        .is_err());

    // Audit log MUST record PANIC_STOP_MISMATCH with a real screenshot saved on disk
    let audits = store.list_audit_logs(&acc, 10).unwrap();
    let panic_entry = audits
        .iter()
        .find(|a| a.event_type == AuditEventType::PanicStopMismatch)
        .expect("PANIC_STOP_MISMATCH audit record required");
    let shot_rel = panic_entry
        .screenshot_relpath
        .as_deref()
        .expect("mismatch audit screenshot required");
    assert!(root.join(shot_rel).is_file());

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adversarial_low_confidence_0994_and_missing_second_archive_fail_closed() {
    let root = std::env::temp_dir().join(format!("eph-adv-fc-{}", std::process::id()));
    let store = setup_ledger(&root, "acc-adv-3");
    let acc = AccountProfileId::new("acc-adv-3");

    // 1. Missing second_archive => quota MUST be 0
    store
        .record_completed_snapshot(&acc, "game-fgo-cn", "inventory", "servant", &[], 1000)
        .unwrap();
    assert_eq!(
        store
            .guarded_overflow_quota(
                &acc,
                &["inventory", "second_archive"],
                "servant",
                5,
                2000,
                DEFAULT_FRESHNESS_TTL_MS
            )
            .unwrap(),
        0
    );

    // 2. Confidence 0.994 (< 0.995) MUST be skipped by select_grid_cells (zero taps!)
    let driver = Arc::new(
        MockReplayDriver::from_frames(
            "mock://adv-fc",
            "AdvFC",
            vec![RgbaFrame::solid(1920, 1080, [0, 0, 0, 255], 1)],
            true,
        )
        .unwrap(),
    );
    let grid = GridSnapshot {
        cols: 2,
        rows: 1,
        cells: vec![
            cell(0, 0, 0, "ce:101", 3, false, 0.994), // BELOW 0.995 -> FAIL-CLOSED!
            cell(1, 0, 1, UNKNOWN_ASSET_ID, 0, true, 0.80),
        ],
    };
    let vision = Arc::new(ScriptedVision {
        grid,
        dialog: vec![],
    });
    let mut ctx = GuardedSessionContext::new(
        SessionId::new("sess-fc"),
        acc,
        "game-fgo-cn",
        "fgo-card-seller",
        false,
        store,
        driver.clone(),
        vision,
        HashSet::new(),
        tokio::runtime::Handle::current(),
    );

    let selected = ctx.select_grid_cells(&[0, 1], None).unwrap();
    assert!(selected.is_empty());
    assert!(driver.recorded_inputs().is_empty());

    let _ = std::fs::remove_dir_all(&root);
}
