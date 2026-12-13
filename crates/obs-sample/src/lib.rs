//! Timestamped observability sample records and fixed-capacity ring views.
//!
//! `obs-sample` is the first crate of the observability analytics plane
//! (ADR-0027, layer L1): the record shape every later analytics crate
//! (`obs-window`, `obs-slo`, `obs-journey`) reads. A [`Sample`] is a value
//! with a monotonic timestamp in nanoseconds, plus optional interned label
//! and session identifiers. [`SampleRing`] keeps the newest `N` samples in
//! a const-generic ring (no allocation, no lock, no unsafe), and the views
//! over it answer the deterministic questions the plane needs first:
//! time-window selection, nearest-rank quantiles, means, counter deltas,
//! and the sampling-adequacy declaration.
//!
//! # Evidence class
//!
//! Everything here is `recorded` evidence: deterministic arithmetic over
//! recorded samples. No wall-clock threshold is claimed or gated.
//!
//! # Laws
//!
//! The observability law harness (ADR-0028) applies where a law has a
//! shape here; `crates/obs-sample/REQUIREMENTS.md` records the per-law
//! disposition and proof tier. In short: L-1 (zero denominators), L-2
//! (merge additivity), L-3 (scale invariance), L-4 (sample-count tier on
//! every read), L-9 (counter delta integrity), and L-18 (sampling
//! adequacy) are property-tested; L-8 is honored by construction (one
//! timestamp per record, no wait/service merge).
//!
//! # Example
//!
//! ```
//! use obs_sample::{Sample, SampleRing};
//!
//! let mut ring = SampleRing::<4>::new();
//! ring.push(Sample::new(10, 1.0));
//! ring.push(Sample::new(20, 2.0));
//!
//! assert_eq!(ring.window(15..=20).count(), 1);
//! assert_eq!(ring.quantile(0.5).value, Some(1.0));
//! assert_eq!(ring.mean().value, Some(1.5));
//! assert_eq!(ring.counter_deltas().count(), 1);
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod oracle;

use core::fmt;
use core::ops::RangeInclusive;

use ds_ring::SampleRing as Ring;
use percentile_kit::nearest_rank;

/// Sample count at or above which a distribution read is disclosed as
/// adequate (L-4). Below it the read is still returned, marked
/// [`SampleTier::UnderSampled`], never silently presented as resolved.
pub const DISCLOSURE_MIN_SAMPLES: usize = 100;

/// One timestamped observation: a value at a monotonic timestamp, with
/// optional interned label and session identifiers.
///
/// The record is `Copy` and fixed-size, so ring slots move by value and
/// nothing is allocated per sample. `label` is an interned identifier (the
/// registry mapping lives outside this crate); `session` correlates the
/// sample with a journey or request session.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    ns: u64,
    value: f64,
    label: Option<u32>,
    session: Option<u64>,
}

impl Sample {
    /// New unlabeled, sessionless sample at `ns` nanoseconds.
    #[must_use]
    pub const fn new(ns: u64, value: f64) -> Self {
        Self {
            ns,
            value,
            label: None,
            session: None,
        }
    }

    /// Same sample with an interned label identifier attached.
    #[must_use]
    pub const fn with_label(mut self, label: u32) -> Self {
        self.label = Some(label);
        self
    }

    /// Same sample with a session identifier attached.
    #[must_use]
    pub const fn with_session(mut self, session: u64) -> Self {
        self.session = Some(session);
        self
    }

    /// Monotonic timestamp in nanoseconds.
    #[must_use]
    pub const fn ns(&self) -> u64 {
        self.ns
    }

    /// Recorded value.
    #[must_use]
    pub const fn value(&self) -> f64 {
        self.value
    }

    /// Interned label identifier, when one was attached.
    #[must_use]
    pub const fn label(&self) -> Option<u32> {
        self.label
    }

    /// Session identifier, when one was attached.
    #[must_use]
    pub const fn session(&self) -> Option<u64> {
        self.session
    }
}

/// Disclosure tier of a distribution read (L-4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleTier {
    /// Fewer than [`DISCLOSURE_MIN_SAMPLES`] samples: the read is a
    /// low-volume hint, not a resolved distribution.
    UnderSampled,
    /// At least [`DISCLOSURE_MIN_SAMPLES`] samples: the read is disclosed
    /// with its count.
    Disclosed,
}

impl SampleTier {
    /// Tier for a read over `count` samples.
    #[must_use]
    pub const fn of(count: usize) -> Self {
        if count >= DISCLOSURE_MIN_SAMPLES {
            Self::Disclosed
        } else {
            Self::UnderSampled
        }
    }

    /// Whether the read cleared the disclosure floor.
    #[must_use]
    pub const fn is_disclosed(self) -> bool {
        matches!(self, Self::Disclosed)
    }
}

/// A distribution read: value (when defined), sample count, and the
/// count's disclosure tier. Every statistic this crate returns is one of
/// these, so a caller cannot consume a number without its count tier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DistributionRead {
    /// Read value; `None` when the denominator is zero or the input is
    /// invalid (empty window, quantile outside `0.0..=1.0`).
    pub value: Option<f64>,
    /// Samples that entered the read (NaN values are excluded).
    pub count: usize,
    /// Disclosure tier of `count`.
    pub tier: SampleTier,
}

impl DistributionRead {
    const fn new(value: Option<f64>, count: usize) -> Self {
        Self {
            value,
            count,
            tier: SampleTier::of(count),
        }
    }
}

/// One step of a cumulative-counter delta view (L-9).
///
/// `delta` is non-negative for finite, non-negative counter values:
/// either the rise since the previous sample, or, when the counter
/// dropped, the current value with `reset` set (the counter restarted at
/// zero).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CounterDelta {
    /// Timestamp of the sample that closed this delta.
    pub ns: u64,
    /// Delta since the previous sample; on a reset, the current value.
    pub delta: f64,
    /// Whether the counter dropped since the previous sample.
    pub reset: bool,
}

/// Declared sampling period of a telemetry source (L-18).
///
/// A source that samples every `period_ns` cannot observe a signal whose
/// period is shorter than twice that: the read is aliased and must say so
/// instead of presenting it as observed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SamplingDecl {
    period_ns: u64,
}

impl SamplingDecl {
    /// Declaration for a source sampling every `period_ns` nanoseconds.
    /// A zero period means continuous capture (never aliased).
    #[must_use]
    pub const fn new(period_ns: u64) -> Self {
        Self { period_ns }
    }

    /// Declared sampling period in nanoseconds.
    #[must_use]
    pub const fn period_ns(self) -> u64 {
        self.period_ns
    }

    /// Shortest signal period this declaration can observe without
    /// aliasing (twice the sampling period).
    #[must_use]
    pub const fn min_observable_period_ns(self) -> u64 {
        self.period_ns.saturating_mul(2)
    }

    /// Whether a signal of `signal_period_ns` is aliased at this sampling
    /// period, i.e. shorter than [`Self::min_observable_period_ns`].
    #[must_use]
    pub const fn aliases(self, signal_period_ns: u64) -> bool {
        signal_period_ns < self.min_observable_period_ns()
    }
}

/// Fixed-capacity ring of the newest samples, oldest first.
///
/// Capacity is a const generic: the ring lives inline in the owner and
/// never allocates, matching [`ds_ring::SampleRing`]'s contract. Pushing
/// into a full ring evicts and returns the oldest sample. Insertion order
/// is preserved as recorded; timestamps are not reordered.
#[derive(Clone)]
pub struct SampleRing<const N: usize> {
    inner: Ring<Sample, N>,
}

impl<const N: usize> SampleRing<N> {
    /// New empty ring.
    #[must_use]
    pub fn new() -> Self {
        Self { inner: Ring::new() }
    }

    /// Push one sample. Returns the evicted oldest sample when the ring
    /// was full, `None` otherwise. With `N == 0` the sample is handed
    /// straight back.
    pub fn push(&mut self, sample: Sample) -> Option<Sample> {
        self.inner.push(sample)
    }

    /// Number of live samples.
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.len()
    }

    /// Whether no sample is stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    /// Whether the ring holds `N` samples (always true for `N == 0`).
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.len() == N
    }

    /// Capacity `N`.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        N
    }

    /// Newest sample, when one is stored.
    #[must_use]
    pub fn last(&self) -> Option<&Sample> {
        self.inner.last()
    }

    /// Oldest-first iterator over the live samples.
    #[must_use]
    pub fn iter(&self) -> ds_ring::Iter<'_, Sample, N> {
        self.inner.iter()
    }

    /// Samples whose timestamp lies in `range` (inclusive on both ends),
    /// in insertion order. An inverted range yields nothing.
    pub fn window(&self, range: RangeInclusive<u64>) -> impl Iterator<Item = &Sample> + '_ {
        let lo = *range.start();
        let hi = *range.end();
        self.iter()
            .filter(move |sample| sample.ns() >= lo && sample.ns() <= hi)
    }

    /// The newest `n` samples, oldest first (all samples when `n` exceeds
    /// the length).
    pub fn latest(&self, n: usize) -> impl Iterator<Item = &Sample> + '_ {
        let skip = self.len().saturating_sub(n);
        self.iter().skip(skip)
    }

    /// Nearest-rank quantile `q` (`0.0..=1.0`) over the stored values.
    ///
    /// NaN values are excluded from the read and from its count. An empty
    /// ring or an out-of-range `q` yields `value: None` (L-1); the count
    /// and tier are still reported (L-4).
    #[must_use]
    pub fn quantile(&self, q: f64) -> DistributionRead {
        let mut values: Vec<f64> = self
            .iter()
            .map(Sample::value)
            .filter(|value| !value.is_nan())
            .collect();
        values.sort_by(f64::total_cmp);
        DistributionRead::new(nearest_rank(&values, q), values.len())
    }

    /// Arithmetic mean over the stored values, NaN excluded.
    ///
    /// An empty ring yields `value: None` instead of dividing by zero
    /// (L-1).
    #[must_use]
    pub fn mean(&self) -> DistributionRead {
        // -0.0 is f64's additive identity that preserves the sign of an
        // all-negative-zero window (the same identity `Iterator::sum` uses).
        let mut sum = -0.0;
        let mut count = 0;
        for sample in self {
            let value = sample.value();
            if value.is_nan() {
                continue;
            }
            sum += value;
            count += 1;
        }
        let value = if count == 0 {
            None
        } else {
            Some(sum / count as f64)
        };
        DistributionRead::new(value, count)
    }

    /// Delta view over the stored values read as a cumulative counter
    /// (L-9).
    ///
    /// The first sample is the baseline and yields no delta. A rise
    /// yields the difference; a drop is a counter reset, yielding the
    /// current value with `reset` set. Non-finite values propagate (a NaN
    /// counter value yields a NaN delta); integrity is stated for finite,
    /// non-negative counters.
    #[must_use]
    pub fn counter_deltas(&self) -> CounterDeltas<'_, N> {
        CounterDeltas {
            inner: self.iter(),
            prev: None,
        }
    }
}

impl<const N: usize> Default for SampleRing<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a, const N: usize> IntoIterator for &'a SampleRing<N> {
    type Item = &'a Sample;
    type IntoIter = ds_ring::Iter<'a, Sample, N>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<const N: usize> fmt::Debug for SampleRing<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SampleRing")
            .field("capacity", &N)
            .field("len", &self.len())
            .field("samples", &self.iter().collect::<Vec<_>>())
            .finish()
    }
}

/// Iterator over counter deltas, produced by
/// [`SampleRing::counter_deltas`].
pub struct CounterDeltas<'a, const N: usize> {
    inner: ds_ring::Iter<'a, Sample, N>,
    prev: Option<f64>,
}

impl<const N: usize> Iterator for CounterDeltas<'_, N> {
    type Item = CounterDelta;

    fn next(&mut self) -> Option<CounterDelta> {
        for sample in self.inner.by_ref() {
            let value = sample.value();
            if let Some(prev) = self.prev {
                self.prev = Some(value);
                let (delta, reset) = if value >= prev {
                    (value - prev, false)
                } else {
                    (value, true)
                };
                return Some(CounterDelta {
                    ns: sample.ns(),
                    delta,
                    reset,
                });
            }
            self.prev = Some(value);
        }
        None
    }
}

/// Merge two timestamp-ascending sample slices into one ascending
/// iterator (L-2: shard plus merge equals monolithic).
///
/// Each input must be non-decreasing by [`Sample::ns`]; on equal
/// timestamps the left slice wins, matching a stable sort of the
/// concatenation (the oracle's definition).
pub fn merge_sorted<'a>(a: &'a [Sample], b: &'a [Sample]) -> impl Iterator<Item = &'a Sample> {
    let mut left = a.iter().peekable();
    let mut right = b.iter().peekable();
    core::iter::from_fn(move || match (left.peek(), right.peek()) {
        (Some(l), Some(r)) => {
            if l.ns() <= r.ns() {
                left.next()
            } else {
                right.next()
            }
        }
        (Some(_), None) => left.next(),
        (None, Some(_)) => right.next(),
        (None, None) => None,
    })
}
