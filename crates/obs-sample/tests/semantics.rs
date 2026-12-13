//! Concrete semantics: ring overwrite, window bounds, rank reads, counter
//! resets, merge tie order, sampling declaration.

use obs_sample::{CounterDelta, Sample, SampleRing, SampleTier, SamplingDecl, merge_sorted};

#[test]
fn ring_overwrites_oldest_and_preserves_order() {
    let mut ring = SampleRing::<3>::new();
    assert_eq!(ring.push(Sample::new(10, 1.0)), None);
    assert_eq!(ring.push(Sample::new(20, 2.0)), None);
    assert_eq!(ring.push(Sample::new(30, 3.0)), None);
    assert!(ring.is_full());
    assert_eq!(ring.push(Sample::new(40, 4.0)), Some(Sample::new(10, 1.0)));
    let kept: Vec<Sample> = ring.iter().copied().collect();
    assert_eq!(
        kept,
        vec![
            Sample::new(20, 2.0),
            Sample::new(30, 3.0),
            Sample::new(40, 4.0),
        ]
    );
    assert_eq!(ring.last(), Some(&Sample::new(40, 4.0)));
}

#[test]
fn zero_capacity_bounces_every_sample() {
    let mut ring = SampleRing::<0>::new();
    let sample = Sample::new(1, 1.0);
    assert_eq!(ring.push(sample), Some(sample));
    assert!(ring.is_empty());
    assert!(ring.is_full());
    assert_eq!(ring.len(), 0);
    assert_eq!(ring.capacity(), 0);
}

#[test]
fn window_is_inclusive_and_empty_when_inverted() {
    let mut ring = SampleRing::<4>::new();
    for (ns, value) in [(10, 1.0), (20, 2.0), (30, 3.0)] {
        ring.push(Sample::new(ns, value));
    }
    let hits: Vec<u64> = ring.window(10..=20).map(Sample::ns).collect();
    assert_eq!(hits, vec![10, 20]);
    assert_eq!(ring.window(11..=19).count(), 0);
    let (inverted_lo, inverted_hi) = (30, 10);
    assert_eq!(ring.window(inverted_lo..=inverted_hi).count(), 0);
    assert_eq!(ring.window(0..=u64::MAX).count(), 3);
}

#[test]
fn quantile_uses_nearest_rank() {
    let mut ring = SampleRing::<5>::new();
    for value in [10.0, 20.0, 30.0, 40.0] {
        ring.push(Sample::new(0, value));
    }
    assert_eq!(ring.quantile(0.0).value, Some(10.0));
    assert_eq!(ring.quantile(0.5).value, Some(20.0));
    assert_eq!(ring.quantile(0.51).value, Some(30.0));
    assert_eq!(ring.quantile(1.0).value, Some(40.0));
    assert_eq!(ring.quantile(1.1).value, None);
    assert_eq!(ring.quantile(-0.1).value, None);
    assert_eq!(ring.quantile(f64::NAN).value, None);
    let read = ring.quantile(0.5);
    assert_eq!(read.count, 4);
    assert_eq!(read.tier, SampleTier::UnderSampled);
}

#[test]
fn quantile_excludes_nan_from_value_and_count() {
    let mut ring = SampleRing::<4>::new();
    ring.push(Sample::new(1, 1.0));
    ring.push(Sample::new(2, f64::NAN));
    ring.push(Sample::new(3, 3.0));
    let read = ring.quantile(0.5);
    assert_eq!(read.count, 2);
    assert_eq!(read.value, Some(1.0));
    let mean = ring.mean();
    assert_eq!(mean.count, 2);
    assert_eq!(mean.value, Some(2.0));
}

#[test]
fn mean_is_none_on_empty_ring() {
    let ring = SampleRing::<2>::new();
    let read = ring.mean();
    assert_eq!(read.value, None);
    assert_eq!(read.count, 0);
    assert_eq!(read.tier, SampleTier::UnderSampled);
}

#[test]
fn disclosure_tier_tracks_the_floor() {
    assert_eq!(SampleTier::of(0), SampleTier::UnderSampled);
    assert_eq!(
        SampleTier::of(obs_sample::DISCLOSURE_MIN_SAMPLES - 1),
        SampleTier::UnderSampled
    );
    assert_eq!(
        SampleTier::of(obs_sample::DISCLOSURE_MIN_SAMPLES),
        SampleTier::Disclosed
    );
    assert!(SampleTier::Disclosed.is_disclosed());
}

#[test]
fn counter_delta_flags_resets() {
    let mut ring = SampleRing::<4>::new();
    for (ns, value) in [(1, 5.0), (2, 7.0), (3, 3.0), (4, 4.0)] {
        ring.push(Sample::new(ns, value));
    }
    let deltas: Vec<CounterDelta> = ring.counter_deltas().collect();
    assert_eq!(
        deltas,
        vec![
            CounterDelta {
                ns: 2,
                delta: 2.0,
                reset: false,
            },
            CounterDelta {
                ns: 3,
                delta: 3.0,
                reset: true,
            },
            CounterDelta {
                ns: 4,
                delta: 1.0,
                reset: false,
            },
        ]
    );
}

#[test]
fn merge_keeps_left_slice_first_on_equal_timestamps() {
    let a = [Sample::new(1, 10.0), Sample::new(3, 30.0)];
    let b = [Sample::new(1, 11.0), Sample::new(2, 20.0)];
    let merged: Vec<Sample> = merge_sorted(&a, &b).copied().collect();
    assert_eq!(
        merged,
        vec![
            Sample::new(1, 10.0),
            Sample::new(1, 11.0),
            Sample::new(2, 20.0),
            Sample::new(3, 30.0),
        ]
    );
}

#[test]
fn sampling_declaration_bounds_observability() {
    let decl = SamplingDecl::new(100);
    assert_eq!(decl.period_ns(), 100);
    assert_eq!(decl.min_observable_period_ns(), 200);
    assert!(decl.aliases(199));
    assert!(!decl.aliases(200));
    assert!(!decl.aliases(1_000));
    let continuous = SamplingDecl::new(0);
    assert!(!continuous.aliases(1));
}

#[test]
fn labels_and_sessions_round_trip() {
    let sample = Sample::new(7, 1.5).with_label(9).with_session(11);
    assert_eq!(sample.ns(), 7);
    assert_eq!(sample.value(), 1.5);
    assert_eq!(sample.label(), Some(9));
    assert_eq!(sample.session(), Some(11));
    let bare = Sample::new(8, 2.5);
    assert_eq!(bare.label(), None);
    assert_eq!(bare.session(), None);
}
