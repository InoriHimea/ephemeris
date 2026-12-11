//! Two-Stage Commit confirmation dialog 1:1 thumbnail verifier (`T3-05`, `ledger-schema.md` §3.1).
//!
//! Independently verifies that the multiset of thumbnails displayed inside the game's final
//! confirmation dialog (`Actual`) is strictly identical to the authorized multiset (`Expected`)
//! with every thumbnail matching at confidence `>= 0.995`. Any deviation triggers `PanicStop`.

use ephemeris_plugin_sdk::{ExpectedItem, FAIL_CLOSED_MIN_CONFIDENCE, UNKNOWN_ASSET_ID};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Single thumbnail recognized inside the confirmation dialog ROI `(360, 300, 1200, 380)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialogThumbnail {
    pub slot_index: usize,
    pub asset_id: String,
    pub confidence: f32,
}

/// Outcome of 1:1 confirmation dialog verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommitVerificationResult {
    Matched {
        verified_items: Vec<ExpectedItem>,
    },
    Mismatch {
        reason: String,
        expected: BTreeMap<String, u32>,
        actual: BTreeMap<String, u32>,
    },
}

/// Performs strict multiset equality verification (`Expected == Actual` and all confidences `>= 0.995`).
pub fn verify_confirmation_dialog(
    expected_items: &[ExpectedItem],
    actual_thumbnails: &[DialogThumbnail],
) -> CommitVerificationResult {
    let mut expected_map: BTreeMap<String, u32> = BTreeMap::new();
    for item in expected_items {
        if item.qty > 0 {
            *expected_map.entry(item.asset_id.clone()).or_insert(0) += item.qty;
        }
    }

    let mut actual_map: BTreeMap<String, u32> = BTreeMap::new();
    for thumb in actual_thumbnails {
        if thumb.asset_id == UNKNOWN_ASSET_ID || thumb.confidence < FAIL_CLOSED_MIN_CONFIDENCE {
            return CommitVerificationResult::Mismatch {
                reason: format!(
                    "confirmation dialog slot {} failed Fail-Closed confidence check (asset_id={}, confidence={:.4} < {:.3})",
                    thumb.slot_index, thumb.asset_id, thumb.confidence, FAIL_CLOSED_MIN_CONFIDENCE
                ),
                expected: expected_map,
                actual: actual_map,
            };
        }
        *actual_map.entry(thumb.asset_id.clone()).or_insert(0) += 1;
    }

    if expected_map.is_empty() {
        return CommitVerificationResult::Mismatch {
            reason: "expected item list is empty; refusing unverified commit".into(),
            expected: expected_map,
            actual: actual_map,
        };
    }

    if expected_map != actual_map {
        return CommitVerificationResult::Mismatch {
            reason: format!(
                "confirmation dialog 1:1 multiset mismatch: expected {expected_map:?}, actual {actual_map:?}"
            ),
            expected: expected_map,
            actual: actual_map,
        };
    }

    let verified_items = actual_map
        .into_iter()
        .map(|(asset_id, qty)| ExpectedItem { asset_id, qty })
        .collect();
    CommitVerificationResult::Matched { verified_items }
}
