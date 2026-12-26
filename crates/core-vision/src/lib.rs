//! Shared ONNX Runtime inference pool, dynamic 5..8 column grid segmentation,
//! Fail-Closed two-stage retrieval, corner ROI inspection, and inertia-free scroll deduplication.

pub mod element_extractor;
pub mod features;
pub mod grid;
pub mod pool;
pub mod return_shop;
pub mod roi;
pub mod scroll;
pub mod template;
pub mod ui_primitives;

pub use element_extractor::{
    analyze_region_as_element, compute_warm_gold_ratio, crop_logical_rect_rgba,
    default_search_window_for_rect, extract_ui_elements, sanitize_logical_rect, ExtractedUiElement,
    SuggestedUsage, UiElementKind,
};
pub use features::{
    compute_center_dhash64, cosine_similarity, decode_features_bin, encode_features_bin,
    extract_center_embedding_128, normalize_l2, FeatureIndex, FeatureRecord, MatchDecision,
    VisionError, CARD_NORM_HEIGHT, CARD_NORM_WIDTH, FEATURE_BIN_MAGIC, FEATURE_DIM,
    MIN_SIMILARITY_MARGIN, MIN_SIMILARITY_THRESHOLD,
};
pub use grid::{
    crop_and_resize_rgba, GridLayout, GridSegmenter, SegmentedCell, SegmentedGrid,
    FGO_GRID_VIEWPORT, FGO_SECOND_ARCHIVE_VIEWPORT, MAX_ROW_CLIP_RATIO,
};
pub use pool::{InferencePoolConfig, SharedInferencePool};
pub use return_shop::{
    detect_return_shop_padlock, estimate_vertical_shift, layout_return_shop_cards,
    return_shop_active_tab, return_shop_card_index, ReturnShopCard, ReturnShopGeometry,
    ReturnShopTab, FGO_RETURN_SHOP_VIEWPORT, RETURN_SHOP_COLS, RETURN_SHOP_GEOMETRY,
    RETURN_SHOP_PADLOCK_MIN_BRIGHT_RATIO, RETURN_SHOP_SCROLLBAR_X, RETURN_SHOP_THUMB_AT_END_MIN_Y,
    RETURN_SHOP_THUMB_AT_TOP_MAX_Y,
};
pub use roi::{
    check_card_frame_presence, compute_dynamic_scan_max_pages, detect_active_tab_capacity,
    detect_fgo_screen_state, detect_unified_lock_mode_active, find_filter_kind_row_y,
    inspect_card_rois, is_empty_list_notice, parse_bottom_ocr_text, parse_tab_counter_in_rect,
    CardPresenceReport, CardRoiState, FgoUiScreenState, TabCapacityReading,
    LOCK_DETECTION_BIAS_THRESHOLD, WRITE_MODE_MAX_UNLOCKED_LOCK_SCORE,
};
pub use scroll::{
    estimate_scrollbar_thumb_y, estimate_scrollbar_thumb_y_at_x,
    estimate_scrollbar_thumb_y_in_range, frame_diff_ratio, is_frame_settled, row_lcs_similarity,
    viewport_diff_ratio, CellRowSignature, ScrollDeduplicator, ROW_OVERLAP_MIN_SIMILARITY,
    SCROLL_END_HOLD_MS, STATIC_FRAME_MAX_DIFF_RATIO,
};
pub use template::{find_glyph, find_glyph_all, GlyphMatch, GlyphTemplate};
pub use ui_primitives::{
    detect_diamond_icon_in_rect, detect_red_dot_in_rect, is_button_enabled,
    sample_region_color_stats, ButtonEnabledProbe, DiamondIconGuardResult, RedDotDetection,
    RegionColorStats,
};
