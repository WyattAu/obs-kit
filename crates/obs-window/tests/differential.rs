//! Differential test against the forever-oracle (MS-9): every aggregator
//! is compared with the naive reference on arbitrary samples, spans,
//! thresholds, and axes.

#![cfg(not(target_family = "wasm"))]

mod common;

use common::{
    bucket_read_bits, sample_strategy, span_strategy, value_axis_strategy, violation_read_bits,
};
use obs_window::{bad_minutes, bucket_reads, clusters, heatmap, oracle, violation_reads};
use proptest::prelude::*;

proptest! {
    #[test]
    fn differential_bucket_reads(
        samples in prop::collection::vec(sample_strategy(), 0..64),
        span in span_strategy(),
    ) {
        let actual: Vec<_> = bucket_reads(&samples, span).iter().map(bucket_read_bits).collect();
        let expected: Vec<_> = oracle::bucket_reads(&samples, span).iter().map(bucket_read_bits).collect();
        prop_assert_eq!(actual, expected);
    }

    #[test]
    fn differential_violation_reads(
        samples in prop::collection::vec(sample_strategy(), 0..64),
        span in span_strategy(),
        threshold in prop::num::f64::ANY,
    ) {
        let actual: Vec<_> = violation_reads(&samples, span, threshold)
            .iter()
            .map(violation_read_bits)
            .collect();
        let expected: Vec<_> = oracle::violation_reads(&samples, span, threshold)
            .iter()
            .map(violation_read_bits)
            .collect();
        prop_assert_eq!(actual, expected);
    }

    #[test]
    fn differential_bad_minutes(
        samples in prop::collection::vec(sample_strategy(), 0..64),
        span in span_strategy(),
        min_samples in 0usize..8,
        threshold in prop::num::f64::ANY,
    ) {
        let predicate = |read: &obs_window::BucketRead| read.mean.is_some_and(|mean| mean > threshold);
        let actual: Vec<_> = bad_minutes(&samples, span, min_samples, predicate)
            .iter()
            .map(|mark| (mark.index, mark.start_ns, mark.count, mark.tier, mark.flagged))
            .collect();
        let expected: Vec<_> = oracle::bad_minutes(&samples, span, min_samples, predicate)
            .iter()
            .map(|mark| (mark.index, mark.start_ns, mark.count, mark.tier, mark.flagged))
            .collect();
        prop_assert_eq!(actual, expected);
    }

    #[test]
    fn differential_heatmap(
        samples in prop::collection::vec(sample_strategy(), 0..64),
        time in span_strategy(),
        values in value_axis_strategy(),
    ) {
        let actual: Vec<_> = heatmap(&samples, time, values)
            .iter()
            .map(|cell| (cell.time_index, cell.value_index, cell.count, cell.tier))
            .collect();
        let expected: Vec<_> = oracle::heatmap(&samples, time, values)
            .iter()
            .map(|cell| (cell.time_index, cell.value_index, cell.count, cell.tier))
            .collect();
        prop_assert_eq!(actual, expected);
    }

    #[test]
    fn differential_clusters(
        samples in prop::collection::vec(sample_strategy(), 0..64),
        span in span_strategy(),
        max_gap in 0u64..4,
    ) {
        prop_assert_eq!(
            clusters(&samples, span, max_gap),
            oracle::clusters(&samples, span, max_gap),
        );
    }
}
