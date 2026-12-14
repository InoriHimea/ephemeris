//! Library entrypoint for `fgo-cn-asset-builder` (shared with `ephemerisd` local offline rebuilds).

pub mod atlas;
pub mod clairvoyance;
pub mod pack;

pub use atlas::{
    normalize_cn_command_codes, normalize_cn_equips, normalize_cn_materials, normalize_cn_servants,
    AtlasCommandCode, AtlasEquip, AtlasServant, AtlasServantCoin, FGO_CN_GAME_ID,
    FP_RARE_SERVANT_IDS,
};
pub use clairvoyance::{apply_clairvoyance_ex, AtlasJpEvent, ClairvoyanceEventRef, CN_JP_LAG_SECS};
pub use pack::{
    build_ephpack, sha256_hex, unpack_ephpack, PackManifest, UnpackedEphpack, THUMB_SIZE_PX,
};

#[cfg(test)]
mod tests {
    use super::*;
    use core_hal::{encode_rgba_to_png, RgbaFrame};
    use std::collections::BTreeMap;

    #[test]
    fn builds_and_verifies_ephpack_with_clairvoyance_and_hard_protections() {
        let servants = vec![
            AtlasServant {
                id: 100100,
                collection_no: 2,
                name: "阿尔托莉雅·潘德拉贡".into(),
                class_name: "saber".into(),
                rarity: 5,
                entity_type: "normal".into(),
                flag: "normal".into(),
                sell_rare_pri: Some(5),
                sell_mana: 5,
                coin: Some(AtlasServantCoin {
                    summon_num: Some(90),
                }),
                face: None,
                extra_assets: serde_json::Value::Null,
            },
            AtlasServant {
                id: 1100100, // Angra Mainyu (verified CN FP rare ID)
                collection_no: 107,
                name: "安哥拉曼纽".into(),
                class_name: "avenger".into(),
                rarity: 0,
                entity_type: "normal".into(),
                flag: "normal".into(),
                sell_rare_pri: Some(0),
                sell_mana: 0,
                coin: Some(AtlasServantCoin {
                    summon_num: Some(50),
                }),
                face: None,
                extra_assets: serde_json::Value::Null,
            },
            AtlasServant {
                id: 101000, // Welfare 4★ (detected via coin.summon_num == 0 in nice_servant.json)
                collection_no: 138,
                name: "伊丽莎白·巴托里〔勇者〕".into(),
                class_name: "saber".into(),
                rarity: 4,
                entity_type: "normal".into(),
                flag: "normal".into(),
                sell_rare_pri: None,
                sell_mana: 3,
                coin: Some(AtlasServantCoin {
                    summon_num: Some(0),
                }),
                face: None,
                extra_assets: serde_json::Value::Null,
            },
        ];

        let equips = vec![
            AtlasEquip {
                id: 9400010,
                collection_no: 100,
                name: "未来活动加成礼装".into(),
                rarity: 4,
                entity_type: "servantEquip".into(),
                flag: "normal".into(),
                sell_rare_pri: 0,
                sell_mana: 3,
                face: None,
            },
            AtlasEquip {
                id: 9400999,
                collection_no: 200,
                name: "某从者羁绊礼装".into(),
                rarity: 4,
                entity_type: "servantEquip".into(),
                flag: "svtEquipFriendShip".into(),
                sell_rare_pri: 0,
                sell_mana: 3,
                face: None,
            },
        ];

        let mut catalog = normalize_cn_servants(&servants, "fgo-cn-test");
        catalog.extend(normalize_cn_equips(&equips, "fgo-cn-test"));

        // Verify hard protection flags
        let gacha5 = catalog.iter().find(|c| c.asset_id == "svt:100100").unwrap();
        assert!(!gacha5.hard_protected);
        let angra = catalog
            .iter()
            .find(|c| c.asset_id == "svt:1100100")
            .unwrap();
        assert!(angra.hard_protected);
        let welfare = catalog.iter().find(|c| c.asset_id == "svt:101000").unwrap();
        assert!(welfare.hard_protected);
        let bond_ce = catalog.iter().find(|c| c.asset_id == "ce:9400999").unwrap();
        assert!(bond_ce.hard_protected);

        // Apply Clairvoyance EX for an event happening 6 months ahead of CN
        let now = 1_765_000_000i64;
        let jp_started_6m_ago = now - (180 * 86400);
        let jp_events = vec![AtlasJpEvent {
            id: 80452,
            name: "奏章联动复刻".into(),
            started_at: jp_started_6m_ago,
            ended_at: jp_started_6m_ago + 14 * 86400,
            bonus_equip_ids: vec![9400010],
        }];
        let annotated = apply_clairvoyance_ex(&mut catalog, &jp_events, now);
        assert_eq!(annotated, 1);

        let bonus_ce = catalog.iter().find(|c| c.asset_id == "ce:9400010").unwrap();
        assert_eq!(
            bonus_ce.meta_json["clairvoyance_events"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        // Pack into .ephpack with real icon PNG + template and verify unpack & SHA-256
        let tmp = std::env::temp_dir().join(format!("eph-pack-test-{}", std::process::id()));
        let icons_dir = tmp.join("icons");
        std::fs::create_dir_all(&icons_dir).unwrap();
        let icon = RgbaFrame::solid(128, 140, [90, 130, 210, 255], 0);
        encode_rgba_to_png(&icon, &icons_dir.join("svt_100100.png")).unwrap();

        let pack_path = tmp.join("fgo-cn-test.ephpack");
        let mut templates = BTreeMap::new();
        templates.insert("lock_icon.png".into(), b"FAKEPNG".to_vec());

        let manifest = build_ephpack(
            &pack_path,
            FGO_CN_GAME_ID,
            "fgo-cn-test",
            &catalog,
            Some(&icons_dir),
            &templates,
        )
        .unwrap();
        assert_eq!(manifest.catalog_count, 5);
        assert_eq!(manifest.feature_count, 5);

        let unpacked = unpack_ephpack(&pack_path).unwrap();
        assert_eq!(unpacked.catalog.len(), 5);
        assert_eq!(unpacked.feature_index.len(), 5);
        assert!(unpacked.templates.contains_key("lock_icon.png"));
        // Verify compact 56x56 offline JPEG thumbnail was bundled and verified
        let thumb = unpacked.thumbs.get("svt_100100.jpg").unwrap();
        assert!(thumb.len() > 100 && thumb[0] == 0xFF && thumb[1] == 0xD8);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn collapses_exp_and_fou_classes_and_localizes_harmonized_names() {
        let mk_mat = |id: u32, name: &str, class_name: &str, rarity: u8, ty: &str, face: &str| {
            AtlasServant {
                id,
                collection_no: 0,
                name: name.into(),
                class_name: class_name.into(),
                rarity,
                entity_type: ty.into(),
                flag: "normal".into(),
                sell_rare_pri: None,
                sell_mana: 1,
                coin: None,
                face: Some(face.into()),
                extra_assets: serde_json::Value::Null,
            }
        };
        let mats = vec![
            mk_mat(
                9701400,
                "睿智的猛火",
                "saber",
                4,
                "combineMaterial",
                "https://static.atlasacademy.io/CN/Faces/f_97014000.png",
            ),
            mk_mat(
                9702400,
                "睿智的猛火",
                "lancer",
                4,
                "combineMaterial",
                "https://static.atlasacademy.io/CN/Faces/f_97024000.png",
            ),
            mk_mat(
                9770400,
                "睿智的猛火",
                "ALL",
                4,
                "combineMaterial",
                "https://static.atlasacademy.io/CN/Faces/f_97704000.png",
            ),
            mk_mat(
                9501400,
                "英灵结晶·流星之芙芙",
                "saber",
                4,
                "statusUp",
                "https://static.atlasacademy.io/CN/Faces/f_95014000.png",
            ),
            mk_mat(
                9570400,
                "英灵结晶·流星之芙芙",
                "ALL",
                4,
                "statusUp",
                "https://static.atlasacademy.io/CN/Faces/f_95704000.png",
            ),
        ];
        let norm = normalize_cn_materials(&mats, "fgo-cn-test");
        assert_eq!(norm.len(), 2);
        let exp4 = norm.iter().find(|c| c.asset_category == "exp").unwrap();
        assert_eq!(exp4.asset_id, "exp:9701400");
        assert!(!exp4.hard_protected);
        assert_eq!(exp4.meta_json["face_urls"].as_array().unwrap().len(), 2);

        let fou4 = norm.iter().find(|c| c.asset_category == "fou").unwrap();
        assert_eq!(fou4.asset_id, "fou:9501400");
        assert!(fou4.hard_protected);
        assert_eq!(fou4.meta_json["face_urls"].as_array().unwrap().len(), 2);

        assert_eq!(atlas::localize_cn_servant_name(303100, "莲偶"), "哪吒");
        assert_eq!(
            atlas::localize_cn_servant_name(1000300, "瞑生院祈荒"),
            "杀生院祈荒"
        );
    }
}
