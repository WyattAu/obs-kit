//! Concrete semantics: the split arithmetic, the incomplete-span
//! policy, TTFB/TTLB ordering, commit markers, the variance attribution
//! identity, and the bucket bridge.

mod common;

use common::approx_eq;
use obs_journey::{
    ByteMarks, Span, SplitDisclosure, TraceSpan, byte_read, commit_read, journey_read, span_read,
    summary_from_buckets, variance_attribution,
};
use obs_sample::SampleTier;
use obs_window::BucketRead;

/// One bucket read with a full summary.
fn bucket(
    index: u64,
    count: usize,
    mean: Option<f64>,
    min: Option<f64>,
    max: Option<f64>,
) -> BucketRead {
    BucketRead {
        index,
        start_ns: index * 1_000,
        count,
        tier: SampleTier::of(count),
        mean,
        min,
        max,
    }
}

#[test]
fn split_arithmetic_sums_to_total() {
    let read = span_read(Span::complete(1, 100, 150, 400));
    assert_eq!(read.queue_ns, Some(50));
    assert_eq!(read.service_ns, Some(250));
    assert_eq!(read.total_ns, Some(300));
    assert_eq!(read.split, SplitDisclosure::Exact);
    assert_eq!(
        read.queue_ns.unwrap_or(0) + read.service_ns.unwrap_or(0),
        300
    );
}

#[test]
fn done_without_start_is_unsplit_never_imputed() {
    let read = span_read(Span::new(7, Some(10), None, Some(50)));
    assert_eq!(read.total_ns, Some(40));
    assert_eq!(read.queue_ns, None);
    assert_eq!(read.service_ns, None);
    assert_eq!(read.split, SplitDisclosure::Unsplit);
    assert!(!read.regressed);

    let journey = journey_read(&[
        Span::new(7, Some(10), None, Some(50)),
        Span::complete(8, 0, 10, 30),
    ]);
    assert_eq!(journey.spans, 2);
    assert_eq!(journey.splittable, 1);
    assert_eq!(journey.unsplittable, 1);
    assert_eq!(journey.total_count, 2);
    assert_eq!(journey.queue_count, 1);
    assert_eq!(journey.mean_queue_ns(), Some(10.0));
    assert_eq!(journey.mean_service_ns(), Some(20.0));
}

#[test]
fn regressed_marks_yield_no_negative_duration() {
    let read = span_read(Span::new(3, Some(10), Some(100), Some(50)));
    assert_eq!(read.service_ns, None);
    assert_eq!(read.total_ns, Some(40));
    assert_eq!(read.split, SplitDisclosure::Unsplit);
    assert!(read.regressed);
}

#[test]
fn single_mark_pairs_are_disclosed() {
    let queue_only = span_read(Span::new(1, Some(5), Some(25), None));
    assert_eq!(queue_only.queue_ns, Some(20));
    assert_eq!(queue_only.split, SplitDisclosure::QueueOnly);

    let service_only = span_read(Span::new(2, None, Some(25), Some(45)));
    assert_eq!(service_only.service_ns, Some(20));
    assert_eq!(service_only.split, SplitDisclosure::ServiceOnly);

    let lone_done = span_read(Span::new(3, None, None, Some(45)));
    assert_eq!(lone_done.split, SplitDisclosure::Empty);
}

#[test]
fn empty_journey_is_defined() {
    let journey = journey_read(&[]);
    assert_eq!(journey.spans, 0);
    assert_eq!(journey.tier, SampleTier::UnderSampled);
    assert_eq!(journey.queue_ns, None);
    assert_eq!(journey.mean_queue_ns(), None);
    assert_eq!(journey.mean_service_ns(), None);
}

#[test]
fn ttfb_precedes_ttlb_when_ordered() {
    let read = byte_read(ByteMarks {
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
    let read = byte_read(ByteMarks {
        start_ns: 100,
        first_byte_ns: Some(180),
        last_byte_ns: Some(130),
    });
    assert!(!read.ordered);
    assert_eq!(read.ttfb_ns, Some(80));
    assert_eq!(read.ttlb_ns, Some(30));

    let regressed = byte_read(ByteMarks {
        start_ns: 100,
        first_byte_ns: Some(80),
        last_byte_ns: None,
    });
    assert!(!regressed.ordered);
    assert_eq!(regressed.ttfb_ns, None);
}

#[test]
fn commit_counts_are_deterministic_and_wait_is_carried() {
    let read = commit_read(&[10, 20, 30], &[15], Some(7));
    assert_eq!(read.commits, 3);
    assert_eq!(read.syncs, 1);
    assert_eq!(read.pending, 2);
    assert_eq!(read.wait_ns, Some(7));

    let over_synced = commit_read(&[10], &[15, 20, 30], None);
    assert_eq!(over_synced.pending, 0);
    assert_eq!(over_synced.wait_ns, None);
}

#[test]
fn variance_attribution_decomposes_a_journey() {
    // Two spans per trace; span 1 varies, span 0 is constant.
    let traces = vec![
        vec![
            TraceSpan {
                id: 0,
                duration_ns: 10,
            },
            TraceSpan {
                id: 1,
                duration_ns: 10,
            },
        ],
        vec![
            TraceSpan {
                id: 0,
                duration_ns: 10,
            },
            TraceSpan {
                id: 1,
                duration_ns: 30,
            },
        ],
        vec![
            TraceSpan {
                id: 0,
                duration_ns: 10,
            },
            TraceSpan {
                id: 1,
                duration_ns: 20,
            },
        ],
    ];
    let read = variance_attribution(&traces);
    assert_eq!(read.traces, 3);
    assert_eq!(read.excluded, 0);
    let total = read.total_variance_ns2.unwrap_or(0.0);
    assert!(approx_eq(total, 100.0));
    let shares: f64 = read.attributions.iter().filter_map(|a| a.share).sum();
    assert!(approx_eq(shares, 1.0));
    let varying = read.attributions.iter().find(|a| a.id == 1);
    assert!(varying.is_some_and(|a| approx_eq(a.share.unwrap_or(0.0), 1.0)));
    let constant = read.attributions.iter().find(|a| a.id == 0);
    assert!(constant.is_some_and(|a| approx_eq(a.share.unwrap_or(1.0), 0.0)));
}

#[test]
fn variance_attribution_excludes_incomplete_traces() {
    let traces = vec![
        vec![
            TraceSpan {
                id: 0,
                duration_ns: 10,
            },
            TraceSpan {
                id: 1,
                duration_ns: 20,
            },
        ],
        vec![TraceSpan {
            id: 0,
            duration_ns: 10,
        }],
        vec![
            TraceSpan {
                id: 0,
                duration_ns: 10,
            },
            TraceSpan {
                id: 0,
                duration_ns: 20,
            },
        ],
    ];
    let read = variance_attribution(&traces);
    assert_eq!(read.traces, 1);
    assert_eq!(read.excluded, 2);
    assert_eq!(read.total_variance_ns2, None);
    assert!(read.attributions.iter().all(|a| a.share.is_none()));
}

#[test]
fn bucket_bridge_is_exact_where_summaries_are() {
    let buckets = vec![
        bucket(0, 10, Some(5.0), Some(1.0), Some(9.0)),
        bucket(1, 20, Some(7.0), Some(2.0), Some(12.0)),
    ];
    let summary = summary_from_buckets(&buckets);
    assert_eq!(summary.buckets, 2);
    assert_eq!(summary.count, 30);
    assert_eq!(summary.tier, SampleTier::UnderSampled);
    assert_eq!(summary.mean, None);
    assert_eq!(summary.min, Some(1.0));
    assert_eq!(summary.max, Some(12.0));

    let single = summary_from_buckets(&[bucket(0, 10, Some(5.0), Some(1.0), Some(9.0))]);
    assert_eq!(single.mean, Some(5.0));
    assert_eq!(single.min, Some(1.0));
}
