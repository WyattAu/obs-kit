//! Session and journey spans with dual timestamps.
//!
//! `obs-journey` is the fourth crate of the observability analytics plane
//! (ADR-0027): the span record and the journey analytics over it
//! (ADR-0028). A [`Span`] carries three marks - enqueue, service start,
//! done - so the queue wait and the processing time are measured at
//! distinct boundaries and split apart (catalog Q-1), never merged into
//! one number without disclosure (L-8). On top of the span record the
//! crate answers: the TTFB/TTLB pair from first-byte and last-byte write
//! markers (Q-2), the per-span variance decomposition of a journey's
//! duration (Q-11), and the commit-wait marker counts with externally
//! supplied durations (Q-7). [`summary_from_buckets`] bridges
//! `obs-window` bucket reads: it recovers exactly what a summary still
//! holds and reports nothing it cannot.
//!
//! Nothing here reads a clock, a file, or a network; the arithmetic is
//! deterministic over recorded marks.
//!
//! # Evidence class
//!
//! Everything here is `recorded` evidence (deterministic arithmetic over
//! recorded marks), except the commit-wait duration, which is `feed`
//! evidence: it is carried exactly as supplied and never derived here.
//!
//! # Incomplete spans
//!
//! A duration is defined only from two present, ordered marks
//! (`later - earlier`). The policy for every incomplete or regressed span
//! is:
//!
//! - a span with `done` but no service start, or with a regressed mark
//!   pair, is [`SplitDisclosure::Unsplit`] when its total is measured: the
//!   total is reported, each measured phase stays separate, and no phase
//!   is imputed from the total;
//! - a regressed mark pair (later mark before the earlier one) yields no
//!   duration for that pair, sets [`SpanRead::regressed`], and is never
//!   saturated to zero or made negative (L-9);
//! - a span with only one mark pair is `QueueOnly` or `ServiceOnly`, and a
//!   span with no pair is `Empty`.
//!
//! # Laws
//!
//! The observability law harness (ADR-0028) applies where a law has a
//! shape here; `crates/obs-journey/REQUIREMENTS.md` records the per-law
//! disposition and proof tier. In short: L-1 (zero denominators), L-2
//! (shard merge and variance decomposition identity), L-3 (time-unit
//! scaling), L-4 (span counts and tiers on every read), L-8 (queue versus
//! processing never merged without disclosure), and L-9 (exact delta and
//! count integrity) are property-tested.
//!
//! # Example
//!
//! ```
//! use obs_journey::{Span, journey_read, span_read};
//!
//! let span = Span::complete(1, 100, 150, 400);
//! let read = span_read(span);
//! assert_eq!(read.queue_ns, Some(50));
//! assert_eq!(read.service_ns, Some(250));
//! assert_eq!(read.total_ns, Some(300));
//!
//! let journey = journey_read(&[span, Span::complete(2, 0, 10, 30)]);
//! assert_eq!(journey.spans, 2);
//! assert_eq!(journey.splittable, 2);
//! assert_eq!(journey.total_ns, Some(330));
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod oracle;

use std::collections::BTreeSet;

use obs_sample::SampleTier;
use obs_window::BucketRead;

/// One span's marks: enqueue, service start, and done.
///
/// Any mark may be missing (a span in flight, a dropped mark). The marks
/// are monotonic nanoseconds; the identity [`Span::id`] is the interned
/// span name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// Interned span identity.
    pub id: u64,
    /// Time the work was enqueued.
    pub enqueue_ns: Option<u64>,
    /// Time service began on the work.
    pub service_start_ns: Option<u64>,
    /// Time the work completed.
    pub done_ns: Option<u64>,
}

impl Span {
    /// Span from three optional marks.
    #[must_use]
    pub const fn new(
        id: u64,
        enqueue_ns: Option<u64>,
        service_start_ns: Option<u64>,
        done_ns: Option<u64>,
    ) -> Self {
        Self {
            id,
            enqueue_ns,
            service_start_ns,
            done_ns,
        }
    }

    /// Span with all three marks present.
    #[must_use]
    pub const fn complete(id: u64, enqueue_ns: u64, service_start_ns: u64, done_ns: u64) -> Self {
        Self {
            id,
            enqueue_ns: Some(enqueue_ns),
            service_start_ns: Some(service_start_ns),
            done_ns: Some(done_ns),
        }
    }
}

/// How much of a span's queue/service split is measured (L-8).
///
/// The split is disclosed, never assumed: an `Unsplit` span reports its
/// total and no phase, so an aggregate can never silently fold queue time
/// into processing time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitDisclosure {
    /// All three marks present and ordered: queue and service are both
    /// measured and `queue + service == total`.
    Exact,
    /// The total is measured (enqueue and done) but the split is not
    /// exact: the service start is missing or a mark pair is regressed.
    /// A measured phase stays reported as measured, and no phase is ever
    /// imputed from the total.
    Unsplit,
    /// Only the queue phase is measurable (enqueue and service start).
    QueueOnly,
    /// Only the service phase is measurable (service start and done).
    ServiceOnly,
    /// No pair of marks is measurable.
    Empty,
}

/// Per-span read: the measured phases, their disclosure, and the
/// regression flag (L-4, L-8, L-9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpanRead {
    /// Interned span identity.
    pub id: u64,
    /// Queue wait (service start minus enqueue); `None` when either mark
    /// is absent or the pair is regressed.
    pub queue_ns: Option<u64>,
    /// Processing time (done minus service start); `None` when either
    /// mark is absent or the pair is regressed.
    pub service_ns: Option<u64>,
    /// End-to-end time (done minus enqueue); `None` when either mark is
    /// absent or the pair is regressed.
    pub total_ns: Option<u64>,
    /// How much of the split is measured.
    pub split: SplitDisclosure,
    /// Whether any present mark pair is out of order.
    pub regressed: bool,
}

/// `later - earlier` when both marks are present and ordered.
const fn pair_ns(earlier: Option<u64>, later: Option<u64>) -> Option<u64> {
    match (earlier, later) {
        (Some(earlier), Some(later)) => later.checked_sub(earlier),
        _ => None,
    }
}

/// Whether both marks are present and the later one precedes the earlier.
const fn out_of_order(earlier: Option<u64>, later: Option<u64>) -> bool {
    match (earlier, later) {
        (Some(earlier), Some(later)) => later < earlier,
        _ => false,
    }
}

/// Read one span: the queue/service/total phases, the split disclosure,
/// and the regression flag.
///
/// A duration exists only when both bounding marks are present and
/// ordered; a regressed pair is reported as `None`, never as zero or a
/// wrapped value (L-9).
#[must_use]
pub fn span_read(span: Span) -> SpanRead {
    let queue_ns = pair_ns(span.enqueue_ns, span.service_start_ns);
    let service_ns = pair_ns(span.service_start_ns, span.done_ns);
    let total_ns = pair_ns(span.enqueue_ns, span.done_ns);
    let regressed = out_of_order(span.enqueue_ns, span.service_start_ns)
        || out_of_order(span.service_start_ns, span.done_ns)
        || out_of_order(span.enqueue_ns, span.done_ns);
    let split = if queue_ns.is_some() && service_ns.is_some() && total_ns.is_some() {
        SplitDisclosure::Exact
    } else if total_ns.is_some() {
        SplitDisclosure::Unsplit
    } else if queue_ns.is_some() {
        SplitDisclosure::QueueOnly
    } else if service_ns.is_some() {
        SplitDisclosure::ServiceOnly
    } else {
        SplitDisclosure::Empty
    };
    SpanRead {
        id: span.id,
        queue_ns,
        service_ns,
        total_ns,
        split,
        regressed,
    }
}

/// Sum of two optional totals: `None` only when both are `None`.
const fn sum_opt(left: Option<u64>, right: Option<u64>) -> Option<u64> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.saturating_add(right)),
        (Some(value), None) | (None, Some(value)) => Some(value),
        (None, None) => None,
    }
}

/// Journey aggregate over a span set (L-4).
///
/// Every duration sum carries the count of spans that contributed to it,
/// so a mean is never consumed without its volume. Sums saturate at
/// [`u64::MAX`] instead of wrapping (L-9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JourneyRead {
    /// Spans read.
    pub spans: usize,
    /// Spans with an exact queue/service split.
    pub splittable: usize,
    /// Spans with a measured total but no exact split.
    pub unsplittable: usize,
    /// Spans with at least one regressed mark pair.
    pub regressed: usize,
    /// Disclosure tier of [`JourneyRead::spans`].
    pub tier: SampleTier,
    /// Sum of queue waits over spans that measured one.
    pub queue_ns: Option<u64>,
    /// Spans that contributed to [`JourneyRead::queue_ns`].
    pub queue_count: usize,
    /// Sum of processing times over spans that measured one.
    pub service_ns: Option<u64>,
    /// Spans that contributed to [`JourneyRead::service_ns`].
    pub service_count: usize,
    /// Sum of end-to-end times over spans that measured one.
    pub total_ns: Option<u64>,
    /// Spans that contributed to [`JourneyRead::total_ns`].
    pub total_count: usize,
}

impl JourneyRead {
    /// Empty journey: zero spans, no durations.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            spans: 0,
            splittable: 0,
            unsplittable: 0,
            regressed: 0,
            tier: SampleTier::UnderSampled,
            queue_ns: None,
            queue_count: 0,
            service_ns: None,
            service_count: 0,
            total_ns: None,
            total_count: 0,
        }
    }

    /// Merge two journey reads (L-2).
    ///
    /// Counts and duration sums add, the tier is recomputed from the
    /// merged span count, and an optional sum stays `None` only while
    /// both sides are `None`. The merge is associative and commutative
    /// with [`JourneyRead::empty`] as identity, so shard order never
    /// changes the result.
    #[must_use]
    pub fn merge(self, other: Self) -> Self {
        let spans = self.spans.saturating_add(other.spans);
        Self {
            spans,
            splittable: self.splittable.saturating_add(other.splittable),
            unsplittable: self.unsplittable.saturating_add(other.unsplittable),
            regressed: self.regressed.saturating_add(other.regressed),
            tier: SampleTier::of(spans),
            queue_ns: sum_opt(self.queue_ns, other.queue_ns),
            queue_count: self.queue_count.saturating_add(other.queue_count),
            service_ns: sum_opt(self.service_ns, other.service_ns),
            service_count: self.service_count.saturating_add(other.service_count),
            total_ns: sum_opt(self.total_ns, other.total_ns),
            total_count: self.total_count.saturating_add(other.total_count),
        }
    }

    /// Mean queue wait over the spans that measured one, or `None` when
    /// none did (L-1: zero denominator).
    #[must_use]
    pub fn mean_queue_ns(&self) -> Option<f64> {
        match (self.queue_ns, self.queue_count) {
            (Some(total), count) if count > 0 => Some(total as f64 / count as f64),
            _ => None,
        }
    }

    /// Mean processing time over the spans that measured one, or `None`
    /// when none did (L-1: zero denominator).
    #[must_use]
    pub fn mean_service_ns(&self) -> Option<f64> {
        match (self.service_ns, self.service_count) {
            (Some(total), count) if count > 0 => Some(total as f64 / count as f64),
            _ => None,
        }
    }
}

impl Default for JourneyRead {
    fn default() -> Self {
        Self::empty()
    }
}

/// Aggregate a span set into one journey read.
///
/// `splittable` counts exact splits, `unsplittable` counts spans whose
/// total is measured without an exact split, and every duration sum keeps
/// its contributing count (L-4). The fold is exactly
/// [`JourneyRead::merge`], so [`journey_read`] over a concatenation equals
/// the merge of the parts (L-2).
#[must_use]
pub fn journey_read(spans: &[Span]) -> JourneyRead {
    spans.iter().fold(JourneyRead::empty(), |read, span| {
        let span = span_read(*span);
        let phase = |value: Option<u64>| usize::from(value.is_some());
        JourneyRead {
            spans: read.spans.saturating_add(1),
            splittable: read
                .splittable
                .saturating_add(usize::from(span.split == SplitDisclosure::Exact)),
            unsplittable: read.unsplittable.saturating_add(usize::from(
                span.total_ns.is_some() && span.split != SplitDisclosure::Exact,
            )),
            regressed: read.regressed.saturating_add(usize::from(span.regressed)),
            tier: SampleTier::of(read.spans.saturating_add(1)),
            queue_ns: sum_opt(read.queue_ns, span.queue_ns),
            queue_count: read.queue_count.saturating_add(phase(span.queue_ns)),
            service_ns: sum_opt(read.service_ns, span.service_ns),
            service_count: read.service_count.saturating_add(phase(span.service_ns)),
            total_ns: sum_opt(read.total_ns, span.total_ns),
            total_count: read.total_count.saturating_add(phase(span.total_ns)),
        }
    })
}

/// Request byte markers: send start, first byte written, last byte
/// written (catalog Q-2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteMarks {
    /// Time the request was sent.
    pub start_ns: u64,
    /// Time the first response byte was written.
    pub first_byte_ns: Option<u64>,
    /// Time the last response byte was written.
    pub last_byte_ns: Option<u64>,
}

/// TTFB/TTLB read (catalog Q-2).
///
/// Each delta is measured independently against the send mark and is
/// `None` when its marker is absent or regressed. `ordered` discloses
/// whether the marks are monotone (`start <= first <= last`); when it is
/// false the deltas are still the measured values and the caller must
/// treat them as inconsistent, never silently trust one ordering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteRead {
    /// Time to first byte (first byte minus send).
    pub ttfb_ns: Option<u64>,
    /// Time to last byte (last byte minus send).
    pub ttlb_ns: Option<u64>,
    /// Whether the three marks are monotone.
    pub ordered: bool,
}

/// Read the TTFB/TTLB pair from byte markers.
#[must_use]
#[allow(clippy::similar_names)] // TTFB and TTLB are the domain terms (catalog Q-2).
pub fn byte_read(marks: ByteMarks) -> ByteRead {
    let ttfb_ns = pair_ns(Some(marks.start_ns), marks.first_byte_ns);
    let ttlb_ns = pair_ns(Some(marks.start_ns), marks.last_byte_ns);
    let ordered = match (marks.first_byte_ns, marks.last_byte_ns) {
        (Some(first), Some(last)) => marks.start_ns <= first && first <= last,
        (Some(first), None) => marks.start_ns <= first,
        (None, Some(last)) => marks.start_ns <= last,
        (None, None) => true,
    };
    ByteRead {
        ttfb_ns,
        ttlb_ns,
        ordered,
    }
}

/// Commit-wait read (catalog Q-7).
///
/// `commits` and `syncs` are deterministic marker counts; `pending` is
/// the saturating excess of commit starts over sync completions.
/// `wait_ns` is `feed` evidence: it is externally supplied and carried
/// as given, never derived from the markers here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommitRead {
    /// Commit-start markers.
    pub commits: usize,
    /// Sync-done markers.
    pub syncs: usize,
    /// Commits without a recorded sync (`commits - syncs`, saturating).
    pub pending: usize,
    /// Externally supplied commit-wait duration.
    pub wait_ns: Option<u64>,
}

/// Count commit-start and sync-done markers and carry the externally
/// supplied wait duration.
#[must_use]
pub fn commit_read(
    commit_start_ns: &[u64],
    sync_done_ns: &[u64],
    wait_ns: Option<u64>,
) -> CommitRead {
    let commits = commit_start_ns.len();
    let syncs = sync_done_ns.len();
    CommitRead {
        commits,
        syncs,
        pending: commits.saturating_sub(syncs),
        wait_ns,
    }
}

/// One span observation inside a trace: interned identity and recorded
/// duration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TraceSpan {
    /// Interned span identity.
    pub id: u64,
    /// Recorded span duration.
    pub duration_ns: u64,
}

/// Per-span variance attribution (catalog Q-11).
///
/// `contribution_ns2` is the span's covariance with the journey total;
/// the contributions sum to the total variance exactly (ANOVA
/// decomposition of a sum). `share` is the contribution over the total
/// variance, `None` when the total variance is zero (L-1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpanAttribution {
    /// Interned span identity.
    pub id: u64,
    /// Traces that contributed.
    pub samples: usize,
    /// Mean span duration; `None` with no samples.
    pub mean_ns: Option<f64>,
    /// Sample variance of the span duration; `None` with fewer than two
    /// samples.
    pub variance_ns2: Option<f64>,
    /// Covariance of the span duration with the journey total; `None`
    /// with fewer than two samples.
    pub contribution_ns2: Option<f64>,
    /// Contribution over total variance; `None` when the total variance
    /// is zero or undefined.
    pub share: Option<f64>,
}

/// Variance attribution over a trace set (catalog Q-11).
///
/// Only complete traces are attributed: a trace that misses a span or
/// repeats one is excluded and counted, never imputed (L-12). `tier`
/// discloses the retained trace count (L-4).
#[derive(Clone, Debug, PartialEq)]
pub struct VarianceRead {
    /// Traces retained for attribution.
    pub traces: usize,
    /// Traces excluded for a missing or repeated span.
    pub excluded: usize,
    /// Sample variance of the journey totals; `None` with fewer than two
    /// retained traces.
    pub total_variance_ns2: Option<f64>,
    /// Per-span attributions, sorted by span identity.
    pub attributions: Vec<SpanAttribution>,
    /// Disclosure tier of [`VarianceRead::traces`].
    pub tier: SampleTier,
}

/// Sample-mean helper: `None` for an empty slice.
fn mean(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let sum: f64 = values.iter().sum();
    Some(sum / values.len() as f64)
}

/// Two-pass sample variance: `None` below two samples.
fn sample_variance(values: &[f64], center: f64) -> Option<f64> {
    if values.len() < 2 {
        return None;
    }
    let sum_sq: f64 = values
        .iter()
        .map(|value| {
            let delta = value - center;
            delta * delta
        })
        .sum();
    Some(sum_sq / (values.len() - 1) as f64)
}

/// Two-pass sample covariance with a center pair: `None` below two
/// samples.
fn sample_covariance(xs: &[f64], mean_x: f64, ys: &[f64], mean_y: f64) -> Option<f64> {
    if xs.len() < 2 || xs.len() != ys.len() {
        return None;
    }
    let sum: f64 = xs
        .iter()
        .zip(ys)
        .map(|(x, y)| (x - mean_x) * (y - mean_y))
        .sum();
    Some(sum / (xs.len() - 1) as f64)
}

/// Attribute the variance of journey totals to their spans (catalog
/// Q-11).
///
/// The identity used is the ANOVA decomposition of a sum: the variance of
/// the total is the sum over spans of each span's covariance with the
/// total, so `sum(contribution_ns2) == total_variance_ns2` and the shares
/// sum to one whenever the total variance is positive. Attribution runs
/// over the traces that contain every span identity exactly once;
/// incomplete or duplicated traces are excluded and disclosed.
#[must_use]
pub fn variance_attribution(traces: &[Vec<TraceSpan>]) -> VarianceRead {
    let ids: BTreeSet<u64> = traces
        .iter()
        .flat_map(|trace| trace.iter().map(|span| span.id))
        .collect();
    let complete = |trace: &Vec<TraceSpan>| {
        let distinct: BTreeSet<u64> = trace.iter().map(|span| span.id).collect();
        trace.len() == ids.len() && distinct == ids
    };
    let retained: Vec<&Vec<TraceSpan>> = traces.iter().filter(|trace| complete(trace)).collect();
    let excluded = traces.len() - retained.len();

    let totals: Vec<f64> = retained
        .iter()
        .map(|trace| {
            trace
                .iter()
                .fold(0u64, |sum, span| sum.saturating_add(span.duration_ns)) as f64
        })
        .collect();
    let mean_total = mean(&totals);
    let total_variance = mean_total.and_then(|center| sample_variance(&totals, center));

    let attributions: Vec<SpanAttribution> = ids
        .iter()
        .map(|id| {
            let durations: Vec<f64> = retained
                .iter()
                .filter_map(|trace| {
                    trace
                        .iter()
                        .find(|span| span.id == *id)
                        .map(|span| span.duration_ns as f64)
                })
                .collect();
            let mean_span = mean(&durations);
            let variance = mean_span.and_then(|center| sample_variance(&durations, center));
            let contribution = match (mean_span, mean_total) {
                (Some(mean_span), Some(mean_total)) => {
                    sample_covariance(&durations, mean_span, &totals, mean_total)
                }
                _ => None,
            };
            let share = match (contribution, total_variance) {
                (Some(contribution), Some(total)) if total > 0.0 => Some(contribution / total),
                _ => None,
            };
            SpanAttribution {
                id: *id,
                samples: durations.len(),
                mean_ns: mean_span,
                variance_ns2: variance,
                contribution_ns2: contribution,
                share,
            }
        })
        .collect();

    VarianceRead {
        traces: retained.len(),
        excluded,
        total_variance_ns2: total_variance,
        attributions,
        tier: SampleTier::of(retained.len()),
    }
}

/// Exact summary of `obs-window` bucket reads (L-2, L-4).
///
/// A bucket read is a summary, so the bridge recovers only what summaries
/// still hold exactly: the total count (and its tier), the value envelope
/// (`min` of mins, `max` of maxes), and a mean only when a single
/// non-empty bucket carries one. A bucket summary carries its count with
/// NaN included and its mean with NaN excluded, so a weighted mean across
/// buckets cannot be reconstructed; it is reported as `None`, never
/// approximated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SummaryRead {
    /// Bucket reads merged.
    pub buckets: usize,
    /// Total samples across buckets.
    pub count: usize,
    /// Disclosure tier of [`SummaryRead::count`].
    pub tier: SampleTier,
    /// Mean, exact only when one non-empty bucket carries it.
    pub mean: Option<f64>,
    /// Smallest bucket minimum.
    pub min: Option<f64>,
    /// Largest bucket maximum.
    pub max: Option<f64>,
}

impl SummaryRead {
    /// Empty summary: no buckets, no values.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            buckets: 0,
            count: 0,
            tier: SampleTier::UnderSampled,
            mean: None,
            min: None,
            max: None,
        }
    }

    /// Summary of one bucket read.
    #[must_use]
    pub fn from_bucket(bucket: &BucketRead) -> Self {
        Self {
            buckets: 1,
            count: bucket.count,
            tier: SampleTier::of(bucket.count),
            mean: if bucket.count > 0 { bucket.mean } else { None },
            min: bucket.min,
            max: bucket.max,
        }
    }

    /// Merge two summaries (L-2).
    ///
    /// Counts and bucket counts add, the tier is recomputed, the envelope
    /// widens, and the mean survives only when at most one side holds
    /// samples (a mean across buckets is not reconstructible from
    /// summaries). The merge is associative and commutative with
    /// [`SummaryRead::empty`] as identity.
    #[must_use]
    pub fn merge(self, other: Self) -> Self {
        let count = self.count.saturating_add(other.count);
        let mean = if self.count == 0 {
            other.mean
        } else if other.count == 0 {
            self.mean
        } else {
            None
        };
        Self {
            buckets: self.buckets.saturating_add(other.buckets),
            count,
            tier: SampleTier::of(count),
            mean,
            min: min_opt(self.min, other.min),
            max: max_opt(self.max, other.max),
        }
    }
}

impl Default for SummaryRead {
    fn default() -> Self {
        Self::empty()
    }
}

/// Smaller of two optional values.
fn min_opt(left: Option<f64>, right: Option<f64>) -> Option<f64> {
    match (left, right) {
        (Some(left), Some(right)) => Some(if right < left { right } else { left }),
        (left, right) => left.or(right),
    }
}

/// Larger of two optional values.
fn max_opt(left: Option<f64>, right: Option<f64>) -> Option<f64> {
    match (left, right) {
        (Some(left), Some(right)) => Some(if right > left { right } else { left }),
        (left, right) => left.or(right),
    }
}

/// Bridge `obs-window` bucket reads into one exact summary.
///
/// Folds [`SummaryRead::from_bucket`] with [`SummaryRead::merge`], so the
/// summary of a concatenation equals the merge of the summaries (L-2).
#[must_use]
pub fn summary_from_buckets(buckets: &[BucketRead]) -> SummaryRead {
    buckets
        .iter()
        .fold(SummaryRead::empty(), |summary, bucket| {
            summary.merge(SummaryRead::from_bucket(bucket))
        })
}
