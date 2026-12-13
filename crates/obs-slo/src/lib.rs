//! SLI/SLO bookkeeping over recorded observability windows.
//!
//! `obs-slo` is the third crate of the observability analytics plane
//! (ADR-0027): the SRE budget formalism over recorded windows
//! (ADR-0028). It turns window counters (total events, bad events) into
//! error-budget state, burn rate and burn acceleration (catalog W-5),
//! multi-window multi-burn-rate conditions (W-4), the composite
//! dependency ceiling (W-7), and the SLI coverage ratio (W-6).
//!
//! Every input is a [`WindowRead`]: an evaluation interval with its
//! event volume and its bad-event count, plus the volume's disclosure
//! tier (L-4). Nothing here reads a clock, a file, or a network; the
//! arithmetic is deterministic over recorded counters.
//!
//! # Evidence class
//!
//! Everything here is `recorded` evidence: deterministic arithmetic over
//! recorded window counters. No wall-clock threshold is claimed or
//! gated.
//!
//! # Zero denominators
//!
//! Every ratio site returns `Option<f64>` and yields `None` when its
//! denominator is zero (L-1): an empty window, a target of 1.0 (no bad
//! event is allowed), a zero lookback, an empty dependency list, or an
//! empty requirement inventory. A defined value is never invented for an
//! undefined ratio.
//!
//! # Laws
//!
//! The observability law harness (ADR-0028) applies where a law has a
//! shape here; `crates/obs-slo/REQUIREMENTS.md` records the per-law
//! disposition and proof tier. In short: L-1 (zero denominators), L-2
//! (window merge and registry union), L-3 (time-unit scaling), L-4
//! (counts and tiers on every read), and L-9 (exact, monotone consumed
//! budget) are property-tested. L-15 is N/A: no SLI weighting is
//! offered, so no arrival-regime claim is made.
//!
//! # Example
//!
//! ```
//! use obs_slo::{Slo, WindowRead, budget_read, burn_read};
//!
//! let slo = Slo::new(0.999);
//! let window = WindowRead::new(0, 60_000_000_000, 1_000, 1);
//!
//! let budget = budget_read(window, slo);
//! assert!(budget.allowed_bad > 0.9);
//! assert!(!budget.exhausted);
//!
//! let burn = burn_read(window, slo);
//! assert!(burn.burn.is_some_and(|burn| burn > 0.9));
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod oracle;

use std::collections::BTreeSet;

use obs_sample::{Sample, SampleTier};
use obs_window::{BucketSpan, ViolationRead};

/// Nanoseconds per second: the time unit of burn acceleration.
pub const NS_PER_SECOND: f64 = 1_000_000_000.0;

/// An SLO objective over one evaluation window.
///
/// The target is clamped into `0.0..=1.0`; a NaN target clamps to `0.0`
/// (an unknown objective can never be assumed stricter than "anything
/// goes"). A target of `1.0` allows no bad event, so every budget ratio
/// is undefined at that target (L-1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slo {
    target: f64,
}

impl Slo {
    /// New SLO with `target` clamped into `0.0..=1.0`.
    #[must_use]
    pub fn new(target: f64) -> Self {
        let target = if target.is_nan() {
            0.0
        } else {
            target.clamp(0.0, 1.0)
        };
        Self { target }
    }

    /// The objective target in `0.0..=1.0`.
    #[must_use]
    pub const fn target(self) -> f64 {
        self.target
    }

    /// Fraction of events the target allows to be bad: `1 - target`.
    #[must_use]
    pub fn allowed_bad_fraction(self) -> f64 {
        1.0 - self.target
    }
}

/// Recorded counters for one evaluation window (L-4).
///
/// `total` is the window's event volume and `bad` the events that failed
/// the SLI. `bad` never exceeds `total`: a counter delta cannot report
/// more bad events than events. `tier` discloses the volume class of
/// `total`, so no budget or burn number is consumed without its volume
/// context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowRead {
    /// Inclusive start timestamp.
    pub start_ns: u64,
    /// Exclusive end timestamp.
    pub end_ns: u64,
    /// Events recorded in the window.
    pub total: usize,
    /// Events that failed the SLI (at most `total`).
    pub bad: usize,
    /// Disclosure tier of `total`.
    pub tier: SampleTier,
}

impl WindowRead {
    /// Window from raw counters; `bad` saturates at `total`.
    #[must_use]
    pub fn new(start_ns: u64, end_ns: u64, total: usize, bad: usize) -> Self {
        let bad = bad.min(total);
        Self {
            start_ns,
            end_ns,
            total,
            bad,
            tier: SampleTier::of(total),
        }
    }

    /// Window spanning one `obs-window` bucket of threshold violations
    /// (catalog W-1).
    ///
    /// The bucket's `total` becomes the window volume and its
    /// `violations` the bad count; the window ends where the next bucket
    /// starts (`u64::MAX` for the degenerate zero-width span). The
    /// disclosure tier is recomputed from the volume.
    #[must_use]
    pub fn from_violation(read: &ViolationRead, span: BucketSpan) -> Self {
        Self::new(
            read.start_ns,
            span.bucket_start(read.index.saturating_add(1)),
            read.total,
            read.violations,
        )
    }

    /// Good events: `total - bad`.
    #[must_use]
    pub const fn good(&self) -> usize {
        self.total - self.bad
    }

    /// Fraction of events that were bad, or `None` when the window holds
    /// no events (L-1).
    #[must_use]
    pub fn bad_fraction(&self) -> Option<f64> {
        if self.total == 0 {
            None
        } else {
            Some(self.bad as f64 / self.total as f64)
        }
    }

    /// Window length in nanoseconds (`end - start`, saturating).
    #[must_use]
    pub const fn span_ns(&self) -> u64 {
        self.end_ns.saturating_sub(self.start_ns)
    }
}

/// Per-bucket windows from recorded samples, where a sample is bad when
/// its value strictly exceeds `threshold` (the W-1 SLI primitive).
///
/// This is the `obs-window` bridge: the buckets are
/// [`obs_window::violation_reads`] and each bucket becomes one
/// [`WindowRead`].
#[must_use]
pub fn window_reads<'a, I>(samples: I, span: BucketSpan, threshold: f64) -> Vec<WindowRead>
where
    I: IntoIterator<Item = &'a Sample>,
{
    obs_window::violation_reads(samples, span, threshold)
        .iter()
        .map(|read| WindowRead::from_violation(read, span))
        .collect()
}

/// Error-budget state for one window or an accumulated ledger (L-4, L-9).
///
/// `allowed_bad` is the budget the target grants (`total * (1 - target)`)
/// and `consumed_bad` is the bad events actually recorded. `remaining_bad`
/// is their difference: negative means the budget is overspent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BudgetRead {
    /// Events recorded.
    pub total: usize,
    /// Events that failed the SLI.
    pub bad: usize,
    /// Bad events the target allows: `total * (1 - target)`.
    pub allowed_bad: f64,
    /// Budget consumed: the bad events.
    pub consumed_bad: usize,
    /// `allowed_bad - consumed_bad`; negative means overspent.
    pub remaining_bad: f64,
    /// Consumed fraction of the allowed budget, or `None` when the
    /// budget is zero (L-1).
    pub consumed_fraction: Option<f64>,
    /// Whether the budget is overspent: `remaining_bad < 0.0`. A budget
    /// exactly at zero remaining is spent but not overspent.
    pub exhausted: bool,
    /// Disclosure tier of `total`.
    pub tier: SampleTier,
}

fn budget_of(total: usize, bad: usize, target: f64) -> BudgetRead {
    let allowed_bad = total as f64 * (1.0 - target);
    let remaining_bad = allowed_bad - bad as f64;
    BudgetRead {
        total,
        bad,
        allowed_bad,
        consumed_bad: bad,
        remaining_bad,
        consumed_fraction: if allowed_bad > 0.0 {
            Some(bad as f64 / allowed_bad)
        } else {
            None
        },
        exhausted: remaining_bad < 0.0,
        tier: SampleTier::of(total),
    }
}

/// Error-budget state of one window under `slo`.
#[must_use]
pub fn budget_read(window: WindowRead, slo: Slo) -> BudgetRead {
    budget_of(window.total, window.bad, slo.target())
}

/// Accumulated error budget over replayed windows (L-2, L-9).
///
/// Recording windows only adds counters, so the consumed budget is
/// monotone non-decreasing under replay and order independent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BudgetLedger {
    target: f64,
    total: usize,
    bad: usize,
    windows: usize,
}

impl BudgetLedger {
    /// Empty ledger for `slo`.
    #[must_use]
    pub const fn new(slo: Slo) -> Self {
        Self {
            target: slo.target(),
            total: 0,
            bad: 0,
            windows: 0,
        }
    }

    /// Replay one window into the ledger.
    pub fn record(&mut self, window: WindowRead) {
        self.total = self.total.saturating_add(window.total);
        self.bad = self.bad.saturating_add(window.bad);
        self.windows = self.windows.saturating_add(1);
    }

    /// Windows recorded.
    #[must_use]
    pub const fn windows(&self) -> usize {
        self.windows
    }

    /// Current budget state.
    #[must_use]
    pub fn read(&self) -> BudgetRead {
        budget_of(self.total, self.bad, self.target)
    }
}

/// Burn rate for one window: consumed budget over allowed budget (W-5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BurnRead {
    /// Inclusive start timestamp.
    pub start_ns: u64,
    /// Exclusive end timestamp.
    pub end_ns: u64,
    /// Events recorded in the window.
    pub total: usize,
    /// Events that failed the SLI.
    pub bad: usize,
    /// Disclosure tier of `total`.
    pub tier: SampleTier,
    /// `bad / (total * (1 - target))`; `None` at zero denominator (L-1).
    pub burn: Option<f64>,
}

impl BurnRead {
    /// Burn rate of `window` under `slo`.
    #[must_use]
    pub fn of(window: WindowRead, slo: Slo) -> Self {
        Self {
            start_ns: window.start_ns,
            end_ns: window.end_ns,
            total: window.total,
            bad: window.bad,
            tier: window.tier,
            burn: burn_rate(window.total, window.bad, slo.target()),
        }
    }
}

fn burn_rate(total: usize, bad: usize, target: f64) -> Option<f64> {
    let allowed_bad = total as f64 * (1.0 - target);
    if allowed_bad > 0.0 {
        Some(bad as f64 / allowed_bad)
    } else {
        None
    }
}

/// Burn rate of one window under `slo`.
#[must_use]
pub fn burn_read(window: WindowRead, slo: Slo) -> BurnRead {
    BurnRead::of(window, slo)
}

/// Burn series over a window series, one read per window (W-5).
#[must_use]
pub fn burn_series(windows: &[WindowRead], slo: Slo) -> Vec<BurnRead> {
    windows
        .iter()
        .map(|window| BurnRead::of(*window, slo))
        .collect()
}

/// `d(burn)/dt` between two consecutive windows, in burn per second
/// (W-5).
///
/// `None` when either window has no defined burn, when the start
/// timestamps do not advance, or when they go backwards. Windows must be
/// replayed in ascending time order for the derivative to be meaningful.
#[must_use]
pub fn burn_acceleration(previous: &BurnRead, next: &BurnRead) -> Option<f64> {
    let previous_burn = previous.burn?;
    let next_burn = next.burn?;
    let dt_ns = next.start_ns.checked_sub(previous.start_ns)?;
    if dt_ns == 0 {
        return None;
    }
    Some((next_burn - previous_burn) / (dt_ns as f64 / NS_PER_SECOND))
}

/// `d(burn)/dt` for every adjacent pair in a burn series: one entry per
/// pair, `None` where the derivative is undefined.
#[must_use]
pub fn burn_accelerations(series: &[BurnRead]) -> Vec<Option<f64>> {
    series
        .windows(2)
        .map(|pair| match pair {
            [previous, next] => burn_acceleration(previous, next),
            _ => None,
        })
        .collect()
}

/// One leg of a multi-window policy: a lookback and its burn threshold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BurnCondition {
    /// Lookback length in nanoseconds; `0` selects no window (L-1).
    pub lookback_ns: u64,
    /// Burn rate at or above which the leg fires.
    pub threshold: f64,
}

impl BurnCondition {
    /// New condition.
    #[must_use]
    pub const fn new(lookback_ns: u64, threshold: f64) -> Self {
        Self {
            lookback_ns,
            threshold,
        }
    }
}

/// Paired fast/slow conditions: the SRE multi-window multi-burn-rate
/// policy (catalog W-4).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MultiWindowPolicy {
    /// Short lookback, high threshold.
    pub fast: BurnCondition,
    /// Long lookback, lower threshold.
    pub slow: BurnCondition,
}

impl MultiWindowPolicy {
    /// New policy from its two legs.
    #[must_use]
    pub const fn new(fast: BurnCondition, slow: BurnCondition) -> Self {
        Self { fast, slow }
    }
}

/// Evaluation of a multi-window policy over a recorded window series.
///
/// Each leg aggregates every window overlapping the half-open lookback
/// `[anchor - lookback, anchor)`, where `anchor` is the latest window
/// end. The policy fires only when both legs are defined and at or above
/// their thresholds (the SRE pair condition).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MultiWindowRead {
    /// End timestamp the lookbacks are anchored at.
    pub anchor_ns: u64,
    /// Events aggregated over the fast lookback.
    pub fast_total: usize,
    /// Bad events aggregated over the fast lookback.
    pub fast_bad: usize,
    /// Disclosure tier of `fast_total`.
    pub fast_tier: SampleTier,
    /// Fast burn; `None` at zero denominator.
    pub fast_burn: Option<f64>,
    /// Events aggregated over the slow lookback.
    pub slow_total: usize,
    /// Bad events aggregated over the slow lookback.
    pub slow_bad: usize,
    /// Disclosure tier of `slow_total`.
    pub slow_tier: SampleTier,
    /// Slow burn; `None` at zero denominator.
    pub slow_burn: Option<f64>,
    /// Both legs are defined and at or above their thresholds.
    pub firing: bool,
}

fn lookback_totals(windows: &[WindowRead], anchor_ns: u64, lookback_ns: u64) -> (usize, usize) {
    if lookback_ns == 0 {
        return (0, 0);
    }
    let start = anchor_ns.saturating_sub(lookback_ns);
    windows
        .iter()
        .filter(|window| window.end_ns > start && window.start_ns < anchor_ns)
        .fold((0usize, 0usize), |(total, bad), window| {
            (
                total.saturating_add(window.total),
                bad.saturating_add(window.bad),
            )
        })
}

/// Evaluate a paired fast/slow burn-rate policy over a window series
/// (catalog W-4).
#[must_use]
pub fn multi_window_read(
    windows: &[WindowRead],
    slo: Slo,
    policy: MultiWindowPolicy,
) -> MultiWindowRead {
    let anchor_ns = windows
        .iter()
        .map(|window| window.end_ns)
        .max()
        .unwrap_or(0);
    let (fast_total, fast_bad) = lookback_totals(windows, anchor_ns, policy.fast.lookback_ns);
    let (slow_total, slow_bad) = lookback_totals(windows, anchor_ns, policy.slow.lookback_ns);
    let fast_burn = burn_rate(fast_total, fast_bad, slo.target());
    let slow_burn = burn_rate(slow_total, slow_bad, slo.target());
    let firing = fast_burn.is_some_and(|burn| burn >= policy.fast.threshold)
        && slow_burn.is_some_and(|burn| burn >= policy.slow.threshold);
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

/// How dependency availabilities compose into a system ceiling (W-7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Composition {
    /// Every dependency must succeed: the ceiling is the product of the
    /// availabilities.
    Serial,
    /// Any dependency may succeed: the ceiling is
    /// `1 - product(1 - availability)`.
    Redundant,
}

/// Composite dependency ceiling for a system SLO (catalog W-7).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CeilingRead {
    /// Composition used.
    pub composition: Composition,
    /// Dependencies composed.
    pub dependencies: usize,
    /// System availability ceiling; `None` with no dependencies (L-1).
    pub ceiling: Option<f64>,
    /// Index of the least available dependency (the binding one);
    /// `None` with no dependencies.
    pub binding: Option<usize>,
}

impl CeilingRead {
    /// Whether the ceiling clears `target`; false when undefined.
    #[must_use]
    pub fn meets(&self, target: f64) -> bool {
        self.ceiling.is_some_and(|ceiling| ceiling >= target)
    }
}

fn sanitize_availability(availability: f64) -> f64 {
    if availability.is_nan() {
        0.0
    } else {
        availability.clamp(0.0, 1.0)
    }
}

/// System SLO ceiling composed from dependency availabilities (W-7).
///
/// Each availability is clamped into `0.0..=1.0`; NaN counts as `0.0`
/// (an unknown dependency cannot raise the ceiling). An empty
/// dependency list has no ceiling (L-1).
#[must_use]
pub fn composite_ceiling(availabilities: &[f64], composition: Composition) -> CeilingRead {
    let mut binding = None;
    let mut weakest = f64::INFINITY;
    let mut serial = 1.0f64;
    let mut failure = 1.0f64;
    for (index, raw) in availabilities.iter().enumerate() {
        let availability = sanitize_availability(*raw);
        if availability < weakest {
            weakest = availability;
            binding = Some(index);
        }
        serial *= availability;
        failure *= 1.0 - availability;
    }
    let ceiling = if availabilities.is_empty() {
        None
    } else {
        Some(match composition {
            Composition::Serial => serial.clamp(0.0, 1.0),
            Composition::Redundant => (1.0 - failure).clamp(0.0, 1.0),
        })
    };
    CeilingRead {
        composition,
        dependencies: availabilities.len(),
        ceiling,
        binding,
    }
}

/// One journey's required SLI identifiers (catalog W-6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JourneyRequirements<'a> {
    /// Journey identifier.
    pub journey: u64,
    /// SLI identifiers the journey needs; duplicates count once.
    pub required_slis: &'a [u64],
}

impl<'a> JourneyRequirements<'a> {
    /// New journey requirement set.
    #[must_use]
    pub const fn new(journey: u64, required_slis: &'a [u64]) -> Self {
        Self {
            journey,
            required_slis,
        }
    }
}

/// SLI coverage over a journey registry and an SLI registry (W-6).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoverageRead {
    /// Journeys in the registry.
    pub journeys: usize,
    /// Journeys whose requirement set is non-empty and fully covered.
    pub journeys_covered: usize,
    /// Distinct journey-SLI requirements.
    pub required: usize,
    /// Requirements present in the SLI registry.
    pub covered: usize,
    /// `covered / required`; `None` when nothing is required (L-1).
    pub ratio: Option<f64>,
}

/// Inventory coverage of each journey's required SLIs by the registered
/// SLI set (catalog W-6).
///
/// Requirements are deduplicated per journey. A journey with no
/// requirements contributes nothing (it is not counted as covered: no
/// evidence exists for it), so the ratio is `None` when no journey
/// requires anything (L-1).
#[must_use]
pub fn coverage_ratio(
    journeys: &[JourneyRequirements<'_>],
    registered_slis: &[u64],
) -> CoverageRead {
    let registered: BTreeSet<u64> = registered_slis.iter().copied().collect();
    let mut required = 0usize;
    let mut covered = 0usize;
    let mut journeys_covered = 0usize;
    for journey in journeys {
        let unique: BTreeSet<u64> = journey.required_slis.iter().copied().collect();
        if unique.is_empty() {
            continue;
        }
        let hits = unique.iter().filter(|id| registered.contains(*id)).count();
        required = required.saturating_add(unique.len());
        covered = covered.saturating_add(hits);
        if hits == unique.len() {
            journeys_covered = journeys_covered.saturating_add(1);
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
