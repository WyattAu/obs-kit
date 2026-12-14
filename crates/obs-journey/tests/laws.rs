//! Law harness (MS-8): the L-1, L-2, L-3, L-4, L-8, and L-9 sections
//! claimed in REQUIREMENTS.md, each as a property where one is provable
//! now.

#![cfg(not(target_family = "wasm"))]

mod common;

use common::{
    approx_eq, approx_opt, buckets_strategy, byte_marks_strategy, mark_strategy, markers_strategy,
    scaled, span_strategy, spans_strategy, traces_strategy,
};
use obs_journey::{
    ByteMarks, JourneyRead, Span, SplitDisclosure, byte_read, commit_read, journey_read, span_read,
    summary_from_buckets, variance_attribution,
};
use obs_sample::SampleTier;
use proptest::prelude::*;

proptest! {
    // L-1: no span mark pair means no phase and the Empty disclosure.
    #[test]
    fn l1_markless_span_is_empty(id in 0u64..8) {
        let read = span_read(Span::new(id, None, None, None));
        prop_assert_eq!(read.queue_ns, None);
        prop_assert_eq!(read.service_ns, None);
        prop_assert_eq!(read.total_ns, None);
        prop_assert_eq!(read.split, SplitDisclosure::Empty);
        prop_assert!(!read.regressed);
    }

    // L-1: fewer than two attributed traces has no variance and no share.
    #[test]
    fn l1_degenerate_variance_is_undefined(traces in traces_strategy()) {
        let read = variance_attribution(&traces);
        if read.traces < 2 {
            prop_assert_eq!(read.total_variance_ns2, None);
            for attribution in &read.attributions {
                prop_assert_eq!(attribution.share, None);
            }
        }
    }

    // L-2: journey merge equals the monolithic read and is commutative.
    #[test]
    fn l2_journey_merge_across_shards(left in spans_strategy(), right in spans_strategy()) {
        let monolithic: JourneyRead = journey_read(&[left.clone(), right.clone()].concat());
        let merged = journey_read(&left).merge(journey_read(&right));
        prop_assert_eq!(monolithic, merged);
        prop_assert_eq!(merged, journey_read(&right).merge(journey_read(&left)));
    }

    // L-2: merge is associative with the empty journey as identity.
    #[test]
    fn l2_journey_merge_is_associative(
        a in spans_strategy(),
        b in spans_strategy(),
        c in spans_strategy(),
    ) {
        let left = journey_read(&a).merge(journey_read(&b)).merge(journey_read(&c));
        let right = journey_read(&a).merge(journey_read(&b).merge(journey_read(&c)));
        prop_assert_eq!(left, right);
        prop_assert_eq!(journey_read(&a).merge(JourneyRead::empty()), journey_read(&a));
    }

    // L-2: the bucket bridge of a concatenation equals the merge of the
    // bridges.
    #[test]
    fn l2_summary_bridge_merge_across_shards(
        left in buckets_strategy(),
        right in buckets_strategy(),
    ) {
        let monolithic = summary_from_buckets(&[left.clone(), right.clone()].concat());
        let merged = summary_from_buckets(&left).merge(summary_from_buckets(&right));
        prop_assert_eq!(monolithic, merged);
    }

    // L-2: the per-span contributions decompose the total variance, and
    // the shares sum to one when the total variance is positive.
    #[test]
    fn l2_variance_contributions_sum_to_total(traces in traces_strategy()) {
        let read = variance_attribution(&traces);
        if let Some(total) = read.total_variance_ns2 {
            let mut sum = 0.0;
            let mut shares = 0.0;
            for attribution in &read.attributions {
                sum += attribution.contribution_ns2.unwrap_or(0.0);
                shares += attribution.share.unwrap_or(0.0);
            }
            prop_assert!(approx_eq(sum, total));
            if total > 0.0 {
                prop_assert!(approx_eq(shares, 1.0));
            }
        }
    }

    // L-3: scaling every mark by k scales every phase by k and preserves
    // the disclosure and the regression flag.
    #[test]
    fn l3_mark_scaling_preserves_disclosure(span in span_strategy(), factor in 1u64..50) {
        let read = span_read(span);
        let scaled_read = span_read(scaled(span, factor));
        prop_assert_eq!(scaled_read.queue_ns, read.queue_ns.map(|value| value * factor));
        prop_assert_eq!(scaled_read.service_ns, read.service_ns.map(|value| value * factor));
        prop_assert_eq!(scaled_read.total_ns, read.total_ns.map(|value| value * factor));
        prop_assert_eq!(scaled_read.split, read.split);
        prop_assert_eq!(scaled_read.regressed, read.regressed);
    }

    // L-3: byte deltas scale with the marks.
    #[test]
    fn l3_byte_deltas_scale(marks in byte_marks_strategy(), factor in 1u64..50) {
        let read = byte_read(marks);
        let scaled_read = byte_read(ByteMarks {
            start_ns: marks.start_ns * factor,
            first_byte_ns: marks.first_byte_ns.map(|mark| mark * factor),
            last_byte_ns: marks.last_byte_ns.map(|mark| mark * factor),
        });
        prop_assert_eq!(scaled_read.ttfb_ns, read.ttfb_ns.map(|value| value * factor));
        prop_assert_eq!(scaled_read.ttlb_ns, read.ttlb_ns.map(|value| value * factor));
        prop_assert_eq!(scaled_read.ordered, read.ordered);
    }

    // L-3: scaling durations by k scales variances by k squared and
    // preserves the shares.
    #[test]
    fn l3_variance_scaling(traces in traces_strategy(), factor in 2u64..10) {
        let read = variance_attribution(&traces);
        let scaled_traces: Vec<Vec<obs_journey::TraceSpan>> = traces
            .iter()
            .map(|trace| {
                trace
                    .iter()
                    .map(|span| obs_journey::TraceSpan {
                        id: span.id,
                        duration_ns: span.duration_ns * factor,
                    })
                    .collect()
            })
            .collect();
        let scaled_read = variance_attribution(&scaled_traces);
        prop_assert_eq!(scaled_read.traces, read.traces);
        prop_assert_eq!(scaled_read.excluded, read.excluded);
        let square = (factor * factor) as f64;
        prop_assert!(approx_opt(
            scaled_read.total_variance_ns2,
            read.total_variance_ns2.map(|value| value * square),
        ));
        for (scaled_attribution, attribution) in
            scaled_read.attributions.iter().zip(&read.attributions)
        {
            prop_assert_eq!(scaled_attribution.id, attribution.id);
            prop_assert!(approx_opt(scaled_attribution.share, attribution.share));
            prop_assert!(approx_opt(
                scaled_attribution.contribution_ns2,
                attribution.contribution_ns2.map(|value| value * square),
            ));
        }
    }

    // L-4: every journey read carries its span count and tier, and every
    // phase count matches the spans that measured it.
    #[test]
    fn l4_journey_reads_carry_counts(spans in spans_strategy()) {
        let read = journey_read(&spans);
        let reads: Vec<_> = spans.iter().map(|span| span_read(*span)).collect();
        prop_assert_eq!(read.spans, spans.len());
        prop_assert_eq!(read.tier, SampleTier::of(spans.len()));
        prop_assert_eq!(
            read.queue_count,
            reads.iter().filter(|span| span.queue_ns.is_some()).count()
        );
        prop_assert_eq!(
            read.service_count,
            reads.iter().filter(|span| span.service_ns.is_some()).count()
        );
        prop_assert_eq!(
            read.total_count,
            reads.iter().filter(|span| span.total_ns.is_some()).count()
        );
    }

    // L-4: the bridge carries the summed count and its tier.
    #[test]
    fn l4_summary_carries_count(buckets in buckets_strategy()) {
        let summary = summary_from_buckets(&buckets);
        let expected: usize = buckets.iter().map(|bucket| bucket.count).sum();
        prop_assert_eq!(summary.buckets, buckets.len());
        prop_assert_eq!(summary.count, expected);
        prop_assert_eq!(summary.tier, SampleTier::of(expected));
    }

    // L-8: an exact split is exactly queue plus service; an unsplit span
    // reports no phase at all.
    #[test]
    fn l8_split_is_disclosed_never_merged(span in span_strategy()) {
        let read = span_read(span);
        match read.split {
            SplitDisclosure::Exact => {
                prop_assert_eq!(
                    read.queue_ns.zip(read.service_ns).and_then(|(queue, service)| {
                        queue.checked_add(service)
                    }),
                    read.total_ns
                );
            }
            SplitDisclosure::Unsplit => {
                prop_assert!(read.queue_ns.is_none() || read.service_ns.is_none());
                prop_assert!(read.total_ns.is_some());
            }
            SplitDisclosure::QueueOnly => {
                prop_assert!(read.queue_ns.is_some());
                prop_assert_eq!(read.service_ns, None);
                prop_assert_eq!(read.total_ns, None);
            }
            SplitDisclosure::ServiceOnly => {
                prop_assert_eq!(read.queue_ns, None);
                prop_assert!(read.service_ns.is_some());
                prop_assert_eq!(read.total_ns, None);
            }
            SplitDisclosure::Empty => {
                prop_assert_eq!(read.queue_ns, None);
                prop_assert_eq!(read.service_ns, None);
                prop_assert_eq!(read.total_ns, None);
            }
        }
    }

    // L-9: every phase is the exact difference of its marks and counts
    // partition the total.
    #[test]
    fn l9_deltas_are_exact_and_counts_partition(span in span_strategy()) {
        let read = span_read(span);
        prop_assert_eq!(read.queue_ns, span.enqueue_ns.zip(span.service_start_ns)
            .and_then(|(earlier, later)| later.checked_sub(earlier)));
        prop_assert_eq!(read.service_ns, span.service_start_ns.zip(span.done_ns)
            .and_then(|(earlier, later)| later.checked_sub(earlier)));
        prop_assert_eq!(read.total_ns, span.enqueue_ns.zip(span.done_ns)
            .and_then(|(earlier, later)| later.checked_sub(earlier)));

        let journey = journey_read(&[span]);
        prop_assert_eq!(journey.total_count, journey.splittable + journey.unsplittable);
    }

    // L-9: commit counts are the marker lengths and pending never wraps.
    #[test]
    fn l9_commit_counts(markers in markers_strategy(), wait in mark_strategy()) {
        let (commits, syncs) = markers;
        let read = commit_read(&commits, &syncs, wait);
        prop_assert_eq!(read.commits, commits.len());
        prop_assert_eq!(read.syncs, syncs.len());
        prop_assert_eq!(read.pending, commits.len().saturating_sub(syncs.len()));
        prop_assert_eq!(read.wait_ns, wait);
    }
}
