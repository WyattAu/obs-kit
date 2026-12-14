//! Differential test against the forever-oracle (MS-9): every read is
//! compared with the naive reference on arbitrary records, marks, curves,
//! variability parameters, and demand records.
//!
//! Integer fields and flags compare exactly; `f64` fields compare within a
//! relative tolerance because the oracle deliberately takes a different
//! arithmetic path.

#![cfg(not(target_family = "wasm"))]

mod common;

use common::{
    approx_opt, curve_pair_strategy, demand_strategy, kingman_strategy, queue_sample_strategy,
    queue_samples_strategy, responses_strategy, ttfb_marks_strategy,
};
use obs_queue::{
    coo_corrected, kingman_vut, min_plus_delay_bound, oracle, queue_aggregate, queue_read,
    ttfb_read,
};
use proptest::prelude::*;

proptest! {
    #[test]
    fn differential_queue_read(sample in queue_sample_strategy()) {
        let actual = queue_read(sample);
        let expected = oracle::queue_read(sample);
        prop_assert_eq!(actual.id, expected.id);
        prop_assert_eq!(actual.queue_wait_ns, expected.queue_wait_ns);
        prop_assert_eq!(actual.service_time_ns, expected.service_time_ns);
        prop_assert_eq!(actual.total_ns, expected.total_ns);
        prop_assert_eq!(actual.split, expected.split);
        prop_assert_eq!(actual.regressed, expected.regressed);
    }

    #[test]
    fn differential_queue_aggregate(samples in queue_samples_strategy()) {
        prop_assert_eq!(queue_aggregate(&samples), oracle::queue_aggregate(&samples));
    }

    #[test]
    fn differential_ttfb_read(marks in ttfb_marks_strategy()) {
        prop_assert_eq!(ttfb_read(marks), oracle::ttfb_read(marks));
    }

    #[test]
    fn differential_kingman_vut((rho, ca2, cs2, ts) in kingman_strategy()) {
        prop_assert!(approx_opt(
            kingman_vut(rho, ca2, cs2, ts),
            oracle::kingman_vut(rho, ca2, cs2, ts),
        ));
    }

    #[test]
    fn differential_min_plus((arrival, service) in curve_pair_strategy()) {
        prop_assert!(approx_opt(
            min_plus_delay_bound(&arrival, &service),
            oracle::min_plus_delay_bound(&arrival, &service),
        ));
    }

    #[test]
    fn differential_coo(demand in demand_strategy(), responses in responses_strategy()) {
        prop_assert_eq!(
            coo_corrected(&demand, &responses),
            oracle::coo_corrected(&demand, &responses),
        );
    }
}
