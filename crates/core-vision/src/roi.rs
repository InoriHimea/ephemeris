//! Corner & bottom independent ROI detectors for normalized `128x140` cards (`T2-10`).
//!
//! - Top-left (`TL`): Lock icon `🔒` with safety-biased threshold `>= 0.65` (blur/doubt -> locked!)
//! - Bottom-right (`BR`): MLB Gold Star `★` via HSV gold hue/saturation ratio
//! - Top-right (`TR`): Equipped `E` & blue selection order badge
//! - Full card: Dimmed overlay luminance check
//! - Bottom strip (`BOTTOM`): Restricted-charset OCR parser (`Lv.` / `宝具Lv.1~5` / `MAX`)

use crate::features::{VisionError, CARD_NORM_HEIGHT, CARD_NORM_WIDTH};
use serde::{Deserialize, Serialize};

/// Safety-biased lock detection threshold (`vision-fgo-cn.md` §3.2).
pub const LOCK_DETECTION_BIAS_THRESHOLD: f32 = 0.65;
/// Minimum HSV gold ratio inside bottom-right star ROI to declare MLB `★`.
pub const MLB_GOLD_STAR_THRESHOLD: f32 = 0.14;
/// Minimum blue-badge pixel ratio in top-right ROI to declare card selected.
/// Calibrated against real FGO CN summer/sky portraits (e.g. Archer Jeanne `svt:203200`) so
/// pastel blue water/sky backgrounds do not trigger false-positive selection states.
pub const SELECTED_BADGE_THRESHOLD: f32 = 0.24;
/// Mean brightness below which a card is considered dimmed/unselectable.
pub const DIMMED_LUMA_THRESHOLD: f32 = 72.0;

/// Combined corner & bottom ROI inspection output for one normalized card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardRoiState {
    pub lock_score: f32,
    pub is_locked: bool,
    pub is_mlb: bool,
    pub is_equipped: bool,
    pub is_dimmed: bool,
    pub is_selected: bool,
    pub selection_order: Option<u32>,
    pub level: Option<u32>,
    pub np_level: Option<u8>,
}

/// Inspects all corner and status ROIs on a normalized `128x140` RGBA card.
pub fn inspect_card_rois(rgba: &[u8]) -> Result<CardRoiState, VisionError> {
    let expected = (CARD_NORM_WIDTH * CARD_NORM_HEIGHT * 4) as usize;
    if rgba.len() != expected {
        return Err(VisionError::InvalidBufferLength {
            expected,
            actual: rgba.len(),
        });
    }

    // 1. Top-left lock ROI (x: 4..30, y: 4..30)
    // Lock icon in FGO CN has bright silvery-white/yellow metallic contour with sharp edge contrast.
    let (lock_bright_ratio, lock_edge_sharpness) =
        measure_lock_roi(rgba, CARD_NORM_WIDTH, 4, 4, 26, 26);
    let lock_score = (lock_bright_ratio * 1.8).min(1.0);
    // Safety-biased Fail-Closed rule: score >= 0.65 OR severely blurred corner defaults to locked!
    let is_blur_ambiguous = lock_edge_sharpness < 1.5 && lock_bright_ratio > 0.25;
    let is_locked = lock_score >= LOCK_DETECTION_BIAS_THRESHOLD || is_blur_ambiguous;

    // 2. Bottom-right MLB Gold Star ROI (x: 96..124, y: 84..112)
    let gold_ratio = measure_hsv_color_ratio(rgba, CARD_NORM_WIDTH, 96, 84, 28, 28, |h, s, v| {
        (32.0..=62.0).contains(&h) && s >= 0.50 && v >= 0.65
    });
    let is_mlb = gold_ratio >= MLB_GOLD_STAR_THRESHOLD;

    // 3. Top-right Equipped `E` (amber/orange badge) & Selected (vivid cyan/blue order badge)
    let equipped_ratio =
        measure_hsv_color_ratio(rgba, CARD_NORM_WIDTH, 96, 4, 28, 26, |h, s, v| {
            (15.0..=35.0).contains(&h) && s >= 0.55 && v >= 0.65
        });
    let selected_ratio =
        measure_hsv_color_ratio(rgba, CARD_NORM_WIDTH, 96, 4, 28, 26, |h, s, v| {
            (205.0..=232.0).contains(&h) && s >= 0.72 && v >= 0.55
        });
    let is_equipped = equipped_ratio >= 0.18;
    let is_selected = selected_ratio >= SELECTED_BADGE_THRESHOLD;

    // 4. Dimmed overlay detector (mean luma over center region)
    let mean_luma = measure_mean_luma(rgba, CARD_NORM_WIDTH, 24, 22, 80, 72);
    let is_dimmed = mean_luma < DIMMED_LUMA_THRESHOLD;

    Ok(CardRoiState {
        lock_score,
        is_locked,
        is_mlb,
        is_equipped,
        is_dimmed,
        is_selected,
        selection_order: None,
        level: None,
        np_level: None,
    })
}

/// Parses bottom text strip OCR output (charset `0-9 Lv. 宝具 MAX`) into `(level, np_level)`.
pub fn parse_bottom_ocr_text(raw: &str) -> (Option<u32>, Option<u8>) {
    let cleaned = raw.trim().replace(' ', "");
    if cleaned.is_empty() {
        return (None, None);
    }
    if cleaned.contains("宝具") || cleaned.contains("NP") {
        let digits: String = cleaned.chars().filter(|c| c.is_ascii_digit()).collect();
        if let Ok(np) = digits.parse::<u8>() {
            if (1..=5).contains(&np) {
                return (None, Some(np));
            }
        }
    }
    if cleaned.contains("Lv.") || cleaned.contains("LV.") || cleaned.contains("Lv") {
        let digits: String = cleaned.chars().filter(|c| c.is_ascii_digit()).collect();
        if let Ok(lv) = digits.parse::<u32>() {
            if (1..=120).contains(&lv) {
                return (Some(lv), None);
            }
        }
    }
    if cleaned.eq_ignore_ascii_case("MAX") {
        return (Some(100), None);
    }
    (None, None)
}

fn measure_lock_roi(rgba: &[u8], stride_px: u32, x0: u32, y0: u32, w: u32, h: u32) -> (f32, f32) {
    let mut bright = 0u32;
    let mut grad_sum = 0.0f32;
    let mut total = 0u32;
    for y in y0..(y0 + h) {
        for x in x0..(x0 + w) {
            let idx = ((y * stride_px + x) * 4) as usize;
            let (r, g, b) = (rgba[idx] as f32, rgba[idx + 1] as f32, rgba[idx + 2] as f32);
            let luma = 0.299 * r + 0.587 * g + 0.114 * b;
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            // Bright white/silver or bright yellow lock glyph
            if luma >= 205.0 && (max_c - min_c <= 80.0 || (r >= 210.0 && g >= 190.0 && b <= 110.0))
            {
                bright += 1;
            }
            if x + 1 < x0 + w {
                let nidx = ((y * stride_px + (x + 1)) * 4) as usize;
                let nluma = 0.299 * rgba[nidx] as f32
                    + 0.587 * rgba[nidx + 1] as f32
                    + 0.114 * rgba[nidx + 2] as f32;
                grad_sum += (nluma - luma).abs();
            }
            total += 1;
        }
    }
    let total_f = total.max(1) as f32;
    (bright as f32 / total_f, grad_sum / total_f)
}

fn measure_hsv_color_ratio<F>(
    rgba: &[u8],
    stride_px: u32,
    x0: u32,
    y0: u32,
    w: u32,
    h: u32,
    pred: F,
) -> f32
where
    F: Fn(f32, f32, f32) -> bool,
{
    let mut hits = 0u32;
    let mut total = 0u32;
    for y in y0..(y0 + h) {
        for x in x0..(x0 + w) {
            let idx = ((y * stride_px + x) * 4) as usize;
            let (hue, sat, val) = rgb_to_hsv(rgba[idx], rgba[idx + 1], rgba[idx + 2]);
            if pred(hue, sat, val) {
                hits += 1;
            }
            total += 1;
        }
    }
    hits as f32 / total.max(1) as f32
}

/// Classified FGO CN warehouse/navigation screen state on a normalized `1920x1080` frame
/// (pixel-calibrated against live FGO CN `编制` / `灵基一览` / `灵基保管室` / `筛选设定` frames).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FgoUiScreenState {
    FormationMenu,
    Inventory {
        active_tab: usize,
    },
    SecondArchive {
        active_tab: usize,
        /// `true` when `灵基保管室 → 所持栏位` (top-right button) is active (viewing Second Archive).
        showing_archive_contents: bool,
        archive_current: Option<u32>,
        archive_capacity: Option<u32>,
    },
    FilterDialog,
    Unknown,
}

/// Classifies the active FGO CN screen state on a canonical `1920x1080` RGBA frame.
pub fn detect_fgo_screen_state(rgba: &[u8], width: u32, height: u32) -> FgoUiScreenState {
    if width < 1900 || height < 1060 || rgba.len() != (width as usize) * (height as usize) * 4 {
        return FgoUiScreenState::Unknown;
    }

    let sample_avg_rgb = |cx: u32, cy: u32, half: u32| -> (f32, f32, f32) {
        let mut r = 0.0f32;
        let mut g = 0.0f32;
        let mut b = 0.0f32;
        let mut n = 0.0f32;
        for y in cy.saturating_sub(half)..=(cy + half).min(height - 1) {
            for x in cx.saturating_sub(half)..=(cx + half).min(width - 1) {
                let p = ((y * width + x) * 4) as usize;
                r += rgba[p] as f32;
                g += rgba[p + 1] as f32;
                b += rgba[p + 2] as f32;
                n += 1.0;
            }
        }
        if n > 0.0 {
            (r / n, g / n, b / n)
        } else {
            (0.0, 0.0, 0.0)
        }
    };

    // 1. Filter dialog (`筛选设定`): 4 bright white pill buttons along bottom (sample glossy white
    //    upper strip at y=926 above the black button text at y=951) + dark modal top bar
    let (tr, tg, tb) = sample_avg_rgb(960, 96, 8);
    let modal_top_dark = tr < 120.0 && tg < 130.0 && tb < 155.0;
    let bottom_pills_white = [(337u32, 926u32), (689, 926), (1229, 926), (1581, 926)]
        .iter()
        .all(|&(x, y)| {
            let (r, g, b) = sample_avg_rgb(x, y, 6);
            r > 200.0 && g > 200.0 && b > 195.0
        });
    if modal_top_dark && bottom_pills_white {
        return FgoUiScreenState::FilterDialog;
    }

    // 2. Formation menu (`编制`): 4 stacked bright white horizontal menu bars on right (x=1400)
    let formation_bars_white = [220u32, 445, 670, 895].iter().all(|&y| {
        let (r, g, b) = sample_avg_rgb(1400, y, 8);
        r > 205.0 && g > 205.0 && b > 195.0
    });
    if formation_bars_white {
        return FgoUiScreenState::FormationMenu;
    }

    // 3. Warehouse screens (`灵基一览` vs `灵基保管室`): check top-left tab colors
    let tab_warmth = |idx: usize| -> f32 {
        let (x0, x1) = FGO_TAB_X_RANGES[idx];
        let (r, _, b) = sample_avg_rgb((x0 + x1) / 2, 158, 8);
        r - b
    };
    let w0 = tab_warmth(0);
    let w1 = tab_warmth(1);
    let w2 = tab_warmth(2);

    // Check Second Archive right sidebar (`保管室→所持` at y=350 vs `所持→保管室` at y=550)
    // Sample BOTH left (x=1640) and right (x=1820) ends of each button AND verify Tab 2 (`指令纹章`)
    // is absent (`|w2| < 80`) so 6-column Inventory servant portraits in Col 5 can NEVER false-trigger!
    let (tl_r, _, tl_b) = sample_avg_rgb(1640, 350, 8);
    let (tr_r, _, tr_b) = sample_avg_rgb(1820, 350, 8);
    let (ml_r, _, ml_b) = sample_avg_rgb(1640, 550, 8);
    let (mr_r, _, mr_b) = sample_avg_rgb(1820, 550, 8);
    let top_warm = (tl_r - tl_b) > 75.0 && (tr_r - tr_b) > 75.0;
    let top_cool = (tl_b - tl_r) > 75.0 && (tr_b - tr_r) > 75.0;
    let mid_warm = (ml_r - ml_b) > 75.0 && (mr_r - mr_b) > 75.0;
    let mid_cool = (ml_b - ml_r) > 75.0 && (mr_b - mr_r) > 75.0;
    let has_sa_toggle_pair = (top_warm && mid_cool) || (top_cool && mid_warm);
    let tab2_absent = w2.abs() < 80.0;

    let has_active_tab_01 = w0 > 55.0 || w1 > 55.0;
    if has_active_tab_01 && tab2_absent && has_sa_toggle_pair {
        let active_tab = if w1 > w0 { 1 } else { 0 };
        let sa_cap = parse_tab_counter_in_rect(rgba, width, 1580, 1880, 850, 922);
        return FgoUiScreenState::SecondArchive {
            active_tab,
            showing_archive_contents: top_warm,
            archive_current: sa_cap.map(|(c, _)| c),
            archive_capacity: sa_cap.map(|(_, l)| l),
        };
    }

    // Inventory (`灵基一览`): exactly one warm tab among Tabs 0..2 and at least one cool tab
    let warm_tabs = [w0, w1, w2].iter().filter(|&&w| w > 55.0).count();
    let cool_tabs = [w0, w1, w2].iter().filter(|&&w| w < -50.0).count();
    if warm_tabs == 1 && cool_tabs >= 1 {
        let active_tab = if w0 >= w1 && w0 >= w2 {
            0
        } else if w1 >= w2 {
            1
        } else {
            2
        };
        return FgoUiScreenState::Inventory { active_tab };
    }

    FgoUiScreenState::Unknown
}

/// Dynamically locates the vertical center `y` of a 3-button row (`x = 641, 960, 1278` with dark
/// modal margins at `x = 330` and `x = 1580`) inside FGO CN's `筛选设定` modal (`y ∈ 320..820`).
/// When the modal scrollbar thumb sits in `[340..425]`, returns the exact live `y` center of the
/// `种类（从者 / 经验值 / 芙芙）` row regardless of ±150px scroll variance.
pub fn find_filter_kind_row_y(rgba: &[u8], width: u32, height: u32) -> Option<f32> {
    if width < 1900 || height < 1060 || rgba.len() != (width as usize) * (height as usize) * 4 {
        return None;
    }
    let px = |x: u32, y: u32| -> (i32, i32, i32) {
        let p = ((y * width + x) * 4) as usize;
        (rgba[p] as i32, rgba[p + 1] as i32, rgba[p + 2] as i32)
    };
    let is_btn = |(r, g, b): (i32, i32, i32)| -> bool {
        (r > 185 && g > 185 && b > 180) || (b - r > 55 && b > 140)
    };
    let is_bg = |(r, g, b): (i32, i32, i32)| -> bool { r < 95 && g < 115 && b < 150 };

    // Group contiguous matching scanlines into bands and pick the bottommost band >= 36px tall
    // (excludes `宝具类型` above `种类` if both happen to be visible simultaneously).
    let mut bands: Vec<(u32, u32)> = Vec::new();
    let mut in_band = false;
    let mut b0 = 0u32;
    for y in (320..=820u32).step_by(4) {
        let ok = is_btn(px(541, y))
            && is_btn(px(860, y))
            && is_btn(px(1178, y))
            && is_bg(px(330, y))
            && is_bg(px(1580, y));
        if ok && !in_band {
            in_band = true;
            b0 = y;
        } else if !ok && in_band {
            in_band = false;
            if y.saturating_sub(b0) >= 36 {
                bands.push((b0, y.saturating_sub(4)));
            }
        }
    }
    if in_band && 820u32.saturating_sub(b0) >= 36 {
        bands.push((b0, 820));
    }
    bands.last().map(|&(y0, y1)| (y0 as f32 + y1 as f32) * 0.5)
}

/// Live recognized capacity counter (`current / capacity_limit`) from FGO CN's active
/// warehouse tab header (`从者` / `概念礼装` / `指令纹章` in both Inventory and Second Archive).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabCapacityReading {
    pub tab_index: usize,
    pub current_count: u32,
    pub capacity_limit: u32,
}

/// Computes the dynamic safety ceiling for multi-page warehouse scrolling without hardcoding
/// FGO's current capacity limit (supports anniversary capacity expansions and Second Archive
/// Mana Prism expansions).
///
/// Priority:
/// 1. Explicit user `max_pages_override` (`> 0`) if configured.
/// 2. Live recognized `current_count` from FGO's active tab header (`ceil(current / cols) + safety_margin`).
/// 3. Configured fallback capacity (`fallback_capacity + overflow_allowance`) / `cols` + `safety_margin`.
pub fn compute_dynamic_scan_max_pages(
    cols: usize,
    live_reading: Option<TabCapacityReading>,
    max_pages_override: Option<u32>,
    fallback_capacity_limit: u32,
    overflow_allowance: u32,
    safety_margin_pages: u32,
) -> u32 {
    if let Some(explicit) = max_pages_override.filter(|&v| v > 0) {
        return explicit.clamp(1, 2000);
    }
    let effective_cols = cols.clamp(4, 10) as u32;
    let margin = safety_margin_pages.clamp(5, 200);
    let estimated_items = match live_reading {
        Some(r) if r.current_count > 0 => r.current_count,
        Some(r) if r.capacity_limit > 0 => r.capacity_limit.saturating_add(overflow_allowance),
        _ => fallback_capacity_limit
            .max(100)
            .saturating_add(overflow_allowance),
    };
    let estimated_rows = estimated_items.div_ceil(effective_cols);
    estimated_rows.saturating_add(margin).clamp(10, 2000)
}

/// Canonical `1920x1080` tab bounding boxes for FGO CN `灵基一览` / `灵基保管室` top-left tabs.
const FGO_TAB_X_RANGES: [(u32, u32); 3] = [(25, 275), (305, 555), (585, 835)];

/// 8x12 calibrated bitmap templates for FGO CN's crisp white sans-serif tab counter digits `0..9`.
const DIGIT_TEMPLATES_8X12: [([&str; 12], f32); 10] = [
    (
        [
            "..####..", ".##..##.", "##....##", "##....##", "##....##", "##....##", "##....##",
            "##....##", "##....##", "##....##", ".##..##.", "..####..",
        ],
        0.69,
    ),
    (
        [
            "....###.", "...####.", ".######.", ".....##.", ".....##.", ".....##.", ".....##.",
            ".....##.", ".....##.", ".....##.", ".....##.", ".....##.",
        ],
        0.35,
    ),
    (
        [
            "..####..", ".##..##.", "##....##", "......##", "......##", ".....##.", "....##..",
            "...##...", "..##....", ".##.....", "##......", "########",
        ],
        0.68,
    ),
    (
        [
            ".#####..", "##...##.", "##....##", "......##", ".....##.", "...###..", "....###.",
            "......##", "......##", "##....##", "##...##.", "..####..",
        ],
        0.69,
    ),
    (
        [
            ".....##.", "....###.", "...####.", "...#.##.", "..##.##.", ".##..##.", "##...##.",
            "##...##.", "########", ".....##.", ".....##.", ".....##.",
        ],
        0.65,
    ),
    (
        [
            "#######.", "##......", "##......", "##......", "######..", "##...##.", "......##",
            "......##", "......##", "##....##", ".##..##.", "..####..",
        ],
        0.68,
    ),
    (
        [
            "..####..", ".##...##", "##......", "##......", "##......", "#######.", "##....##",
            "##....##", "##....##", "##....##", ".##..##.", "..####..",
        ],
        0.69,
    ),
    (
        [
            "########", "......##", ".....##.", ".....##.", "....##..", "....##..", "...##...",
            "...##...", "..##....", "..##....", ".##.....", ".##.....",
        ],
        0.60,
    ),
    (
        [
            "..####..", "##....##", "##....##", "##....##", ".##..##.", "..####..", ".##..##.",
            "##....##", "##....##", "##....##", "##....##", "..####..",
        ],
        0.69,
    ),
    (
        [
            "..####..", ".##..##.", "##....##", "##....##", "##....##", "##....##", ".#######",
            "......##", "......##", "##....##", ".##..##.", "..####..",
        ],
        0.69,
    ),
];

/// Detects the active FGO CN warehouse tab (`从者` / `概念礼装` / `指令纹章`) on a normalized
/// `1920x1080` RGBA frame and parses its `current / capacity_limit` counter (e.g. `638 / 1000`).
/// Returns `None` conservatively if the counter cannot be parsed with high confidence.
pub fn detect_active_tab_capacity(
    rgba: &[u8],
    width: u32,
    height: u32,
    preferred_tab_index: Option<usize>,
) -> Option<TabCapacityReading> {
    if width < 1900 || height < 1060 || rgba.len() != (width as usize) * (height as usize) * 4 {
        return None;
    }

    // Detect active orange-gold tab (`avg_r > avg_b + 55` along top strip `y = 152..166`)
    let mut active_tab = preferred_tab_index;
    let mut best_warmth = 55.0f32;
    for (idx, &(x0, x1)) in FGO_TAB_X_RANGES.iter().enumerate() {
        let mut r_sum = 0.0f32;
        let mut b_sum = 0.0f32;
        let mut cnt = 0.0f32;
        for y in (152..=166).step_by(2) {
            for x in ((x0 + 25)..=(x1 - 25)).step_by(8) {
                let p = ((y * width + x) * 4) as usize;
                r_sum += rgba[p] as f32;
                b_sum += rgba[p + 2] as f32;
                cnt += 1.0;
            }
        }
        if cnt > 0.0 {
            let warmth = (r_sum - b_sum) / cnt;
            if warmth > best_warmth {
                best_warmth = warmth;
                active_tab = Some(idx);
            }
        }
    }

    let tab_idx = active_tab.unwrap_or(0).min(FGO_TAB_X_RANGES.len() - 1);
    let (x0, x1) = FGO_TAB_X_RANGES[tab_idx];
    parse_tab_counter_in_rect(rgba, width, x0, x1, 200, 233).map(|(cur, cap)| TabCapacityReading {
        tab_index: tab_idx,
        current_count: cur,
        capacity_limit: cap,
    })
}

/// Parses a white `NNN / MMMM` numeric counter inside `(x0..x1, y0..y1)` of a `1920x1080` frame.
pub fn parse_tab_counter_in_rect(
    rgba: &[u8],
    frame_w: u32,
    x0: u32,
    x1: u32,
    y0: u32,
    y1: u32,
) -> Option<(u32, u32)> {
    let is_bright = |x: u32, y: u32| -> bool {
        let p = ((y * frame_w + x) * 4) as usize;
        if p + 2 >= rgba.len() {
            return false;
        }
        rgba[p] > 180 && rgba[p + 1] > 180 && rgba[p + 2] > 160
    };

    // 1. Segment connected bright vertical columns
    let mut segs: Vec<(u32, u32)> = Vec::new();
    let mut in_seg = false;
    let mut s0 = 0u32;
    for x in (x0 + 12)..(x1.saturating_sub(12)) {
        let has_px = (y0..=y1).any(|y| is_bright(x, y));
        if has_px && !in_seg {
            in_seg = true;
            s0 = x;
        } else if !has_px && in_seg {
            in_seg = false;
            if x.saturating_sub(s0) >= 3 {
                segs.push((s0, x - 1));
            }
        }
    }
    if in_seg && x1.saturating_sub(12).saturating_sub(s0) >= 3 {
        segs.push((s0, x1.saturating_sub(13)));
    }
    if segs.len() < 3 {
        return None;
    }

    // 2. Locate the '/' separator: narrow glyph (width <= 13) leaning diagonally from
    //    top-right to bottom-left (works for both `"638 / 1000"` and compact `"638/1000"` / `"0/300"`).
    let mut slash_idx = None;
    let mut best_slash_score = 0.0f32;
    for i in 1..(segs.len() - 1) {
        let (gx0, gx1) = segs[i];
        let gw = gx1 - gx0 + 1;
        if gw > 13 {
            continue;
        }
        let gap_l = gx0.saturating_sub(segs[i - 1].1) as f32;
        let gap_r = segs[i + 1].0.saturating_sub(gx1) as f32;
        if gap_l < 3.0 || gap_r < 3.0 {
            continue;
        }
        let mut gy0 = y1;
        let mut gy1 = y0;
        for y in y0..=y1 {
            if (gx0..=gx1).any(|x| is_bright(x, y)) {
                gy0 = gy0.min(y);
                gy1 = gy1.max(y);
            }
        }
        if gy1 <= gy0 + 8 {
            continue;
        }
        // Check top-half mean x > bottom-half mean x (diagonal '/' slant)
        let mut top_x = 0.0f32;
        let mut top_n = 0.0f32;
        let mut bot_x = 0.0f32;
        let mut bot_n = 0.0f32;
        let y_mid = (gy0 + gy1) / 2;
        for y in gy0..=gy1 {
            for x in gx0..=gx1 {
                if is_bright(x, y) {
                    if y <= y_mid {
                        top_x += (x - gx0) as f32;
                        top_n += 1.0;
                    } else {
                        bot_x += (x - gx0) as f32;
                        bot_n += 1.0;
                    }
                }
            }
        }
        if top_n > 0.0 && bot_n > 0.0 && (top_x / top_n) > (bot_x / bot_n) + 0.8 {
            let slant = (top_x / top_n) - (bot_x / bot_n);
            let score = gap_l.min(gap_r) + slant * 2.0;
            if score > best_slash_score {
                best_slash_score = score;
                slash_idx = Some(i);
            }
        }
    }

    let sidx = slash_idx?;
    let parse_group = |group: &[(u32, u32)]| -> Option<u32> {
        if group.is_empty() || group.len() > 5 {
            return None;
        }
        let mut val = 0u32;
        for &(gx0, gx1) in group {
            let mut gy0 = y1;
            let mut gy1 = y0;
            for y in y0..=y1 {
                if (gx0..=gx1).any(|x| is_bright(x, y)) {
                    gy0 = gy0.min(y);
                    gy1 = gy1.max(y);
                }
            }
            if gy1 <= gy0 + 8 {
                return None;
            }
            let gw = gx1 - gx0 + 1;
            let gh = gy1 - gy0 + 1;
            let mut bits = [[false; 8]; 12];
            for (ry, row) in bits.iter_mut().enumerate() {
                for (rx, cell) in row.iter_mut().enumerate() {
                    let sx = gx0 + (((rx as f32 + 0.5) * gw as f32) / 8.0) as u32;
                    let sy = gy0 + (((ry as f32 + 0.5) * gh as f32) / 12.0) as u32;
                    *cell = is_bright(sx.min(gx1), sy.min(gy1));
                }
            }
            let aspect = gw as f32 / gh as f32;
            let (digit, conf) = match_digit_8x12(&bits, aspect);
            if conf < 0.52 {
                return None;
            }
            val = val.checked_mul(10)?.checked_add(digit)?;
        }
        Some(val)
    };

    let cur = parse_group(&segs[..sidx])?;
    let cap = parse_group(&segs[(sidx + 1)..])?;
    // Sanity bounds: capacity must be plausible (50..=50000), current <= capacity + 2000
    if !(50..=50_000).contains(&cap) || cur > cap.saturating_add(2_000) {
        return None;
    }
    Some((cur, cap))
}

fn match_digit_8x12(bits: &[[bool; 8]; 12], aspect: f32) -> (u32, f32) {
    let mut best_d = 0u32;
    let mut best_score = f32::NEG_INFINITY;
    for (d, (tpl, tpl_aspect)) in DIGIT_TEMPLATES_8X12.iter().enumerate() {
        let mut inter = 0.0f32;
        let mut a_cnt = 0.0f32;
        let mut b_cnt = 0.0f32;
        for (ry, line) in tpl.iter().enumerate() {
            for (rx, ch) in line.bytes().enumerate() {
                let tb = ch == b'#';
                let qb = bits[ry][rx];
                if qb {
                    a_cnt += 1.0;
                }
                if tb {
                    b_cnt += 1.0;
                }
                if qb && tb {
                    inter += 1.0;
                }
            }
        }
        let dice = if a_cnt + b_cnt > 0.0 {
            (2.0 * inter) / (a_cnt + b_cnt)
        } else {
            0.0
        };
        let aspect_penalty = (aspect - *tpl_aspect).abs() * 0.45;
        let score = dice - aspect_penalty;
        if score > best_score {
            best_score = score;
            best_d = d as u32;
        }
    }
    (best_d, best_score)
}

fn measure_mean_luma(rgba: &[u8], stride_px: u32, x0: u32, y0: u32, w: u32, h: u32) -> f32 {
    let mut sum = 0.0f32;
    let mut total = 0u32;
    for y in y0..(y0 + h) {
        for x in x0..(x0 + w) {
            let idx = ((y * stride_px + x) * 4) as usize;
            sum += 0.299 * rgba[idx] as f32
                + 0.587 * rgba[idx + 1] as f32
                + 0.114 * rgba[idx + 2] as f32;
            total += 1;
        }
    }
    sum / total.max(1) as f32
}

fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;

    let h = if delta < 1e-6 {
        0.0
    } else if (max - rf).abs() < 1e-6 {
        60.0 * (((gf - bf) / delta).rem_euclid(6.0))
    } else if (max - gf).abs() < 1e-6 {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };
    let s = if max < 1e-6 { 0.0 } else { delta / max };
    (h, s, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paint_rect(rgba: &mut [u8], x0: u32, y0: u32, w: u32, h: u32, color: [u8; 4]) {
        for y in y0..(y0 + h) {
            for x in x0..(x0 + w) {
                let idx = ((y * CARD_NORM_WIDTH + x) * 4) as usize;
                rgba[idx..idx + 4].copy_from_slice(&color);
            }
        }
    }

    #[test]
    fn detects_lock_mlb_gold_star_selected_and_dimmed_states() {
        let mut card = vec![140u8; (CARD_NORM_WIDTH * CARD_NORM_HEIGHT * 4) as usize];
        // Clean unlocked card
        let s0 = inspect_card_rois(&card).unwrap();
        assert!(!s0.is_locked);
        assert!(!s0.is_mlb);
        assert!(!s0.is_selected);
        assert!(!s0.is_dimmed);

        // Paint bright silver lock icon in TL, gold star in BR, blue selection badge in TR
        paint_rect(&mut card, 8, 8, 18, 18, [245, 245, 245, 255]);
        paint_rect(&mut card, 100, 88, 18, 18, [255, 215, 20, 255]);
        paint_rect(&mut card, 100, 8, 18, 18, [30, 144, 255, 255]);

        let s1 = inspect_card_rois(&card).unwrap();
        assert!(s1.is_locked);
        assert!(s1.is_mlb);
        assert!(s1.is_selected);
        assert!(!s1.is_dimmed);

        // Dimmed card
        let dimmed = vec![40u8; (CARD_NORM_WIDTH * CARD_NORM_HEIGHT * 4) as usize];
        assert!(inspect_card_rois(&dimmed).unwrap().is_dimmed);
    }

    #[test]
    fn pastel_sky_portrait_does_not_false_trigger_selected_badge() {
        let mut card = vec![150u8; (CARD_NORM_WIDTH * CARD_NORM_HEIGHT * 4) as usize];
        // Bright summer sky/water background similar to Archer Jeanne (svt:203200) top-right
        paint_rect(&mut card, 96, 4, 28, 26, [110, 200, 238, 255]);
        let s = inspect_card_rois(&card).unwrap();
        assert!(
            !s.is_selected,
            "bright summer sky portrait should not trigger is_selected"
        );
    }

    #[test]
    fn computes_dynamic_max_pages_without_hardcoded_capacity_ceiling() {
        // Live recognized 638 / 1000 on 6 cols -> ceil(638/6) + 20 = 127 pages
        let r = TabCapacityReading {
            tab_index: 0,
            current_count: 638,
            capacity_limit: 1000,
        };
        assert_eq!(
            compute_dynamic_scan_max_pages(6, Some(r), None, 1000, 100, 20),
            127
        );
        // Anniversary expansion to 1800 / 2000 on 6 cols -> ceil(1800/6) + 20 = 320 pages (not capped!)
        let expanded = TabCapacityReading {
            tab_index: 0,
            current_count: 1800,
            capacity_limit: 2000,
        };
        assert_eq!(
            compute_dynamic_scan_max_pages(6, Some(expanded), None, 1000, 100, 20),
            320
        );
        // Fallback when live counter unavailable: configurable capacity + overflow
        assert_eq!(
            compute_dynamic_scan_max_pages(6, None, None, 1500, 100, 20),
            287
        );
        // Explicit user override takes precedence
        assert_eq!(
            compute_dynamic_scan_max_pages(6, Some(r), Some(80), 1000, 100, 20),
            80
        );
    }

    #[test]
    fn parses_bottom_ocr_level_and_np_level() {
        assert_eq!(parse_bottom_ocr_text("Lv.90"), (Some(90), None));
        assert_eq!(parse_bottom_ocr_text("宝具Lv.5"), (None, Some(5)));
        assert_eq!(parse_bottom_ocr_text("NP 3"), (None, Some(3)));
        assert_eq!(parse_bottom_ocr_text("MAX"), (Some(100), None));
    }

    #[test]
    fn classifies_fgo_ui_screen_states() {
        let paint_full = |buf: &mut [u8], x0: u32, y0: u32, w: u32, h: u32, rgba: [u8; 4]| {
            for y in y0..(y0 + h).min(1080) {
                for x in x0..(x0 + w).min(1920) {
                    let p = ((y * 1920 + x) * 4) as usize;
                    buf[p..p + 4].copy_from_slice(&rgba);
                }
            }
        };

        // 1. FormationMenu
        let mut fm = vec![40u8; 1920 * 1080 * 4];
        for &y in &[220u32, 445, 670, 895] {
            paint_full(&mut fm, 1380, y - 12, 40, 24, [240, 238, 233, 255]);
        }
        assert_eq!(
            detect_fgo_screen_state(&fm, 1920, 1080),
            FgoUiScreenState::FormationMenu
        );

        // 2. Inventory (active tab 1)
        let mut inv = vec![40u8; 1920 * 1080 * 4];
        paint_full(&mut inv, 60, 145, 180, 30, [40, 120, 190, 255]);
        paint_full(&mut inv, 340, 145, 180, 30, [230, 130, 40, 255]);
        paint_full(&mut inv, 620, 145, 180, 30, [40, 120, 190, 255]);
        assert_eq!(
            detect_fgo_screen_state(&inv, 1920, 1080),
            FgoUiScreenState::Inventory { active_tab: 1 }
        );

        // 3. SecondArchive (showing archive contents)
        let mut sa = vec![40u8; 1920 * 1080 * 4];
        paint_full(&mut sa, 60, 145, 180, 30, [230, 130, 40, 255]);
        paint_full(&mut sa, 340, 145, 180, 30, [40, 120, 190, 255]);
        paint_full(&mut sa, 1610, 330, 240, 40, [235, 140, 35, 255]);
        paint_full(&mut sa, 1610, 530, 240, 40, [35, 125, 215, 255]);
        assert!(matches!(
            detect_fgo_screen_state(&sa, 1920, 1080),
            FgoUiScreenState::SecondArchive {
                active_tab: 0,
                showing_archive_contents: true,
                ..
            }
        ));

        // 4. FilterDialog
        let mut fd = vec![80u8; 1920 * 1080 * 4];
        paint_full(&mut fd, 940, 80, 40, 32, [103, 113, 134, 255]);
        for &x in &[337u32, 689, 1229, 1581] {
            paint_full(&mut fd, x - 20, 916, 40, 20, [242, 242, 242, 255]);
        }
        assert_eq!(
            detect_fgo_screen_state(&fd, 1920, 1080),
            FgoUiScreenState::FilterDialog
        );
    }
}
