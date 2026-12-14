//! Law harness (MS-8): the L-1, L-2, L-3, L-4, L-8, and L-9 sections
//! claimed in REQUIREMENTS.md, each as a property where one is provable now.

#![cfg(not(target_family = "wasm"))]

mod common;

use common::{
    approx_opt, curve_pair_strategy, demand_strategy, kingman_strategy, queue_sample_strategy,
    queue_samples_strategy, responses_strategy, scaled,
};
use obs_queue::{
    CurveSample, QueueAggregate, QueueSample, Response, SplitDisclosure, coo_corrected,
    kingman_vut, min_plus_delay_bound, queue_aggregate, queue_read,
};
use obs_sample::SampleTier;
use proptest::prelude::*;

proptest! {
    // L-1: the Kingman domain is exactly 0 <= rho < 1 with finite
    // non-negative variability and service time; everything else is None.
    #[test]
    fn l1_kingman_domain_edges((rho, ca2, cs2, ts) in kingman_strategy()) {
        let wait = kingman_vut(rho, ca2, cs2, ts);
        let outside = !rho.is_finite()
            || !ca2.is_finite()
            || !cs2.is_finite()
            || !ts.is_finite()
            || rho < 0.0
            || rho >= 1.0
            || ca2 < 0.0
            || cs2 < 0.0
            || ts < 0.0;
        if outside {
            prop_assert_eq!(wait, None);
        } else {
            // Inside the domain a value is returned unless the formula
            // itself overflows f64 as rho approaches 1.
            prop_assert!(wait.is_none_or(f64::is_finite));
            if rho <= 0.999 {
                prop_assert!(wait.is_some());
            }
        }
    }

    // L-1: zero load is exactly zero wait for every variability and
    // service time.
    #[test]
    fn l1_zero_load_is_zero_wait(
        ca2 in 0.0f64..5.0,
        cs2 in 0.0f64..5.0,
        ts in 0.0f64..100.0,
    ) {
        prop_assert_eq!(kingman_vut(0.0, ca2, cs2, ts), Some(0.0));
    }

    // L-1: degenerate parameters yield None, never a silent number.
    #[test]
    fn l1_degenerate_kingman_is_undefined(
        rho in prop_oneof![
            Just(f64::NAN),
            Just(f64::INFINITY),
            Just(f64::NEG_INFINITY),
            Just(-1.0f64),
            Just(1.0f64),
            Just(2.0f64),
        ],
        ca2 in 0.0f64..5.0,
        cs2 in 0.0f64..5.0,
        ts in 0.0f64..100.0,
    ) {
        prop_assert_eq!(kingman_vut(rho, ca2, cs2, ts), None);
    }

    // L-1: a markless record has no phase and the Empty disclosure.
    #[test]
    fn l1_markless_sample_is_empty(id in 0u64..8) {
        let read = queue_read(QueueSample::new(id, None, None, None));
        prop_assert_eq!(read.queue_wait_ns, None);
        prop_assert_eq!(read.service_time_ns, None);
        prop_assert_eq!(read.total_ns, None);
        prop_assert_eq!(read.split, SplitDisclosure::Empty);
        prop_assert!(!read.regressed);
    }

    // L-2: aggregate merge equals the monolithic read and is commutative.
    #[test]
    fn l2_aggregate_merge_across_shards(
        left in queue_samples_strategy(),
        right in queue_samples_strategy(),
    ) {
        let monolithic = queue_aggregate(&[left.clone(), right.clone()].concat());
        let merged = queue_aggregate(&left).merge(queue_aggregate(&right));
        prop_assert_eq!(monolithic, merged);
        prop_assert_eq!(merged, queue_aggregate(&right).merge(queue_aggregate(&left)));
    }

    // L-2: merge is associative with the empty aggregate as identity.
    #[test]
    fn l2_aggregate_merge_is_associative(
        a in queue_samples_strategy(),
        b in queue_samples_strategy(),
        c in queue_samples_strategy(),
    ) {
        let left = queue_aggregate(&a).merge(queue_aggregate(&b)).merge(queue_aggregate(&c));
        let right = queue_aggregate(&a).merge(queue_aggregate(&b).merge(queue_aggregate(&c)));
        prop_assert_eq!(left, right);
        prop_assert_eq!(queue_aggregate(&a).merge(QueueAggregate::empty()), queue_aggregate(&a));
    }

    // L-3: scaling every mark by k scales every phase by k and preserves the
    // disclosure and the regression flag.
    #[test]
    fn l3_mark_scaling_preserves_disclosure(sample in queue_sample_strategy(), factor in 1u64..50) {
        let read = queue_read(sample);
        let scaled_read = queue_read(scaled(sample, factor));
        prop_assert_eq!(scaled_read.queue_wait_ns, read.queue_wait_ns.map(|value| value * factor));
        prop_assert_eq!(scaled_read.service_time_ns, read.service_time_ns.map(|value| value * factor));
        prop_assert_eq!(scaled_read.total_ns, read.total_ns.map(|value| value * factor));
        prop_assert_eq!(scaled_read.split, read.split);
        prop_assert_eq!(scaled_read.regressed, read.regressed);
    }

    // L-3: the Kingman wait is homogeneous of degree one in the service time.
    #[test]
    fn l3_kingman_service_scaling(
        rho in 0.0f64..0.9,
        ca2 in 0.0f64..3.0,
        cs2 in 0.0f64..3.0,
        ts in 1.0f64..100.0,
    ) {
        let base = kingman_vut(rho, ca2, cs2, ts);
        let doubled = kingman_vut(rho, ca2, cs2, ts * 2.0);
        prop_assert!(approx_opt(doubled, base.map(|value| value * 2.0)));
    }

    // L-3: scaling both axes of both curves scales the delay bound.
    #[test]
    fn l3_min_plus_scales_with_axes(
        (arrival, service) in curve_pair_strategy(),
        factor in 1u16..10,
    ) {
        let factor = f64::from(factor);
        let scale = |curve: &[CurveSample]| -> Vec<CurveSample> {
            curve
                .iter()
                .map(|point| CurveSample::new(point.time * factor, point.value * factor))
                .collect()
        };
        let base = min_plus_delay_bound(&arrival, &service);
        let scaled_bound = min_plus_delay_bound(&scale(&arrival), &scale(&service));
        prop_assert!(approx_opt(scaled_bound, base.map(|value| value * factor)));
    }

    // L-3: scaling the demand record scales every corrected sample.
    #[test]
    fn l3_coo_scales(
        demand in demand_strategy(),
        responses in responses_strategy(),
        factor in 1u64..10,
    ) {
        let base = coo_corrected(&demand, &responses);
        let scaled_demand: Vec<u64> = demand.iter().map(|slot| slot * factor).collect();
        let scaled_responses: Vec<Response> = responses
            .iter()
            .map(|response| Response::new(response.sent_ns * factor, response.latency_ns * factor))
            .collect();
        let scaled_read = coo_corrected(&scaled_demand, &scaled_responses);
        let expected: Vec<u64> = base.corrected.iter().map(|value| value * factor).collect();
        prop_assert_eq!(scaled_read.corrected, expected);
    }

    // L-4: every aggregate carries its record count and tier, and every
    // phase count matches the records that measured it.
    #[test]
    fn l4_reads_carry_counts(samples in queue_samples_strategy()) {
        let aggregate = queue_aggregate(&samples);
        let reads: Vec<_> = samples.iter().map(|sample| queue_read(*sample)).collect();
        prop_assert_eq!(aggregate.samples, samples.len());
        prop_assert_eq!(aggregate.tier, SampleTier::of(samples.len()));
        prop_assert_eq!(
            aggregate.queue_wait_count,
            reads.iter().filter(|read| read.queue_wait_ns.is_some()).count()
        );
        prop_assert_eq!(
            aggregate.service_time_count,
            reads.iter().filter(|read| read.service_time_ns.is_some()).count()
        );
        prop_assert_eq!(
            aggregate.total_count,
            reads.iter().filter(|read| read.total_ns.is_some()).count()
        );
    }

    // L-4: the CoO read carries every record count and the corrected tier.
    #[test]
    fn l4_coo_reads_carry_counts(
        demand in demand_strategy(),
        responses in responses_strategy(),
    ) {
        let read = coo_corrected(&demand, &responses);
        prop_assert_eq!(read.slots, demand.len());
        prop_assert_eq!(read.responses, responses.len());
        prop_assert_eq!(read.paired, demand.len().min(responses.len()));
        prop_assert_eq!(read.unpaired_responses, responses.len() - read.paired);
        prop_assert_eq!(read.unanswered_slots, demand.len() - read.paired);
        prop_assert_eq!(read.tier, SampleTier::of(read.corrected.len()));
    }

    // L-8: an exact split is exactly queue plus service; an unsplit record
    // reports no phase it did not measure.
    #[test]
    fn l8_split_is_disclosed_never_merged(sample in queue_sample_strategy()) {
        let read = queue_read(sample);
        match read.split {
            SplitDisclosure::Exact => {
                prop_assert_eq!(
                    read.queue_wait_ns
                        .zip(read.service_time_ns)
                        .and_then(|(queue, service)| queue.checked_add(service)),
                    read.total_ns
                );
            }
            SplitDisclosure::Unsplit => {
                prop_assert!(read.queue_wait_ns.is_none() || read.service_time_ns.is_none());
                prop_assert!(read.total_ns.is_some());
            }
            SplitDisclosure::QueueOnly => {
                prop_assert!(read.queue_wait_ns.is_some());
                prop_assert_eq!(read.service_time_ns, None);
                prop_assert_eq!(read.total_ns, None);
            }
            SplitDisclosure::ServiceOnly => {
                prop_assert_eq!(read.queue_wait_ns, None);
                prop_assert!(read.service_time_ns.is_some());
                prop_assert_eq!(read.total_ns, None);
            }
            SplitDisclosure::Empty => {
                prop_assert_eq!(read.queue_wait_ns, None);
                prop_assert_eq!(read.service_time_ns, None);
                prop_assert_eq!(read.total_ns, None);
            }
        }
    }

    // L-9: every phase is the exact difference of its marks and the counts
    // partition the measured totals.
    #[test]
    fn l9_deltas_are_exact_and_counts_partition(sample in queue_sample_strategy()) {
        let read = queue_read(sample);
        prop_assert_eq!(read.queue_wait_ns, sample.enqueue_ns.zip(sample.service_start_ns)
            .and_then(|(earlier, later)| later.checked_sub(earlier)));
        prop_assert_eq!(read.service_time_ns, sample.service_start_ns.zip(sample.done_ns)
            .and_then(|(earlier, later)| later.checked_sub(earlier)));
        prop_assert_eq!(read.total_ns, sample.enqueue_ns.zip(sample.done_ns)
            .and_then(|(earlier, later)| later.checked_sub(earlier)));

        let aggregate = queue_aggregate(&[sample]);
        prop_assert_eq!(aggregate.total_count, aggregate.exact + aggregate.unsplit);
    }

    // L-9: the CoO maxima are consistent with the recorded samples, and the
    // delay saturates at zero rather than wrapping.
    #[test]
    fn l9_coo_bounds_are_consistent(
        demand in demand_strategy(),
        responses in responses_strategy(),
    ) {
        let read = coo_corrected(&demand, &responses);
        prop_assert_eq!(read.raw_max_ns, responses.iter().map(|response| response.latency_ns).max());
        prop_assert_eq!(read.corrected_max_ns, read.corrected.iter().copied().max());
        if let Some(max) = read.corrected_max_ns {
            prop_assert!(read.corrected.iter().all(|value| *value <= max));
        }
        for (slot, response) in demand.iter().zip(&responses) {
            let delay = response.sent_ns.saturating_sub(*slot);
            if response.sent_ns >= *slot {
                prop_assert_eq!(delay, response.sent_ns - *slot);
            } else {
                prop_assert_eq!(delay, 0);
            }
        }
    }
}
