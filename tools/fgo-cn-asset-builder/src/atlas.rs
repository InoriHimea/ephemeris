//! Atlas Academy CN data ingestion, classification, and hard-protection annotator (`T2-01`).

use ephemeris_plugin_sdk::CatalogEntry;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;

pub const FGO_CN_GAME_ID: &str = "game-fgo-cn";

/// Known Friend Point gacha rare / story-unique servants that MUST be hard-protected against auto-burn/auto-NP.
/// Verified against Atlas Academy CN `nice_servant.json`:
/// - `1100100`: 安哥拉曼纽 (Angra Mainyu, 0★)
/// - `100300`: 阿尔托莉雅·潘德拉贡〔Lily〕 (Artoria Lily, 4★)
/// - `404200`: 哈贝特洛特 (Habetrot, 4★)
/// - `304900`: 玛丽·安宁 (Mary Anning, 1★)
/// - `204100`: 织田信胜 (Oda Nobukatsu, 1★)
/// - `2300700` / `2300800`: 岸波白野 (Kishinami Hakuno, 4★)
/// - `800100`: 玛修·基列莱特 (Mash, heroine)
pub const FP_RARE_SERVANT_IDS: &[u32] = &[
    1100100, 100300, 404200, 304900, 204100, 2300700, 2300800, 800100,
];

/// Coin metadata inside Atlas Academy `nice_servant.json` (`summonNum == 0` identifies 4★ welfare servants).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtlasServantCoin {
    #[serde(default)]
    pub summon_num: Option<u32>,
}

/// Minimal Atlas Academy CN servant JSON subset (compatible with both `nice_servant.json` and `basic_servant.json`).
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
    pub sell_rare_pri: Option<u32>,
    #[serde(default)]
    pub sell_mana: u32,
    #[serde(default)]
    pub coin: Option<AtlasServantCoin>,
    #[serde(default)]
    pub face: Option<String>,
    #[serde(default)]
    pub extra_assets: serde_json::Value,
}

impl AtlasServant {
    /// Extracts the primary stage-1 card face portrait URL from either `basic_servant` or `nice_servant`.
    pub fn face_url(&self) -> Option<String> {
        self.all_face_urls().into_iter().next().map(|(_, u)| u)
    }

    /// Extracts all distinct card face portrait URLs across ascension stages (`1..4`) and spiritron
    /// costumes (`extraAssets.faces.ascension` + `extraAssets.faces.costume`), deduplicated by URL.
    pub fn all_face_urls(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        let mut seen = HashSet::new();
        let mut push_url = |tag: String, url: &str| {
            let trimmed = url.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_owned()) {
                out.push((tag, trimmed.to_owned()));
            }
        };

        if let Some(asc) = self
            .extra_assets
            .get("faces")
            .and_then(|f| f.get("ascension"))
            .and_then(|v| v.as_object())
        {
            for stage in ["1", "2", "3", "4", "0"] {
                if let Some(u) = asc.get(stage).and_then(|v| v.as_str()) {
                    push_url(format!("asc{stage}"), u);
                }
            }
            for (k, v) in asc {
                if let Some(u) = v.as_str() {
                    push_url(format!("asc{k}"), u);
                }
            }
        }

        if let Some(cos) = self
            .extra_assets
            .get("faces")
            .and_then(|f| f.get("costume"))
            .and_then(|v| v.as_object())
        {
            for (k, v) in cos {
                if let Some(u) = v.as_str() {
                    push_url(format!("cos{k}"), u);
                }
            }
        }

        if let Some(ref u) = self.face {
            push_url("base".into(), u);
        }

        out
    }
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
    #[serde(default)]
    pub face: Option<String>,
}

impl AtlasEquip {
    pub fn face_url(&self) -> Option<String> {
        self.face
            .as_ref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }
}

/// Localized CN display-name fallback for a handful of servants whose Atlas Academy CN
/// metadata retains Latin-only strings (e.g. `Meltryllis`).
pub fn localize_cn_servant_name(servant_id: u32, raw_name: &str) -> String {
    let trimmed = raw_name.trim();
    if trimmed.is_ascii() {
        match servant_id {
            1000200 => return "梅尔特莉莉丝".to_owned(),
            1000300 => return "帕森莉普".to_owned(),
            1000900 => return "帝王花".to_owned(),
            _ => {}
        }
    }
    trimmed.to_owned()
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

        let is_welfare_4star = svt.rarity >= 4
            && match (
                svt.sell_rare_pri,
                svt.coin.as_ref().and_then(|c| c.summon_num),
            ) {
                (Some(0), _) => true,
                (Some(_), _) => false,
                (None, Some(0)) => true,
                (None, Some(_)) => false,
                (None, None) => svt.rarity == 4 && svt.entity_type == "normal",
            };

        let (obtain_source, hard_protected, protection_reason) =
            if svt.entity_type == "heroine" || fp_rare.contains(&svt.id) {
                (
                    "fp_rare",
                    true,
                    Some("友情池极稀有/女主从者（默认硬保护）".to_owned()),
                )
            } else if is_welfare_4star {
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

        let burn_rare_prism = svt
            .sell_rare_pri
            .unwrap_or(if hard_protected || is_welfare_4star {
                0
            } else if svt.rarity >= 5 {
                5
            } else if svt.rarity == 4 {
                1
            } else {
                0
            });

        let face_urls_json: Vec<serde_json::Value> = svt
            .all_face_urls()
            .into_iter()
            .map(|(tag, url)| json!({ "tag": tag, "url": url }))
            .collect();

        out.push(CatalogEntry {
            game_id: FGO_CN_GAME_ID.into(),
            asset_id: format!("svt:{}", svt.id),
            asset_category: "servant".into(),
            rarity: svt.rarity,
            display_name: localize_cn_servant_name(svt.id, &svt.name),
            icon_hash: format!("v1:svt:{}", svt.id),
            hard_protected,
            protection_reason,
            meta_json: json!({
                "collection_no": svt.collection_no,
                "class_id": svt.class_name,
                "obtain_source": obtain_source,
                "burn_rare_prism": burn_rare_prism,
                "burn_mana_prism": svt.sell_mana,
                "face_url": svt.face_url(),
                "face_urls": face_urls_json,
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
                "face_url": eq.face_url(),
                "clairvoyance_events": [],
            }),
            pack_version: pack_version.to_owned(),
        });
    }
    out
}
