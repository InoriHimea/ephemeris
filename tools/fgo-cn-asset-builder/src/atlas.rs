//! Atlas Academy CN data ingestion, classification, and hard-protection annotator (`T2-01`).

use ephemeris_plugin_sdk::CatalogEntry;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;

pub const FGO_CN_GAME_ID: &str = "game-fgo-cn";

/// Known Friend Point gacha rare servants that MUST be hard-protected against auto-burn/auto-NP.
/// (Angra Mainyu, Artoria Pendragon [Lily], Habetrot, Mary Anning, Oda Nobukatsu)
pub const FP_RARE_SERVANT_IDS: &[u32] = &[1100500, 100600, 404200, 305100, 204200];

/// Minimal Atlas Academy CN servant JSON subset.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtlasServant {
    pub id: u32,
    #[serde(default)]
    pub collection_no: u32,
    pub name: String,
    #[serde(default)]
    pub class_name: String,
    pub rarity: u8,
    #[serde(default, rename = "type")]
    pub entity_type: String,
    #[serde(default)]
    pub flag: String,
    #[serde(default)]
    pub sell_rare_pri: u32,
    #[serde(default)]
    pub sell_mana: u32,
    #[serde(default)]
    pub extra_assets: serde_json::Value,
}

/// Minimal Atlas Academy CN Craft Essence / EXP item JSON subset.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtlasEquip {
    pub id: u32,
    #[serde(default)]
    pub collection_no: u32,
    pub name: String,
    pub rarity: u8,
    #[serde(default, rename = "type")]
    pub entity_type: String,
    #[serde(default)]
    pub flag: String,
    #[serde(default)]
    pub sell_rare_pri: u32,
    #[serde(default)]
    pub sell_mana: u32,
}

/// Converts raw Atlas Academy CN servants into normalized `CatalogEntry` rows with hard-protection rules.
pub fn normalize_cn_servants(servants: &[AtlasServant], pack_version: &str) -> Vec<CatalogEntry> {
    let fp_rare: HashSet<u32> = FP_RARE_SERVANT_IDS.iter().copied().collect();
    let mut out = Vec::with_capacity(servants.len());

    for svt in servants {
        let is_exp = svt.entity_type == "servantCombineExp" || svt.class_name == "exp";
        if is_exp {
            out.push(CatalogEntry {
                game_id: FGO_CN_GAME_ID.into(),
                asset_id: format!("exp:{}", svt.id),
                asset_category: "exp".into(),
                rarity: svt.rarity,
                display_name: svt.name.clone(),
                icon_hash: format!("v1:exp:{}", svt.id),
                hard_protected: false,
                protection_reason: None,
                meta_json: json!({
                    "collection_no": svt.collection_no,
                    "class_id": svt.class_name,
                    "obtain_source": "quest",
                    "burn_rare_prism": 0,
                    "burn_mana_prism": svt.sell_mana,
                }),
                pack_version: pack_version.to_owned(),
            });
            continue;
        }

        let (obtain_source, hard_protected, protection_reason) = if fp_rare.contains(&svt.id) {
            (
                "fp_rare",
                true,
                Some("友情池极稀有从者（默认硬保护）".to_owned()),
            )
        } else if svt.rarity >= 4 && svt.sell_rare_pri == 0 {
            (
                "welfare",
                true,
                Some("活动赠送/巡灵从者（变还 0 金方，硬保护）".to_owned()),
            )
        } else if svt.rarity <= 3 {
            ("fp_common", false, None)
        } else {
            ("gacha", false, None)
        };

        out.push(CatalogEntry {
            game_id: FGO_CN_GAME_ID.into(),
            asset_id: format!("svt:{}", svt.id),
            asset_category: "servant".into(),
            rarity: svt.rarity,
            display_name: svt.name.clone(),
            icon_hash: format!("v1:svt:{}", svt.id),
            hard_protected,
            protection_reason,
            meta_json: json!({
                "collection_no": svt.collection_no,
                "class_id": svt.class_name,
                "obtain_source": obtain_source,
                "burn_rare_prism": svt.sell_rare_pri,
                "burn_mana_prism": svt.sell_mana,
                "clairvoyance_events": [],
            }),
            pack_version: pack_version.to_owned(),
        });
    }

    out
}

/// Converts raw Atlas Academy CN Craft Essences & CE EXP cards into `CatalogEntry` rows.
pub fn normalize_cn_equips(equips: &[AtlasEquip], pack_version: &str) -> Vec<CatalogEntry> {
    let mut out = Vec::with_capacity(equips.len());
    for eq in equips {
        let is_ce_exp = eq.entity_type == "equipCombineExp"
            || eq.flag == "svtEquipExp"
            || eq.name.contains("经验值")
            || eq.name.contains("礼装EXP");
        if is_ce_exp {
            out.push(CatalogEntry {
                game_id: FGO_CN_GAME_ID.into(),
                asset_id: format!("ce_exp:{}", eq.id),
                asset_category: "ce_exp".into(),
                rarity: eq.rarity,
                display_name: eq.name.clone(),
                icon_hash: format!("v1:ce_exp:{}", eq.id),
                // Hard-protected against auto-selling (only fed into CE bombs)
                hard_protected: true,
                protection_reason: Some("概念礼装经验卡（严禁误卖，仅限搓丸子喂食）".to_owned()),
                meta_json: json!({
                    "collection_no": eq.collection_no,
                    "obtain_source": "event",
                    "burn_rare_prism": 0,
                    "burn_mana_prism": eq.sell_mana,
                    "clairvoyance_events": [],
                }),
                pack_version: pack_version.to_owned(),
            });
            continue;
        }

        let (obtain_source, hard_protected, protection_reason) = match eq.flag.as_str() {
            "svtEquipFriendShip" => (
                "bond",
                true,
                Some("从者羁绊礼装（唯一资产，永久硬保护）".to_owned()),
            ),
            "svtEquipChocolate" => (
                "valentine",
                true,
                Some("情人节回礼礼装（纪念资产，永久硬保护）".to_owned()),
            ),
            "svtEquipCampaign" => (
                "commemorative",
                true,
                Some("周年/纪念限定礼装（永久硬保护）".to_owned()),
            ),
            _ if eq.rarity == 5 => (
                "gacha",
                false,
                Some("5★ 概念礼装（变还 0 金方，默认全局只读保护，仅白名单放行）".to_owned()),
            ),
            _ => ("gacha", false, None),
        };

        out.push(CatalogEntry {
            game_id: FGO_CN_GAME_ID.into(),
            asset_id: format!("ce:{}", eq.id),
            asset_category: "craft_essence".into(),
            rarity: eq.rarity,
            display_name: eq.name.clone(),
            icon_hash: format!("v1:ce:{}", eq.id),
            hard_protected,
            protection_reason,
            meta_json: json!({
                "collection_no": eq.collection_no,
                "obtain_source": obtain_source,
                "burn_rare_prism": 0,
                "burn_mana_prism": eq.sell_mana,
                "clairvoyance_events": [],
            }),
            pack_version: pack_version.to_owned(),
        });
    }
    out
}
