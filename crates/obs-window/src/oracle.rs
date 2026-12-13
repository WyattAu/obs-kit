//! Naive reference implementations: the forever-oracle (MS-9).
//!
//! Every bucket is materialized by filtering the whole input, every
//! statistic is recomputed from scratch, and runs are found by repeated
//! scanning. Differential tests in `tests/differential.rs` prove the
//! real aggregators match these exactly. The oracle is never deleted
//! and never optimized (the only survivor of any retirement).

use std::collections::BTreeMap;

use obs_sample::Sample;

use crate::{
    BadMinuteMark, BucketRead, BucketSpan, Cluster, HeatCell, SampleTier, ValueAxis, ViolationRead,
};

/// Naive per-bucket summaries for [`crate::bucket_reads`].
#[must_use]
pub fn bucket_reads(samples: &[Sample], span: BucketSpan) -> Vec<BucketRead> {
    distinct_indices(samples, span)
        .into_iter()
        .map(|index| {
            let mut count = 0usize;
            let mut sum = -0.0;
            let mut finite_count = 0usize;
            let mut min = f64::INFINITY;
            let mut max = f64::NEG_INFINITY;
            for sample in samples {
                if span.bucket_index(sample.ns()) != index {
                    continue;
                }
                count += 1;
                let value = sample.value();
                if value.is_nan() {
                    continue;
                }
                sum += value;
                finite_count += 1;
                if value < min {
                    min = value;
                }
                if value > max {
                    max = value;
                }
            }
            let (mean, min, max) = if finite_count == 0 {
                (None, None, None)
            } else {
                (Some(sum / finite_count as f64), Some(min), Some(max))
            };
            BucketRead {
                index,
                start_ns: span.bucket_start(index),
                count,
                tier: SampleTier::of(count),
                mean,
                min,
                max,
            }
        })
        .collect()
}

/// Naive violation counters for [`crate::violation_reads`].
#[must_use]
pub fn violation_reads(samples: &[Sample], span: BucketSpan, threshold: f64) -> Vec<ViolationRead> {
    distinct_indices(samples, span)
        .into_iter()
        .map(|index| {
            let mut total = 0usize;
            let mut violations = 0usize;
            for sample in samples {
                if span.bucket_index(sample.ns()) != index {
                    continue;
                }
                total += 1;
                if sample.value() > threshold {
                    violations += 1;
                }
            }
            ViolationRead {
                index,
                start_ns: span.bucket_start(index),
                total,
                violations,
                tier: SampleTier::of(total),
            }
        })
        .collect()
}

/// Naive bad-minute marks for [`crate::bad_minutes`].
#[must_use]
pub fn bad_minutes<F>(
    samples: &[Sample],
    span: BucketSpan,
    min_samples: usize,
    is_bad: F,
) -> Vec<BadMinuteMark>
where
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

/// Naive heatmap cells for [`crate::heatmap`].
#[must_use]
pub fn heatmap(samples: &[Sample], time: BucketSpan, values: ValueAxis) -> Vec<HeatCell> {
    let mut pairs: Vec<(u64, u64)> = Vec::new();
    for sample in samples {
        if let Some(value_index) = values.value_index(sample.value()) {
            pairs.push((time.bucket_index(sample.ns()), value_index));
        }
    }
    pairs.sort_unstable();
    pairs.dedup();
    pairs
        .into_iter()
        .map(|(time_index, value_index)| {
            let mut count = 0usize;
            for sample in samples {
                if time.bucket_index(sample.ns()) == time_index
                    && values.value_index(sample.value()) == Some(value_index)
                {
                    count += 1;
                }
            }
            HeatCell {
                time_index,
                value_index,
                count,
                tier: SampleTier::of(count),
            }
        })
        .collect()
}

/// Naive run detection for [`crate::clusters`]: restart the scan at every
/// run boundary.
#[must_use]
pub fn clusters(samples: &[Sample], span: BucketSpan, max_gap: u64) -> Vec<Cluster> {
    let mut counts: BTreeMap<u64, usize> = BTreeMap::new();
    for sample in samples {
        *counts.entry(span.bucket_index(sample.ns())).or_insert(0) += 1;
    }
    let occupied: Vec<(u64, usize)> = counts.into_iter().collect();
    let mut runs: Vec<Cluster> = Vec::new();
    let mut cursor = 0usize;
    while let Some(&(first_index, first_count)) = occupied.get(cursor) {
        let mut last_index = first_index;
        let mut run_buckets = 1u64;
        let mut sample_count = first_count;
        let mut next = cursor + 1;
        while let Some(&(index, count)) = occupied.get(next) {
            if index.saturating_sub(last_index) > max_gap.saturating_add(1) {
                break;
            }
            last_index = index;
            run_buckets += 1;
            sample_count += count;
            next += 1;
        }
        runs.push(Cluster {
            first_index,
            last_index,
            occupied_buckets: run_buckets,
            span_buckets: last_index.saturating_sub(first_index).saturating_add(1),
            sample_count,
        });
        cursor = next;
    }
    runs
}

fn distinct_indices(samples: &[Sample], span: BucketSpan) -> Vec<u64> {
    let mut indices: Vec<u64> = samples
        .iter()
        .map(|sample| span.bucket_index(sample.ns()))
        .collect();
    indices.sort_unstable();
    indices.dedup();
    indices
}
