//! Concrete semantics: budget arithmetic, burn crossing, multi-window
//! edges, ceiling composition, coverage zero cases, and the obs-window
//! bridge.

use obs_sample::Sample;
use obs_slo::{
    BudgetLedger, BurnCondition, Composition, JourneyRequirements, MultiWindowPolicy, Slo,
    WindowRead, budget_read, burn_acceleration, burn_accelerations, burn_read, composite_ceiling,
    coverage_ratio, multi_window_read, window_reads,
};
use obs_window::BucketSpan;

#[test]
fn budget_arithmetic_matches_the_target() {
    let slo = Slo::new(0.999);
    let window = WindowRead::new(0, 60, 1_000, 1);
    let budget = budget_read(window, slo);
    assert!(budget.allowed_bad > 0.999);
    assert!(budget.allowed_bad <= 1.001);
    assert_eq!(budget.consumed_bad, 1);
    assert!(!budget.exhausted);
    assert!(budget.remaining_bad > 0.0);

    let overspent = budget_read(WindowRead::new(0, 60, 1_000, 2), slo);
    assert!(overspent.exhausted);
    assert!(overspent.remaining_bad < 0.0);
}

#[test]
fn unit_target_exhausts_on_any_bad_event() {
    let slo = Slo::new(1.0);
    let clean = budget_read(WindowRead::new(0, 60, 10, 0), slo);
    assert!(clean.allowed_bad.abs() < f64::EPSILON);
    assert!(!clean.exhausted);
    let dirty = budget_read(WindowRead::new(0, 60, 10, 1), slo);
    assert!(dirty.exhausted);
}

#[test]
fn slo_target_is_clamped_and_nan_is_zero() {
    assert!((Slo::new(2.0).target() - 1.0).abs() < f64::EPSILON);
    assert!(Slo::new(-1.0).target().abs() < f64::EPSILON);
    assert!(Slo::new(f64::NAN).target().abs() < f64::EPSILON);
}

#[test]
fn burn_crosses_threshold_at_equality() {
    let slo = Slo::new(0.5);
    let window = WindowRead::new(0, 60, 1_000, 500);
    let burn = burn_read(window, slo);
    assert!(burn.burn.is_some_and(|burn| (burn - 1.0).abs() < 1e-12));

    let equal = MultiWindowPolicy::new(BurnCondition::new(60, 1.0), BurnCondition::new(60, 1.0));
    assert!(
        multi_window_read(&[window], slo, equal).firing,
        "equality fires"
    );

    let strict = MultiWindowPolicy::new(BurnCondition::new(60, 1.1), BurnCondition::new(60, 1.0));
    assert!(
        !multi_window_read(&[window], slo, strict).firing,
        "fast below threshold"
    );
}

#[test]
fn multi_window_requires_both_legs() {
    let slo = Slo::new(0.5);
    let windows = [
        WindowRead::new(0, 1_000, 1_000, 0),
        WindowRead::new(1_000, 2_000, 1_000, 20),
    ];
    let both = MultiWindowPolicy::new(
        BurnCondition::new(1_000, 0.03),
        BurnCondition::new(2_000, 0.01),
    );
    let read = multi_window_read(&windows, slo, both);
    assert!(
        read.firing,
        "fast burn 0.04 and slow burn 0.02 clear their thresholds"
    );
    assert_eq!(read.fast_total, 1_000);
    assert_eq!(read.slow_total, 2_000);

    let slow_strict = MultiWindowPolicy::new(
        BurnCondition::new(1_000, 0.03),
        BurnCondition::new(2_000, 0.03),
    );
    assert!(!multi_window_read(&windows, slo, slow_strict).firing);

    let empty = multi_window_read(&[], slo, both);
    assert!(!empty.firing);
    assert_eq!(empty.fast_burn, None);
    assert_eq!(empty.anchor_ns, 0);
}

#[test]
fn multi_window_lookback_is_half_open() {
    let slo = Slo::new(0.99);
    let windows = [
        WindowRead::new(0, 1_000, 1_000, 100),
        WindowRead::new(1_000, 2_000, 1_000, 0),
    ];
    let policy = MultiWindowPolicy::new(
        BurnCondition::new(1_000, 0.0),
        BurnCondition::new(1_000, 0.0),
    );
    let read = multi_window_read(&windows, slo, policy);
    assert_eq!(
        read.fast_total, 1_000,
        "the window ending at anchor - lookback is excluded"
    );
    assert_eq!(read.fast_bad, 0);
}

#[test]
fn composite_ceiling_serial_and_redundant() {
    let serial = composite_ceiling(&[0.99, 0.99], Composition::Serial);
    assert!(
        serial
            .ceiling
            .is_some_and(|ceiling| (ceiling - 0.980_1).abs() < 1e-9)
    );
    assert_eq!(serial.binding, Some(0), "ties bind to the first dependency");

    let redundant = composite_ceiling(&[0.99, 0.99], Composition::Redundant);
    assert!(
        redundant
            .ceiling
            .is_some_and(|ceiling| (ceiling - 0.999_9).abs() < 1e-9)
    );

    let weak = composite_ceiling(&[0.99, 0.90], Composition::Serial);
    assert_eq!(weak.binding, Some(1));
    assert!(weak.meets(0.85));
    assert!(!weak.meets(0.95));

    let none = composite_ceiling(&[], Composition::Serial);
    assert_eq!(none.ceiling, None);
    assert!(!none.meets(0.0));

    let nan = composite_ceiling(&[f64::NAN, 0.5], Composition::Serial);
    assert!(nan.ceiling.is_some_and(|ceiling| ceiling.abs() < 1e-12));
    assert_eq!(nan.binding, Some(0), "NaN clamps to 0.0 and binds");
}

#[test]
fn coverage_zero_cases_are_undefined() {
    assert_eq!(coverage_ratio(&[], &[1, 2]).ratio, None);
    let empty_requirement = [JourneyRequirements::new(1, &[])];
    let read = coverage_ratio(&empty_requirement, &[1]);
    assert_eq!(read.ratio, None);
    assert_eq!(read.required, 0);
    assert_eq!(read.journeys_covered, 0);
}

#[test]
fn coverage_deduplicates_requirements_and_counts_journeys() {
    let journeys = [
        JourneyRequirements::new(1, &[10, 10, 20]),
        JourneyRequirements::new(2, &[10, 30]),
        JourneyRequirements::new(3, &[]),
    ];
    let read = coverage_ratio(&journeys, &[10, 20]);
    assert_eq!(read.journeys, 3);
    assert_eq!(
        read.required, 4,
        "duplicates count once; the empty journey adds nothing"
    );
    assert_eq!(read.covered, 3);
    assert_eq!(read.journeys_covered, 1);
    assert!(read.ratio.is_some_and(|ratio| (ratio - 0.75).abs() < 1e-12));
}

#[test]
fn coverage_registry_empty_is_zero_not_undefined() {
    let journeys = [JourneyRequirements::new(1, &[10])];
    let read = coverage_ratio(&journeys, &[]);
    assert_eq!(read.required, 1);
    assert_eq!(read.covered, 0);
    assert!(read.ratio.is_some_and(|ratio| ratio.abs() < f64::EPSILON));
}

#[test]
fn window_reads_bridge_violation_buckets() {
    let samples = [
        Sample::new(0, 10.0),
        Sample::new(1, 100.0),
        Sample::new(100, 5.0),
    ];
    let reads = window_reads(&samples, BucketSpan::new(100), 50.0);
    assert_eq!(reads.len(), 2);
    assert_eq!(
        reads
            .first()
            .map(|read| (read.start_ns, read.end_ns, read.total, read.bad)),
        Some((0, 100, 2, 1)),
    );
    assert_eq!(
        reads
            .get(1)
            .map(|read| (read.start_ns, read.end_ns, read.total, read.bad)),
        Some((100, 200, 1, 0)),
    );
}

#[test]
fn window_bad_saturates_at_total() {
    let window = WindowRead::new(0, 10, 3, 9);
    assert_eq!(window.bad, 3);
    assert_eq!(window.good(), 0);
    assert_eq!(window.span_ns(), 10);
    assert_eq!(window.bad_fraction(), Some(1.0));
    assert_eq!(WindowRead::new(0, 0, 0, 0).bad_fraction(), None);
}

#[test]
fn ledger_telescopes_windows() {
    let slo = Slo::new(0.999);
    let mut ledger = BudgetLedger::new(slo);
    assert_eq!(ledger.windows(), 0);
    ledger.record(WindowRead::new(0, 60, 1_000, 1));
    ledger.record(WindowRead::new(60, 120, 1_000, 2));
    let read = ledger.read();
    assert_eq!(read.total, 2_000);
    assert_eq!(read.bad, 3);
    assert_eq!(read.consumed_bad, 3);
    assert_eq!(ledger.windows(), 2);
}

#[test]
fn burn_acceleration_is_per_second() {
    let slo = Slo::new(0.99);
    let first = burn_read(WindowRead::new(0, 1_000_000_000, 1_000, 5), slo);
    let second = burn_read(
        WindowRead::new(1_000_000_000, 2_000_000_000, 1_000, 15),
        slo,
    );
    let acceleration = burn_acceleration(&first, &second);
    assert!(acceleration.is_some_and(|value| (value - 1.0).abs() < 1e-9));
    assert_eq!(
        burn_acceleration(&second, &first),
        None,
        "backwards is undefined"
    );
    let same_start = burn_read(WindowRead::new(0, 1_000_000_000, 1_000, 15), slo);
    assert_eq!(
        burn_acceleration(&first, &same_start),
        None,
        "zero dt is undefined"
    );
    assert_eq!(burn_accelerations(&[first, second]), vec![acceleration]);
}
