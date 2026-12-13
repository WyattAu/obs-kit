//! Time-bucket aggregation over recorded observability samples.
//!
//! `obs-window` is the second crate of the observability analytics plane
//! (ADR-0027): the windowed aggregator that turns a stream of
//! [`Sample`]s into time buckets and the reads built on them: per-bucket
//! summaries, threshold violation counters (catalog W-1), bad-minute
//! marks with a minimum-volume gate (W-2), time-x-value heatmap cells
//! (W-3), and temporal-cluster runs (the deterministic pre-processing of
//! W-15). It reads `obs-sample` records and never defines its own record
//! shape.
//!
//! The input is anything that yields `&Sample`: a `&[Sample]` slice or a
//! `&SampleRing<N>` (both implement `IntoIterator<Item = &Sample>`).
//!
//! # Evidence class
//!
//! Everything here is `recorded` evidence: deterministic arithmetic over
//! recorded samples. No wall-clock threshold is claimed or gated.
//!
//! # Bucket boundaries
//!
//! Bucket `k` of a [`BucketSpan`] with origin `o` and width `w` holds the
//! timestamps `t` with `o + k*w <= t < o + (k+1)*w`: the start is
//! inclusive, the end exclusive. Timestamps before the origin clamp into
//! bucket 0. A width of zero degenerates to a single bucket holding the
//! whole timeline (L-1: no division by zero, no panic).
//!
//! Buckets with no samples are omitted from every read (L-12: a bucket is
//! never silently zero-filled; absence is the disclosure that nothing was
//! recorded). The minimum-volume gate (W-2) can therefore never flag an
//! empty bucket.
//!
//! # Laws
//!
//! The observability law harness (ADR-0028) applies where a law has a
//! shape here; `crates/obs-window/REQUIREMENTS.md` records the per-law
//! disposition and proof tier. In short: L-1 (zero denominators and
//! zero-width spans), L-2 (bucket additivity across merged shards), L-3
//! (width and value scaling), L-4 (sample-count tier on every read), and
//! L-9 (exact violation counters) are property-tested; L-8 is honored by
//! construction (each timestamp lands in exactly one bucket).
//!
//! # Example
//!
//! ```
//! use obs_sample::Sample;
//! use obs_window::{BucketSpan, bucket_reads, violation_reads};
//!
//! let samples = [
//!     Sample::new(10, 5.0),
//!     Sample::new(20, 500.0),
//!     Sample::new(110, 7.0),
//! ];
//! let minute = BucketSpan::new(100);
//!
//! let buckets = bucket_reads(&samples, minute);
//! assert_eq!(buckets.len(), 2);
//! assert_eq!(buckets.first().map(|bucket| bucket.count), Some(2));
//!
//! let violations = violation_reads(&samples, minute, 100.0);
//! assert_eq!(violations.first().map(|bucket| bucket.violations), Some(1));
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod oracle;

use std::collections::BTreeMap;

pub use obs_sample::{Sample, SampleTier};

/// A fixed-width time-bucket span in nanoseconds.
///
/// Bucket `k` starts at `origin + k*width` (saturating) and covers
/// `[start, start + width)` for a positive width: the start is inclusive,
/// the end exclusive. A zero width is the documented degenerate span:
/// one bucket holds the whole timeline and every timestamp maps to
/// bucket 0 (L-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BucketSpan {
    origin_ns: u64,
    width_ns: u64,
}

impl BucketSpan {
    /// Span of `width_ns` nanoseconds starting at origin 0.
    #[must_use]
    pub const fn new(width_ns: u64) -> Self {
        Self {
            origin_ns: 0,
            width_ns,
        }
    }

    /// Span of `width_ns` nanoseconds starting at `origin_ns`.
    #[must_use]
    pub const fn with_origin(origin_ns: u64, width_ns: u64) -> Self {
        Self {
            origin_ns,
            width_ns,
        }
    }

    /// Bucket width in nanoseconds (0 for the degenerate single-bucket
    /// span).
    #[must_use]
    pub const fn width_ns(self) -> u64 {
        self.width_ns
    }

    /// Timestamp of bucket 0's start.
    #[must_use]
    pub const fn origin_ns(self) -> u64 {
        self.origin_ns
    }

    /// Index of the bucket holding timestamp `ns`.
    ///
    /// A zero width always yields 0. Timestamps before the origin clamp
    /// into bucket 0.
    #[must_use]
    pub const fn bucket_index(self, ns: u64) -> u64 {
        if self.width_ns == 0 {
            return 0;
        }
        ns.saturating_sub(self.origin_ns) / self.width_ns
    }

    /// Start timestamp of bucket `index` (saturating at [`u64::MAX`]).
    ///
    /// For a zero width only bucket 0 has a meaningful start (the
    /// origin); every later index saturates to [`u64::MAX`].
    #[must_use]
    pub const fn bucket_start(self, index: u64) -> u64 {
        if self.width_ns == 0 {
            return if index == 0 { self.origin_ns } else { u64::MAX };
        }
        self.origin_ns
            .saturating_add(index.saturating_mul(self.width_ns))
    }
}

/// Per-bucket summary of the samples that landed in it (L-4).
///
/// `count` is the bucket's volume, including NaN values; the summary
/// fields (`mean`, `min`, `max`) exclude NaN and are `None` when the
/// bucket holds only NaN. `tier` is the disclosure tier of `count`, so a
/// summary is never consumed without its volume context.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BucketRead {
    /// Bucket index.
    pub index: u64,
    /// Start timestamp of the bucket.
    pub start_ns: u64,
    /// Samples assigned to the bucket (NaN included).
    pub count: usize,
    /// Disclosure tier of `count`.
    pub tier: SampleTier,
    /// Arithmetic mean of the non-NaN values; `None` when none exist.
    pub mean: Option<f64>,
    /// Smallest non-NaN value; `None` when none exists.
    pub min: Option<f64>,
    /// Largest non-NaN value; `None` when none exists.
    pub max: Option<f64>,
}

/// Threshold-violation counter for one bucket (catalog W-1).
///
/// A sample violates when its value is strictly greater than the
/// threshold; NaN never violates (IEEE comparison is false). `total` and
/// `violations` are exact integer counts (L-9), so `violations` never
/// exceeds `total`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViolationRead {
    /// Bucket index.
    pub index: u64,
    /// Start timestamp of the bucket.
    pub start_ns: u64,
    /// Samples assigned to the bucket.
    pub total: usize,
    /// Samples whose value exceeded the threshold.
    pub violations: usize,
    /// Disclosure tier of `total`.
    pub tier: SampleTier,
}

impl ViolationRead {
    /// Violation rate in `0.0..=1.0`, or `None` when the bucket holds no
    /// samples (L-1: zero denominator).
    #[must_use]
    pub fn rate(&self) -> Option<f64> {
        if self.total == 0 {
            None
        } else {
            Some(self.violations as f64 / self.total as f64)
        }
    }
}

/// One bad-minute mark: a bucket and whether it was flagged (W-2).
///
/// A bucket is flagged only when it clears the minimum-volume gate and
/// the caller's predicate holds; `count` and `tier` are always reported
/// so a flag (or its absence) carries its volume context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadMinuteMark {
    /// Bucket index.
    pub index: u64,
    /// Start timestamp of the bucket.
    pub start_ns: u64,
    /// Samples assigned to the bucket.
    pub count: usize,
    /// Disclosure tier of `count`.
    pub tier: SampleTier,
    /// Whether the volume gate and the predicate both held.
    pub flagged: bool,
}

/// One cell of a time-x-value heatmap (catalog W-3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeatCell {
    /// Time-bucket index.
    pub time_index: u64,
    /// Value-bucket index.
    pub value_index: u64,
    /// Samples assigned to the cell.
    pub count: usize,
    /// Disclosure tier of `count`.
    pub tier: SampleTier,
}

/// Value axis of a heatmap: fixed-width buckets over `f64` values.
///
/// A value `v` maps to `floor((max(v - origin, 0)) / width)`; values
/// below the origin clamp into bucket 0. NaN maps to no bucket. A
/// non-positive or non-finite width degenerates to one bucket holding
/// every non-NaN value (L-1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ValueAxis {
    origin: f64,
    width: f64,
}

impl ValueAxis {
    /// Axis with the given origin and bucket width.
    #[must_use]
    pub const fn new(origin: f64, width: f64) -> Self {
        Self { origin, width }
    }

    /// Value where bucket 0 starts.
    #[must_use]
    pub const fn origin(self) -> f64 {
        self.origin
    }

    /// Value-bucket width.
    #[must_use]
    pub const fn width(self) -> f64 {
        self.width
    }

    /// Index of the value bucket holding `value`, or `None` for NaN.
    #[must_use]
    pub fn value_index(self, value: f64) -> Option<u64> {
        if value.is_nan() {
            return None;
        }
        if !(self.width.is_finite() && self.width > 0.0) {
            return Some(0);
        }
        let offset = (value - self.origin).max(0.0);
        let index = offset / self.width;
        // `offset` is non-negative and the cast is guarded by the
        // saturation check, so the truncation and sign loss are intended.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let saturated = if index >= u64::MAX as f64 {
            u64::MAX
        } else {
            index as u64
        };
        Some(saturated)
    }
}

/// A run of adjacent occupied time buckets (deterministic temporal
/// clustering pre-processing, catalog W-15).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cluster {
    /// First occupied bucket of the run.
    pub first_index: u64,
    /// Last occupied bucket of the run.
    pub last_index: u64,
    /// Occupied buckets in the run.
    pub occupied_buckets: u64,
    /// Buckets spanned by the run, gaps included (`last - first + 1`).
    pub span_buckets: u64,
    /// Samples in the run.
    pub sample_count: usize,
}

#[derive(Clone, Copy, Debug)]
struct Accum {
    count: usize,
    sum: f64,
    finite_count: usize,
    min: f64,
    max: f64,
}

impl Accum {
    // -0.0 is f64's additive identity that preserves the sign of an
    // all-negative-zero bucket (the same identity `Iterator::sum` uses).
    const fn new() -> Self {
        Self {
            count: 0,
            sum: -0.0,
            finite_count: 0,
            min: f64::INFINITY,
            max: f64::NEG_INFINITY,
        }
    }

    fn add(&mut self, value: f64) {
        self.count += 1;
        if value.is_nan() {
            return;
        }
        self.sum += value;
        self.finite_count += 1;
        if value < self.min {
            self.min = value;
        }
        if value > self.max {
            self.max = value;
        }
    }

    fn read(self, index: u64, start_ns: u64) -> BucketRead {
        let (mean, min, max) = if self.finite_count == 0 {
            (None, None, None)
        } else {
            (
                Some(self.sum / self.finite_count as f64),
                Some(self.min),
                Some(self.max),
            )
        };
        BucketRead {
            index,
            start_ns,
            count: self.count,
            tier: SampleTier::of(self.count),
            mean,
            min,
            max,
        }
    }
}

/// Per-bucket counts and summaries, ascending by bucket index.
///
/// Accepts a `&[Sample]` slice, a `&SampleRing<N>`, or any other
/// `IntoIterator<Item = &Sample>`.
#[must_use]
pub fn bucket_reads<'a, I>(samples: I, span: BucketSpan) -> Vec<BucketRead>
where
    I: IntoIterator<Item = &'a Sample>,
{
    let mut buckets: BTreeMap<u64, Accum> = BTreeMap::new();
    for sample in samples {
        buckets
            .entry(span.bucket_index(sample.ns()))
            .or_insert_with(Accum::new)
            .add(sample.value());
    }
    buckets
        .into_iter()
        .map(|(index, accum)| accum.read(index, span.bucket_start(index)))
        .collect()
}

/// Per-bucket threshold-violation counters, ascending by bucket index
/// (catalog W-1).
///
/// A sample violates when its value is strictly greater than
/// `threshold`; NaN never violates. The rate is available through
/// [`ViolationRead::rate`].
#[must_use]
pub fn violation_reads<'a, I>(samples: I, span: BucketSpan, threshold: f64) -> Vec<ViolationRead>
where
    I: IntoIterator<Item = &'a Sample>,
{
    let mut buckets: BTreeMap<u64, (usize, usize)> = BTreeMap::new();
    for sample in samples {
        let entry = buckets
            .entry(span.bucket_index(sample.ns()))
            .or_insert((0, 0));
        entry.0 += 1;
        if sample.value() > threshold {
            entry.1 += 1;
        }
    }
    buckets
        .into_iter()
        .map(|(index, (total, violations))| ViolationRead {
            index,
            start_ns: span.bucket_start(index),
            total,
            violations,
            tier: SampleTier::of(total),
        })
        .collect()
}

/// Bad-minute marks: every occupied bucket, flagged when it clears the
/// minimum-volume gate and `is_bad` holds (catalog W-2).
///
/// The gate is inclusive: a bucket with exactly `min_samples` samples
/// passes it. Empty buckets are not emitted, so a `min_samples` of 0
/// flags every bucket the predicate accepts.
#[must_use]
pub fn bad_minutes<'a, I, F>(
    samples: I,
    span: BucketSpan,
    min_samples: usize,
    is_bad: F,
) -> Vec<BadMinuteMark>
where
    I: IntoIterator<Item = &'a Sample>,
    F: Fn(&BucketRead) -> bool,
{
    bucket_reads(samples, span)
        .into_iter()
        .map(|read| BadMinuteMark {
            index: read.index,
            start_ns: read.start_ns,
            count: read.count,
            tier: read.tier,
            flagged: read.count >= min_samples && is_bad(&read),
        })
        .collect()
}

/// Time-x-value heatmap cells, ascending by `(time_index, value_index)`
/// (catalog W-3).
///
/// NaN values land in no cell; every other value is assigned through
/// [`ValueAxis::value_index`].
#[must_use]
pub fn heatmap<'a, I>(samples: I, time: BucketSpan, values: ValueAxis) -> Vec<HeatCell>
where
    I: IntoIterator<Item = &'a Sample>,
{
    let mut cells: BTreeMap<(u64, u64), usize> = BTreeMap::new();
    for sample in samples {
        let Some(value_index) = values.value_index(sample.value()) else {
            continue;
        };
        let cell = cells
            .entry((time.bucket_index(sample.ns()), value_index))
            .or_insert(0);
        *cell += 1;
    }
    cells
        .into_iter()
        .map(|((time_index, value_index), count)| HeatCell {
            time_index,
            value_index,
            count,
            tier: SampleTier::of(count),
        })
        .collect()
}

/// Runs of occupied time buckets, ascending (catalog W-15 deterministic
/// pre-processing).
///
/// Two occupied buckets belong to the same run when at most `max_gap`
/// empty buckets separate them, that is when their index difference is
/// at most `max_gap + 1` (saturating). `max_gap` of 0 requires adjacency.
#[must_use]
pub fn clusters<'a, I>(samples: I, span: BucketSpan, max_gap: u64) -> Vec<Cluster>
where
    I: IntoIterator<Item = &'a Sample>,
{
    let mut counts: BTreeMap<u64, usize> = BTreeMap::new();
    for sample in samples {
        *counts.entry(span.bucket_index(sample.ns())).or_insert(0) += 1;
    }
    let mut runs: Vec<Cluster> = Vec::new();
    for (index, count) in counts {
        match runs.last_mut() {
            Some(run) if index.saturating_sub(run.last_index) <= max_gap.saturating_add(1) => {
                run.last_index = index;
                run.occupied_buckets += 1;
                run.span_buckets = run
                    .last_index
                    .saturating_sub(run.first_index)
                    .saturating_add(1);
                run.sample_count += count;
            }
            _ => runs.push(Cluster {
                first_index: index,
                last_index: index,
                occupied_buckets: 1,
                span_buckets: 1,
                sample_count: count,
            }),
        }
    }
    runs
}
