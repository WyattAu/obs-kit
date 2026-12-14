//! Concrete semantics: the queue/service split, TTFB/TTLB ordering, the
//! Kingman domain edges, min-plus bounds on constructed curves, and the
//! coordinated-omission correction.

mod common;

use common::approx_eq;
use obs_queue::{
    CurveSample, QueueSample, Response, SplitDisclosure, TtfbMarks, coo_corrected, kingman_vut,
    min_plus_delay_bound, queue_aggregate, queue_read, ttfb_read,
};
use obs_sample::SampleTier;

#[test]
fn split_arithmetic_sums_to_total() {
    let read = queue_read(QueueSample::complete(1, 100, 150, 400));
    assert_eq!(read.queue_wait_ns, Some(50));
    assert_eq!(read.service_time_ns, Some(250));
    assert_eq!(read.total_ns, Some(300));
    assert_eq!(read.split, SplitDisclosure::Exact);
    assert_eq!(
        read.queue_wait_ns.unwrap_or(0) + read.service_time_ns.unwrap_or(0),
        300
    );
}

#[test]
fn done_without_start_is_unsplit_never_imputed() {
    let read = queue_read(QueueSample::new(7, Some(10), None, Some(50)));
    assert_eq!(read.total_ns, Some(40));
    assert_eq!(read.queue_wait_ns, None);
    assert_eq!(read.service_time_ns, None);
    assert_eq!(read.split, SplitDisclosure::Unsplit);
    assert!(!read.regressed);

    let aggregate = queue_aggregate(&[
        QueueSample::new(7, Some(10), None, Some(50)),
        QueueSample::complete(8, 0, 10, 30),
    ]);
    assert_eq!(aggregate.samples, 2);
    assert_eq!(aggregate.exact, 1);
    assert_eq!(aggregate.unsplit, 1);
    assert_eq!(aggregate.total_count, 2);
    assert_eq!(aggregate.queue_wait_count, 1);
    assert_eq!(aggregate.mean_queue_wait_ns(), Some(10.0));
    assert_eq!(aggregate.mean_service_time_ns(), Some(20.0));
}

#[test]
fn regressed_marks_yield_no_negative_duration() {
    let read = queue_read(QueueSample::new(3, Some(10), Some(100), Some(50)));
    assert_eq!(read.service_time_ns, None);
    assert_eq!(read.total_ns, Some(40));
    assert_eq!(read.split, SplitDisclosure::Unsplit);
    assert!(read.regressed);
}

#[test]
fn single_mark_pairs_are_disclosed() {
    let queue_only = queue_read(QueueSample::new(1, Some(5), Some(25), None));
    assert_eq!(queue_only.queue_wait_ns, Some(20));
    assert_eq!(queue_only.split, SplitDisclosure::QueueOnly);

    let service_only = queue_read(QueueSample::new(2, None, Some(25), Some(45)));
    assert_eq!(service_only.service_time_ns, Some(20));
    assert_eq!(service_only.split, SplitDisclosure::ServiceOnly);

    let lone_done = queue_read(QueueSample::new(3, None, None, Some(45)));
    assert_eq!(lone_done.split, SplitDisclosure::Empty);
}

#[test]
fn empty_aggregate_is_defined() {
    let aggregate = queue_aggregate(&[]);
    assert_eq!(aggregate.samples, 0);
    assert_eq!(aggregate.tier, SampleTier::UnderSampled);
    assert_eq!(aggregate.queue_wait_ns, None);
    assert_eq!(aggregate.mean_queue_wait_ns(), None);
    assert_eq!(aggregate.mean_service_time_ns(), None);
}

#[test]
fn ttfb_precedes_ttlb_when_ordered() {
    let read = ttfb_read(TtfbMarks {
        start_ns: 100,
        first_byte_ns: Some(130),
        last_byte_ns: Some(180),
    });
    assert!(read.ordered);
    assert_eq!(read.ttfb_ns, Some(30));
    assert_eq!(read.ttlb_ns, Some(80));
    assert!(read.ttfb_ns.unwrap_or(u64::MAX) <= read.ttlb_ns.unwrap_or(0));
}

#[test]
fn unordered_byte_marks_are_disclosed() {
    let read = ttfb_read(TtfbMarks {
        start_ns: 100,
        first_byte_ns: Some(180),
        last_byte_ns: Some(130),
    });
    assert!(!read.ordered);
    assert_eq!(read.ttfb_ns, Some(80));
    assert_eq!(read.ttlb_ns, Some(30));

    let regressed = ttfb_read(TtfbMarks {
        start_ns: 100,
        first_byte_ns: Some(80),
        last_byte_ns: None,
    });
    assert!(!regressed.ordered);
    assert_eq!(regressed.ttfb_ns, None);
}

#[test]
fn kingman_mm1_is_exact_and_domain_edges_are_none() {
    // M/M/1: ca2 = cs2 = 1, Ts = 10, rho = 0.5 -> Wq = 10.
    assert!(approx_eq(
        kingman_vut(0.5, 1.0, 1.0, 10.0).unwrap_or(-1.0),
        10.0
    ));
    // Zero load: no wait, for any variability.
    assert_eq!(kingman_vut(0.0, 4.0, 2.0, 10.0), Some(0.0));
    // Exactly at and beyond capacity: no stationary queue.
    assert_eq!(kingman_vut(1.0, 1.0, 1.0, 10.0), None);
    assert_eq!(kingman_vut(1.5, 1.0, 1.0, 10.0), None);
    // Negative load, negative variability, negative service time.
    assert_eq!(kingman_vut(-0.1, 1.0, 1.0, 10.0), None);
    assert_eq!(kingman_vut(0.5, -1.0, 1.0, 10.0), None);
    assert_eq!(kingman_vut(0.5, 1.0, 1.0, -10.0), None);
    // Non-finite inputs.
    assert_eq!(kingman_vut(f64::NAN, 1.0, 1.0, 10.0), None);
    assert_eq!(kingman_vut(0.5, f64::INFINITY, 1.0, 10.0), None);
    assert_eq!(kingman_vut(0.5, 1.0, 1.0, f64::INFINITY), None);
}

#[test]
fn min_plus_bound_is_analytic_on_a_constructed_case() {
    // alpha(t) = 3 + 0.5t, beta(t) = 2t sampled exactly:
    // tau(t) = (3 + 0.5t - 2t) / 2 = 1.5 - 0.75t, maximal at t = 0 -> 1.5.
    let arrival = vec![
        CurveSample::new(0.0, 3.0),
        CurveSample::new(2.0, 4.0),
        CurveSample::new(6.0, 6.0),
        CurveSample::new(10.0, 8.0),
    ];
    let service = vec![
        CurveSample::new(0.0, 0.0),
        CurveSample::new(5.0, 10.0),
        CurveSample::new(10.0, 20.0),
    ];
    let bound = min_plus_delay_bound(&arrival, &service);
    assert!(bound.is_some_and(|bound| approx_eq(bound, 1.5)));
}

#[test]
fn min_plus_has_no_bound_under_overload() {
    // Arrival rate 3 exceeds service rate 2: the supremum is unbounded.
    let arrival = vec![CurveSample::new(0.0, 5.0), CurveSample::new(10.0, 35.0)];
    let service = vec![CurveSample::new(0.0, 0.0), CurveSample::new(10.0, 20.0)];
    assert_eq!(min_plus_delay_bound(&arrival, &service), None);
}

#[test]
fn min_plus_empty_or_invalid_curves_have_no_bound() {
    let service = vec![CurveSample::new(0.0, 0.0), CurveSample::new(10.0, 20.0)];
    assert_eq!(min_plus_delay_bound(&[], &[]), None);
    assert_eq!(min_plus_delay_bound(&[], &service), None);
    assert_eq!(
        min_plus_delay_bound(&[CurveSample::new(0.0, 1.0)], &[]),
        None
    );
    // Regressed value: not a cumulative curve.
    let regressed = vec![CurveSample::new(0.0, 5.0), CurveSample::new(1.0, 3.0)];
    assert_eq!(min_plus_delay_bound(&regressed, &service), None);
    // Duplicate time: not a function of time.
    let duplicate = vec![CurveSample::new(1.0, 1.0), CurveSample::new(1.0, 2.0)];
    assert_eq!(min_plus_delay_bound(&duplicate, &service), None);
    // Arrival beyond the sampled service axis: no sampled evidence.
    let late = vec![CurveSample::new(20.0, 1.0)];
    assert_eq!(min_plus_delay_bound(&late, &service), None);
}

#[test]
fn coo_correction_folds_stall_into_latency() {
    // Intended every 10 units; a 180-unit stall delays the third probe to
    // 200 (60 measured latency, done at 260) and the two after it to 260
    // and 270.
    let demand = [0u64, 10, 20, 30, 40];
    let responses = [
        Response::new(0, 5),
        Response::new(10, 5),
        Response::new(200, 60),
        Response::new(260, 5),
        Response::new(270, 5),
    ];
    let read = coo_corrected(&demand, &responses);
    assert_eq!(read.paired, 5);
    assert_eq!(read.raw_max_ns, Some(60));
    // 60 + (200 - 20) = 240; the Tene fill then adds 230, 220, ..., 10.
    assert_eq!(read.corrected_max_ns, Some(240));
    assert!(read.corrected_max_ns > read.raw_max_ns);
    assert!(read.corrected.contains(&240));
    // Heads 5, 5, 240, 235, 235; fills 23 (for 240) + 22 + 22 (for 235).
    assert_eq!(read.corrected.len(), 5 + 23 + 22 + 22);
    assert!(read.corrected.iter().all(|value| *value <= 240));
}

#[test]
fn coo_regressed_send_never_underflows() {
    let read = coo_corrected(&[100u64], &[Response::new(50, 7)]);
    assert_eq!(read.corrected, vec![7]);
    assert_eq!(read.corrected_max_ns, Some(7));
}

#[test]
fn coo_counts_unpaired_work_without_imputing() {
    let unanswered = coo_corrected(&[0u64, 10, 20], &[Response::new(0, 5)]);
    assert_eq!(unanswered.paired, 1);
    assert_eq!(unanswered.unanswered_slots, 2);
    assert_eq!(unanswered.unpaired_responses, 0);

    let unpaired = coo_corrected(&[0u64], &[Response::new(0, 5), Response::new(10, 5)]);
    assert_eq!(unpaired.paired, 1);
    assert_eq!(unpaired.unpaired_responses, 1);
    assert_eq!(unpaired.unanswered_slots, 0);
}

#[test]
fn coo_empty_record_is_defined() {
    let read = coo_corrected(&[], &[]);
    assert_eq!(read.corrected.len(), 0);
    assert_eq!(read.raw_max_ns, None);
    assert_eq!(read.corrected_max_ns, None);
    assert_eq!(read.tier, SampleTier::UnderSampled);
}
