//! Naive reference implementations: the forever-oracle (MS-9).
//!
//! Every queue read is recomputed phase by phase with explicit matches,
//! every aggregate is collected into vectors and summed field by field, the
//! Kingman value is recomputed with a different arithmetic association, the
//! min-plus bound rescans every service segment for every arrival point, and
//! the coordinated-omission correction replays the demand record with a
//! plain loop. Differential tests in `tests/differential.rs` prove the real
//! implementations agree. The oracle is never deleted and never optimized
//! (the only survivor of any retirement).

use obs_sample::SampleTier;

use crate::{
    CooRead, CurveSample, QueueAggregate, QueueRead, QueueSample, Response, SplitDisclosure,
    TtfbMarks, TtfbRead,
};

/// Naive duration: `later - earlier` only when both are present and
/// ordered.
fn duration(earlier: Option<u64>, later: Option<u64>) -> Option<u64> {
    if let (Some(earlier), Some(later)) = (earlier, later) {
        if later >= earlier {
            return Some(later - earlier);
        }
    }
    None
}

/// Naive queue read for [`crate::queue_read`]: the disclosure is chosen by
/// counting the measured phases.
#[must_use]
pub fn queue_read(sample: QueueSample) -> QueueRead {
    let queue_wait_ns = duration(sample.enqueue_ns, sample.service_start_ns);
    let service_time_ns = duration(sample.service_start_ns, sample.done_ns);
    let total_ns = duration(sample.enqueue_ns, sample.done_ns);

    let measured = usize::from(queue_wait_ns.is_some())
        + usize::from(service_time_ns.is_some())
        + usize::from(total_ns.is_some());
    let split = if measured == 3 {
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

    let mut regressed = false;
    for (earlier, later) in [
        (sample.enqueue_ns, sample.service_start_ns),
        (sample.service_start_ns, sample.done_ns),
        (sample.enqueue_ns, sample.done_ns),
    ] {
        if let (Some(earlier), Some(later)) = (earlier, later) {
            if later < earlier {
                regressed = true;
            }
        }
    }

    QueueRead {
        id: sample.id,
        queue_wait_ns,
        service_time_ns,
        total_ns,
        split,
        regressed,
    }
}

/// Naive aggregate for [`crate::queue_aggregate`]: collect every read, then
/// sum each field from its own filtered vector.
#[must_use]
pub fn queue_aggregate(samples: &[QueueSample]) -> QueueAggregate {
    let reads: Vec<QueueRead> = samples.iter().map(|sample| queue_read(*sample)).collect();

    let queue: Vec<u64> = reads.iter().filter_map(|read| read.queue_wait_ns).collect();
    let service: Vec<u64> = reads
        .iter()
        .filter_map(|read| read.service_time_ns)
        .collect();
    let total: Vec<u64> = reads.iter().filter_map(|read| read.total_ns).collect();

    QueueAggregate {
        samples: reads.len(),
        exact: reads
            .iter()
            .filter(|read| read.split == SplitDisclosure::Exact)
            .count(),
        unsplit: reads
            .iter()
            .filter(|read| read.total_ns.is_some() && read.split != SplitDisclosure::Exact)
            .count(),
        regressed: reads.iter().filter(|read| read.regressed).count(),
        tier: SampleTier::of(reads.len()),
        queue_wait_ns: queue.iter().copied().reduce(u64::saturating_add),
        queue_wait_count: queue.len(),
        service_time_ns: service.iter().copied().reduce(u64::saturating_add),
        service_time_count: service.len(),
        total_ns: total.iter().copied().reduce(u64::saturating_add),
        total_count: total.len(),
    }
}

/// Naive TTFB/TTLB read for [`crate::ttfb_read`].
#[must_use]
#[allow(clippy::similar_names)] // TTFB and TTLB are the domain terms (catalog Q-2).
pub fn ttfb_read(marks: TtfbMarks) -> TtfbRead {
    let ttfb_ns = match marks.first_byte_ns {
        Some(first) if first >= marks.start_ns => Some(first - marks.start_ns),
        _ => None,
    };
    let ttlb_ns = match marks.last_byte_ns {
        Some(last) if last >= marks.start_ns => Some(last - marks.start_ns),
        _ => None,
    };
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

/// Naive Kingman VUT for [`crate::kingman_vut`]: domain checks first, then
/// the same formula with a deliberately different association.
#[must_use]
pub fn kingman_vut(rho: f64, ca2: f64, cs2: f64, ts: f64) -> Option<f64> {
    let finite = rho.is_finite() && ca2.is_finite() && cs2.is_finite() && ts.is_finite();
    if !finite || rho < 0.0 || rho >= 1.0 || ca2 < 0.0 || cs2 < 0.0 || ts < 0.0 {
        return None;
    }
    let utilization = rho;
    let residual = 1.0 - rho;
    let variability = ca2 / 2.0 + cs2 / 2.0;
    let wait = utilization * ts * variability / residual;
    if wait.is_finite() { Some(wait) } else { None }
}

/// Naive service value at `time` for the min-plus oracle.
fn service_at(service: &[CurveSample], time: f64) -> Option<f64> {
    let first = service.first()?;
    let last = service.last()?;
    if time < first.time || time > last.time {
        return None;
    }
    for (earlier, later) in service.iter().zip(service.iter().skip(1)) {
        if time <= later.time {
            let width = later.time - earlier.time;
            if width <= 0.0 {
                return Some(later.value);
            }
            return Some(
                earlier.value + (later.value - earlier.value) * ((time - earlier.time) / width),
            );
        }
    }
    Some(last.value)
}

/// Naive crossing search for the min-plus oracle: rescan from the start.
fn first_cross(service: &[CurveSample], from: f64, level: f64) -> Option<f64> {
    let last = service.last()?;
    if level > last.value || from > last.time {
        return None;
    }
    if service_at(service, from)? >= level {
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

/// Naive min-plus delay bound for [`crate::min_plus_delay_bound`]: validate
/// each curve field by field, then rescan every service segment for every
/// arrival point.
#[must_use]
pub fn min_plus_delay_bound(
    arrival_curve: &[CurveSample],
    service_curve: &[CurveSample],
) -> Option<f64> {
    let valid = |curve: &[CurveSample]| {
        curve.iter().all(|point| {
            point.time.is_finite()
                && point.value.is_finite()
                && point.time >= 0.0
                && point.value >= 0.0
        }) && curve
            .iter()
            .zip(curve.iter().skip(1))
            .all(|(earlier, later)| earlier.time < later.time && earlier.value <= later.value)
    };
    if !valid(arrival_curve) || !valid(service_curve) {
        return None;
    }
    let mut supremum: Option<f64> = None;
    for arrival in arrival_curve {
        let crossing = first_cross(service_curve, arrival.time, arrival.value)?;
        let delay = crossing - arrival.time;
        supremum = Some(match supremum {
            Some(current) => current.max(delay),
            None => delay,
        });
    }
    supremum
}

/// Naive `CoO` correction for [`crate::coo_corrected`]: replay the record with
/// a plain loop and explicit interval arithmetic.
#[must_use]
pub fn coo_corrected(demand_schedule: &[u64], responses: &[Response]) -> CooRead {
    let mut raw_max: Option<u64> = None;
    for response in responses {
        raw_max = Some(match raw_max {
            Some(current) => current.max(response.latency_ns),
            None => response.latency_ns,
        });
    }

    let mut corrected: Vec<u64> = Vec::new();
    let mut paired = 0usize;
    for (index, response) in responses.iter().enumerate() {
        let Some(slot) = demand_schedule.get(index) else {
            break;
        };
        paired += 1;
        let delay = response.sent_ns.saturating_sub(*slot);
        let value = response.latency_ns + delay;
        corrected.push(value);

        let interval = if index == 0 {
            match (demand_schedule.first(), demand_schedule.get(1)) {
                (Some(first), Some(second)) => second.saturating_sub(*first),
                _ => 0,
            }
        } else {
            match (demand_schedule.get(index - 1), demand_schedule.get(index)) {
                (Some(previous), Some(current)) => current.saturating_sub(*previous),
                _ => 0,
            }
        };
        if interval > 0 {
            let mut remaining = value;
            loop {
                remaining = match remaining.checked_sub(interval) {
                    Some(next) => next,
                    None => break,
                };
                if remaining < interval {
                    break;
                }
                corrected.push(remaining);
            }
        }
    }

    let corrected_max = corrected.iter().copied().max();
    CooRead {
        slots: demand_schedule.len(),
        responses: responses.len(),
        paired,
        unpaired_responses: responses.len().saturating_sub(paired),
        unanswered_slots: demand_schedule.len().saturating_sub(paired),
        tier: SampleTier::of(corrected.len()),
        corrected,
        raw_max_ns: raw_max,
        corrected_max_ns: corrected_max,
    }
}
