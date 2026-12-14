//! Law harness (MS-8): the L-1, L-2, L-3, L-4, and L-9 sections claimed
//! in REQUIREMENTS.md, each as a property where one is provable now.

#![cfg(not(target_family = "wasm"))]

mod common;

use std::collections::BTreeMap;

use common::{finite_sample_strategy, sample_strategy, sorted_samples, span_strategy};
use obs_sample::{Sample, SampleTier, merge_sorted};
use obs_window::{
    BucketRead, BucketSpan, ValueAxis, bad_minutes, bucket_reads, clusters, heatmap,
    violation_reads,
};
use proptest::prelude::*;

fn counts_by_index(reads: &[BucketRead]) -> BTreeMap<u64, usize> {
    reads.iter().map(|read| (read.index, read.count)).collect()
}

fn add_counts(target: &mut BTreeMap<u64, usize>, reads: &[BucketRead]) {
    for read in reads {
        *target.entry(read.index).or_insert(0) += read.count;
    }
}

proptest! {
    // L-1: every aggregator is total on an empty input, for any span.
    #[test]
    fn l1_empty_inputs_are_defined(
        span in span_strategy(),
        threshold in prop::num::f64::ANY,
        min_samples in 0usize..10,
        max_gap in 0u64..10,
    ) {
        let empty: &[Sample] = &[];
        prop_assert!(bucket_reads(empty, span).is_empty());
        prop_assert!(violation_reads(empty, span, threshold).is_empty());
        prop_assert!(bad_minutes(empty, span, min_samples, |_| true).is_empty());
        prop_assert!(heatmap(empty, span, ValueAxis::new(0.0, 1.0)).is_empty());
        prop_assert!(clusters(empty, span, max_gap).is_empty());
    }

    // L-1: a zero-width span is one bucket, never a division by zero.
    #[test]
    fn l1_zero_width_is_one_bucket(samples in prop::collection::vec(sample_strategy(), 0..64)) {
        let reads = bucket_reads(&samples, BucketSpan::new(0));
        if samples.is_empty() {
            prop_assert!(reads.is_empty());
        } else {
            prop_assert_eq!(reads.len(), 1);
            prop_assert_eq!(reads.first().map(|read| read.index), Some(0));
            prop_assert_eq!(reads.first().map(|read| read.count), Some(samples.len()));
        }
    }

    // L-2: bucket counts add across merged shards (shard + merge = monolithic).
    #[test]
    fn l2_bucket_counts_add_across_shards(a in sorted_samples(), b in sorted_samples()) {
        let merged: Vec<Sample> = merge_sorted(&a, &b).copied().collect();
        let span = BucketSpan::new(1_000);
        let both = counts_by_index(&bucket_reads(&merged, span));
        let mut expected = counts_by_index(&bucket_reads(&a, span));
        add_counts(&mut expected, &bucket_reads(&b, span));
        prop_assert_eq!(both, expected);
    }

    // L-2: bucket counts and extremes are order independent.
    #[test]
    fn l2_counts_are_order_independent(samples in prop::collection::vec(finite_sample_strategy(), 0..64)) {
        let mut reversed = samples.clone();
        reversed.reverse();
        let span = BucketSpan::new(500);
        let forward = bucket_reads(&samples, span);
        let backward = bucket_reads(&reversed, span);
        prop_assert_eq!(counts_by_index(&forward), counts_by_index(&backward));
        let extremes = |reads: &[BucketRead]| -> Vec<(u64, Option<u64>, Option<u64>)> {
            reads
                .iter()
                .map(|read| (read.index, read.min.map(f64::to_bits), read.max.map(f64::to_bits)))
                .collect()
        };
        prop_assert_eq!(extremes(&forward), extremes(&backward));
    }

    // L-3: scaling timestamps and width together preserves the bucket index.
    #[test]
    fn l3_width_scaling_preserves_assignment(
        ns in 0u64..1_000_000,
        width in 1u64..10_000,
        scale in 1u64..100,
    ) {
        prop_assert_eq!(
            BucketSpan::new(width).bucket_index(ns),
            BucketSpan::new(width * scale).bucket_index(ns * scale),
        );
    }

    // L-3: violation verdicts are invariant under positive power-of-two
    // value scaling when the threshold is scaled with them.
    #[test]
    fn l3_violation_verdicts_scale(
        value in -1e6f64..1e6f64,
        threshold in -1e6f64..1e6f64,
        exponent in 0u32..10,
    ) {
        let scale = (0..exponent).fold(1.0, |acc, _| acc * 2.0);
        let span = BucketSpan::new(10);
        let base = violation_reads(&[Sample::new(0, value)], span, threshold);
        let scaled = violation_reads(&[Sample::new(0, value * scale)], span, threshold * scale);
        prop_assert_eq!(
            base.first().map(|read| read.violations),
            scaled.first().map(|read| read.violations),
        );
    }

    // L-4: every read carries its count and the count's disclosure tier.
    #[test]
    fn l4_reads_carry_count_and_tier(
        samples in prop::collection::vec(sample_strategy(), 0..64),
        span in span_strategy(),
    ) {
        for read in bucket_reads(&samples, span) {
            prop_assert_eq!(read.tier, SampleTier::of(read.count));
        }
        for read in violation_reads(&samples, span, 0.0) {
            prop_assert_eq!(read.tier, SampleTier::of(read.total));
        }
        for cell in heatmap(&samples, span, ValueAxis::new(0.0, 10.0)) {
            prop_assert_eq!(cell.tier, SampleTier::of(cell.count));
        }
        for mark in bad_minutes(&samples, span, 3, |read| read.count > 0) {
            prop_assert_eq!(mark.tier, SampleTier::of(mark.count));
        }
    }

    // L-9: violation counts are exact integers: bounded by the bucket
    // volume, summing to the direct count, with a rate in 0.0..=1.0.
    #[test]
    fn l9_violation_counts_are_exact(
        samples in prop::collection::vec(sample_strategy(), 0..64),
        threshold in prop::num::f64::ANY,
    ) {
        let reads = violation_reads(&samples, BucketSpan::new(1_000), threshold);
        let direct = samples.iter().filter(|sample| sample.value() > threshold).count();
        let summed: usize = reads.iter().map(|read| read.violations).sum();
        prop_assert_eq!(summed, direct);
        for read in &reads {
            prop_assert!(read.violations <= read.total);
            if let Some(rate) = read.rate() {
                prop_assert!((0.0..=1.0).contains(&rate));
            }
        }
    }

    // L-9: per-bucket violation deltas telescope to the single-bucket total.
    #[test]
    fn l9_violations_telescope(
        samples in prop::collection::vec(sample_strategy(), 0..64),
        threshold in prop::num::f64::ANY,
    ) {
        let split: usize = violation_reads(&samples, BucketSpan::new(1_000), threshold)
            .iter()
            .map(|read| read.violations)
            .sum();
        let single: usize = violation_reads(&samples, BucketSpan::new(0), threshold)
            .iter()
            .map(|read| read.violations)
            .sum();
        prop_assert_eq!(split, single);
    }
}
