//! Drag-to-Tap Fallback geometric safety guard (`T3-04`, `vision-fgo-cn.md` §4.2).
//!
//! Before permitting a fast `long_press_drag_polyline` across a batch of grid cells `T`,
//! expands the full geometric cell closure `PathCells(c_1 -> c_k)` and verifies NO non-target
//! cell along the path is unknown, low-confidence, unlocked high-star (`>= 4★`), protected,
//! or otherwise selectable. Any hazard forces immediate fallback to individual cell taps.

use ephemeris_plugin_sdk::{GridCellSnapshot, GridSnapshot, LogicalPoint};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};

/// Minimum batch size to even consider polyline dragging (`vision-fgo-cn.md` §4.2).
pub const MIN_DRAG_BATCH_SIZE: usize = 4;

/// Geometric risk reason causing Drag-to-Tap Fallback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DragHazard {
    pub cell_index: usize,
    pub row: usize,
    pub col: usize,
    pub asset_id: String,
    pub reason: String,
}

/// Output of `evaluate_drag_safety`.
#[derive(Debug, Clone, PartialEq)]
pub enum DragSafetyDecision {
    /// Safe to execute `long_press_drag_polyline` along these ordered cell centers.
    AllowPolylineDrag { waypoints: Vec<LogicalPoint> },
    /// Drag forbidden; MUST execute individual per-cell taps instead.
    FallbackToTap {
        /// Empty when batch size < 4 (normal tap); non-empty when triggered by a safety hazard
        /// (which must be recorded as `DRAG_FALLBACK_TO_TAP` in `audit_logs`).
        hazards: Vec<DragHazard>,
        safe_target_indices: Vec<usize>,
    },
}

/// Computes all grid `(row, col)` cells traversed by a polyline drag connecting ordered targets.
/// Uses Bresenham grid supercover between consecutive waypoints so diagonal or multi-row drags
/// never miss a grazed intermediate slot.
pub fn expand_polyline_path_cells(
    grid: &GridSnapshot,
    ordered_targets: &[usize],
) -> BTreeSet<usize> {
    let mut visited = BTreeSet::new();
    let by_index: std::collections::HashMap<usize, &GridCellSnapshot> =
        grid.cells.iter().map(|c| (c.cell_index, c)).collect();
    let by_rc: std::collections::HashMap<(usize, usize), usize> = grid
        .cells
        .iter()
        .map(|c| ((c.row, c.col), c.cell_index))
        .collect();

    for &idx in ordered_targets {
        visited.insert(idx);
    }

    for pair in ordered_targets.windows(2) {
        let (Some(a), Some(b)) = (by_index.get(&pair[0]), by_index.get(&pair[1])) else {
            continue;
        };
        // Supercover line + row-sweep closure between (a.row, a.col) and (b.row, b.col)
        let r0 = a.row as isize;
        let c0 = a.col as isize;
        let r1 = b.row as isize;
        let c1 = b.col as isize;
        let steps = (r1 - r0).abs().max((c1 - c0).abs()).max(1);
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let rf = r0 as f32 + (r1 - r0) as f32 * t;
            let cf = c0 as f32 + (c1 - c0) as f32 * t;
            // Include floor & ceil neighbors to conservatively capture grazed diagonal slots
            for dr in [rf.floor() as isize, rf.ceil() as isize] {
                for dc in [cf.floor() as isize, cf.ceil() as isize] {
                    if dr >= 0 && dc >= 0 {
                        if let Some(&cid) = by_rc.get(&(dr as usize, dc as usize)) {
                            visited.insert(cid);
                        }
                    }
                }
            }
        }
    }

    visited
}

/// Evaluates whether a batch of target cells may use `long_press_drag_polyline`
/// or must fall back to individual taps (`DRAG_FALLBACK_TO_TAP`).
pub fn evaluate_drag_safety(
    grid: &GridSnapshot,
    target_indices: &[usize],
    protected_asset_ids: &HashSet<String>,
) -> DragSafetyDecision {
    let target_set: HashSet<usize> = target_indices.iter().copied().collect();
    let by_index: std::collections::HashMap<usize, &GridCellSnapshot> =
        grid.cells.iter().map(|c| (c.cell_index, c)).collect();

    // Filter out any target cell that itself violates Fail-Closed safety
    let safe_targets: Vec<usize> = target_indices
        .iter()
        .copied()
        .filter(|idx| {
            by_index
                .get(idx)
                .map(|cell| {
                    !cell.is_unknown()
                        && !cell.is_locked
                        && !cell.is_dimmed
                        && !protected_asset_ids.contains(&cell.asset_id)
                })
                .unwrap_or(false)
        })
        .collect();

    if safe_targets.len() < MIN_DRAG_BATCH_SIZE {
        return DragSafetyDecision::FallbackToTap {
            hazards: Vec::new(),
            safe_target_indices: safe_targets,
        };
    }

    let path_cells = expand_polyline_path_cells(grid, &safe_targets);
    let mut hazards = Vec::new();

    for cid in path_cells {
        if target_set.contains(&cid) {
            continue;
        }
        let Some(cell) = by_index.get(&cid) else {
            continue;
        };

        if cell.is_unknown() {
            hazards.push(DragHazard {
                cell_index: cid,
                row: cell.row,
                col: cell.col,
                asset_id: cell.asset_id.clone(),
                reason: "unknown or low-confidence (<0.995) card in drag path".into(),
            });
        } else if !cell.is_locked && cell.rarity >= 4 {
            hazards.push(DragHazard {
                cell_index: cid,
                row: cell.row,
                col: cell.col,
                asset_id: cell.asset_id.clone(),
                reason: format!("unlocked {}★ high-star card in drag path", cell.rarity),
            });
        } else if !cell.is_locked && protected_asset_ids.contains(&cell.asset_id) {
            hazards.push(DragHazard {
                cell_index: cid,
                row: cell.row,
                col: cell.col,
                asset_id: cell.asset_id.clone(),
                reason: "unlocked hard-protected or clairvoyance-protected card in drag path"
                    .into(),
            });
        } else if !(cell.is_locked && cell.is_dimmed) {
            // Spec §4.2 rule 3: only allow non-target path cells that are BOTH locked AND dimmed!
            hazards.push(DragHazard {
                cell_index: cid,
                row: cell.row,
                col: cell.col,
                asset_id: cell.asset_id.clone(),
                reason: "non-target cell in drag path is not both locked and dimmed".into(),
            });
        }
    }

    if !hazards.is_empty() {
        return DragSafetyDecision::FallbackToTap {
            hazards,
            safe_target_indices: safe_targets,
        };
    }

    let waypoints = safe_targets
        .iter()
        .filter_map(|idx| by_index.get(idx).map(|c| c.bounds.center()))
        .collect();
    DragSafetyDecision::AllowPolylineDrag { waypoints }
}
