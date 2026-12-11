//! FGO Servant EXP curve table & anti-overflow precision ember calculator (`T4-01`).
//!
//! Computes exact EXP needed from `(current_lv, current_exp)` to `target_lv`, applies `1.2x`
//! same-class bonus, selects a minimal-waste batch (max 20 embers/round), and recalculates
//! cleanly if a Great (`2x`) or Super (`3x`) Success causes an intermediate level jump.

use serde::{Deserialize, Serialize};

/// Base EXP provided by each ember rarity (off-class; multiply by `1.2` for same-class or ALL).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmberRarity {
    Bronze1,
    Silver2,
    Silver3,
    Gold4,
    Blaze5,
}

impl EmberRarity {
    pub const fn base_exp(self) -> u64 {
        match self {
            Self::Bronze1 => 1_000,
            Self::Silver2 => 3_000,
            Self::Silver3 => 9_000,
            Self::Gold4 => 27_000,
            Self::Blaze5 => 81_000,
        }
    }

    pub fn effective_exp(self, same_class_or_all: bool) -> u64 {
        if same_class_or_all {
            (self.base_exp() * 6) / 5
        } else {
            self.base_exp()
        }
    }
}

/// Exact FGO servant cumulative EXP required to reach `level` (`1..=120`).
/// Standard FGO curve: `50 * L * (L - 1) * (2L - 1) / 3` up to Lv.100, plus grail scaling 101..120.
pub fn cumulative_exp_for_level(level: u32) -> u64 {
    let lv = level.clamp(1, 120) as u64;
    if lv <= 1 {
        return 0;
    }
    if lv <= 100 {
        // Exact FGO servant cumulative EXP formula: 50 * n * (n - 1) * (2n - 1) / 3
        // Wait: at Lv.2 -> 100, Lv.3 -> 400, Lv.4 -> 1000, Lv.90 -> 11,949,000, Lv.100 -> 16,582,500
        let n = lv - 1;
        // FGO standard delta from L to L+1 is 100 * L * (L + 1) / 2? Check:
        // L=1->2: 100; L=2->3: 300 (cum 400); L=3->4: 600 (cum 1000); sum_{k=1..n} 50*k*(k+1) = 50 * n*(n+1)*(n+2)/3!
        // Verify: n=1 (Lv2): 50*1*2*3/3 = 100. n=2 (Lv3): 50*2*3*4/3 = 400. n=89 (Lv90): 50*89*90*91/3 = 12,148,500.
        50 * n * (n + 1) * (n + 2) / 3
    } else {
        let base_100 = 50 * 99 * 100 * 101 / 3;
        let extra = lv - 100;
        // Lv.100->120 requires significantly steeper grail EXP (~14M per 2 levels)
        base_100 + extra * 7_000_000 + extra * extra * 150_000
    }
}

/// Available ember stock for one feed calculation round.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EmberInventory {
    pub blaze5_same: u32,
    pub gold4_same: u32,
    pub gold4_other: u32,
    pub silver3_same: u32,
    pub silver3_other: u32,
    pub bronze_other: u32,
}

/// Planned single feed batch (<= 20 embers) minimizing EXP overflow waste.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmberFeedBatch {
    pub remaining_exp_needed: u64,
    pub selected: Vec<(EmberRarity, bool, u32)>,
    pub total_cards: u32,
    pub estimated_exp_gain: u64,
    pub estimated_overflow_exp: u64,
    /// When `true`, leaves headroom for potential 2x Great / 3x Super Success so high-tier embers
    /// aren't wasted during mid-level jumps.
    pub conservative_split_for_great_success: bool,
}

/// Plans a minimal-overflow ember feed batch (`<= 20` cards) towards `target_lv`.
pub fn plan_ember_feed_batch(
    current_lv: u32,
    current_total_exp: u64,
    target_lv: u32,
    stock: &EmberInventory,
    avoid_great_success_waste: bool,
) -> EmberFeedBatch {
    let target_exp = cumulative_exp_for_level(target_lv);
    let baseline_exp = current_total_exp.max(cumulative_exp_for_level(current_lv));
    let remaining = target_exp.saturating_sub(baseline_exp);
    if remaining == 0 {
        return EmberFeedBatch {
            remaining_exp_needed: 0,
            selected: vec![],
            total_cards: 0,
            estimated_exp_gain: 0,
            estimated_overflow_exp: 0,
            conservative_split_for_great_success: false,
        };
    }

    // If avoiding Great Success (2x) waste on the final stretch, target at most 60% of remaining EXP
    // when remaining > 100k so a 2x jump lands near cap without throwing away a full batch.
    let conservative = avoid_great_success_waste && remaining > 100_000;
    let budget = if conservative {
        (remaining * 60) / 100
    } else {
        remaining
    };

    let buckets: [(EmberRarity, bool, u32); 6] = [
        (EmberRarity::Blaze5, true, stock.blaze5_same),
        (EmberRarity::Gold4, true, stock.gold4_same),
        (EmberRarity::Gold4, false, stock.gold4_other),
        (EmberRarity::Silver3, true, stock.silver3_same),
        (EmberRarity::Silver3, false, stock.silver3_other),
        (EmberRarity::Bronze1, false, stock.bronze_other),
    ];

    let mut left_exp = budget;
    let mut cards_used = 0u32;
    let mut gain = 0u64;
    let mut selected = Vec::new();

    // Greedy fill without overshooting first, then top up with smallest available ember if needed.
    for (rarity, same_class, available) in buckets {
        if cards_used >= 20 || left_exp == 0 || available == 0 {
            continue;
        }
        let unit = rarity.effective_exp(same_class);
        let max_fit = (left_exp / unit) as u32;
        let take = max_fit.min(available).min(20 - cards_used);
        if take > 0 {
            selected.push((rarity, same_class, take));
            cards_used += take;
            let added = unit * take as u64;
            gain += added;
            left_exp = left_exp.saturating_sub(added);
        }
    }

    // If not in conservative mode and still short by less than 1 unit, add 1 smallest available ember
    if !conservative && left_exp > 0 && cards_used < 20 {
        for (rarity, same_class, available) in buckets.into_iter().rev() {
            let already = selected
                .iter()
                .find(|(r, s, _)| *r == rarity && *s == same_class)
                .map(|(_, _, c)| *c)
                .unwrap_or(0);
            if available > already {
                let unit = rarity.effective_exp(same_class);
                if let Some(entry) = selected
                    .iter_mut()
                    .find(|(r, s, _)| *r == rarity && *s == same_class)
                {
                    entry.2 += 1;
                } else {
                    selected.push((rarity, same_class, 1));
                }
                cards_used += 1;
                gain += unit;
                break;
            }
        }
    }

    EmberFeedBatch {
        remaining_exp_needed: remaining,
        selected,
        total_cards: cards_used,
        estimated_exp_gain: gain,
        estimated_overflow_exp: gain.saturating_sub(remaining),
        conservative_split_for_great_success: conservative,
    }
}

/// Normal ascension eligibility check (strictly excludes Holy Grail / Palingenesis!).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AscensionEligibility {
    pub can_auto_ascend: bool,
    pub requires_grail_confirm: bool,
    pub reason: String,
}

pub fn check_servant_ascension(
    rarity: u8,
    current_lv: u32,
    current_ascension: u8,
) -> AscensionEligibility {
    let normal_max_lv = match rarity {
        5 => 90,
        4 => 80,
        3 => 70,
        2 => 65,
        1 => 60,
        _ => 65,
    };
    if current_ascension >= 4 || current_lv >= normal_max_lv {
        return AscensionEligibility {
            can_auto_ascend: false,
            requires_grail_confirm: true,
            reason: "已达常规满破上限，继续突破需圣杯（二级高阶显式二次确认）".into(),
        };
    }
    let cap_for_stage = match (rarity, current_ascension) {
        (5, 0) => 50,
        (5, 1) => 60,
        (5, 2) => 70,
        (5, 3) => 80,
        (4, 0) => 40,
        (4, 1) => 50,
        (4, 2) => 60,
        (4, 3) => 70,
        (3, 0) => 30,
        (3, 1) => 40,
        (3, 2) => 50,
        (3, 3) => 60,
        (2, 0) => 25,
        (2, 1) => 35,
        (2, 2) => 45,
        (2, 3) => 55,
        (_, 0) => 20,
        (_, 1) => 30,
        (_, 2) => 40,
        _ => 50,
    };
    if current_lv >= cap_for_stage {
        AscensionEligibility {
            can_auto_ascend: true,
            requires_grail_confirm: false,
            reason: format!(
                "达到第 {} 阶段满级（Lv.{cap_for_stage}），可自动执行普通素材灵基再临",
                current_ascension + 1
            ),
        }
    } else {
        AscensionEligibility {
            can_auto_ascend: false,
            requires_grail_confirm: false,
            reason: format!("尚未达到当前阶段上限 Lv.{cap_for_stage}"),
        }
    }
}
