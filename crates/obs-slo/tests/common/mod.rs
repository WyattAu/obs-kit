//! Shared proptest strategies for the obs-slo law and differential
//! suites.

#![allow(dead_code)]

use obs_slo::{
    BurnCondition, Composition, JourneyRequirements, MultiWindowPolicy, Slo, WindowRead,
};
use proptest::prelude::*;

/// Relative float comparison: exact for `None`, tolerant for `Some`.
pub fn approx_opt(actual: Option<f64>, expected: Option<f64>) -> bool {
    match (actual, expected) {
        (None, None) => true,
        (Some(actual), Some(expected)) => {
            (actual - expected).abs() <= 1e-9 * expected.abs().max(1.0)
        }
        _ => false,
    }
}

/// Relative float comparison with an absolute floor of 1.
pub fn approx_eq(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() <= 1e-9 * expected.abs().max(1.0)
}

/// Arbitrary window, including `bad > total` (which the constructor
/// saturates) and empty windows.
pub fn window_strategy() -> impl Strategy<Value = WindowRead> {
    (0u64..1_000_000, 0u64..10_000, 0usize..200, 0usize..200).prop_map(
        |(start, span, total, bad)| WindowRead::new(start, start.saturating_add(span), total, bad),
    )
}

/// Arbitrary window series.
pub fn windows_strategy() -> impl Strategy<Value = Vec<WindowRead>> {
    prop::collection::vec(window_strategy(), 0..12)
}

/// Target including out-of-range and NaN inputs (clamped by `Slo`).
pub fn slo_strategy() -> impl Strategy<Value = Slo> {
    prop_oneof![
        Just(0.0f64),
        Just(1.0f64),
        -1.0f64..2.0,
        prop::num::f64::ANY,
    ]
    .prop_map(Slo::new)
}

/// Arbitrary burn condition.
pub fn condition_strategy() -> impl Strategy<Value = BurnCondition> {
    (0u64..100_000, 0.0f64..40.0)
        .prop_map(|(lookback, threshold)| BurnCondition::new(lookback, threshold))
}

/// Arbitrary paired fast/slow policy.
pub fn policy_strategy() -> impl Strategy<Value = MultiWindowPolicy> {
    (condition_strategy(), condition_strategy())
        .prop_map(|(fast, slow)| MultiWindowPolicy::new(fast, slow))
}

/// Arbitrary availability including NaN and out-of-range values (clamped
/// by the ceiling).
pub fn availability_strategy() -> impl Strategy<Value = f64> {
    prop_oneof![0.0f64..=1.0, Just(f64::NAN), Just(-1.0), Just(2.0)]
}

/// Either composition.
pub fn composition_strategy() -> impl Strategy<Value = Composition> {
    prop_oneof![Just(Composition::Serial), Just(Composition::Redundant)]
}

/// Journey registry spec: `(journey id, required SLI ids)`.
pub fn journeys_strategy() -> impl Strategy<Value = Vec<(u64, Vec<u64>)>> {
    prop::collection::vec((0u64..5, prop::collection::vec(0u64..8, 0..5)), 0..6)
}

/// Registered SLI id set, duplicates included.
pub fn registered_strategy() -> impl Strategy<Value = Vec<u64>> {
    prop::collection::vec(0u64..8, 0..8)
}

/// Borrowed requirements from a registry spec.
pub fn requirements(specs: &[(u64, Vec<u64>)]) -> Vec<JourneyRequirements<'_>> {
    specs
        .iter()
        .map(|(journey, slis)| JourneyRequirements::new(*journey, slis))
        .collect()
}
