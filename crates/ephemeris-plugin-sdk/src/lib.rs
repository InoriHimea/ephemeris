//! Ephemeris Plugin SDK (`MIT OR Apache-2.0`).
//!
//! Defines the cross-game foundational types, canonical `1920x1080` viewport coordinates,
//! Fail-Closed asset contracts, and capability-restricted `EphemerisPlugin` Host ABI.

pub mod plugin;
pub mod types;

pub use plugin::{EphemerisPlugin, HostGuardedContext, HostReadContext, PluginError};
pub use types::{
    AccountProfileId, ActionId, ApprovedStep, AssetRecord, CatalogEntry, ExecutionPlan,
    ExpectedItem, GridCellSnapshot, GridSnapshot, HighTierActionType, LogicalPoint, LogicalRect,
    LowTierPlan, PendingHighTierAction, PhysicalPoint, PhysicalSize, PlannedStep, PluginKind,
    PluginManifest, PluginPermissions, PluginRuntimeConfig, QuotaTokenId, RoiOverlayBox, SessionId,
    StepOutcome, ViewportTransform, FAIL_CLOSED_MIN_CONFIDENCE, LOGICAL_HEIGHT, LOGICAL_WIDTH,
    UNKNOWN_ASSET_ID,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_transform_roundtrip_20_9_phone() {
        // 2400x1080 phone: 16:9 effective area is 1920x1080 centered at offset_x = 240
        let vt = ViewportTransform {
            physical_width: 2400,
            physical_height: 1080,
            offset_x: 240,
            offset_y: 0,
            effective_width: 1920,
            effective_height: 1080,
        };
        let logical = LogicalPoint::new(960.0, 540.0);
        let phys = vt.logical_to_physical(logical);
        assert_eq!(phys, PhysicalPoint::new(1200, 540));

        let back = vt
            .physical_to_logical(phys)
            .expect("inside effective viewport");
        assert!((back.x - 960.0).abs() < 0.01);
        assert!((back.y - 540.0).abs() < 0.01);

        // Left decorative pillarbox must map to None
        assert!(vt
            .physical_to_logical(PhysicalPoint::new(100, 540))
            .is_none());
    }

    #[test]
    fn fail_closed_asset_protection_rules() {
        let mut record = AssetRecord {
            instance_uid: "u1".into(),
            snapshot_id: "s1".into(),
            account_profile_id: AccountProfileId::new("acc-1"),
            game_id: "game-fgo-cn".into(),
            container_id: "inventory".into(),
            asset_id: "svt:100100".into(),
            asset_category: "servant".into(),
            rarity: 3,
            is_locked: false,
            confidence: 0.998,
            grid_order_index: 0,
            attrs_json: serde_json::json!({}),
            captured_at: 1_700_000_000_000,
        };
        assert!(!record.is_fail_closed_protected());

        // Confidence below 0.995 must be Fail-Closed protected
        record.confidence = 0.994;
        assert!(record.is_fail_closed_protected());

        // Unknown sentinel must be Fail-Closed protected regardless of confidence
        record.confidence = 1.0;
        record.asset_id = UNKNOWN_ASSET_ID.into();
        assert!(record.is_fail_closed_protected());

        // Locked must always be Fail-Closed protected
        record.asset_id = "svt:100100".into();
        record.is_locked = true;
        assert!(record.is_fail_closed_protected());
    }

    #[test]
    fn unknown_grid_cell_defaults_to_locked() {
        let cell =
            GridCellSnapshot::unknown(0, 0, 0, LogicalRect::new(0.0, 0.0, 128.0, 140.0), 0.91);
        assert_eq!(cell.asset_id, UNKNOWN_ASSET_ID);
        assert!(cell.is_locked);
        assert!(cell.is_unknown());
    }

    #[test]
    fn plugin_manifest_deserializes_from_spec_fields() {
        let json = serde_json::json!({
            "schema_version": 1,
            "plugin_id": "fgo-card-seller",
            "name": "FGO 灵基变还安全清仓",
            "version": "1.0.0",
            "kind": "feature",
            "game_id": "game-fgo-cn",
            "min_core_version": "0.5.0",
            "requires": ["game-fgo-cn >= 1.0.0"],
            "author": "Ephemeris Official",
            "license": "MIT OR Apache-2.0",
            "runtime": {
                "entry_wasm": "logic.wasm",
                "memory_limit_mb": 64,
                "fuel_per_tick": 5000000
            },
            "permissions": {
                "vision_read": true,
                "ledger_read": true,
                "ledger_submit_pending": true,
                "hal_guarded_input": true
            }
        });
        let manifest: PluginManifest = serde_json::from_value(json).unwrap();
        assert_eq!(manifest.plugin_id, "fgo-card-seller");
        assert_eq!(manifest.kind, PluginKind::Feature);
        assert!(manifest.permissions.hal_guarded_input);
    }
}
