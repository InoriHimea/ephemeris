//! Ephemeris execution engine and Fail-Closed physical safety guardrails (`core-engine`).

pub mod commit_guard;
pub mod drag_guard;
pub mod executor;

pub use commit_guard::{verify_confirmation_dialog, CommitVerificationResult, DialogThumbnail};
pub use drag_guard::{
    evaluate_drag_safety, expand_polyline_path_cells, DragHazard, DragSafetyDecision,
    MIN_DRAG_BATCH_SIZE,
};
pub use executor::{
    GuardedSessionContext, VisionProvider, FGO_CONFIRM_BUTTON_CENTER, FGO_DECIDE_BUTTON_CENTER,
};
