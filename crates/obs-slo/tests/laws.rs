//! Law harness (MS-8): the L-1, L-2, L-3, L-4, and L-9 sections claimed
//! in REQUIREMENTS.md, each as a property where one is provable now.

#![cfg(not(target_family = "wasm"))]

mod common;

use common::{
    approx_eq, journeys_strategy, policy_strategy, registered_strategy, requirements, slo_strategy,
    window_strategy, windows_strategy,
};
use obs_sample::SampleTier;
use obs_slo::{
    BudgetLedger, BurnCondition, BurnRead, Composition, MultiWindowPolicy, Slo, WindowRead,
    budget_read, burn_acceleration, burn_read, composite_ceiling, coverage_ratio,
    multi_window_read,
};
use proptest::prelude::*;

proptest! {
    // L-1: every read is defined on empty inputs and empty registries.
    #[test]
    fn l1_empty_inputs_are_defined(slo in slo_strategy(), policy in policy_strategy()) {
        let empty = WindowRead::new(0, 0, 0, 0);
        let budget = budget_read(empty, slo);
        prop_assert_eq!(budget.total, 0);
        prop_assert!(approx_eq(budget.allowed_bad, 0.0));
        prop_assert_eq!(budget.consumed_fraction, None);
        prop_assert_eq!(burn_read(empty, slo).burn, None);

        let multi = multi_window_read(&[], slo, policy);
        prop_assert!(!multi.firing);
        prop_assert_eq!(multi.fast_total, 0);
        prop_assert_eq!(multi.slow_total, 0);
        prop_assert_eq!(multi.fast_burn, None);
        prop_assert_eq!(multi.slow_burn, None);

        let ceiling = composite_ceiling(&[], Composition::Serial);
        prop_assert_eq!(ceiling.ceiling, None);
        prop_assert_eq!(ceiling.binding, None);

        let coverage = coverage_ratio(&[], &[]);
        prop_assert_eq!(coverage.required, 0);
        prop_assert_eq!(coverage.ratio, None);
    }

    // L-1: a target of 1.0 allows no bad event, so every ratio is
    // undefined whatever the window volume.
    #[test]
    fn l1_unit_target_has_no_ratio(window in window_strategy()) {
        let slo = Slo::new(1.0);
        prop_assert_eq!(burn_read(window, slo).burn, None);
        prop_assert_eq!(budget_read(window, slo).consumed_fraction, None);
    }

    // L-1: a target of 0.0 allows every event to be bad.
    #[test]
    fn l1_zero_target_allows_everything(window in window_strategy()) {
        let slo = Slo::new(0.0);
        let budget = budget_read(window, slo);
        prop_assert!(approx_eq(budget.allowed_bad, window.total as f64));
        prop_assert_eq!(budget.consumed_fraction.is_some(), window.total > 0);
        let burn = burn_read(window, slo);
        if window.total == 0 {
            prop_assert_eq!(burn.burn, None);
        } else {
            prop_assert!(burn.burn.is_some());
        }
    }

    // L-1: a zero lookback selects no window and never fires.
    #[test]
    fn l1_zero_lookback_selects_nothing(
        windows in windows_strategy(),
        slo in slo_strategy(),
    ) {
        let policy = MultiWindowPolicy::new(
            BurnCondition::new(0, 0.0),
            BurnCondition::new(0, 0.0),
        );
        let read = multi_window_read(&windows, slo, policy);
        prop_assert_eq!(read.fast_total, 0);
        prop_assert_eq!(read.slow_total, 0);
        prop_assert_eq!(read.fast_burn, None);
        prop_assert_eq!(read.slow_burn, None);
        prop_assert!(!read.firing);
    }

    // L-2: budget counters add across shards: shard + shard = monolithic.
    #[test]
    fn l2_budget_totals_add_across_shards(
        a in windows_strategy(),
        b in windows_strategy(),
        slo in slo_strategy(),
    ) {
        let mut left = BudgetLedger::new(slo);
        for window in &a { left.record(*window); }
        let mut right = BudgetLedger::new(slo);
        for window in &b { right.record(*window); }
        let mut both = BudgetLedger::new(slo);
        for window in a.iter().chain(b.iter()) { both.record(*window); }

        let left = left.read();
        let right = right.read();
        let both = both.read();
        prop_assert_eq!(both.total, left.total + right.total);
        prop_assert_eq!(both.bad, left.bad + right.bad);
        prop_assert!(approx_eq(both.allowed_bad, left.allowed_bad + right.allowed_bad));
        prop_assert!(approx_eq(both.remaining_bad, left.remaining_bad + right.remaining_bad));
    }

    // L-2: multi-window aggregation is order independent.
    #[test]
    fn l2_multi_window_is_order_independent(
        windows in windows_strategy(),
        slo in slo_strategy(),
        policy in policy_strategy(),
    ) {
        let mut reversed = windows.clone();
        reversed.reverse();
        let forward = multi_window_read(&windows, slo, policy);
        let backward = multi_window_read(&reversed, slo, policy);
        prop_assert_eq!(forward.fast_total, backward.fast_total);
        prop_assert_eq!(forward.fast_bad, backward.fast_bad);
        prop_assert_eq!(forward.slow_total, backward.slow_total);
        prop_assert_eq!(forward.slow_bad, backward.slow_bad);
        prop_assert_eq!(forward.firing, backward.firing);
    }

    // L-2: coverage over a registry union is monotone in the covered
    // count, and the requirement inventory does not depend on the
    // registry.
    #[test]
    fn l2_coverage_union_is_monotone(
        specs in journeys_strategy(),
        a in registered_strategy(),
        b in registered_strategy(),
    ) {
        let reqs = requirements(&specs);
        let left = coverage_ratio(&reqs, &a);
        let right = coverage_ratio(&reqs, &b);
        let mut union = a.clone();
        union.extend(&b);
        let both = coverage_ratio(&reqs, &union);
        prop_assert_eq!(both.required, left.required);
        prop_assert!(both.covered >= left.covered);
        prop_assert!(both.covered >= right.covered);
    }

    // L-3: scaling timestamps, span ends, and lookbacks by the same
    // factor preserves the selected windows, their burns, and the
    // firing verdict.
    #[test]
    fn l3_time_scaling_preserves_multi_window(
        windows in windows_strategy(),
        slo in slo_strategy(),
        policy in policy_strategy(),
        scale in 1u64..16,
    ) {
        let scaled: Vec<WindowRead> = windows
            .iter()
            .map(|window| {
                WindowRead::new(
                    window.start_ns * scale,
                    window.end_ns * scale,
                    window.total,
                    window.bad,
                )
            })
            .collect();
        let scaled_policy = MultiWindowPolicy::new(
            BurnCondition::new(policy.fast.lookback_ns * scale, policy.fast.threshold),
            BurnCondition::new(policy.slow.lookback_ns * scale, policy.slow.threshold),
        );
        let base = multi_window_read(&windows, slo, policy);
        let scaled = multi_window_read(&scaled, slo, scaled_policy);
        prop_assert_eq!(base.fast_total, scaled.fast_total);
        prop_assert_eq!(base.fast_bad, scaled.fast_bad);
        prop_assert_eq!(base.slow_total, scaled.slow_total);
        prop_assert_eq!(base.slow_bad, scaled.slow_bad);
        prop_assert_eq!(base.fast_burn, scaled.fast_burn);
        prop_assert_eq!(base.slow_burn, scaled.slow_burn);
        prop_assert_eq!(base.firing, scaled.firing);
    }

    // L-3: burn acceleration is a per-second derivative, so scaling the
    // time unit by k scales it by 1/k.
    #[test]
    fn l3_burn_acceleration_scales_inverse(
        window in window_strategy(),
        other in window_strategy(),
        slo in slo_strategy(),
        scale in 2u64..16,
    ) {
        let previous = burn_read(window, slo);
        let next = burn_read(other, slo);
        let scaled_previous = BurnRead { start_ns: previous.start_ns * scale, ..previous };
        let scaled_next = BurnRead { start_ns: next.start_ns * scale, ..next };
        match (
            burn_acceleration(&previous, &next),
            burn_acceleration(&scaled_previous, &scaled_next),
        ) {
            (Some(base), Some(scaled)) => {
                prop_assert!(approx_eq(scaled * scale as f64, base));
            }
            (None, None) => {}
            (base, scaled) => prop_assert!(false, "definedness changed: {:?} vs {:?}", base, scaled),
        }
    }

    // L-4: every read carries its count and the count's disclosure tier.
    #[test]
    fn l4_reads_carry_counts_and_tiers(window in window_strategy(), slo in slo_strategy()) {
        prop_assert_eq!(window.tier, SampleTier::of(window.total));
        let budget = budget_read(window, slo);
        prop_assert_eq!(budget.tier, SampleTier::of(budget.total));
        prop_assert_eq!(budget.consumed_bad, window.bad);
        let burn = burn_read(window, slo);
        prop_assert_eq!(burn.tier, SampleTier::of(burn.total));
        prop_assert_eq!(burn.bad, window.bad);
    }

    // L-4: multi-window aggregation discloses each leg's volume.
    #[test]
    fn l4_multi_window_carries_counts_and_tiers(
        windows in windows_strategy(),
        slo in slo_strategy(),
        policy in policy_strategy(),
    ) {
        let read = multi_window_read(&windows, slo, policy);
        prop_assert_eq!(read.fast_tier, SampleTier::of(read.fast_total));
        prop_assert_eq!(read.slow_tier, SampleTier::of(read.slow_total));
        prop_assert!(read.fast_bad <= read.fast_total);
        prop_assert!(read.slow_bad <= read.slow_total);
    }

    // L-9: replaying windows only adds counters, so the consumed budget
    // is monotone and telescopes to the direct sum.
    #[test]
    fn l9_consumed_budget_is_monotone_under_replay(
        windows in windows_strategy(),
        slo in slo_strategy(),
    ) {
        let mut ledger = BudgetLedger::new(slo);
        let mut previous = ledger.read();
        let mut expected_bad = 0usize;
        let mut expected_total = 0usize;
        for window in &windows {
            ledger.record(*window);
            expected_bad += window.bad;
            expected_total += window.total;
            let current = ledger.read();
            prop_assert!(current.consumed_bad >= previous.consumed_bad);
            prop_assert!(current.total >= previous.total);
            prop_assert_eq!(current.consumed_bad, expected_bad);
            prop_assert_eq!(current.total, expected_total);
            previous = current;
        }
        prop_assert_eq!(ledger.windows(), windows.len());
    }

    // L-9: bad counters are bounded by their volume and partition it.
    #[test]
    fn l9_window_bad_is_bounded(window in window_strategy()) {
        prop_assert!(window.bad <= window.total);
        prop_assert_eq!(window.good() + window.bad, window.total);
        let burn = burn_read(window, Slo::new(0.99));
        prop_assert!(burn.bad <= burn.total);
    }

    // L-9: the remaining budget is the exact complement of consumed and
    // the exhausted flag is its sign.
    #[test]
    fn l9_remaining_is_exact_complement(window in window_strategy(), slo in slo_strategy()) {
        let budget = budget_read(window, slo);
        prop_assert!(approx_eq(
            budget.remaining_bad,
            budget.allowed_bad - budget.consumed_bad as f64,
        ));
        prop_assert_eq!(budget.exhausted, budget.remaining_bad < 0.0);
        if let Some(fraction) = budget.consumed_fraction {
            prop_assert!(approx_eq(
                fraction,
                budget.consumed_bad as f64 / budget.allowed_bad,
            ));
            prop_assert!(fraction >= 0.0);
        }
    }
}
