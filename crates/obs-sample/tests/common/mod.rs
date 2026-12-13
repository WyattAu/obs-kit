//! Shared proptest strategies for the obs-sample law and differential
//! suites.

#![allow(dead_code)]

use obs_sample::{CounterDelta, DistributionRead, Sample};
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

/// Assert two sample sequences are bitwise identical records.
pub fn assert_samples_eq(actual: &[Sample], expected: &[Sample]) {
    let actual: Vec<_> = actual.iter().map(sample_bits).collect();
    let expected: Vec<_> = expected.iter().map(sample_bits).collect();
    assert_eq!(actual, expected);
}

/// Bitwise identity key for a counter delta.
pub fn delta_bits(delta: &CounterDelta) -> (u64, u64, bool) {
    (delta.ns, delta.delta.to_bits(), delta.reset)
}

/// Bitwise identity key for a distribution read.
pub fn read_bits(read: &DistributionRead) -> (Option<u64>, usize, obs_sample::SampleTier) {
    (read.value.map(f64::to_bits), read.count, read.tier)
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

/// Finite, bounded sample for scale-invariance properties.
pub fn finite_sample_strategy() -> impl Strategy<Value = Sample> {
    (0u64..1_000_000, -1e6f64..1e6f64).prop_map(|(ns, value)| Sample::new(ns, value))
}

/// Non-negative finite sample for counter-delta properties.
pub fn counter_sample_strategy() -> impl Strategy<Value = Sample> {
    (0u64..1_000_000, 0.0f64..1e9).prop_map(|(ns, value)| Sample::new(ns, value))
}

/// Timestamp-ascending sample vector (a shard ready for merge).
pub fn sorted_samples() -> impl Strategy<Value = Vec<Sample>> {
    prop::collection::vec(finite_sample_strategy(), 0..48).prop_map(|mut samples| {
        samples.sort_by_key(Sample::ns);
        samples
    })
}
