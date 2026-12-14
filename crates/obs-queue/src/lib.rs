//! Queueing decomposition and bounds (ADR-0028 family F1).
//!
//! `obs-queue` is the fifth crate of the observability analytics plane
//! (ADR-0027): the queueing view of the plane (ADR-0028). It decomposes a
//! message's delay at a queue from three marks (enqueue, service start,
//! done) into queue wait and service time with a disclosed split (catalog
//! Q-1, L-8), reads the TTFB/TTLB pair from write markers (Q-2), evaluates
//! the Kingman VUT approximation only inside its stated validity domain
//! (Q-3), computes the min-plus vertical deviation - the delay bound - of an
//! arrival curve against a service curve (Q-4), and corrects a demand record
//! for coordinated omission with Tene's method (Q-8).
//!
//! Nothing here reads a clock, a file, or a network; the arithmetic is
//! deterministic over recorded marks, curves, and demand records.
//!
//! # Evidence class
//!
//! Everything here is `recorded` evidence (deterministic arithmetic over
//! recorded input). The intended and actual issue times in a demand record
//! are captured by the load generator; the correction computed from them is
//! deterministic.
//!
//! # Incomplete records
//!
//! A duration is defined only from two present, ordered marks
//! (`later - earlier`). The policy for every incomplete or regressed
//! [`QueueSample`] is:
//!
//! - a record with `done` but no service start, or with a regressed mark
//!   pair, is [`SplitDisclosure::Unsplit`] when its total is measured: the
//!   total is reported, each measured phase stays separate, and no phase is
//!   imputed from the total;
//! - a regressed mark pair (later mark before the earlier one) yields no
//!   duration for that pair, sets [`QueueRead::regressed`], and is never
//!   saturated to zero or made negative (L-9);
//! - a record with only one mark pair is `QueueOnly` or `ServiceOnly`, and a
//!   record with no pair is `Empty`.
//!
//! # Approximation domains
//!
//! Two functions are approximations by nature, and both state their domain
//! instead of returning a silent number: [`kingman_vut`] is `None` outside
//! `0 <= rho < 1` with finite non-negative variability and service time,
//! and [`min_plus_delay_bound`] is `None` when the sampled curves do not
//! support a finite bound.
//!
//! # Laws
//!
//! The observability law harness (ADR-0028) applies where a law has a shape
//! here; `crates/obs-queue/REQUIREMENTS.md` records the per-law disposition
//! and proof tier. In short: L-1 (zero/negative load, empty curves), L-2
//! (aggregate merge), L-3 (time-unit scaling), L-4 (counts on every read),
//! L-8 (queue versus processing never merged without disclosure), and L-9
//! (exact delta and count integrity) are property-tested.
//!
//! # Example
//!
//! ```
//! use obs_queue::{QueueSample, kingman_vut, queue_aggregate, queue_read};
//!
//! let read = queue_read(QueueSample::complete(1, 100, 150, 400));
//! assert_eq!(read.queue_wait_ns, Some(50));
//! assert_eq!(read.service_time_ns, Some(250));
//! assert_eq!(read.total_ns, Some(300));
//!
//! let aggregate = queue_aggregate(&[QueueSample::complete(1, 100, 150, 400)]);
//! assert_eq!(aggregate.queue_wait_count, 1);
//!
//! // M/M/1 at half load: Wq = rho / (1 - rho) * Ts = 1 * Ts.
//! assert_eq!(kingman_vut(0.5, 1.0, 1.0, 10.0), Some(10.0));
//! assert_eq!(kingman_vut(1.0, 1.0, 1.0, 10.0), None);
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod oracle;

use obs_sample::SampleTier;

/// One queue record: three marks - enqueue, service start, done.
///
/// Any mark may be missing (work in flight, a dropped mark). Marks are
/// monotonic nanoseconds; [`QueueSample::id`] is the interned record
/// identity. The queue and service phases are measured at distinct marked
/// boundaries, never inferred from each other (L-8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueSample {
    /// Interned record identity.
    pub id: u64,
    /// Time the work was enqueued.
    pub enqueue_ns: Option<u64>,
    /// Time service began on the work.
    pub service_start_ns: Option<u64>,
    /// Time the work completed.
    pub done_ns: Option<u64>,
}

impl QueueSample {
    /// Queue record from three optional marks.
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

    /// Queue record with all three marks present.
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

/// How much of a record's queue/service split is measured (L-8).
///
/// The split is disclosed, never assumed: an `Unsplit` record reports its
/// total and no phase it did not measure, so an aggregate can never
/// silently fold queue time into service time.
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

/// Per-record read: the measured phases, their disclosure, and the
/// regression flag (L-4, L-8, L-9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueRead {
    /// Interned record identity.
    pub id: u64,
    /// Queue wait (service start minus enqueue); `None` when either mark is
    /// absent or the pair is regressed.
    pub queue_wait_ns: Option<u64>,
    /// Service time (done minus service start); `None` when either mark is
    /// absent or the pair is regressed.
    pub service_time_ns: Option<u64>,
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

/// Read one queue record: the queue/service/total phases, the split
/// disclosure, and the regression flag.
///
/// A duration exists only when both bounding marks are present and ordered;
/// a regressed pair is reported as `None`, never as zero or a wrapped value
/// (L-9).
#[must_use]
pub fn queue_read(sample: QueueSample) -> QueueRead {
    let queue_wait_ns = pair_ns(sample.enqueue_ns, sample.service_start_ns);
    let service_time_ns = pair_ns(sample.service_start_ns, sample.done_ns);
    let total_ns = pair_ns(sample.enqueue_ns, sample.done_ns);
    let regressed = out_of_order(sample.enqueue_ns, sample.service_start_ns)
        || out_of_order(sample.service_start_ns, sample.done_ns)
        || out_of_order(sample.enqueue_ns, sample.done_ns);
    let split = if queue_wait_ns.is_some() && service_time_ns.is_some() && total_ns.is_some() {
        SplitDisclosure::Exact
    } else if total_ns.is_some() {
        SplitDisclosure::Unsplit
    } else if queue_wait_ns.is_some() {
        SplitDisclosure::QueueOnly
    } else if service_time_ns.is_some() {
        SplitDisclosure::ServiceOnly
    } else {
        SplitDisclosure::Empty
    };
    QueueRead {
        id: sample.id,
        queue_wait_ns,
        service_time_ns,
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

/// Aggregate over a queue record set (L-2, L-4).
///
/// Every duration sum carries the count of records that contributed to it,
/// so a mean is never consumed without its volume. Sums saturate at
/// [`u64::MAX`] instead of wrapping (L-9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueAggregate {
    /// Records read.
    pub samples: usize,
    /// Records with an exact queue/service split.
    pub exact: usize,
    /// Records with a measured total but no exact split.
    pub unsplit: usize,
    /// Records with at least one regressed mark pair.
    pub regressed: usize,
    /// Disclosure tier of [`QueueAggregate::samples`].
    pub tier: SampleTier,
    /// Sum of queue waits over records that measured one.
    pub queue_wait_ns: Option<u64>,
    /// Records that contributed to [`QueueAggregate::queue_wait_ns`].
    pub queue_wait_count: usize,
    /// Sum of service times over records that measured one.
    pub service_time_ns: Option<u64>,
    /// Records that contributed to [`QueueAggregate::service_time_ns`].
    pub service_time_count: usize,
    /// Sum of end-to-end times over records that measured one.
    pub total_ns: Option<u64>,
    /// Records that contributed to [`QueueAggregate::total_ns`].
    pub total_count: usize,
}

impl QueueAggregate {
    /// Empty aggregate: zero records, no durations.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            samples: 0,
            exact: 0,
            unsplit: 0,
            regressed: 0,
            tier: SampleTier::UnderSampled,
            queue_wait_ns: None,
            queue_wait_count: 0,
            service_time_ns: None,
            service_time_count: 0,
            total_ns: None,
            total_count: 0,
        }
    }

    /// Merge two aggregates (L-2).
    ///
    /// Counts and duration sums add, the tier is recomputed from the merged
    /// record count, and an optional sum stays `None` only while both sides
    /// are `None`. The merge is associative and commutative with
    /// [`QueueAggregate::empty`] as identity, so shard order never changes
    /// the result.
    #[must_use]
    pub fn merge(self, other: Self) -> Self {
        let samples = self.samples.saturating_add(other.samples);
        Self {
            samples,
            exact: self.exact.saturating_add(other.exact),
            unsplit: self.unsplit.saturating_add(other.unsplit),
            regressed: self.regressed.saturating_add(other.regressed),
            tier: SampleTier::of(samples),
            queue_wait_ns: sum_opt(self.queue_wait_ns, other.queue_wait_ns),
            queue_wait_count: self.queue_wait_count.saturating_add(other.queue_wait_count),
            service_time_ns: sum_opt(self.service_time_ns, other.service_time_ns),
            service_time_count: self
                .service_time_count
                .saturating_add(other.service_time_count),
            total_ns: sum_opt(self.total_ns, other.total_ns),
            total_count: self.total_count.saturating_add(other.total_count),
        }
    }

    /// Mean queue wait over the records that measured one, or `None` when
    /// none did (L-1: zero denominator).
    #[must_use]
    pub fn mean_queue_wait_ns(&self) -> Option<f64> {
        match (self.queue_wait_ns, self.queue_wait_count) {
            (Some(total), count) if count > 0 => Some(total as f64 / count as f64),
            _ => None,
        }
    }

    /// Mean service time over the records that measured one, or `None` when
    /// none did (L-1: zero denominator).
    #[must_use]
    pub fn mean_service_time_ns(&self) -> Option<f64> {
        match (self.service_time_ns, self.service_time_count) {
            (Some(total), count) if count > 0 => Some(total as f64 / count as f64),
            _ => None,
        }
    }
}

impl Default for QueueAggregate {
    fn default() -> Self {
        Self::empty()
    }
}

/// Aggregate a queue record set into one read.
///
/// `exact` counts exact splits, `unsplit` counts records whose total is
/// measured without an exact split, and every duration sum keeps its
/// contributing count (L-4). The fold is exactly [`QueueAggregate::merge`],
/// so [`queue_aggregate`] over a concatenation equals the merge of the parts
/// (L-2).
#[must_use]
pub fn queue_aggregate(samples: &[QueueSample]) -> QueueAggregate {
    samples
        .iter()
        .fold(QueueAggregate::empty(), |aggregate, sample| {
            let read = queue_read(*sample);
            let phase = |value: Option<u64>| usize::from(value.is_some());
            QueueAggregate {
                samples: aggregate.samples.saturating_add(1),
                exact: aggregate
                    .exact
                    .saturating_add(usize::from(read.split == SplitDisclosure::Exact)),
                unsplit: aggregate.unsplit.saturating_add(usize::from(
                    read.total_ns.is_some() && read.split != SplitDisclosure::Exact,
                )),
                regressed: aggregate
                    .regressed
                    .saturating_add(usize::from(read.regressed)),
                tier: SampleTier::of(aggregate.samples.saturating_add(1)),
                queue_wait_ns: sum_opt(aggregate.queue_wait_ns, read.queue_wait_ns),
                queue_wait_count: aggregate
                    .queue_wait_count
                    .saturating_add(phase(read.queue_wait_ns)),
                service_time_ns: sum_opt(aggregate.service_time_ns, read.service_time_ns),
                service_time_count: aggregate
                    .service_time_count
                    .saturating_add(phase(read.service_time_ns)),
                total_ns: sum_opt(aggregate.total_ns, read.total_ns),
                total_count: aggregate.total_count.saturating_add(phase(read.total_ns)),
            }
        })
}

/// Write marks for one request: send start, first byte written, last byte
/// written (catalog Q-2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TtfbMarks {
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
/// false the deltas are still the measured values and the caller must treat
/// them as inconsistent, never silently trust one ordering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TtfbRead {
    /// Time to first byte (first byte minus send).
    pub ttfb_ns: Option<u64>,
    /// Time to last byte (last byte minus send).
    pub ttlb_ns: Option<u64>,
    /// Whether the three marks are monotone.
    pub ordered: bool,
}

/// Read the TTFB/TTLB pair from write marks.
#[must_use]
#[allow(clippy::similar_names)] // TTFB and TTLB are the domain terms (catalog Q-2).
pub fn ttfb_read(marks: TtfbMarks) -> TtfbRead {
    let ttfb_ns = pair_ns(Some(marks.start_ns), marks.first_byte_ns);
    let ttlb_ns = pair_ns(Some(marks.start_ns), marks.last_byte_ns);
    let ordered = match (marks.first_byte_ns, marks.last_byte_ns) {
        (Some(first), Some(last)) => marks.start_ns <= first && first <= last,
        (Some(first), None) => marks.start_ns <= first,
        (None, Some(last)) => marks.start_ns <= last,
        (None, None) => true,
    };
    TtfbRead {
        ttfb_ns,
        ttlb_ns,
        ordered,
    }
}

/// Kingman VUT approximation of mean wait in queue (catalog Q-3).
///
/// `Wq ~= rho / (1 - rho) * (ca2 + cs2) / 2 * ts`, where `rho` is the
/// utilization, `ca2` the squared coefficient of variation of interarrival
/// times, `cs2` that of service times, and `ts` the mean service time.
///
/// # Validity domain
///
/// The approximation is a diffusion approximation and is returned only for
/// input inside its domain:
///
/// - `0 <= rho < 1` (at `rho = 0` the wait is exactly `0`; at `rho >= 1`
///   there is no stationary queue and no finite value);
/// - finite `ca2 >= 0`, `cs2 >= 0`, and `ts >= 0`.
///
/// Every other input (negative or non-finite parameter, `rho < 0`,
/// `rho >= 1`) returns `None`: outside the domain the formula is neither a
/// bound nor an estimate, so it is never returned silently.
///
/// Even inside the domain the value is an approximation: it is exact for
/// M/M/1 (`ca2 = cs2 = 1`), assumes stationary independent arrivals of
/// "moderate variability", and degrades in heavy traffic (`rho -> 1`, where
/// the Halfin-Whitt regime governs) and for heavy-tailed or
/// long-range-dependent arrivals; catalog T-7 records both caveats.
#[must_use]
pub fn kingman_vut(rho: f64, ca2: f64, cs2: f64, ts: f64) -> Option<f64> {
    if !rho.is_finite() || !ca2.is_finite() || !cs2.is_finite() || !ts.is_finite() {
        return None;
    }
    if !(0.0..1.0).contains(&rho) || ca2 < 0.0 || cs2 < 0.0 || ts < 0.0 {
        return None;
    }
    let wait = rho / (1.0 - rho) * 0.5 * (ca2 + cs2) * ts;
    wait.is_finite().then_some(wait)
}

/// One point of a sampled cumulative curve: the curve's value at a time.
///
/// Network-calculus curves are cumulative and non-decreasing: `time` is the
/// elapsed time and `value` the cumulative arrivals (or service) by then.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveSample {
    /// Elapsed time.
    pub time: f64,
    /// Cumulative value by `time`.
    pub value: f64,
}

impl CurveSample {
    /// Curve point at `time` with cumulative `value`.
    #[must_use]
    pub const fn new(time: f64, value: f64) -> Self {
        Self { time, value }
    }
}

/// Whether a sampled curve is a cumulative function of time: finite,
/// non-negative, strictly increasing times, non-decreasing values.
fn curve_is_valid(curve: &[CurveSample]) -> bool {
    curve.iter().all(|point| {
        point.time.is_finite() && point.value.is_finite() && point.time >= 0.0 && point.value >= 0.0
    }) && curve
        .iter()
        .zip(curve.iter().skip(1))
        .all(|(earlier, later)| earlier.time < later.time && earlier.value <= later.value)
}

/// Linear interpolation of a valid curve at `time`; `None` outside the
/// sampled axis (never extrapolated).
fn value_at(curve: &[CurveSample], time: f64) -> Option<f64> {
    let first = curve.first()?;
    let last = curve.last()?;
    if time < first.time || time > last.time {
        return None;
    }
    for (earlier, later) in curve.iter().zip(curve.iter().skip(1)) {
        if time <= later.time {
            let width = later.time - earlier.time;
            if width <= 0.0 {
                return Some(later.value);
            }
            return Some(
                earlier.value + (later.value - earlier.value) * (time - earlier.time) / width,
            );
        }
    }
    Some(last.value)
}

/// Smallest `tau >= 0` with `service(from + tau) >= level`; `None` when the
/// sampled service curve never reaches `level` at or after `from`.
fn first_cross(service: &[CurveSample], from: f64, level: f64) -> Option<f64> {
    let last = service.last()?;
    if level > last.value || from > last.time {
        return None;
    }
    if value_at(service, from)? >= level {
        return Some(from);
    }
    for (earlier, later) in service.iter().zip(service.iter().skip(1)) {
        if later.time <= from || later.value < level {
            continue;
        }
        let width = later.time - earlier.time;
        if width <= 0.0 {
            return Some(later.time);
        }
        let slope = (later.value - earlier.value) / width;
        if slope <= 0.0 {
            return Some(later.time);
        }
        let crossing = earlier.time + (level - earlier.value) / slope;
        return Some(if crossing < from { from } else { crossing });
    }
    None
}

/// Min-plus vertical deviation: the delay bound (catalog Q-4).
///
/// For an arrival curve `alpha` and a service curve `beta`, the delay bound
/// is the vertical deviation
///
/// `sup_{t >= 0} inf { tau >= 0 : alpha(t) <= beta(t + tau) }`
///
/// evaluated at every sampled point of `arrival_curve` against the
/// piecewise-linear `service_curve`. Both curves must be cumulative:
/// strictly increasing times, non-decreasing values, all finite and
/// non-negative. The service curve is linearly interpolated between its
/// samples and never extrapolated past its last sample.
///
/// Returns `None` when the record does not support a finite bound:
///
/// - either curve is empty or invalid (non-finite, negative, unordered
///   time, regressed value);
/// - an arrival point lies after the service curve's last time (no sampled
///   service evidence there);
/// - an arrival level exceeds the service curve's final value (the backlog
///   never drains, so the supremum is unbounded).
#[must_use]
pub fn min_plus_delay_bound(
    arrival_curve: &[CurveSample],
    service_curve: &[CurveSample],
) -> Option<f64> {
    if !curve_is_valid(arrival_curve) || !curve_is_valid(service_curve) {
        return None;
    }
    let mut bound: Option<f64> = None;
    for arrival in arrival_curve {
        let crossing = first_cross(service_curve, arrival.time, arrival.value)?;
        let delay = crossing - arrival.time;
        bound = Some(bound.map_or(delay, |current| current.max(delay)));
    }
    bound
}

/// One recorded response in a demand record.
///
/// The demand record pairs an intended issue schedule with what the load
/// generator actually did: `sent_ns` is the actual issue time and
/// `latency_ns` the measured latency from that issue to completion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Response {
    /// Time the request was actually issued.
    pub sent_ns: u64,
    /// Measured latency from the actual issue to completion.
    pub latency_ns: u64,
}

impl Response {
    /// Response sent at `sent_ns` with measured `latency_ns`.
    #[must_use]
    pub const fn new(sent_ns: u64, latency_ns: u64) -> Self {
        Self {
            sent_ns,
            latency_ns,
        }
    }
}

/// Corrected-sample read of a demand record (catalog Q-8, L-4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CooRead {
    /// Demand slots recorded.
    pub slots: usize,
    /// Responses recorded.
    pub responses: usize,
    /// Responses paired with a demand slot and corrected.
    pub paired: usize,
    /// Responses without a demand slot (not corrected).
    pub unpaired_responses: usize,
    /// Demand slots without a response (never imputed).
    pub unanswered_slots: usize,
    /// Corrected latency samples in record order, Tene fill included.
    pub corrected: Vec<u64>,
    /// Largest measured latency; `None` with no responses.
    pub raw_max_ns: Option<u64>,
    /// Largest corrected sample; `None` with no corrected samples.
    pub corrected_max_ns: Option<u64>,
    /// Disclosure tier of [`CooRead::corrected`]'s length.
    pub tier: SampleTier,
}

/// Local expected interval of the demand schedule at `index`.
fn expected_interval(schedule: &[u64], index: usize) -> u64 {
    let previous = index.checked_sub(1).and_then(|slot| schedule.get(slot));
    if let (Some(previous), Some(current)) = (previous, schedule.get(index)) {
        return current.saturating_sub(*previous);
    }
    match (schedule.first(), schedule.get(1)) {
        (Some(first), Some(second)) => second.saturating_sub(*first),
        _ => 0,
    }
}

/// Coordinated-omission correction over a demand record (catalog Q-8).
///
/// A closed-loop load generator waits for a response before issuing the next
/// request, so a stall hides the requests that would have been issued during
/// it. The demand record fixes that: `demand_schedule` holds the intended
/// issue times and `responses` the actual issue time plus measured latency
/// of each response, paired by index.
///
/// For each paired response the corrected latency is
/// `latency + max(0, sent - intended)`: the time the request spent waiting
/// to be issued is folded back into its latency (Tene). The corrected value
/// `v` is then recorded together with the Tene fill `v - I`, `v - 2I`, ...
/// while the value stays `>= I`, where `I` is the local expected interval of
/// the demand schedule (the gap from the previous slot, or the first gap for
/// slot zero; `0` disables the fill).
///
/// A response sent before its intended time has zero delay (saturating,
/// never wrapping), and an unpaired response or unanswered slot is counted,
/// never imputed. An empty record yields an empty read.
#[must_use]
pub fn coo_corrected(demand_schedule: &[u64], responses: &[Response]) -> CooRead {
    let paired = demand_schedule.len().min(responses.len());
    let mut corrected: Vec<u64> = Vec::with_capacity(paired);
    let mut corrected_max_ns: Option<u64> = None;
    for (index, (slot, response)) in demand_schedule.iter().zip(responses).enumerate() {
        let delay = response.sent_ns.saturating_sub(*slot);
        let value = response.latency_ns.saturating_add(delay);
        corrected_max_ns = Some(corrected_max_ns.map_or(value, |current| current.max(value)));
        corrected.push(value);
        let interval = expected_interval(demand_schedule, index);
        if interval > 0 {
            let mut missing = value.checked_sub(interval);
            while let Some(current) = missing {
                if current < interval {
                    break;
                }
                corrected.push(current);
                missing = current.checked_sub(interval);
            }
        }
    }
    CooRead {
        slots: demand_schedule.len(),
        responses: responses.len(),
        paired,
        unpaired_responses: responses.len().saturating_sub(paired),
        unanswered_slots: demand_schedule.len().saturating_sub(paired),
        tier: SampleTier::of(corrected.len()),
        corrected,
        raw_max_ns: responses.iter().map(|response| response.latency_ns).max(),
        corrected_max_ns,
    }
}
