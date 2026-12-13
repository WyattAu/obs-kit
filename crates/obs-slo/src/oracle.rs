//! Naive reference implementations: the forever-oracle (MS-9).
//!
//! Every budget is recomputed event by event, every burn rate from its
//! fraction, every lookback by an explicit filter loop, and every
//! inventory by linear search. Differential tests in
//! `tests/differential.rs` prove the real implementations agree. The
//! oracle is never deleted and never optimized (the only survivor of any
//! retirement).

use obs_sample::SampleTier;

use crate::{
    BudgetRead, BurnCondition, BurnRead, CeilingRead, Composition, CoverageRead,
    JourneyRequirements, MultiWindowPolicy, MultiWindowRead, Slo, WindowRead,
};

fn sanitize(availability: f64) -> f64 {
    if availability.is_nan() {
        0.0
    } else {
        availability.clamp(0.0, 1.0)
    }
}

/// Naive error-budget state for [`crate::budget_read`]: the allowed
/// budget is accumulated one event at a time.
#[must_use]
pub fn budget_read(window: WindowRead, slo: Slo) -> BudgetRead {
    let mut allowed_bad = 0.0;
    let mut events = 0usize;
    while events < window.total {
        allowed_bad += 1.0 - slo.target();
        events += 1;
    }
    let remaining_bad = allowed_bad - window.bad as f64;
    BudgetRead {
        total: window.total,
        bad: window.bad,
        allowed_bad,
        consumed_bad: window.bad,
        remaining_bad,
        consumed_fraction: if allowed_bad > 0.0 {
            Some(window.bad as f64 / allowed_bad)
        } else {
            None
        },
        exhausted: remaining_bad < 0.0,
        tier: SampleTier::of(window.total),
    }
}

/// Naive burn rate for [`crate::burn_read`]: divide the bad fraction by
/// the allowed fraction.
#[must_use]
pub fn burn_read(window: WindowRead, slo: Slo) -> BurnRead {
    let allowed = slo.allowed_bad_fraction();
    let burn = match window.bad_fraction() {
        Some(fraction) if allowed > 0.0 => Some(fraction / allowed),
        _ => None,
    };
    BurnRead {
        start_ns: window.start_ns,
        end_ns: window.end_ns,
        total: window.total,
        bad: window.bad,
        tier: window.tier,
        burn,
    }
}

/// Naive burn acceleration for [`crate::burn_acceleration`], with the
/// time unit converted by multiplication.
#[must_use]
pub fn burn_acceleration(previous: &BurnRead, next: &BurnRead) -> Option<f64> {
    let previous_burn = previous.burn?;
    let next_burn = next.burn?;
    let dt_ns = next.start_ns.checked_sub(previous.start_ns)?;
    if dt_ns == 0 {
        return None;
    }
    Some((next_burn - previous_burn) / (dt_ns as f64 * 1e-9))
}

fn leg(
    windows: &[WindowRead],
    anchor_ns: u64,
    condition: BurnCondition,
    target: f64,
) -> (usize, usize, Option<f64>) {
    let mut total = 0usize;
    let mut bad = 0usize;
    if condition.lookback_ns > 0 {
        let start = anchor_ns.saturating_sub(condition.lookback_ns);
        for window in windows {
            if window.end_ns > start && window.start_ns < anchor_ns {
                total += window.total;
                bad += window.bad;
            }
        }
    }
    let allowed = total as f64 * (1.0 - target);
    let burn = if allowed > 0.0 {
        Some(bad as f64 / allowed)
    } else {
        None
    };
    (total, bad, burn)
}

/// Naive multi-window evaluation for [`crate::multi_window_read`].
#[must_use]
pub fn multi_window_read(
    windows: &[WindowRead],
    slo: Slo,
    policy: MultiWindowPolicy,
) -> MultiWindowRead {
    let mut anchor_ns = 0u64;
    for window in windows {
        if window.end_ns > anchor_ns {
            anchor_ns = window.end_ns;
        }
    }
    let (fast_total, fast_bad, fast_burn) = leg(windows, anchor_ns, policy.fast, slo.target());
    let (slow_total, slow_bad, slow_burn) = leg(windows, anchor_ns, policy.slow, slo.target());
    let firing = match (fast_burn, slow_burn) {
        (Some(fast), Some(slow)) => fast >= policy.fast.threshold && slow >= policy.slow.threshold,
        _ => false,
    };
    MultiWindowRead {
        anchor_ns,
        fast_total,
        fast_bad,
        fast_tier: SampleTier::of(fast_total),
        fast_burn,
        slow_total,
        slow_bad,
        slow_tier: SampleTier::of(slow_total),
        slow_burn,
        firing,
    }
}

/// Naive composite ceiling for [`crate::composite_ceiling`]: separate
/// accumulation loops per composition.
#[must_use]
pub fn composite_ceiling(availabilities: &[f64], composition: Composition) -> CeilingRead {
    let mut binding = None;
    if !availabilities.is_empty() {
        let mut weakest = f64::INFINITY;
        for (index, raw) in availabilities.iter().enumerate() {
            let availability = sanitize(*raw);
            if availability < weakest {
                weakest = availability;
                binding = Some(index);
            }
        }
    }
    let ceiling = if availabilities.is_empty() {
        None
    } else {
        match composition {
            Composition::Serial => {
                let mut product = 1.0;
                for raw in availabilities {
                    product *= sanitize(*raw);
                }
                Some(product.clamp(0.0, 1.0))
            }
            Composition::Redundant => {
                let mut failure = 1.0;
                for raw in availabilities {
                    failure *= 1.0 - sanitize(*raw);
                }
                Some((1.0 - failure).clamp(0.0, 1.0))
            }
        }
    };
    CeilingRead {
        composition,
        dependencies: availabilities.len(),
        ceiling,
        binding,
    }
}

/// Naive SLI coverage for [`crate::coverage_ratio`]: deduplicate by
/// linear scan and look requirements up by `Vec::contains`.
#[must_use]
pub fn coverage_ratio(
    journeys: &[JourneyRequirements<'_>],
    registered_slis: &[u64],
) -> CoverageRead {
    let mut required = 0usize;
    let mut covered = 0usize;
    let mut journeys_covered = 0usize;
    for journey in journeys {
        let mut unique: Vec<u64> = Vec::new();
        for id in journey.required_slis {
            if !unique.contains(id) {
                unique.push(*id);
            }
        }
        if unique.is_empty() {
            continue;
        }
        let mut hits = 0usize;
        for id in &unique {
            if registered_slis.contains(id) {
                hits += 1;
            }
        }
        required += unique.len();
        covered += hits;
        if hits == unique.len() {
            journeys_covered += 1;
        }
    }
    CoverageRead {
        journeys: journeys.len(),
        journeys_covered,
        required,
        covered,
        ratio: if required == 0 {
            None
        } else {
            Some(covered as f64 / required as f64)
        },
    }
}
