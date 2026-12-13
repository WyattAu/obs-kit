//! Shared proptest strategies for the obs-window law and differential
//! suites.

#![allow(dead_code)]

use obs_sample::Sample;
use obs_window::{BucketSpan, ValueAxis};
use proptest::prelude::*;

/// Bitwise identity key for a recorded sample: NaN equals NaN and -0.0
/// differs from 0.0, so differential comparisons do not depend on IEEE
/// `==` semantics.
pub fn sample_bits(sample: &Sample) -> (u64, u64, Option<u32>, Option<u64>) {
    (
        sample.ns(),
        sample.value().to_bits(),
        sample.label(),
        sample.session(),
    )
}

/// Bitwise identity key for a bucket read.
pub fn bucket_read_bits(
    read: &obs_window::BucketRead,
) -> (
    u64,
    u64,
    usize,
    obs_window::SampleTier,
    Option<u64>,
    Option<u64>,
    Option<u64>,
) {
    (
        read.index,
        read.start_ns,
        read.count,
        read.tier,
        read.mean.map(f64::to_bits),
        read.min.map(f64::to_bits),
        read.max.map(f64::to_bits),
    )
}

/// Bitwise identity key for a violation read.
pub fn violation_read_bits(
    read: &obs_window::ViolationRead,
) -> (u64, u64, usize, usize, obs_window::SampleTier) {
    (
        read.index,
        read.start_ns,
        read.total,
        read.violations,
        read.tier,
    )
}

/// Arbitrary sample, including NaN and infinite values.
pub fn sample_strategy() -> impl Strategy<Value = Sample> {
    (
        0u64..1_000_000,
        prop::num::f64::ANY,
        prop::option::of(any::<u32>()),
        prop::option::of(any::<u64>()),
    )
        .prop_map(|(ns, value, label, session)| {
            let base = Sample::new(ns, value);
            let labeled = match label {
                Some(id) => base.with_label(id),
                None => base,
            };
            match session {
                Some(id) => labeled.with_session(id),
                None => labeled,
            }
        })
}

/// Finite, bounded sample.
pub fn finite_sample_strategy() -> impl Strategy<Value = Sample> {
    (0u64..1_000_000, -1e6f64..1e6f64).prop_map(|(ns, value)| Sample::new(ns, value))
}

/// Timestamp-ascending sample vector (a shard ready for merge).
pub fn sorted_samples() -> impl Strategy<Value = Vec<Sample>> {
    prop::collection::vec(finite_sample_strategy(), 0..48).prop_map(|mut samples| {
        samples.sort_by_key(Sample::ns);
        samples
    })
}

/// Bucket span, including the zero-width degenerate case.
pub fn span_strategy() -> impl Strategy<Value = BucketSpan> {
    (0u64..10_000, 0u64..100_000).prop_map(|(origin, width)| BucketSpan::with_origin(origin, width))
}

/// Value axis, including degenerate widths.
pub fn value_axis_strategy() -> impl Strategy<Value = ValueAxis> {
    (-1_000f64..1_000.0, 0f64..100.0).prop_map(|(origin, width)| ValueAxis::new(origin, width))
}
