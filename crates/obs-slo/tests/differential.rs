//! Differential test against the forever-oracle (MS-9): every read is
//! compared with the naive reference on arbitrary windows, targets,
//! policies, availabilities, and registries.
//!
//! Integer fields and flags compare exactly; `f64` fields compare within
//! a relative tolerance because the oracle deliberately takes a different
//! arithmetic path (event-by-event accumulation, fraction-first burn).

#![cfg(not(target_family = "wasm"))]

mod common;

use common::{
    approx_eq, approx_opt, availability_strategy, composition_strategy, journeys_strategy,
    policy_strategy, registered_strategy, requirements, slo_strategy, window_strategy,
    windows_strategy,
};
use obs_slo::{
    budget_read, burn_acceleration, burn_accelerations, burn_read, composite_ceiling,
    coverage_ratio, multi_window_read, oracle,
};
use proptest::prelude::*;

proptest! {
    #[test]
    fn differential_budget(window in window_strategy(), slo in slo_strategy()) {
        let actual = budget_read(window, slo);
        let expected = oracle::budget_read(window, slo);
        prop_assert_eq!(actual.total, expected.total);
        prop_assert_eq!(actual.bad, expected.bad);
        prop_assert_eq!(actual.consumed_bad, expected.consumed_bad);
        prop_assert_eq!(actual.exhausted, expected.exhausted);
        prop_assert_eq!(actual.tier, expected.tier);
        prop_assert!(approx_eq(actual.allowed_bad, expected.allowed_bad));
        prop_assert!(approx_eq(actual.remaining_bad, expected.remaining_bad));
        prop_assert!(approx_opt(actual.consumed_fraction, expected.consumed_fraction));
    }

    #[test]
    fn differential_burn(window in window_strategy(), slo in slo_strategy()) {
        let actual = burn_read(window, slo);
        let expected = oracle::burn_read(window, slo);
        prop_assert_eq!(actual.start_ns, expected.start_ns);
        prop_assert_eq!(actual.end_ns, expected.end_ns);
        prop_assert_eq!(actual.total, expected.total);
        prop_assert_eq!(actual.bad, expected.bad);
        prop_assert_eq!(actual.tier, expected.tier);
        prop_assert!(approx_opt(actual.burn, expected.burn));
    }

    #[test]
    fn differential_burn_acceleration(
        window in window_strategy(),
        other in window_strategy(),
        slo in slo_strategy(),
    ) {
        let previous = burn_read(window, slo);
        let next = burn_read(other, slo);
        let actual = burn_acceleration(&previous, &next);
        let expected = oracle::burn_acceleration(&previous, &next);
        prop_assert!(approx_opt(actual, expected));
        let series = burn_accelerations(&[previous, next]);
        prop_assert_eq!(series.len(), 1);
        prop_assert!(approx_opt(series.first().copied().flatten(), expected));
    }

    #[test]
    fn differential_multi_window(
        windows in windows_strategy(),
        slo in slo_strategy(),
        policy in policy_strategy(),
    ) {
        let actual = multi_window_read(&windows, slo, policy);
        let expected = oracle::multi_window_read(&windows, slo, policy);
        prop_assert_eq!(actual.anchor_ns, expected.anchor_ns);
        prop_assert_eq!(actual.fast_total, expected.fast_total);
        prop_assert_eq!(actual.fast_bad, expected.fast_bad);
        prop_assert_eq!(actual.fast_tier, expected.fast_tier);
        prop_assert_eq!(actual.slow_total, expected.slow_total);
        prop_assert_eq!(actual.slow_bad, expected.slow_bad);
        prop_assert_eq!(actual.slow_tier, expected.slow_tier);
        prop_assert_eq!(actual.firing, expected.firing);
        prop_assert!(approx_opt(actual.fast_burn, expected.fast_burn));
        prop_assert!(approx_opt(actual.slow_burn, expected.slow_burn));
    }

    #[test]
    fn differential_composite_ceiling(
        availabilities in prop::collection::vec(availability_strategy(), 0..6),
        composition in composition_strategy(),
    ) {
        let actual = composite_ceiling(&availabilities, composition);
        let expected = oracle::composite_ceiling(&availabilities, composition);
        prop_assert_eq!(actual.composition, expected.composition);
        prop_assert_eq!(actual.dependencies, expected.dependencies);
        prop_assert_eq!(actual.binding, expected.binding);
        prop_assert!(approx_opt(actual.ceiling, expected.ceiling));
    }

    #[test]
    fn differential_coverage(
        specs in journeys_strategy(),
        registered in registered_strategy(),
    ) {
        let journeys = requirements(&specs);
        let actual = coverage_ratio(&journeys, &registered);
        let expected = oracle::coverage_ratio(&journeys, &registered);
        prop_assert_eq!(actual.journeys, expected.journeys);
        prop_assert_eq!(actual.journeys_covered, expected.journeys_covered);
        prop_assert_eq!(actual.required, expected.required);
        prop_assert_eq!(actual.covered, expected.covered);
        prop_assert!(approx_opt(actual.ratio, expected.ratio));
    }
}
