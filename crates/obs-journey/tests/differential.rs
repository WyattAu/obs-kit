//! Differential test against the forever-oracle (MS-9): every read is
//! compared with the naive reference on arbitrary spans, marks, traces,
//! and bucket summaries.
//!
//! Integer fields and flags compare exactly; `f64` fields compare within
//! a relative tolerance because the oracle deliberately takes a different
//! arithmetic path (one-pass `E[XY] - E[X]E[Y]` against the two-pass
//! centered sums).

#![cfg(not(target_family = "wasm"))]

mod common;

use common::{
    approx_opt, buckets_strategy, byte_marks_strategy, mark_strategy, markers_strategy,
    span_strategy, spans_strategy, traces_strategy,
};
use obs_journey::{
    byte_read, commit_read, journey_read, oracle, span_read, summary_from_buckets,
    variance_attribution,
};
use proptest::prelude::*;

proptest! {
    #[test]
    fn differential_span_read(span in span_strategy()) {
        let actual = span_read(span);
        let expected = oracle::span_read(span);
        prop_assert_eq!(actual.id, expected.id);
        prop_assert_eq!(actual.queue_ns, expected.queue_ns);
        prop_assert_eq!(actual.service_ns, expected.service_ns);
        prop_assert_eq!(actual.total_ns, expected.total_ns);
        prop_assert_eq!(actual.split, expected.split);
        prop_assert_eq!(actual.regressed, expected.regressed);
    }

    #[test]
    fn differential_journey_read(spans in spans_strategy()) {
        let actual = journey_read(&spans);
        let expected = oracle::journey_read(&spans);
        prop_assert_eq!(actual, expected);
    }

    #[test]
    fn differential_byte_read(marks in byte_marks_strategy()) {
        let actual = byte_read(marks);
        let expected = oracle::byte_read(marks);
        prop_assert_eq!(actual, expected);
    }

    #[test]
    fn differential_commit_read(markers in markers_strategy(), wait in mark_strategy()) {
        let (commits, syncs) = markers;
        let actual = commit_read(&commits, &syncs, wait);
        let expected = oracle::commit_read(&commits, &syncs, wait);
        prop_assert_eq!(actual, expected);
    }

    #[test]
    fn differential_summary_from_buckets(buckets in buckets_strategy()) {
        let actual = summary_from_buckets(&buckets);
        let expected = oracle::summary_from_buckets(&buckets);
        prop_assert_eq!(actual.buckets, expected.buckets);
        prop_assert_eq!(actual.count, expected.count);
        prop_assert_eq!(actual.tier, expected.tier);
        prop_assert_eq!(actual.min, expected.min);
        prop_assert_eq!(actual.max, expected.max);
        prop_assert!(approx_opt(actual.mean, expected.mean));
    }

    #[test]
    fn differential_variance_attribution(traces in traces_strategy()) {
        let actual = variance_attribution(&traces);
        let expected = oracle::variance_attribution(&traces);
        prop_assert_eq!(actual.traces, expected.traces);
        prop_assert_eq!(actual.excluded, expected.excluded);
        prop_assert_eq!(actual.tier, expected.tier);
        prop_assert!(approx_opt(actual.total_variance_ns2, expected.total_variance_ns2));
        prop_assert_eq!(actual.attributions.len(), expected.attributions.len());
        for (actual_span, expected_span) in actual.attributions.iter().zip(&expected.attributions) {
            prop_assert_eq!(actual_span.id, expected_span.id);
            prop_assert_eq!(actual_span.samples, expected_span.samples);
            prop_assert!(approx_opt(actual_span.mean_ns, expected_span.mean_ns));
            prop_assert!(approx_opt(actual_span.variance_ns2, expected_span.variance_ns2));
            prop_assert!(approx_opt(actual_span.contribution_ns2, expected_span.contribution_ns2));
            prop_assert!(approx_opt(actual_span.share, expected_span.share));
        }
    }
}
