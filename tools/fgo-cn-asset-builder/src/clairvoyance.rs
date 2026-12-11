//! FGO CN Clairvoyance EX cross-matcher (`T2-02`).
//!
//! Ingests Atlas Academy JP `eventBonus` data for the ~12-month version lag window ahead of CN
//! and annotates matching CN Craft Essence `CatalogEntry` rows with `clairvoyance_events`.

use chrono::{DateTime, Datelike};
use ephemeris_plugin_sdk::CatalogEntry;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;

/// Approximate CN-vs-JP release lag (365 days in seconds).
pub const CN_JP_LAG_SECS: i64 = 365 * 24 * 60 * 60;

/// Minimal JP event descriptor from Atlas Academy JP `nice_event.json`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtlasJpEvent {
    pub id: u64,
    pub name: String,
    pub started_at: i64,
    pub ended_at: i64,
    /// Craft Essence IDs granting drop/damage bonus in this JP event.
    #[serde(default)]
    pub bonus_equip_ids: Vec<u32>,
}

/// Output entry written into `asset_catalog.meta_json.clairvoyance_events`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClairvoyanceEventRef {
    pub jp_event_id: u64,
    pub est_cn_date: String,
    pub name: String,
}

/// Cross-matches JP events whose estimated CN arrival (`jp.started_at + 1 year`) falls within
/// `[now_epoch_secs, now_epoch_secs + 365 days]` and writes `clairvoyance_events` onto matching CEs.
/// Returns the number of Craft Essences annotated with upcoming bonus events.
pub fn apply_clairvoyance_ex(
    catalog: &mut [CatalogEntry],
    jp_events: &[AtlasJpEvent],
    now_epoch_secs: i64,
) -> usize {
    let window_start = now_epoch_secs;
    let window_end = now_epoch_secs + CN_JP_LAG_SECS;

    let mut ce_map: HashMap<String, Vec<ClairvoyanceEventRef>> = HashMap::new();
    for ev in jp_events {
        let est_cn_start = ev.started_at + CN_JP_LAG_SECS;
        if est_cn_start < window_start || est_cn_start > window_end {
            continue;
        }
        let est_cn_date = DateTime::from_timestamp(est_cn_start, 0)
            .map(|dt| format!("{:04}-{:02}", dt.year(), dt.month()))
            .unwrap_or_else(|| "upcoming".into());

        for &equip_id in &ev.bonus_equip_ids {
            let asset_id = format!("ce:{equip_id}");
            let entry = ce_map.entry(asset_id).or_default();
            if !entry.iter().any(|x| x.jp_event_id == ev.id) {
                entry.push(ClairvoyanceEventRef {
                    jp_event_id: ev.id,
                    est_cn_date: est_cn_date.clone(),
                    name: ev.name.clone(),
                });
            }
        }
    }

    let mut annotated = 0usize;
    for entry in catalog.iter_mut() {
        if entry.asset_category != "craft_essence" {
            continue;
        }
        if let Some(events) = ce_map.get(&entry.asset_id) {
            if let Some(obj) = entry.meta_json.as_object_mut() {
                obj.insert(
                    "clairvoyance_events".into(),
                    serde_json::to_value(events).unwrap_or_else(|_| json!([])),
                );
            }
            annotated += 1;
        }
    }

    annotated
}
