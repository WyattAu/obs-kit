//! Law harness (MS-8): the L-1..L-19 sections claimed in REQUIREMENTS.md,
//! each as a property where one is provable now.

#![cfg(not(target_family = "wasm"))]

mod common;

use common::{
    assert_samples_eq, counter_sample_strategy, finite_sample_strategy, sample_bits,
    sample_strategy, sorted_samples,
};
use obs_sample::{
    CounterDelta, Sample, SampleRing, SampleTier, SamplingDecl, merge_sorted, oracle,
};
use proptest::prelude::*;

const N: usize = 7;

fn ring_from(samples: &[Sample]) -> SampleRing<N> {
    let mut ring = SampleRing::new();
    for sample in samples {
        ring.push(*sample);
    }
    ring
}

proptest! {
    // L-1: zero denominator resilience.
    #[test]
    fn l1_empty_reads_are_defined(q in 0.0f64..=1.0) {
        let ring = SampleRing::<N>::new();
        let quantile = ring.quantile(q);
        prop_assert_eq!(quantile.value, None);
        prop_assert_eq!(quantile.count, 0);
        let mean = ring.mean();
        prop_assert_eq!(mean.value, None);
        prop_assert_eq!(mean.count, 0);
    }

    // L-1: a non-empty quantile read over a valid q always has a value.
    // Finite samples only: an all-NaN window is legitimately empty after
    // NaN exclusion (covered by the L-4 properties), and this property is
    // about the non-empty case.
    #[test]
    fn l1_nonempty_quantile_is_defined(samples in prop::collection::vec(finite_sample_strategy(), 1..64), q in 0.0f64..=1.0) {
        let ring = ring_from(&samples);
        let read = ring.quantile(q);
        prop_assert!(read.count > 0);
        prop_assert!(read.value.is_some());
    }

    // L-2: shard plus merge equals monolithic (the oracle's stable sort).
    #[test]
    fn l2_merge_equals_sorted_union(a in sorted_samples(), b in sorted_samples()) {
        let merged: Vec<Sample> = merge_sorted(&a, &b).copied().collect();
        prop_assert_eq!(merged, oracle::merge_sorted(&a, &b));
    }

    // L-2: filtering a merged stream equals merging filtered shards.
    #[test]
    fn l2_window_commutes_with_merge(
        a in sorted_samples(),
        b in sorted_samples(),
        lo in any::<u64>(),
        hi in any::<u64>(),
    ) {
        let range = lo.min(hi)..=lo.max(hi);
        let merged_filtered: Vec<Sample> = merge_sorted(&a, &b)
            .filter(|sample| range.contains(&sample.ns()))
            .copied()
            .collect();
        let a_filtered: Vec<Sample> = a
            .iter()
            .copied()
            .filter(|sample| range.contains(&sample.ns()))
            .collect();
        let b_filtered: Vec<Sample> = b
            .iter()
            .copied()
            .filter(|sample| range.contains(&sample.ns()))
            .collect();
        let filtered_merged: Vec<Sample> = merge_sorted(&a_filtered, &b_filtered).copied().collect();
        prop_assert_eq!(merged_filtered, filtered_merged);
    }

    // L-3: unit scaling preserves the quantile (positive scale).
    #[test]
    fn l3_value_scaling_commutes_with_quantile(
        samples in prop::collection::vec(finite_sample_strategy(), 0..48),
        q in 0.0f64..=1.0,
        k in 1e-3f64..1e3,
    ) {
        let scaled: Vec<Sample> = samples
            .iter()
            .map(|sample| Sample::new(sample.ns(), sample.value() * k))
            .collect();
        let base = ring_from(&samples).quantile(q).value;
        let scaled_read = ring_from(&scaled).quantile(q).value;
        match (base, scaled_read) {
            (Some(x), Some(y)) => {
                let expected = x * k;
                prop_assert!(
                    (expected - y).abs() <= 1e-9 * (1.0 + y.abs()),
                    "expected {} got {}",
                    expected,
                    y
                );
            }
            (None, None) => {}
            other => prop_assert!(false, "scale invariance mismatch: {:?}", other),
        }
    }

    // L-4: every read carries the sample count and its disclosure tier.
    #[test]
    fn l4_reads_carry_count_and_tier(samples in prop::collection::vec(sample_strategy(), 0..64), q in 0.0f64..=1.0) {
        let ring = ring_from(&samples);
        for read in [ring.quantile(q), ring.mean()] {
            prop_assert_eq!(read.tier, SampleTier::of(read.count));
            prop_assert!(read.count <= ring.len());
            if read.count == 0 {
                prop_assert_eq!(read.value, None);
            }
        }
        let quantile = ring.quantile(q);
        prop_assert_eq!(quantile.value.is_some(), quantile.count > 0);
    }

    // L-9: deltas are non-negative on non-negative counters and resets
    // flag exactly the drops.
    #[test]
    fn l9_counter_deltas_are_non_negative_and_flag_drops(
        samples in prop::collection::vec(counter_sample_strategy(), 0..64),
    ) {
        let ring = ring_from(&samples);
        let deltas: Vec<CounterDelta> = ring.counter_deltas().collect();
        let live: Vec<Sample> = ring.iter().copied().collect();
        prop_assert_eq!(deltas.len(), live.len().saturating_sub(1));
        for delta in &deltas {
            prop_assert!(delta.delta >= 0.0);
            prop_assert!(delta.delta.is_finite());
        }
        let mut expected = Vec::new();
        let mut prev: Option<Sample> = None;
        for sample in &live {
            if let Some(previous) = prev {
                let reset = sample.value() < previous.value();
                expected.push(CounterDelta {
                    ns: sample.ns(),
                    delta: if reset {
                        sample.value()
                    } else {
                        sample.value() - previous.value()
                    },
                    reset,
                });
            }
            prev = Some(*sample);
        }
        prop_assert_eq!(deltas, expected);
        // A non-decreasing counter has no resets and telescopes.
        if live.windows(2).all(|w| match w {
            [a, b] => b.value() >= a.value(),
            _ => false,
        }) {
            prop_assert!(ring.counter_deltas().all(|delta| !delta.reset));
            if let (Some(first), Some(last)) = (live.first(), live.last()) {
                let total: f64 = ring.counter_deltas().map(|delta| delta.delta).sum();
                let span = last.value() - first.value();
                prop_assert!((total - span).abs() <= 1e-6 * (1.0 + span.abs()));
            }
        }
    }

    // L-18: aliasing is downward closed in signal period, and exactly the
    // declared Nyquist bound is observable.
    #[test]
    fn l18_aliasing_is_downward_closed(
        p1 in 0u64..1_000_000,
        p2 in 0u64..1_000_000,
        signal in 1u64..2_000_000,
    ) {
        let (fine, coarse) = if p1 <= p2 {
            (SamplingDecl::new(p1), SamplingDecl::new(p2))
        } else {
            (SamplingDecl::new(p2), SamplingDecl::new(p1))
        };
        prop_assert!(!fine.aliases(signal) || coarse.aliases(signal));
        prop_assert_eq!(fine.aliases(signal), signal < fine.min_observable_period_ns());
        prop_assert!(!fine.aliases(fine.min_observable_period_ns()));
        prop_assert!(coarse.min_observable_period_ns() >= fine.min_observable_period_ns());
    }

    // Window selection: in-bounds subsequence of the ring stream.
    #[test]
    fn window_is_an_in_bounds_subsequence(
        samples in prop::collection::vec(sample_strategy(), 0..64),
        a in any::<u64>(),
        b in any::<u64>(),
    ) {
        let (lo, hi) = (a.min(b), a.max(b));
        let ring = ring_from(&samples);
        let all: Vec<Sample> = ring.iter().copied().collect();
        let windowed: Vec<Sample> = ring.window(lo..=hi).copied().collect();
        let mut cursor = 0;
        for sample in &windowed {
            prop_assert!(sample.ns() >= lo && sample.ns() <= hi);
            match all.iter().skip(cursor).position(|candidate| sample_bits(candidate) == sample_bits(sample)) {
                Some(offset) => cursor += offset + 1,
                None => prop_assert!(false, "window item is not a subsequence element"),
            }
        }
    }

    // Ring retention: the newest N in insertion order.
    #[test]
    fn ring_keeps_the_newest_n(samples in prop::collection::vec(sample_strategy(), 0..64)) {
        let mut ring = SampleRing::<N>::new();
        let mut history = Vec::new();
        for sample in &samples {
            ring.push(*sample);
            history.push(*sample);
        }
        let start = history.len().saturating_sub(N);
        let expected: Vec<Sample> = history.iter().skip(start).copied().collect();
        let expected_len = expected.len();
        let actual: Vec<Sample> = ring.iter().copied().collect();
        assert_samples_eq(&actual, &expected);
        prop_assert_eq!(ring.len(), expected_len);
        prop_assert_eq!(ring.is_full(), history.len() >= N);
    }

    // Ring overwrite: push returns the evicted oldest exactly when full.
    #[test]
    fn eviction_returns_the_oldest(samples in prop::collection::vec(sample_strategy(), 0..64)) {
        let mut ring = SampleRing::<N>::new();
        let mut history: Vec<Sample> = Vec::new();
        for sample in &samples {
            let expected = if history.len() == N {
                Some(history.remove(0))
            } else {
                None
            };
            prop_assert_eq!(
                ring.push(*sample).map(|evicted| sample_bits(&evicted)),
                expected.map(|evicted| sample_bits(&evicted))
            );
            history.push(*sample);
        }
    }

    // Latest: exactly the newest tail.
    #[test]
    fn latest_returns_the_newest_tail(
        samples in prop::collection::vec(sample_strategy(), 0..64),
        n in 0usize..16,
    ) {
        let ring = ring_from(&samples);
        let all: Vec<Sample> = ring.iter().copied().collect();
        let expected: Vec<Sample> = all.iter().skip(all.len().saturating_sub(n)).copied().collect();
        let actual: Vec<Sample> = ring.latest(n).copied().collect();
        assert_samples_eq(&actual, &expected);
    }
}
