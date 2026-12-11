//! Low-star CE Bomb (`Lv.50/55`) pipeline & `3★` CE MLB router (`T4-03`, `T4-04`).

use ephemeris_plugin_sdk::{AssetRecord, CatalogEntry};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Routing policy for non-clairvoyance regular `3★` Craft Essences (`T4-04`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreeStarCeRoute {
    #[default]
    FeedCeBomb,
    BurnManaPrism,
    Keep,
}

/// Next step in the low-star CE Bomb state machine (`T4-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CeBombStage {
    /// Step 1: Select a `1★/2★` base CE and IMMEDIATELY lock it (never unlock finished bombs!).
    SelectAndLockNewBase {
        base_asset_id: String,
        target_max_lv: u32,
    },
    /// Step 2: Limit-break the locked base with same-name unlocked copies until MLB (`Lv.50/55`).
    LimitBreakBase {
        base_asset_id: String,
        same_name_fodder_count: u32,
    },
    /// Step 3: Feed unlocked `1★~2★` CEs, CE EXP cards, and optionally `3★` CEs into the locked base.
    FeedFodder {
        base_asset_id: String,
        fodder_asset_ids: Vec<String>,
    },
    /// Step 4: Current bomb reached `Lv.50/55` — keep LOCKED in storage and advance to next bomb!
    BombCompletedKeepLocked {
        base_asset_id: String,
        achieved_lv: u32,
    },
    NoEligibleBaseOrFodder,
}

/// Checks whether a Craft Essence has upcoming Clairvoyance EX future event bonus protection.
pub fn has_clairvoyance_protection(catalog_entry: Option<&CatalogEntry>) -> bool {
    let Some(meta) = catalog_entry else {
        // Fail-Closed: missing catalog metadata => treat as protected!
        return true;
    };
    if meta.hard_protected {
        return true;
    }
    meta.meta_json
        .get("clairvoyance_events")
        .and_then(|v| v.as_array())
        .map(|arr| !arr.is_empty())
        .unwrap_or(false)
}

/// Evaluates the next CE Bomb action from the current inventory CEs and catalog metadata.
pub fn plan_next_ce_bomb_stage(
    inventory_ces: &[AssetRecord],
    catalog: &HashMap<String, CatalogEntry>,
    three_star_route: ThreeStarCeRoute,
) -> CeBombStage {
    // Look for an in-progress locked 1★/2★ CE bomb (rarity 1..=2, locked, level < max)
    let in_progress = inventory_ces.iter().find(|c| {
        c.asset_category == "craft_essence"
            && (1..=2).contains(&c.rarity)
            && c.is_locked
            && !c.is_fail_closed_protected_except_lock()
    });

    if let Some(base) = in_progress {
        let lv = base
            .attrs_json
            .get("level")
            .and_then(|v| v.as_u64())
            .unwrap_or(1) as u32;
        let is_mlb = base
            .attrs_json
            .get("is_mlb")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let max_lv = if base.rarity == 1 { 50 } else { 55 };

        if is_mlb && lv >= max_lv {
            return CeBombStage::BombCompletedKeepLocked {
                base_asset_id: base.asset_id.clone(),
                achieved_lv: lv,
            };
        }

        if !is_mlb {
            let same_name = inventory_ces
                .iter()
                .filter(|c| !c.is_fail_closed_protected() && c.asset_id == base.asset_id)
                .count() as u32;
            if same_name > 0 {
                return CeBombStage::LimitBreakBase {
                    base_asset_id: base.asset_id.clone(),
                    same_name_fodder_count: same_name.min(4),
                };
            }
        }

        // Gather safe unlocked fodder: 1★~2★ CEs, CE EXP cards, and optionally non-clairvoyance 3★ CEs
        let mut fodder = Vec::new();
        for c in inventory_ces {
            if c.is_fail_closed_protected() {
                continue;
            }
            if c.asset_category == "ce_exp" {
                fodder.push(c.asset_id.clone());
                continue;
            }
            if c.asset_category != "craft_essence" {
                continue;
            }
            let meta = catalog.get(&c.asset_id);
            if has_clairvoyance_protection(meta) {
                continue;
            }
            if (1..=2).contains(&c.rarity)
                || (c.rarity == 3 && three_star_route == ThreeStarCeRoute::FeedCeBomb)
            {
                fodder.push(c.asset_id.clone());
            }
        }
        if !fodder.is_empty() {
            fodder.truncate(20);
            return CeBombStage::FeedFodder {
                base_asset_id: base.asset_id.clone(),
                fodder_asset_ids: fodder,
            };
        }
    }

    // Otherwise pick an unlocked 1★/2★ CE to lock immediately as the new bomb base
    if let Some(new_base) = inventory_ces.iter().find(|c| {
        c.asset_category == "craft_essence"
            && (1..=2).contains(&c.rarity)
            && !c.is_fail_closed_protected()
            && !has_clairvoyance_protection(catalog.get(&c.asset_id))
    }) {
        let target_max_lv = if new_base.rarity == 1 { 50 } else { 55 };
        return CeBombStage::SelectAndLockNewBase {
            base_asset_id: new_base.asset_id.clone(),
            target_max_lv,
        };
    }

    CeBombStage::NoEligibleBaseOrFodder
}

trait AssetRecordExt {
    fn is_fail_closed_protected_except_lock(&self) -> bool;
}

impl AssetRecordExt for AssetRecord {
    fn is_fail_closed_protected_except_lock(&self) -> bool {
        self.asset_id == ephemeris_plugin_sdk::UNKNOWN_ASSET_ID
            || self.confidence < ephemeris_plugin_sdk::FAIL_CLOSED_MIN_CONFIDENCE
    }
}
