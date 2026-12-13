//! Naive reference implementations: the forever-oracle (MS-9).
//!
//! Every span read is recomputed phase by phase with explicit matches,
//! every journey is collected into a vector and summed field by field,
//! every attribution uses the one-pass `E[XY] - E[X]E[Y]` formula, and
//! every bucket summary is collected before folding. Differential tests
//! in `tests/differential.rs` prove the real implementations agree. The
//! oracle is never deleted and never optimized (the only survivor of any
//! retirement).

use std::collections::BTreeSet;

use obs_sample::SampleTier;
use obs_window::BucketRead;

use crate::{
    ByteMarks, ByteRead, CommitRead, JourneyRead, Span, SpanAttribution, SpanRead, SplitDisclosure,
    SummaryRead, TraceSpan, VarianceRead,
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

/// Naive span read for [`crate::span_read`]: the disclosure is chosen by
/// counting the measured phases.
#[must_use]
pub fn span_read(span: Span) -> SpanRead {
    let queue_ns = duration(span.enqueue_ns, span.service_start_ns);
    let service_ns = duration(span.service_start_ns, span.done_ns);
    let total_ns = duration(span.enqueue_ns, span.done_ns);

    let measured = usize::from(queue_ns.is_some())
        + usize::from(service_ns.is_some())
        + usize::from(total_ns.is_some());
    let split = if measured == 3 {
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

    let mut regressed = false;
    for (earlier, later) in [
        (span.enqueue_ns, span.service_start_ns),
        (span.service_start_ns, span.done_ns),
        (span.enqueue_ns, span.done_ns),
    ] {
        if let (Some(earlier), Some(later)) = (earlier, later) {
            if later < earlier {
                regressed = true;
            }
        }
    }

    SpanRead {
        id: span.id,
        queue_ns,
        service_ns,
        total_ns,
        split,
        regressed,
    }
}

/// Naive journey aggregate for [`crate::journey_read`]: collect every
/// span read, then sum each field from its own filtered vector.
#[must_use]
pub fn journey_read(spans: &[Span]) -> JourneyRead {
    let reads: Vec<SpanRead> = spans.iter().map(|span| span_read(*span)).collect();

    let queue: Vec<u64> = reads.iter().filter_map(|read| read.queue_ns).collect();
    let service: Vec<u64> = reads.iter().filter_map(|read| read.service_ns).collect();
    let total: Vec<u64> = reads.iter().filter_map(|read| read.total_ns).collect();

    JourneyRead {
        spans: reads.len(),
        splittable: reads
            .iter()
            .filter(|read| read.split == SplitDisclosure::Exact)
            .count(),
        unsplittable: reads
            .iter()
            .filter(|read| read.total_ns.is_some() && read.split != SplitDisclosure::Exact)
            .count(),
        regressed: reads.iter().filter(|read| read.regressed).count(),
        tier: SampleTier::of(reads.len()),
        queue_ns: queue.iter().copied().reduce(u64::saturating_add),
        queue_count: queue.len(),
        service_ns: service.iter().copied().reduce(u64::saturating_add),
        service_count: service.len(),
        total_ns: total.iter().copied().reduce(u64::saturating_add),
        total_count: total.len(),
    }
}

/// Naive TTFB/TTLB read for [`crate::byte_read`].
#[must_use]
#[allow(clippy::similar_names)] // TTFB and TTLB are the domain terms (catalog Q-2).
pub fn byte_read(marks: ByteMarks) -> ByteRead {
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
    ByteRead {
        ttfb_ns,
        ttlb_ns,
        ordered,
    }
}

/// Naive commit-wait read for [`crate::commit_read`]: count markers one
/// by one.
#[must_use]
pub fn commit_read(
    commit_start_ns: &[u64],
    sync_done_ns: &[u64],
    wait_ns: Option<u64>,
) -> CommitRead {
    let mut commits = 0usize;
    for _ in commit_start_ns {
        commits += 1;
    }
    let mut syncs = 0usize;
    for _ in sync_done_ns {
        syncs += 1;
    }
    let pending = commits.saturating_sub(syncs);
    CommitRead {
        commits,
        syncs,
        pending,
        wait_ns,
    }
}

/// Naive variance attribution for [`crate::variance_attribution`]: the
/// one-pass formula `E[XY] - E[X]E[Y]`, which loses digits where the
/// two-pass implementation does not (the point of differential testing).
#[must_use]
pub fn variance_attribution(traces: &[Vec<TraceSpan>]) -> VarianceRead {
    let mut ids: Vec<u64> = Vec::new();
    for trace in traces {
        for span in trace {
            if !ids.contains(&span.id) {
                ids.push(span.id);
            }
        }
    }
    ids.sort_unstable();

    let mut retained: Vec<&Vec<TraceSpan>> = Vec::new();
    let mut excluded = 0usize;
    for trace in traces {
        let distinct: BTreeSet<u64> = trace.iter().map(|span| span.id).collect();
        if trace.len() == ids.len()
            && distinct.len() == ids.len()
            && distinct.iter().all(|id| ids.contains(id))
        {
            retained.push(trace);
        } else {
            excluded += 1;
        }
    }

    let totals: Vec<f64> = retained
        .iter()
        .map(|trace| {
            let mut sum = 0u64;
            for span in *trace {
                sum = sum.saturating_add(span.duration_ns);
            }
            sum as f64
        })
        .collect();
    let n = totals.len() as f64;
    let mean_total = if totals.is_empty() {
        None
    } else {
        Some(totals.iter().sum::<f64>() / n)
    };
    let total_variance = mean_total.and_then(|mean_total| {
        if totals.len() < 2 {
            return None;
        }
        let mean_square = totals.iter().map(|total| total * total).sum::<f64>() / n;
        Some((mean_square - mean_total * mean_total) * n / (n - 1.0))
    });

    let attributions: Vec<SpanAttribution> = ids
        .iter()
        .map(|id| naive_attribution(*id, &retained, &totals, mean_total, total_variance))
        .collect();

    VarianceRead {
        traces: retained.len(),
        excluded,
        total_variance_ns2: total_variance,
        attributions,
        tier: SampleTier::of(retained.len()),
    }
}

/// One span's attribution by the one-pass formula.
fn naive_attribution(
    id: u64,
    retained: &[&Vec<TraceSpan>],
    totals: &[f64],
    mean_total: Option<f64>,
    total_variance: Option<f64>,
) -> SpanAttribution {
    let durations: Vec<f64> = retained
        .iter()
        .filter_map(|trace| {
            trace
                .iter()
                .find(|span| span.id == id)
                .map(|span| span.duration_ns as f64)
        })
        .collect();
    let count = durations.len() as f64;
    let mean_span = if durations.is_empty() {
        None
    } else {
        Some(durations.iter().sum::<f64>() / count)
    };
    let variance = mean_span.and_then(|mean_span| {
        if durations.len() < 2 {
            return None;
        }
        let mean_square = durations.iter().map(|value| value * value).sum::<f64>() / count;
        Some((mean_square - mean_span * mean_span) * count / (count - 1.0))
    });
    let contribution = match (mean_span, mean_total) {
        (Some(mean_span), Some(mean_total)) if durations.len() >= 2 => {
            let product_mean: f64 = durations
                .iter()
                .zip(totals)
                .map(|(duration, total)| duration * total)
                .sum::<f64>()
                / count;
            Some((product_mean - mean_span * mean_total) * count / (count - 1.0))
        }
        _ => None,
    };
    let share = match (contribution, total_variance) {
        (Some(contribution), Some(total)) if total > 0.0 => Some(contribution / total),
        _ => None,
    };
    SpanAttribution {
        id,
        samples: durations.len(),
        mean_ns: mean_span,
        variance_ns2: variance,
        contribution_ns2: contribution,
        share,
    }
}

/// Naive bucket-summary bridge for [`crate::summary_from_buckets`]:
/// collect every count, minimum, and maximum, then fold.
#[must_use]
pub fn summary_from_buckets(buckets: &[BucketRead]) -> SummaryRead {
    let count: usize = buckets.iter().map(|bucket| bucket.count).sum();
    let mut means: Vec<f64> = Vec::new();
    let mut non_empty = 0usize;
    let mut min: Option<f64> = None;
    let mut max: Option<f64> = None;
    for bucket in buckets {
        if bucket.count > 0 {
            non_empty += 1;
            if let Some(mean) = bucket.mean {
                means.push(mean);
            }
        }
        if let Some(value) = bucket.min {
            min = Some(match min {
                Some(current) => current.min(value),
                None => value,
            });
        }
        if let Some(value) = bucket.max {
            max = Some(match max {
                Some(current) => current.max(value),
                None => value,
            });
        }
    }
    let mean = if non_empty <= 1 {
        means.first().copied()
    } else {
        None
    };
    SummaryRead {
        buckets: buckets.len(),
        count,
        tier: SampleTier::of(count),
        mean,
        min,
        max,
    }
}
