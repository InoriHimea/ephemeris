//! Button-label templates for the MementoMori harvest and the gem-cost dialog reader.
//!
//! The templates are crops of real `1920x1080` frames (zh-TW client, MuMu 12) embedded at build
//! time. They are matched on local contrast (see [`core_vision::GlyphTemplate`]), so only the
//! label strokes count, never the stone/gold backdrop of the button.
//!
//! Two jobs:
//! - **locate**: find where a button really is, and whether it is on screen at all, instead of
//!   trusting an estimated coordinate (`locate_button`);
//! - **guard**: recognise the confirmation dialog the game shows before anything costs gems
//!   (`需要 N` / `取消` / `確定`) and tell a free `需要 0` from a paid one (`gem_cost_state`).

use core_hal::{decode_png_bytes_to_rgba, RgbaFrame};
use core_vision::{find_glyph, GlyphMatch, GlyphTemplate};
use ephemeris_plugin_sdk::LogicalRect;
use std::collections::HashMap;
use std::sync::OnceLock;

/// `(key, png bytes, minimum score)`. Scores come from the live matrix (36 real frames): a
/// template reached 0.95-1.00 where its label was on screen, and at most 0.40 on a page whose
/// button carries a different label (0.61 for the gift box's `全部領取` under the fountain's
/// template, which is never looked for outside the fountain).
const SOURCES: &[(&str, &[u8], f32)] = &[
    (
        "sweep",
        include_bytes!("../assets/mm_templates/sweep.png") as &[u8],
        0.65,
    ),
    (
        "claim_all",
        include_bytes!("../assets/mm_templates/claim_all.png") as &[u8],
        0.55,
    ),
    // The arena's `挑戰` is a small dark button: the tower's light `挑戰` scores only 0.25 on it.
    (
        "arena_challenge",
        include_bytes!("../assets/mm_templates/arena_challenge.png") as &[u8],
        0.65,
    ),
    // The fountain's claim button is gold with a dark outline: the gift box label scores only
    // 0.61 on it, so it has a template of its own.
    (
        "claim_fountain",
        include_bytes!("../assets/mm_templates/claim_fountain.png") as &[u8],
        0.65,
    ),
    (
        "claim_gift_all",
        include_bytes!("../assets/mm_templates/claim_gift_all.png") as &[u8],
        0.55,
    ),
    (
        "claim_row",
        include_bytes!("../assets/mm_templates/claim_row.png") as &[u8],
        0.65,
    ),
    (
        "fast_battle",
        include_bytes!("../assets/mm_templates/fast_battle.png") as &[u8],
        0.60,
    ),
    (
        "cancel",
        include_bytes!("../assets/mm_templates/cancel.png") as &[u8],
        0.60,
    ),
    (
        "close",
        include_bytes!("../assets/mm_templates/close.png") as &[u8],
        0.60,
    ),
    // `戰鬥開始` shares `戰鬥` with the fast-battle dialog's `高速戰鬥`, where it scores 0.61.
    (
        "start_battle",
        include_bytes!("../assets/mm_templates/start_battle.png") as &[u8],
        0.70,
    ),
    (
        "need",
        include_bytes!("../assets/mm_templates/need.png") as &[u8],
        0.55,
    ),
    (
        "zero",
        include_bytes!("../assets/mm_templates/zero.png") as &[u8],
        0.80,
    ),
    // Cropped from a user screenshot rescaled to 1080p; it reaches 0.46 on pages with no
    // battle-skip icon (decorative scroll work), so it is not matched more leniently than that.
    (
        "battle_skip",
        include_bytes!("../assets/mm_templates/battle_skip.png") as &[u8],
        0.60,
    ),
];

pub struct MmTemplate {
    pub template: GlyphTemplate,
    pub min_score: f32,
}

fn registry() -> &'static HashMap<&'static str, MmTemplate> {
    static REGISTRY: OnceLock<HashMap<&'static str, MmTemplate>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut map = HashMap::new();
        for (key, bytes, min_score) in SOURCES {
            let Ok(frame) = decode_png_bytes_to_rgba(bytes, 0) else {
                continue;
            };
            if let Some(template) = GlyphTemplate::from_rgba(&frame.data, frame.width, frame.height)
            {
                map.insert(
                    *key,
                    MmTemplate {
                        template,
                        min_score: *min_score,
                    },
                );
            }
        }
        map
    })
}

/// Looks a template up by key.
pub fn mm_template(key: &str) -> Option<&'static MmTemplate> {
    registry().get(key)
}

/// Finds `key` inside `search` of a normalized `1920x1080` frame.
pub fn locate_template(frame: &RgbaFrame, key: &str, search: LogicalRect) -> Option<GlyphMatch> {
    let t = mm_template(key)?;
    find_glyph(
        &frame.data,
        frame.width,
        frame.height,
        &t.template,
        search,
        t.min_score,
    )
}

/// The search window used for a button whose estimated rect is `anchor`: the rect grown by
/// `pad_x`/`pad_y` on every side, so a button that sits a little off the estimate is still found.
pub fn search_window(anchor: LogicalRect, pad_x: f32, pad_y: f32) -> LogicalRect {
    LogicalRect::new(
        (anchor.x - pad_x).max(0.0),
        (anchor.y - pad_y).max(0.0),
        anchor.width + 2.0 * pad_x,
        anchor.height + 2.0 * pad_y,
    )
}

/// What the confirmation dialog on screen asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GemCostState {
    /// No `需要 N` cost row on screen.
    NoCostRow,
    /// A cost row reading `需要 0` — free (e.g. the daily free fast battle).
    Free,
    /// A cost row that is anything but a confirmed `0`: treat as spending gems.
    Paid,
}

/// Distance from the `需要` label centre to the centre of the first digit, measured on the live
/// dialog (label at x=668, the `0` at x=731).
const DIGIT_OFFSET_X: f32 = 63.0;
/// Where the cost row can appear: the dialog area, away from the nav bar and the top bar.
const COST_ROW_SEARCH: LogicalRect = LogicalRect {
    x: 300.0,
    y: 220.0,
    width: 1320.0,
    height: 600.0,
};

/// Reads the `需要 N` row of a gem-cost dialog.
///
/// Fail-closed: only a `0` that sits exactly where the first digit goes, with nothing after it,
/// is `Free`. `3,000` is `Paid` even though it contains zeros, because its first glyph is a `3`.
/// A dialog this cannot read as `Free` is `Paid`, never `NoCostRow`, once the label was found.
pub fn gem_cost_state(frame: &RgbaFrame) -> GemCostState {
    let Some(need) = locate_template(frame, "need", COST_ROW_SEARCH) else {
        return GemCostState::NoCostRow;
    };
    let digit_cx = need.center.x + DIGIT_OFFSET_X;
    // `zero` is 34x46: a window 20px wider/taller than it lets its centre drift ±10px of the slot.
    let first_digit = LogicalRect::new(digit_cx - 27.0, need.center.y - 33.0, 54.0, 66.0);
    let Some(zero) = locate_template(frame, "zero", first_digit) else {
        return GemCostState::Paid;
    };
    // The `0` must be centred on the first-digit slot and the bar to its right must be empty.
    if (zero.center.x - digit_cx).abs() > 8.0 || (zero.center.y - need.center.y).abs() > 8.0 {
        return GemCostState::Paid;
    }
    if text_ink_right_of(frame, zero.center.x + 24.0, need.center.y) {
        return GemCostState::Paid;
    }
    GemCostState::Free
}

/// `true` when there are glyph strokes in the cost bar from `x_from` for 100px (a second digit, a
/// comma...). The empty bar is a smooth grey, so any strong local contrast means text. The span is
/// kept short of the bar's right end (about 350px past the label), whose edge would read as ink.
fn text_ink_right_of(frame: &RgbaFrame, x_from: f32, cy: f32) -> bool {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let x0 = x_from.max(0.0) as usize;
    let x1 = ((x_from + 100.0) as usize).min(w);
    let y0 = (cy - 10.0).max(0.0) as usize;
    let y1 = ((cy + 10.0) as usize).min(h);
    if x1 <= x0 + 4 || y1 <= y0 + 4 {
        return false;
    }
    let luma = |x: usize, y: usize| -> f32 {
        let i = (y * w + x) * 4;
        0.299 * f32::from(frame.data[i])
            + 0.587 * f32::from(frame.data[i + 1])
            + 0.114 * f32::from(frame.data[i + 2])
    };
    let mut strong = 0usize;
    for y in y0..y1 {
        for x in x0..x1 - 1 {
            if (luma(x, y) - luma(x + 1, y)).abs() > 40.0 {
                strong += 1;
            }
        }
    }
    strong > 24
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_embedded_template_decodes_and_has_structure() {
        for (key, _, _) in SOURCES {
            assert!(
                mm_template(key).is_some(),
                "template `{key}` failed to load"
            );
        }
        assert!(mm_template("nope").is_none());
    }

    #[test]
    fn search_window_grows_the_anchor_and_stays_on_screen() {
        let w = search_window(LogicalRect::new(10.0, 20.0, 100.0, 50.0), 40.0, 30.0);
        assert_eq!((w.x, w.y, w.width, w.height), (0.0, 0.0, 180.0, 110.0));
    }

    /// Solid 1920x1080 backdrop with a label template pasted at `(x, y)` (top-left).
    fn frame_with(key: &str, x: u32, y: u32) -> RgbaFrame {
        let bytes = SOURCES.iter().find(|(k, _, _)| *k == key).unwrap().1;
        let tpl = decode_png_bytes_to_rgba(bytes, 0).unwrap();
        let mut frame = RgbaFrame::solid(1920, 1080, [150, 148, 146, 255], 0);
        for ty in 0..tpl.height {
            for tx in 0..tpl.width {
                let s = ((ty * tpl.width + tx) * 4) as usize;
                let d = (((y + ty) * 1920 + x + tx) * 4) as usize;
                frame.data[d..d + 4].copy_from_slice(&tpl.data[s..s + 4]);
            }
        }
        frame
    }

    #[test]
    fn locates_a_label_where_it_was_pasted_and_not_elsewhere() {
        let frame = frame_with("sweep", 1570, 866);
        let m = locate_template(
            &frame,
            "sweep",
            LogicalRect::new(1400.0, 800.0, 520.0, 200.0),
        )
        .expect("sweep label must be found");
        assert!((m.center.x - 1630.0).abs() <= 1.5 && (m.center.y - 894.0).abs() <= 1.5);
        // The same label is not found in a window that does not contain it...
        assert!(locate_template(
            &frame,
            "sweep",
            LogicalRect::new(100.0, 100.0, 400.0, 200.0)
        )
        .is_none());
        // ...and the arena's `挑戰` (a different label on a similar dark button) is not mistaken
        // for it. Confusing the two would start a battle instead of sweeping.
        assert!(locate_template(
            &frame,
            "arena_challenge",
            LogicalRect::new(1400.0, 800.0, 520.0, 200.0)
        )
        .is_none());
    }

    #[test]
    fn gem_cost_reader_is_fail_closed() {
        // No cost row at all.
        let plain = RgbaFrame::solid(1920, 1080, [150, 148, 146, 255], 0);
        assert_eq!(gem_cost_state(&plain), GemCostState::NoCostRow);

        // The label and a `0` in the first-digit slot, nothing after: free.
        let mut free = frame_with("need", 628, 597);
        let zero =
            decode_png_bytes_to_rgba(SOURCES.iter().find(|(k, _, _)| *k == "zero").unwrap().1, 0)
                .unwrap();
        // need label centre = (628+45, 597+23) = (673, 620); first digit centre = 673 + 63.
        let (zx, zy) = (673 + 63 - zero.width / 2, 620 - zero.height / 2);
        for ty in 0..zero.height {
            for tx in 0..zero.width {
                let s = ((ty * zero.width + tx) * 4) as usize;
                let d = (((zy + ty) * 1920 + zx + tx) * 4) as usize;
                free.data[d..d + 4].copy_from_slice(&zero.data[s..s + 4]);
            }
        }
        assert_eq!(gem_cost_state(&free), GemCostState::Free);

        // A label with no `0` where the first digit goes (e.g. `3,000`): paid.
        let only_label = frame_with("need", 628, 597);
        assert_eq!(gem_cost_state(&only_label), GemCostState::Paid);
    }
}
