//! Differential test against the forever-oracle (MS-9): every operation on
//! the real ring is compared with the naive `Vec` reference after every
//! push, for several capacities.

#![cfg(not(target_family = "wasm"))]

mod common;

use common::{assert_samples_eq, delta_bits, read_bits, sample_bits, sample_strategy};
use obs_sample::{Sample, SampleRing, oracle::OracleRing};
use proptest::prelude::*;

fn check_ring<const N: usize>(samples: &[Sample], q: f64, lo: u64, hi: u64) {
    let mut ring = SampleRing::<N>::new();
    let mut reference = OracleRing::new(N);
    for sample in samples {
        assert_eq!(
            ring.push(*sample).map(|evicted| sample_bits(&evicted)),
            reference.push(*sample).map(|evicted| sample_bits(&evicted))
        );
        assert_eq!(ring.len(), reference.len());
        assert_eq!(ring.is_empty(), reference.is_empty());
        assert_eq!(
            ring.last().map(sample_bits),
            reference.last().map(sample_bits)
        );
        let actual: Vec<Sample> = ring.iter().copied().collect();
        let expected: Vec<Sample> = reference.iter().copied().collect();
        assert_samples_eq(&actual, &expected);
    }
    let actual_window: Vec<Sample> = ring.window(lo..=hi).copied().collect();
    let expected_window: Vec<Sample> = reference.window(lo..=hi).copied().collect();
    assert_samples_eq(&actual_window, &expected_window);
    let actual_latest: Vec<Sample> = ring.latest(3).copied().collect();
    let expected_latest: Vec<Sample> = reference.latest(3).copied().collect();
    assert_samples_eq(&actual_latest, &expected_latest);
    assert_eq!(
        read_bits(&ring.quantile(q)),
        read_bits(&reference.quantile(q))
    );
    assert_eq!(read_bits(&ring.mean()), read_bits(&reference.mean()));
    let actual_deltas: Vec<_> = ring.counter_deltas().map(|d| delta_bits(&d)).collect();
    let expected_deltas: Vec<_> = reference.counter_deltas().iter().map(delta_bits).collect();
    assert_eq!(actual_deltas, expected_deltas);
}

proptest! {
    #[test]
    fn differential_zero_capacity(
        samples in prop::collection::vec(sample_strategy(), 0..32),
        q in 0.0f64..=1.0,
        lo in any::<u64>(),
        hi in any::<u64>(),
    ) {
        check_ring::<0>(&samples, q, lo, hi);
    }

    #[test]
    fn differential_capacity_one(
        samples in prop::collection::vec(sample_strategy(), 0..32),
        q in 0.0f64..=1.0,
        lo in any::<u64>(),
        hi in any::<u64>(),
    ) {
        check_ring::<1>(&samples, q, lo, hi);
    }

    #[test]
    fn differential_capacity_two(
        samples in prop::collection::vec(sample_strategy(), 0..32),
        q in 0.0f64..=1.0,
        lo in any::<u64>(),
        hi in any::<u64>(),
    ) {
        check_ring::<2>(&samples, q, lo, hi);
    }

    #[test]
    fn differential_capacity_seven(
        samples in prop::collection::vec(sample_strategy(), 0..64),
        q in 0.0f64..=1.0,
        lo in any::<u64>(),
        hi in any::<u64>(),
    ) {
        check_ring::<7>(&samples, q, lo, hi);
    }
}
