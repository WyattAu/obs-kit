//! Concrete semantics: bucket boundaries, empty and single buckets, ring
//! wrap-around, the minimum-volume gate, heatmap assignment, and cluster
//! runs.

use obs_sample::{Sample, SampleRing};
use obs_window::{
    BucketSpan, ValueAxis, bad_minutes, bucket_reads, clusters, heatmap, violation_reads,
};

fn at(pairs: &[(u64, f64)]) -> Vec<Sample> {
    pairs
        .iter()
        .map(|&(ns, value)| Sample::new(ns, value))
        .collect()
}

#[test]
fn bucket_start_is_inclusive_and_end_exclusive() {
    let samples = at(&[(0, 1.0), (99, 1.0), (100, 1.0), (199, 1.0), (200, 1.0)]);
    let reads = bucket_reads(&samples, BucketSpan::new(100));
    let counts: Vec<usize> = reads.iter().map(|read| read.count).collect();
    assert_eq!(counts, vec![2, 2, 1]);
    let indices: Vec<u64> = reads.iter().map(|read| read.index).collect();
    assert_eq!(indices, vec![0, 1, 2]);
}

#[test]
fn origin_shifts_boundaries_and_clamps_earlier_timestamps() {
    let span = BucketSpan::with_origin(50, 100);
    assert_eq!(span.bucket_index(49), 0, "before the origin clamps to 0");
    assert_eq!(span.bucket_index(50), 0);
    assert_eq!(span.bucket_index(149), 0);
    assert_eq!(span.bucket_index(150), 1);
    assert_eq!(span.bucket_start(0), 50);
    assert_eq!(span.bucket_start(2), 250);
}

#[test]
fn bucket_start_saturates() {
    let span = BucketSpan::new(10);
    assert_eq!(span.bucket_start(u64::MAX), u64::MAX);
    assert_eq!(BucketSpan::new(0).bucket_start(0), 0);
    assert_eq!(BucketSpan::new(0).bucket_start(1), u64::MAX);
}

#[test]
fn empty_ring_yields_no_reads() {
    let ring = SampleRing::<8>::new();
    assert_eq!(bucket_reads(&ring, BucketSpan::new(100)), Vec::new());
    assert_eq!(
        violation_reads(&ring, BucketSpan::new(100), 0.0),
        Vec::new()
    );
    assert_eq!(
        bad_minutes(&ring, BucketSpan::new(100), 0, |_| true),
        Vec::new()
    );
    assert_eq!(
        heatmap(&ring, BucketSpan::new(100), ValueAxis::new(0.0, 10.0)),
        Vec::new()
    );
    assert_eq!(clusters(&ring, BucketSpan::new(100), 0), Vec::new());
}

#[test]
fn empty_slice_is_the_same_as_an_empty_ring() {
    let empty: &[Sample] = &[];
    assert_eq!(bucket_reads(empty, BucketSpan::new(0)), Vec::new());
    assert_eq!(clusters(empty, BucketSpan::new(0), u64::MAX), Vec::new());
}

#[test]
fn single_wide_bucket_holds_everything() {
    let samples = at(&[(0, 1.0), (5, 2.0), (999, 3.0)]);
    let reads = bucket_reads(&samples, BucketSpan::new(1_000));
    assert_eq!(reads.len(), 1);
    let Some(read) = reads.first() else {
        return;
    };
    assert_eq!(read.index, 0);
    assert_eq!(read.count, 3);
    assert_eq!(read.mean, Some(2.0));
    assert_eq!(read.min, Some(1.0));
    assert_eq!(read.max, Some(3.0));
}

#[test]
fn zero_width_span_is_one_bucket() {
    let samples = at(&[(0, 1.0), (7, 3.0), (9_999, 5.0)]);
    let reads = bucket_reads(&samples, BucketSpan::new(0));
    assert_eq!(reads.len(), 1);
    let Some(read) = reads.first() else {
        return;
    };
    assert_eq!(read.index, 0);
    assert_eq!(read.count, 3);
    assert_eq!(read.mean, Some(3.0));
}

#[test]
fn ring_wrap_around_aggregates_only_live_samples() {
    let mut ring = SampleRing::<3>::new();
    for (ns, value) in [(0, 1.0), (10, 2.0), (20, 3.0), (30, 4.0), (40, 5.0)] {
        ring.push(Sample::new(ns, value));
    }
    let wide = bucket_reads(&ring, BucketSpan::new(100));
    assert_eq!(wide.len(), 1);
    assert_eq!(wide.first().map(|read| read.count), Some(3));
    assert_eq!(wide.first().and_then(|read| read.mean), Some(4.0));
    let narrow = bucket_reads(&ring, BucketSpan::new(10));
    let indices: Vec<u64> = narrow.iter().map(|read| read.index).collect();
    assert_eq!(indices, vec![2, 3, 4], "0 and 1 were evicted");
}

#[test]
fn nan_is_counted_but_not_summarized() {
    let samples = at(&[(1, f64::NAN), (2, 4.0), (3, 6.0)]);
    let reads = bucket_reads(&samples, BucketSpan::new(10));
    let Some(read) = reads.first() else {
        return;
    };
    assert_eq!(read.count, 3);
    assert_eq!(read.mean, Some(5.0));
    assert_eq!(read.min, Some(4.0));
    assert_eq!(read.max, Some(6.0));
}

#[test]
fn all_nan_bucket_has_count_but_no_summary() {
    let samples = at(&[(1, f64::NAN)]);
    let reads = bucket_reads(&samples, BucketSpan::new(10));
    let Some(read) = reads.first() else {
        return;
    };
    assert_eq!(read.count, 1);
    assert_eq!(read.mean, None);
    assert_eq!(read.min, None);
    assert_eq!(read.max, None);
}

#[test]
fn violation_threshold_is_strict() {
    let samples = at(&[(1, 10.0), (2, 10.5), (3, f64::NAN)]);
    let reads = violation_reads(&samples, BucketSpan::new(10), 10.0);
    let Some(read) = reads.first() else {
        return;
    };
    assert_eq!(read.total, 3);
    assert_eq!(read.violations, 1, "equal is not a violation, NaN never is");
    assert_eq!(read.rate(), Some(1.0 / 3.0));
}

#[test]
fn violation_rate_is_none_at_zero_denominator() {
    let read = obs_window::ViolationRead {
        index: 0,
        start_ns: 0,
        total: 0,
        violations: 0,
        tier: obs_window::SampleTier::UnderSampled,
    };
    assert_eq!(read.rate(), None);
}

#[test]
fn min_volume_gate_is_inclusive() {
    let samples = at(&[(1, 100.0), (2, 100.0), (3, 100.0)]);
    let span = BucketSpan::new(10);
    let always = |read: &obs_window::BucketRead| read.mean.is_some_and(|mean| mean > 50.0);
    let gate = |min| -> Vec<bool> {
        bad_minutes(&samples, span, min, always)
            .iter()
            .map(|mark| mark.flagged)
            .collect()
    };
    assert_eq!(gate(3), vec![true], "exactly at the gate passes");
    assert_eq!(gate(4), vec![false], "one above fails");
    assert_eq!(gate(0), vec![true], "zero gate passes");
}

#[test]
fn bad_minute_predicate_can_reject() {
    let samples = at(&[(1, 1.0), (2, 2.0)]);
    let marks = bad_minutes(&samples, BucketSpan::new(10), 1, |read| {
        read.max.is_some_and(|max| max > 100.0)
    });
    assert_eq!(marks.len(), 1);
    assert_eq!(marks.first().map(|mark| mark.flagged), Some(false));
}

#[test]
fn heatmap_assigns_time_and_value_cells() {
    let samples = at(&[(0, 5.0), (1, 15.0), (2, 25.0), (3, f64::NAN), (100, 5.0)]);
    let cells = heatmap(&samples, BucketSpan::new(100), ValueAxis::new(0.0, 10.0));
    let keys: Vec<(u64, u64, usize)> = cells
        .iter()
        .map(|cell| (cell.time_index, cell.value_index, cell.count))
        .collect();
    assert_eq!(keys, vec![(0, 0, 1), (0, 1, 1), (0, 2, 1), (1, 0, 1)]);
}

#[test]
fn heatmap_clamps_negative_values_and_degenerate_axis() {
    let samples = at(&[(0, -5.0)]);
    let cells = heatmap(&samples, BucketSpan::new(10), ValueAxis::new(0.0, 10.0));
    assert_eq!(cells.first().map(|cell| cell.value_index), Some(0));
    let degenerate = heatmap(&samples, BucketSpan::new(10), ValueAxis::new(0.0, 0.0));
    assert_eq!(degenerate.len(), 1);
    assert_eq!(degenerate.first().map(|cell| cell.value_index), Some(0));
}

#[test]
fn clusters_merge_across_allowed_gaps() {
    let samples = at(&[(0, 1.0), (10, 1.0), (30, 1.0), (100, 1.0)]);
    let span = BucketSpan::new(10);
    let adjacent = clusters(&samples, span, 0);
    let adjacent_sizes: Vec<u64> = adjacent.iter().map(|run| run.span_buckets).collect();
    assert_eq!(adjacent_sizes, vec![2, 1, 1]);
    let gapped = clusters(&samples, span, 1);
    let gapped_sizes: Vec<u64> = gapped.iter().map(|run| run.span_buckets).collect();
    assert_eq!(gapped_sizes, vec![4, 1], "bucket 1 bridges 0 and 2");
    let merged = clusters(&samples, span, u64::MAX);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged.first().map(|run| run.sample_count), Some(4));
}
