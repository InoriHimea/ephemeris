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
/// Stricter write-mode maximum `lock_score` allowed before treating a card as unlocked (`FEAT-FGO-16`).
/// Any card with `lock_score >= 0.35` is conservatively treated as potentially locked and NEVER tapped.
pub const WRITE_MODE_MAX_UNLOCKED_LOCK_SCORE: f32 = 0.35;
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

/// Structural card-presence check result on a normalized `128x140` RGBA slot (`TODO.md` safety gate
/// blocking `FEAT-FGO-16`).
///
/// Prevents flat/translucent empty warehouse background slots or empty filter-notice panels from
/// bypassing L2-normalized cosine similarity thresholds (`FEAT-SAFE-02`) and matching a real card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardPresenceReport {
    /// Mean interior `(x=14..114, y=18..112)` gradient magnitude `0.5 * (|gx| + |gy|)`.
    pub interior_edge_mean: f32,
    /// Fraction of interior pixels with sharp edge `|gx| + |gy| > 18.0`.
    pub interior_strong_edge_ratio: f32,
    /// 5th-to-95th percentile luminance span inside `x=6..122, y=6..134`.
    pub luma_dynamic_range: f32,
    /// Maximum RGB channel standard deviation inside the portrait interior.
    pub max_channel_std: f32,
    /// Whether the slot perimeter exhibits a distinct card border / bottom bar transition.
    pub has_border_frame: bool,
    /// `true` when the slot is clearly an empty/smooth background or diagonal shimmer without a card.
    pub is_empty_background: bool,
    /// Strict write-safe confirmation (`FEAT-FGO-16`): `true` only when structural card artwork and
    /// frame contrast are unequivocally present (calibrated against both bright Inventory and dimmed
    /// Second Archive live frames).
    pub has_real_card_content: bool,
}

/// Evaluates whether a normalized `128x140` RGBA patch genuinely contains a game card rather than
/// an empty warehouse slot, translucent background shimmer, or empty-notice panel.
pub fn check_card_frame_presence(rgba: &[u8]) -> Result<CardPresenceReport, VisionError> {
    let expected = (CARD_NORM_WIDTH * CARD_NORM_HEIGHT * 4) as usize;
    if rgba.len() != expected {
        return Err(VisionError::InvalidBufferLength {
            expected,
            actual: rgba.len(),
        });
    }

    let luma_at = |x: u32, y: u32| -> f32 {
        let p = ((y * CARD_NORM_WIDTH + x) * 4) as usize;
        0.299 * rgba[p] as f32 + 0.587 * rgba[p + 1] as f32 + 0.114 * rgba[p + 2] as f32
    };

    // 1. Interior portrait texture & edge energy (`x=14..114, y=18..112`)
    let mut edge_sum = 0.0f64;
    let mut strong_edges = 0usize;
    let mut edge_cnt = 0usize;
    let mut sum_rgb = [0.0f64; 3];
    let mut sq_rgb = [0.0f64; 3];

    for y in 18..112u32 {
        for x in 14..114u32 {
            let p = ((y * CARD_NORM_WIDTH + x) * 4) as usize;
            let (r, g, b) = (rgba[p] as f64, rgba[p + 1] as f64, rgba[p + 2] as f64);
            sum_rgb[0] += r;
            sum_rgb[1] += g;
            sum_rgb[2] += b;
            sq_rgb[0] += r * r;
            sq_rgb[1] += g * g;
            sq_rgb[2] += b * b;

            let l = luma_at(x, y);
            let gx = (luma_at(x + 1, y) - l).abs();
            let gy = (luma_at(x, y + 1) - l).abs();
            edge_sum += 0.5 * (gx + gy) as f64;
            if gx + gy > 18.0 {
                strong_edges += 1;
            }
            edge_cnt += 1;
        }
    }

    let n = edge_cnt.max(1) as f64;
    let interior_edge_mean = (edge_sum / n) as f32;
    let interior_strong_edge_ratio = (strong_edges as f64 / n) as f32;
    let max_channel_std = (0..3)
        .map(|c| {
            let mean = sum_rgb[c] / n;
            (sq_rgb[c] / n - mean * mean).max(0.0).sqrt() as f32
        })
        .fold(0.0f32, f32::max);

    // 2. Full-slot luminance dynamic range (`p95 - p05` over `x=6..122, y=6..134`, step 2)
    let mut lumas = Vec::with_capacity(64 * 58);
    for y in (6..134u32).step_by(2) {
        for x in (6..122u32).step_by(2) {
            lumas.push(luma_at(x, y));
        }
    }
    lumas.sort_by(|a, b| a.total_cmp(b));
    let luma_dynamic_range = if lumas.len() >= 20 {
        let p05 = lumas[(lumas.len() * 5) / 100];
        let p95 = lumas[(lumas.len() * 95) / 100];
        (p95 - p05).max(0.0)
    } else {
        0.0
    };

    // 3. Perimeter card-frame / bottom-bar edge check (top/bottom/left/right 8px border bands)
    let mut border_strong = 0usize;
    let mut border_total = 0usize;
    let mut border_min_l = f32::INFINITY;
    let mut border_max_l = 0.0f32;
    for x in (10..118u32).step_by(2) {
        for &y in &[1u32, 3, 5, 132, 135, 138] {
            let l = luma_at(x, y);
            border_min_l = border_min_l.min(l);
            border_max_l = border_max_l.max(l);
            let dy = (luma_at(x, (y + 1).min(CARD_NORM_HEIGHT - 1)) - l).abs();
            if dy > 10.0 {
                border_strong += 1;
            }
            border_total += 1;
        }
    }
    for y in (10..130u32).step_by(2) {
        for &x in &[1u32, 3, 5, 121, 124, 126] {
            let l = luma_at(x, y);
            border_min_l = border_min_l.min(l);
            border_max_l = border_max_l.max(l);
            let dx = (luma_at((x + 1).min(CARD_NORM_WIDTH - 1), y) - l).abs();
            if dx > 10.0 {
                border_strong += 1;
            }
            border_total += 1;
        }
    }
    let border_edge_ratio = border_strong as f32 / border_total.max(1) as f32;
    let border_luma_span = (border_max_l - border_min_l).max(0.0);
    let has_border_frame = border_edge_ratio >= 0.05 || border_luma_span >= 45.0;

    // Calibrated against live FGO CN frames (2026-12-16):
    // - Bright Inventory cards: edge_mean >= 13.8, strong_edge >= 0.43, p95-p05 >= 152, std >= 53
    // - Dimmed Second Archive cards: edge_mean >= 7.1, strong_edge >= 0.28, p95-p05 >= 63, std >= 24
    // - Empty blue shimmer / grey notice panel: edge_mean <= 0.5, strong_edge == 0.0
    let is_empty_background = interior_edge_mean < 2.2 && interior_strong_edge_ratio < 0.05;
    let has_real_card_content = !is_empty_background
        && interior_edge_mean >= 3.8
        && interior_strong_edge_ratio >= 0.12
        && luma_dynamic_range >= 38.0
        && max_channel_std >= 15.0
        && has_border_frame;

    Ok(CardPresenceReport {
        interior_edge_mean,
        interior_strong_edge_ratio,
        luma_dynamic_range,
        max_channel_std,
        has_border_frame,
        is_empty_background,
        has_real_card_content,
    })
}

/// Detects whether FGO CN's left-sidebar `统一锁定` (Unified Lock) mode button is currently active
/// on a normalized `1920x1080` warehouse (`灵基一览` or `灵基保管室`) frame.
///
/// Pixel-calibrated on both `05_inventory.png` and `02_second_archive.png`:
/// - Top button (`确认详情` / `选择对象`): `x=16..76, y=354..390` (warm orange when normal mode active)
/// - Second button (`统一锁定`): `x=16..76, y=516..554` (cool blue normally; turns warm orange when
///   unified lock mode is active).
///
/// Returns `Some(true)` if unified lock mode is active, `Some(false)` if normal detail/select mode
/// is active, or `None` if neither button matches expected colors (fail-closed).
pub fn detect_unified_lock_mode_active(rgba: &[u8], width: u32, height: u32) -> Option<bool> {
    if width < 1900 || height < 1060 || rgba.len() != (width as usize) * (height as usize) * 4 {
        return None;
    }
    let avg_warmth = |y0: u32, y1: u32| -> f32 {
        let mut diff_sum = 0.0f32;
        let mut cnt = 0.0f32;
        for y in (y0..=y1).step_by(2) {
            for x in (18..=74u32).step_by(4) {
                let p = ((y * width + x) * 4) as usize;
                diff_sum += rgba[p] as f32 - rgba[p + 2] as f32;
                cnt += 1.0;
            }
        }
        if cnt > 0.0 {
            diff_sum / cnt
        } else {
            0.0
        }
    };
    let top_warmth = avg_warmth(356, 390);
    let lock_warmth = avg_warmth(518, 554);
    if lock_warmth > 50.0 && top_warmth < -35.0 {
        Some(true)
    } else if top_warmth > 50.0 && lock_warmth < -35.0 {
        Some(false)
    } else {
        None
    }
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
/// (pixel-calibrated against live FGO CN `编制` / `灵基一览` / `灵基保管室` / `筛选设定` / `菜单` frames).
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
    /// Bottom navigation dock expanded after tapping bottom-right `菜单`; `formation_x/y` points
    /// dynamically to the detected leftmost `编队` dock button center.
    MenuDockOpen {
        formation_x: u32,
        formation_y: u32,
    },
    /// Any top-level hub/event/terminal/shop/room screen exposing the bottom-right `菜单` button.
    HubWithMenuButton,
    /// Any nested non-warehouse sub-page exposing the top-left `< 关闭 / 返回` button.
    SubPageWithBackButton,
    /// Full-screen overlay with a top-right white `X` close box (e.g. `游戏公告`, event pop-ups).
    /// Calibrated on a live `游戏公告` frame: the box frame reads `≈(12, 38, 51)` at both top
    /// corners while warehouse / formation screens are bright (`> 145`) at the same points.
    ModalWithTopRightClose,
    /// Dark scene-fade or loading transition frame (must wait for settle, never tap or scan).
    LoadingTransition,
    /// `灵基变还` (servant / craft-essence return shop). It reuses the warehouse tabs and grid, but a
    /// tap on a card there SELECTS it for return and `决定` sells it, so it must never be treated as a
    /// warehouse: scanning and auto-lock stay fail-closed and only the top-left `关闭` is ever tapped.
    ReturnShop,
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

    // 2b. Return shop (`灵基变还`): shares the warehouse tab bar, so it must be recognised BEFORE the
    //     warehouse checks. Three independent probes on the right-hand reward panel / left sidebar,
    //     calibrated on 3 live frames (0.53 / 0.77 / 0.52) with 0 hits over 443 other captured frames:
    //     the dark-crimson `清除全部选择` button, the dark `获得量子 / 魔力棱镜` boxes below it, and the
    //     warm orange `选择对象` sidebar button.
    if is_return_shop_screen(rgba, width, height) {
        return FgoUiScreenState::ReturnShop;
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

    // 3b. Expanded bottom menu dock (`终端 / 编队 / 强化 / 召唤 / 商店 / 好友 / 个人空间`). While the dock is
    //     open the bottom-right pill turns into `关闭` and moves up to `y≈708`, so the dock must be
    //     recognised on its own: >= 5 white diamond tiles (each ~200 px wide at `x ≈ 457 + 252 * k`,
    //     `y ≈ 790..930`), one of them being the `编队` tile (`x ≈ 457`). Calibrated on a live frame
    //     (tile centres 457/709/967/1210/1462/1756); no other captured screen produced a hit.
    let dock_tiles = {
        let mut runs: Vec<(u32, u32)> = Vec::new();
        let mut run_start: Option<u32> = None;
        for x in 0..width {
            let mut white = 0u32;
            for y in 770..930u32 {
                let p = ((y * width + x) * 4) as usize;
                if rgba[p] > 205 && rgba[p + 1] > 205 && rgba[p + 2] > 195 {
                    white += 1;
                }
            }
            if white >= 15 {
                if run_start.is_none() {
                    run_start = Some(x);
                }
            } else if let Some(s0) = run_start.take() {
                if let Some(last) = runs.last_mut() {
                    if s0 - last.1 <= 13 {
                        last.1 = x - 1;
                        continue;
                    }
                }
                runs.push((s0, x - 1));
            }
        }
        if let Some(s0) = run_start {
            let mut merged = false;
            if let Some(last) = runs.last_mut() {
                if s0 - last.1 <= 13 {
                    last.1 = width - 1;
                    merged = true;
                }
            }
            if !merged {
                runs.push((s0, width - 1));
            }
        }
        runs.iter()
            .filter(|&&(a, b)| (150..=300).contains(&(b - a + 1)))
            .map(|&(a, b)| (a + b) / 2)
            .collect::<Vec<u32>>()
    };
    let dock_formation_x = if dock_tiles.len() >= 5 {
        dock_tiles.iter().copied().find(|&c| c.abs_diff(457) <= 70)
    } else {
        None
    };
    if let Some(formation_x) = dock_formation_x {
        return FgoUiScreenState::MenuDockOpen {
            formation_x,
            formation_y: 894,
        };
    }

    // 4. Bottom-right white `菜单` pill (`x=1660..1895, y=935..1015`, calibrated on 01_formation.png
    //    and the live home screen). The pill must carry dark label text: a plain bright region (e.g.
    //    the white announcement page) has no dark pixels inside it. The former luminance probe under
    //    the pill (`y=1028 < 175`) rejected the home screen (177.2) because that spot shows the
    //    changing home background, which made `HubWithMenuButton` unreachable on the home page.
    let is_bright_neutral = |(r, g, b): (f32, f32, f32)| -> bool {
        r > 195.0 && g > 195.0 && b > 190.0 && (r - b).abs() < 35.0 && (r - g).abs() < 25.0
    };
    let has_bottom_right_menu = is_bright_neutral(sample_avg_rgb(1700, 995, 6))
        && is_bright_neutral(sample_avg_rgb(1780, 955, 6))
        && is_bright_neutral(sample_avg_rgb(1860, 995, 6))
        && {
            let mut dark = 0u32;
            for y in 945..1006u32 {
                for x in 1700..1861u32 {
                    let p = ((y * width + x) * 4) as usize;
                    let luma = 0.299 * rgba[p] as f32
                        + 0.587 * rgba[p + 1] as f32
                        + 0.114 * rgba[p + 2] as f32;
                    if luma < 110.0 {
                        dark += 1;
                    }
                }
            }
            dark >= 400
        };
    if has_bottom_right_menu {
        return FgoUiScreenState::HubWithMenuButton;
    }

    // 5. Top-left `< 关闭` / `< 返回` pill (`x=28..257, y=16..112`, pixel-identical across FGO CN sub-pages)
    let has_top_left_back = {
        let top_w = sample_avg_rgb(140, 26, 4);
        let right_w = sample_avg_rgb(220, 62, 5);
        let bot_w = sample_avg_rgb(140, 98, 4);
        let arrow = sample_avg_rgb(55, 62, 5);
        let below = sample_avg_rgb(140, 126, 5);
        let below_luma = 0.299 * below.0 + 0.587 * below.1 + 0.114 * below.2;
        is_bright_neutral(top_w)
            && is_bright_neutral(right_w)
            && is_bright_neutral(bot_w)
            && arrow.0 < 195.0
            && arrow.2 + 5.0 >= arrow.0
            && below_luma < 205.0
    };
    if has_top_left_back {
        return FgoUiScreenState::SubPageWithBackButton;
    }

    // 5b. Top-right white `X` close box (`x=1818..1898, y=4..96`): dark blue-black frame on two
    // corners + a large white glyph inside. Checked after the warehouse / hub / sub-page states so
    // a recognized screen always wins; this only catches overlays such as `游戏公告`.
    let has_top_right_close = {
        let (fr, fg, fb) = sample_avg_rgb(1826, 20, 3);
        let (cr, cg, cb) = sample_avg_rgb(1858, 8, 3);
        let dark_frame = fr < 45.0 && fg < 70.0 && fb < 95.0 && cr < 45.0 && cg < 70.0 && cb < 95.0;
        if !dark_frame {
            false
        } else {
            let mut white = 0u32;
            for y in 14..88u32 {
                for x in 1822..1894u32 {
                    let p = ((y * width + x) * 4) as usize;
                    if rgba[p] > 225 && rgba[p + 1] > 225 && rgba[p + 2] > 225 {
                        white += 1;
                    }
                }
            }
            white >= 220
        }
    };
    if has_top_right_close {
        return FgoUiScreenState::ModalWithTopRightClose;
    }

    // 6. Dark fade / loading transition frame (e.g. FormationMenu -> Inventory fade-to-black or
    //    Fou loading screen): interior is uniformly near-black (`mean_luma < 16`) with zero bright pixels.
    let mut luma_sum = 0.0f32;
    let mut luma_cnt = 0.0f32;
    let mut bright_interior = 0u32;
    for y in (160..=920u32).step_by(16) {
        for x in (200..=1720u32).step_by(16) {
            let p = ((y * width + x) * 4) as usize;
            let lum =
                0.299 * rgba[p] as f32 + 0.587 * rgba[p + 1] as f32 + 0.114 * rgba[p + 2] as f32;
            luma_sum += lum;
            if lum > 80.0 {
                bright_interior += 1;
            }
            luma_cnt += 1.0;
        }
    }
    if luma_cnt > 0.0 && (luma_sum / luma_cnt) < 16.0 && bright_interior == 0 {
        return FgoUiScreenState::LoadingTransition;
    }

    FgoUiScreenState::Unknown
}

/// `true` on the `灵基变还` screen (see [`FgoUiScreenState::ReturnShop`]) on a canonical `1920x1080`
/// RGBA frame.
fn is_return_shop_screen(rgba: &[u8], width: u32, height: u32) -> bool {
    let ratio = |x0: u32, x1: u32, y0: u32, y1: u32, pred: &dyn Fn(f32, f32, f32) -> bool| -> f32 {
        let mut hit = 0u32;
        let mut total = 0u32;
        for y in y0..y1.min(height) {
            for x in x0..x1.min(width) {
                let p = ((y * width + x) * 4) as usize;
                if pred(rgba[p] as f32, rgba[p + 1] as f32, rgba[p + 2] as f32) {
                    hit += 1;
                }
                total += 1;
            }
        }
        hit as f32 / total.max(1) as f32
    };
    let crimson = ratio(1600, 1860, 305, 400, &|r, g, b| {
        r > 45.0 && r < 160.0 && g < 60.0 && r - g > 35.0 && r - b > 15.0
    });
    if crimson < 0.30 {
        return false;
    }
    let dark_panel = ratio(1580, 1880, 455, 620, &|r, g, b| {
        0.299 * r + 0.587 * g + 0.114 * b < 60.0
    });
    if dark_panel < 0.55 {
        return false;
    }
    let warm_sidebar = ratio(10, 80, 300, 420, &|r, _g, b| r - b > 60.0);
    warm_sidebar >= 0.30
}

/// Dynamically locates the vertical center `y` of a full-height 3-button row (`x = 641, 960, 1278`
/// with dark modal margins at `x = 330` and `x = 1580`) inside FGO CN's `筛选设定` modal
/// (`y ∈ 260..860`). When the modal scrollbar thumb sits in `[340..435]`, returns the exact live
/// vertical center `y` of the `种类（从者 / 经验值 / 芙芙）` row regardless of ±180px scroll variance.
pub fn find_filter_kind_row_y(rgba: &[u8], width: u32, height: u32) -> Option<f32> {
    if width < 1900 || height < 1060 || rgba.len() != (width as usize) * (height as usize) * 4 {
        return None;
    }
    let px = |x: u32, y: u32| -> (i32, i32, i32) {
        let p = ((y * width + x) * 4) as usize;
        (rgba[p] as i32, rgba[p + 1] as i32, rgba[p + 2] as i32)
    };
    let is_btn = |(r, g, b): (i32, i32, i32)| -> bool {
        (r > 180 && g > 180 && b > 175 && (r - b).abs() < 35) || (b - r > 45 && b > 130)
    };
    let is_bg = |(r, g, b): (i32, i32, i32)| -> bool { r < 105 && g < 120 && b < 155 };

    // Sample left-blank interiors of the 3 buttons (`从者 [504..780]`, `经验值 [832..1092]`,
    // `芙芙 [1152..1412]`) so centered Chinese button text is never touched. Require a full
    // unclipped band >= 48px tall so edge-clipped buttons never return an off-center `y`.
    let mut bands: Vec<(u32, u32)> = Vec::new();
    let mut in_band = false;
    let mut b0 = 0u32;
    for y in (260..=860u32).step_by(2) {
        let ok = is_btn(px(545, y))
            && is_btn(px(860, y))
            && is_btn(px(1175, y))
            && is_bg(px(330, y))
            && is_bg(px(1580, y));
        if ok && !in_band {
            in_band = true;
            b0 = y;
        } else if !ok && in_band {
            in_band = false;
            if y.saturating_sub(b0) >= 48 {
                bands.push((b0, y.saturating_sub(2)));
            }
        }
    }
    if in_band && 860u32.saturating_sub(b0) >= 48 {
        bands.push((b0, 860));
    }

    // Disambiguate `种类` from other 3-button rows (`宝具类型`, `属性(秩序/中立/混沌)`,
    // `属性(善/中庸/恶)`, ...). Live frames (2026-12-15) show the `种类` row is the only one directly
    // followed by the 2-button `效果类型筛选适用对象` row (`宝具` / `持有技能`, centers `x≈800/1120`,
    // nothing at `x=545` / `x=1380`). Require such a 2-button band within `[y1+40, y1+330]`.
    let has_two_button_row_below = |y1: u32| -> bool {
        let mut run = 0u32;
        let mut best = 0u32;
        let lo = y1 + 40;
        let hi = (y1 + 330).min(860);
        let mut y = lo;
        while y <= hi {
            let ok = is_btn(px(800, y))
                && is_btn(px(1120, y))
                && !is_btn(px(545, y))
                && !is_btn(px(1380, y))
                && is_bg(px(330, y))
                && is_bg(px(1580, y));
            run = if ok { run + 2 } else { 0 };
            best = best.max(run);
            y += 2;
        }
        best >= 40
    };
    bands
        .iter()
        .rev()
        .find(|&&(_, y1)| has_two_button_row_below(y1))
        .map(|&(y0, y1)| (y0 as f32 + y1 as f32) * 0.5)
}

/// Detects FGO CN's centered `没有符合设定条件的对象。` notice that replaces the warehouse grid
/// when an in-game filter matches nothing (e.g. `仅从者` on a Second Archive that only holds EXP
/// cards). Live frame 2026-12-15 (rc.22): a uniform dark-grey panel (`≈(44..51, 53..59, 58..65)`,
/// per-channel std `< 10`) spans `y ≈ 545..780` with one line of white text at `y ≈ 630..690`.
/// Without this check the empty background was segmented into a phantom `7x3` grid and written to
/// the ledger as 33 `__unknown__` plus 3 false matches.
pub fn is_empty_list_notice(rgba: &[u8], width: u32, height: u32) -> bool {
    if width < 1900 || height < 1060 || rgba.len() != (width as usize) * (height as usize) * 4 {
        return false;
    }
    // Probe x-range is shared by the Second Archive (panel x≈222..1390) and the wider Inventory
    // grid, whose centered panel shifts right; both contain x = 430..1340.
    let dark_uniform = |y0: u32, y1: u32| -> bool {
        let mut sum = [0f64; 3];
        let mut sq = [0f64; 3];
        let mut n = 0f64;
        for y in (y0..y1).step_by(2) {
            for x in (430..1340u32).step_by(3) {
                let p = ((y * width + x) * 4) as usize;
                let px = [rgba[p] as f64, rgba[p + 1] as f64, rgba[p + 2] as f64];
                for ((s, q), v) in sum.iter_mut().zip(sq.iter_mut()).zip(px) {
                    *s += v;
                    *q += v * v;
                }
                n += 1.0;
            }
        }
        (0..3).all(|c| {
            let mean = sum[c] / n;
            let var = (sq[c] / n - mean * mean).max(0.0);
            mean < 80.0 && var.sqrt() < 14.0
        })
    };
    if !dark_uniform(560, 610) || !dark_uniform(700, 765) {
        return false;
    }
    let mut white = 0u32;
    for y in 630..690u32 {
        for x in 650..1120u32 {
            let p = ((y * width + x) * 4) as usize;
            if rgba[p] > 200 && rgba[p + 1] > 200 && rgba[p + 2] > 200 {
                white += 1;
            }
        }
    }
    white >= 1500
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
    // Real FGO overlap-preserving swipes advance ~0.83 net rows/page (due to periodic 6x1 clipped
    // frames), so scale row count by 1.25x before adding safety margin to guarantee reaching bottom.
    let estimated_pages = estimated_rows.saturating_mul(125).div_ceil(100);
    estimated_pages.saturating_add(margin).clamp(10, 2000)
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
        // Live recognized 638 / 1000 on 6 cols -> ceil(107 * 1.25) + 20 = 154 pages
        let r = TabCapacityReading {
            tab_index: 0,
            current_count: 638,
            capacity_limit: 1000,
        };
        assert_eq!(
            compute_dynamic_scan_max_pages(6, Some(r), None, 1000, 100, 20),
            154
        );
        // Live recognized 841 / 1000 on 6 cols -> ceil(141 * 1.25) + 20 = 197 pages (reaches bottom!)
        let ce = TabCapacityReading {
            tab_index: 1,
            current_count: 841,
            capacity_limit: 1000,
        };
        assert_eq!(
            compute_dynamic_scan_max_pages(6, Some(ce), None, 1000, 100, 20),
            197
        );
        // Anniversary expansion to 1800 / 2000 on 6 cols -> ceil(300 * 1.25) + 20 = 395 pages (not capped!)
        let expanded = TabCapacityReading {
            tab_index: 0,
            current_count: 1800,
            capacity_limit: 2000,
        };
        assert_eq!(
            compute_dynamic_scan_max_pages(6, Some(expanded), None, 1000, 100, 20),
            395
        );
        // Fallback when live counter unavailable: configurable capacity + overflow
        assert_eq!(
            compute_dynamic_scan_max_pages(6, None, None, 1500, 100, 20),
            354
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
    fn filter_kind_row_locator_requires_two_button_row_below() {
        let paint = |buf: &mut [u8], x0: u32, y0: u32, w: u32, h: u32, rgba: [u8; 4]| {
            for y in y0..(y0 + h).min(1080) {
                for x in x0..(x0 + w).min(1920) {
                    let p = ((y * 1920 + x) * 4) as usize;
                    buf[p..p + 4].copy_from_slice(&rgba);
                }
            }
        };
        let blue = [64u8, 117, 206, 255];
        // Dark-blue modal body (matches live `is_bg`: r<105 g<120 b<155).
        let mut frame = vec![0u8; 1920 * 1080 * 4];
        for i in 0..(1920 * 1080) {
            frame[i * 4..i * 4 + 4].copy_from_slice(&[38, 60, 90, 255]);
        }
        // 3-button `种类` row at y=320..400 (button spans cover probe x=545 / 860 / 1175).
        paint(&mut frame, 504, 320, 276, 80, blue);
        paint(&mut frame, 824, 320, 276, 80, blue);
        paint(&mut frame, 1142, 320, 276, 80, blue);
        // Only a 3-button row (e.g. `属性(秩序/中立/混沌)`) -> must NOT be treated as `种类`.
        assert_eq!(find_filter_kind_row_y(&frame, 1920, 1080), None);

        // Add the 2-button `效果类型筛选适用对象` row below (x≈662..940 and 980..1260).
        paint(&mut frame, 662, 545, 278, 95, blue);
        paint(&mut frame, 980, 545, 278, 95, blue);
        let y = find_filter_kind_row_y(&frame, 1920, 1080).expect("kind row located");
        assert!((355.0..=365.0).contains(&y), "kind row center was {y}");
    }

    #[test]
    fn empty_list_notice_detection() {
        let paint = |buf: &mut [u8], x0: u32, y0: u32, w: u32, h: u32, rgba: [u8; 4]| {
            for y in y0..(y0 + h).min(1080) {
                for x in x0..(x0 + w).min(1920) {
                    let p = ((y * 1920 + x) * 4) as usize;
                    buf[p..p + 4].copy_from_slice(&rgba);
                }
            }
        };
        // Bright crystalline background behind the panel (as on the live Second Archive frame).
        let mut frame = vec![0u8; 1920 * 1080 * 4];
        paint(&mut frame, 0, 0, 1920, 1080, [150, 175, 190, 255]);
        assert!(!is_empty_list_notice(&frame, 1920, 1080));

        // Dark-grey notice panel with one line of white text.
        paint(&mut frame, 222, 545, 1168, 235, [48, 56, 61, 255]);
        assert!(
            !is_empty_list_notice(&frame, 1920, 1080),
            "panel without text must not match"
        );
        paint(&mut frame, 470, 640, 650, 40, [245, 245, 245, 255]);
        assert!(is_empty_list_notice(&frame, 1920, 1080));

        // Wrong buffer size never matches.
        assert!(!is_empty_list_notice(&frame[..16], 1920, 1080));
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

        // 5. HubWithMenuButton (bottom-right white `菜单` pill with dark label text). The region
        //    below the pill stays bright on the live home screen, so only the pill + its dark label
        //    count; a bright page without dark label text (e.g. the announcement) is not a hub.
        let mut hub = vec![80u8; 1920 * 1080 * 4];
        paint_full(&mut hub, 1665, 940, 225, 70, [230, 232, 234, 255]);
        // Bright region below the pill (live home value luma≈177) must not disqualify the hub.
        paint_full(&mut hub, 1665, 1018, 225, 20, [180, 176, 186, 255]);
        paint_full(&mut hub, 1735, 962, 90, 30, [40, 45, 60, 255]);
        assert_eq!(
            detect_fgo_screen_state(&hub, 1920, 1080),
            FgoUiScreenState::HubWithMenuButton
        );
        let mut blank_pill = hub.clone();
        paint_full(&mut blank_pill, 1735, 962, 90, 30, [230, 232, 234, 255]);
        assert_eq!(
            detect_fgo_screen_state(&blank_pill, 1920, 1080),
            FgoUiScreenState::Unknown
        );

        // 6. MenuDockOpen: 6 white diamond tiles along the bottom (`x ≈ 457 + 252*k`, one of them
        //    the `编队` tile at `x≈457`). While the dock is open the bottom-right pill is gone.
        let mut dock = vec![80u8; 1920 * 1080 * 4];
        for &cx in &[457u32, 709, 955, 1210, 1462, 1716] {
            paint_full(&mut dock, cx - 100, 800, 200, 100, [235, 235, 230, 255]);
        }
        assert!(matches!(
            detect_fgo_screen_state(&dock, 1920, 1080),
            FgoUiScreenState::MenuDockOpen {
                formation_x: 407..=507,
                formation_y: 894
            }
        ));
        // Fewer than 5 tiles or no `编队` tile is not a dock.
        let mut sparse = dock.clone();
        paint_full(&mut sparse, 709 - 100, 800, 200, 100, [80, 80, 80, 255]);
        paint_full(&mut sparse, 955 - 100, 800, 200, 100, [80, 80, 80, 255]);
        assert_eq!(
            detect_fgo_screen_state(&sparse, 1920, 1080),
            FgoUiScreenState::Unknown
        );

        // 7. SubPageWithBackButton (top-left `< 关闭` pill)
        let mut sub = vec![80u8; 1920 * 1080 * 4];
        paint_full(&mut sub, 28, 16, 228, 94, [232, 232, 232, 255]);
        paint_full(&mut sub, 42, 46, 30, 32, [130, 145, 175, 255]);
        assert_eq!(
            detect_fgo_screen_state(&sub, 1920, 1080),
            FgoUiScreenState::SubPageWithBackButton
        );

        // 7b. ModalWithTopRightClose (`游戏公告`: dark top bar + top-right white `X` box,
        //     no top-left back pill, no bottom-right menu pill). The white glyph sits INSIDE the
        //     dark frame (live frame: 478 white pixels inside `x=1822..1894, y=14..88`) so both
        //     corner probes `(1826, 20)` and `1858, 8` stay on the dark blue-black frame.
        let mut modal = vec![80u8; 1920 * 1080 * 4];
        paint_full(&mut modal, 0, 0, 1920, 104, [34, 34, 31, 255]);
        paint_full(&mut modal, 1806, 2, 104, 102, [12, 38, 51, 255]);
        paint_full(&mut modal, 1840, 24, 36, 56, [246, 246, 242, 255]);
        paint_full(&mut modal, 1852, 42, 12, 20, [12, 38, 51, 255]);
        assert_eq!(
            detect_fgo_screen_state(&modal, 1920, 1080),
            FgoUiScreenState::ModalWithTopRightClose
        );
        // Same geometry with a bright frame (not an overlay) must NOT classify as the modal.
        let mut bright = vec![80u8; 1920 * 1080 * 4];
        paint_full(&mut bright, 1806, 2, 104, 102, [183, 247, 250, 255]);
        paint_full(&mut bright, 1840, 24, 36, 56, [246, 246, 242, 255]);
        assert_eq!(
            detect_fgo_screen_state(&bright, 1920, 1080),
            FgoUiScreenState::Unknown
        );

        // 7c. ReturnShop (`灵基变还`): warehouse-like tab bar PLUS crimson `清除全部选择` button, dark
        //     reward boxes and warm `选择对象` sidebar. It must win over `Inventory` and must not
        //     trigger on the plain warehouse.
        let mut shop = vec![40u8; 1920 * 1080 * 4];
        paint_full(&mut shop, 60, 145, 180, 30, [40, 120, 190, 255]);
        paint_full(&mut shop, 340, 145, 180, 30, [230, 130, 40, 255]);
        paint_full(&mut shop, 620, 145, 180, 30, [40, 120, 190, 255]);
        assert_eq!(
            detect_fgo_screen_state(&shop, 1920, 1080),
            FgoUiScreenState::Inventory { active_tab: 1 }
        );
        paint_full(&mut shop, 1620, 310, 230, 85, [68, 6, 8, 255]);
        paint_full(&mut shop, 1580, 455, 300, 165, [20, 28, 45, 255]);
        paint_full(&mut shop, 10, 300, 70, 120, [220, 155, 120, 255]);
        assert_eq!(
            detect_fgo_screen_state(&shop, 1920, 1080),
            FgoUiScreenState::ReturnShop
        );
        // Missing any one of the three probes falls back to the plain warehouse.
        let mut no_button = shop.clone();
        paint_full(&mut no_button, 1620, 310, 230, 85, [40, 40, 40, 255]);
        assert_eq!(
            detect_fgo_screen_state(&no_button, 1920, 1080),
            FgoUiScreenState::Inventory { active_tab: 1 }
        );
        let mut no_sidebar = shop.clone();
        paint_full(&mut no_sidebar, 10, 300, 70, 120, [40, 40, 40, 255]);
        assert_eq!(
            detect_fgo_screen_state(&no_sidebar, 1920, 1080),
            FgoUiScreenState::Inventory { active_tab: 1 }
        );

        // 8. LoadingTransition (dark fade screen)
        let black = vec![10u8; 1920 * 1080 * 4];
        assert_eq!(
            detect_fgo_screen_state(&black, 1920, 1080),
            FgoUiScreenState::LoadingTransition
        );
    }

    #[test]
    fn card_frame_presence_blocks_empty_and_shimmer_slots_while_accepting_real_cards() {
        // 1. Flat dark-grey notice background (rc.22 false-match reproduction)
        let mut flat_notice = vec![0u8; (CARD_NORM_WIDTH * CARD_NORM_HEIGHT * 4) as usize];
        for i in 0..(CARD_NORM_WIDTH * CARD_NORM_HEIGHT) as usize {
            flat_notice[i * 4..i * 4 + 4].copy_from_slice(&[48, 56, 62, 255]);
        }
        let r_flat = check_card_frame_presence(&flat_notice).unwrap();
        assert!(r_flat.is_empty_background);
        assert!(!r_flat.has_real_card_content);

        // 2. Translucent diagonal blue shimmer background (partially-filled last row empty slot)
        let mut shimmer = vec![0u8; (CARD_NORM_WIDTH * CARD_NORM_HEIGHT * 4) as usize];
        for y in 0..CARD_NORM_HEIGHT {
            for x in 0..CARD_NORM_WIDTH {
                let diag = (28.0 * (((x + y) as f32) / 45.0).sin()) as i32;
                let p = ((y * CARD_NORM_WIDTH + x) * 4) as usize;
                shimmer[p] = (32 + diag).clamp(0, 255) as u8;
                shimmer[p + 1] = (64 + diag).clamp(0, 255) as u8;
                shimmer[p + 2] = (96 + diag).clamp(0, 255) as u8;
                shimmer[p + 3] = 255;
            }
        }
        let r_shimmer = check_card_frame_presence(&shimmer).unwrap();
        assert!(r_shimmer.is_empty_background);
        assert!(!r_shimmer.has_real_card_content);

        // 3. Textured card portrait with metallic gold frame (normal & dimmed)
        let mut card = vec![0u8; (CARD_NORM_WIDTH * CARD_NORM_HEIGHT * 4) as usize];
        for y in 0..CARD_NORM_HEIGHT {
            for x in 0..CARD_NORM_WIDTH {
                let p = ((y * CARD_NORM_WIDTH + x) * 4) as usize;
                let is_border = !(6..122).contains(&x) || !(6..134).contains(&y);
                if is_border {
                    card[p..p + 4].copy_from_slice(&[225, 185, 70, 255]);
                } else {
                    let v = (((x * 19 + y * 13) % 190) + 30) as u8;
                    let g = (((x * 7 + y * 29) % 180) + 25) as u8;
                    let b = (((x * 11 + y * 5) % 170) + 40) as u8;
                    card[p..p + 4].copy_from_slice(&[v, g, b, 255]);
                }
            }
        }
        let r_card = check_card_frame_presence(&card).unwrap();
        assert!(!r_card.is_empty_background);
        assert!(r_card.has_real_card_content);
    }

    #[test]
    fn detects_left_sidebar_unified_lock_mode_state() {
        let paint_full = |buf: &mut [u8], x0: u32, y0: u32, w: u32, h: u32, rgba: [u8; 4]| {
            for y in y0..(y0 + h).min(1080) {
                for x in x0..(x0 + w).min(1920) {
                    let p = ((y * 1920 + x) * 4) as usize;
                    buf[p..p + 4].copy_from_slice(&rgba);
                }
            }
        };

        // Normal detail mode: top warm orange, lock cool blue
        let mut normal = vec![60u8; 1920 * 1080 * 4];
        paint_full(&mut normal, 10, 350, 72, 48, [225, 130, 50, 255]);
        paint_full(&mut normal, 10, 512, 72, 48, [35, 120, 185, 255]);
        assert_eq!(
            detect_unified_lock_mode_active(&normal, 1920, 1080),
            Some(false)
        );

        // Unified lock mode active: top cool blue, lock warm orange
        let mut lock_on = vec![60u8; 1920 * 1080 * 4];
        paint_full(&mut lock_on, 10, 350, 72, 48, [35, 120, 185, 255]);
        paint_full(&mut lock_on, 10, 512, 72, 48, [225, 130, 50, 255]);
        assert_eq!(
            detect_unified_lock_mode_active(&lock_on, 1920, 1080),
            Some(true)
        );

        // Ambiguous frame -> None (fail-closed)
        let ambiguous = vec![80u8; 1920 * 1080 * 4];
        assert_eq!(
            detect_unified_lock_mode_active(&ambiguous, 1920, 1080),
            None
        );
    }
}
