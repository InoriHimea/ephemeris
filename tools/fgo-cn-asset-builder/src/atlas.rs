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

/// Minimal Atlas Academy CN Command Code JSON subset (`basic_command_code.json`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtlasCommandCode {
    pub id: u32,
    #[serde(default)]
    pub collection_no: u32,
    pub name: String,
    pub rarity: u8,
    #[serde(default)]
    pub face: Option<String>,
}

impl AtlasCommandCode {
    pub fn face_url(&self) -> Option<String> {
        self.face
            .as_ref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }
}

/// Localized & un-harmonized CN display-name mapping for servants whose official Atlas Academy CN
/// metadata uses Latin-only strings or Bilibili-harmonized aliases (Mooncell / fgo.wiki names).
pub fn localize_cn_servant_name(servant_id: u32, raw_name: &str) -> String {
    let trimmed = raw_name.trim();
    match servant_id {
        106300 => "帕森莉普〔Saber〕".to_owned(),
        303100 => "哪吒".to_owned(),
        303500 => "秦良玉".to_owned(),
        304400 => "虞美人〔Lancer〕".to_owned(),
        400800 => "爱德华·蒂奇".to_owned(),
        505200 => "武则天〔Caster〕".to_owned(),
        601100 => "荆轲".to_owned(),
        602700 => "武则天".to_owned(),
        603500 => "虞美人".to_owned(),
        604600 => "呼延灼".to_owned(),
        700300 => "吕布奉先".to_owned(),
        705200 => "呼延灼〔Berserker〕".to_owned(),
        1000100 => "帕森莉普".to_owned(),
        1000200 => "梅尔特莉莉丝".to_owned(),
        1000300 => "杀生院祈荒".to_owned(),
        1000900 => "帝王花".to_owned(),
        1001400 => "徐福".to_owned(),
        1001800 => "卡兹拉德罗普".to_owned(),
        1101900 => "徐福〔Avenger〕".to_owned(),
        2300400 => "杀生院祈荒〔MoonCancer〕".to_owned(),
        2500400 => "杨贵妃".to_owned(),
        2800900 => "幻想月姬".to_owned(),
        _ => trimmed.to_owned(),
    }
}

/// Converts `combineMaterial` (种火 EXP cards) and `statusUp` (芙芙 Fou cards) from Atlas Academy
/// CN `basic_svt.json` into canonical `CatalogEntry` rows.
///
/// All 7 main-class variants of a given `(rarity, name)` share byte-identical center portrait art
/// (differing only in the top-left class icon), while the `ALL`-class variant has a distinct
/// rainbow/white background. Grouping by `(entity_type, rarity, name)` and attaching both distinct
/// face URLs under one canonical `asset_id` prevents cross-class `margin = 0.0` collisions.
pub fn normalize_cn_materials(
    basic_svts: &[AtlasServant],
    pack_version: &str,
) -> Vec<CatalogEntry> {
    use std::collections::BTreeMap;

    // Key: (is_fou, rarity, name) -> Vec<&AtlasServant>
    let mut groups: BTreeMap<(bool, u8, String), Vec<&AtlasServant>> = BTreeMap::new();
    for svt in basic_svts {
        let is_exp = svt.entity_type == "combineMaterial"
            || svt.entity_type == "servantCombineExp"
            || svt.class_name == "exp";
        let is_fou = svt.entity_type == "statusUp";
        if !is_exp && !is_fou {
            continue;
        }
        groups
            .entry((is_fou, svt.rarity, svt.name.trim().to_owned()))
            .or_default()
            .push(svt);
    }

    let mut out = Vec::with_capacity(groups.len());
    for ((is_fou, rarity, name), mut members) in groups {
        members.sort_by_key(|m| m.id);
        let canonical = members[0];
        let asset_category = if is_fou { "fou" } else { "exp" };
        let asset_id = format!("{asset_category}:{}", canonical.id);

        // Keep at most 1 representative class-specific face + 1 ALL-class face (avoids downloading
        // 7 identical copies while capturing both class-colored and ALL-class rainbow artwork).
        let mut selected_urls: Vec<(String, String)> = Vec::new();
        let mut seen_urls: HashSet<String> = HashSet::new();
        for m in &members {
            let is_all = m.class_name.eq_ignore_ascii_case("all") || m.id % 10000 >= 7000;
            let tag = if is_all { "all" } else { "cls" };
            let already_has_tag = selected_urls.iter().any(|(t, _)| t == tag);
            if already_has_tag {
                continue;
            }
            if let Some(url) = m.face_url() {
                if seen_urls.insert(url.clone()) {
                    selected_urls.push((tag.to_owned(), url));
                }
            }
        }
        if selected_urls.is_empty() {
            for m in &members {
                if let Some(url) = m.face_url() {
                    if seen_urls.insert(url.clone()) {
                        selected_urls.push(("base".to_owned(), url));
                        break;
                    }
                }
            }
        }

        let primary_face = selected_urls.first().map(|(_, u)| u.clone());
        let face_urls_json: Vec<serde_json::Value> = selected_urls
            .iter()
            .map(|(tag, url)| json!({ "tag": tag, "url": url }))
            .collect();

        // 4★/5★ Gold Fous (流星/日轮/原初/终局之芙芙) are rare limited resources -> hard-protected!
        let (hard_protected, protection_reason) = if is_fou && rarity >= 4 {
            (
                true,
                Some("4★/5★ 金芙芙（稀有限定强化素材，默认硬保护）".to_owned()),
            )
        } else {
            (false, None)
        };

        out.push(CatalogEntry {
            game_id: FGO_CN_GAME_ID.into(),
            asset_id,
            asset_category: asset_category.into(),
            rarity,
            display_name: name,
            icon_hash: format!("v1:{asset_category}:{}", canonical.id),
            hard_protected,
            protection_reason,
            meta_json: json!({
                "collection_no": canonical.collection_no,
                "class_id": "ALL",
                "obtain_source": "quest",
                "burn_rare_prism": 0,
                "burn_mana_prism": canonical.sell_mana,
                "face_url": primary_face,
                "face_urls": face_urls_json,
                "member_ids": members.iter().map(|m| m.id).collect::<Vec<_>>(),
            }),
            pack_version: pack_version.to_owned(),
        });
    }

    out
}

/// Converts Atlas Academy CN Command Codes (`basic_command_code.json`) into `CatalogEntry` rows.
pub fn normalize_cn_command_codes(
    codes: &[AtlasCommandCode],
    pack_version: &str,
) -> Vec<CatalogEntry> {
    codes
        .iter()
        .map(|cc| CatalogEntry {
            game_id: FGO_CN_GAME_ID.into(),
            asset_id: format!("cc:{}", cc.id),
            asset_category: "command_code".into(),
            rarity: cc.rarity,
            display_name: cc.name.trim().to_owned(),
            icon_hash: format!("v1:cc:{}", cc.id),
            hard_protected: cc.rarity >= 4,
            protection_reason: if cc.rarity >= 4 {
                Some("高星指令纹章（活动/限定资产，默认硬保护）".to_owned())
            } else {
                None
            },
            meta_json: json!({
                "collection_no": cc.collection_no,
                "obtain_source": if cc.rarity >= 4 { "event" } else { "fp_common" },
                "face_url": cc.face_url(),
            }),
            pack_version: pack_version.to_owned(),
        })
        .collect()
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
                    "face_url": svt.face_url(),
                }),
                pack_version: pack_version.to_owned(),
            });
            continue;
        }
        // Skip non-obtainable enemy bosses (`99xxxxx`, e.g. Beast III/R) and battle-only
        // transformation forms (`collection_no == 0`, e.g. Super Aoko `2501500` / Hyde `600710`)
        // that never exist in a player's warehouse and would otherwise collide with playable faces.
        if svt.collection_no == 0 || (9_900_000..10_000_000).contains(&svt.id) {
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
                    "face_url": eq.face_url(),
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
