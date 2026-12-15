//! Law harness (MS-8): the L-1, L-2, L-3, L-4, and L-8 sections claimed
//! in REQUIREMENTS.md, each as a property where one is provable now.

#![cfg(not(target_family = "wasm"))]

mod common;

use std::collections::BTreeMap;

use common::{
    convert::{count_to_int, ns_to_int},
    span_strategy, spans_strategy, trace_strategy,
};
use obs_export::{
    ATTR_JOURNEY_QUEUE_COUNT, ATTR_JOURNEY_REGRESSED, ATTR_JOURNEY_SERVICE_COUNT,
    ATTR_JOURNEY_SPANS, ATTR_JOURNEY_SPLITTABLE, ATTR_JOURNEY_TIER, ATTR_JOURNEY_TOTAL_COUNT,
    ATTR_JOURNEY_UNSPLITTABLE, ATTR_QUEUE_NS, ATTR_SERVICE_NS, ATTR_TOTAL_NS, AttributeValue,
    SpanData, TraceId, export_journey, span_data,
};
use obs_journey::{Span, SpanRead, SplitDisclosure, journey_read, span_read};
use obs_sample::SampleTier;
use proptest::prelude::*;

/// Integer attribute, if present.
fn int_attr(attributes: &BTreeMap<String, AttributeValue>, key: &str) -> Option<i64> {
    match attributes.get(key) {
        Some(AttributeValue::Int(value)) => Some(*value),
        _ => None,
    }
}

/// String attribute, if present.
fn str_attr<'a>(attributes: &'a BTreeMap<String, AttributeValue>, key: &str) -> Option<&'a str> {
    match attributes.get(key) {
        Some(AttributeValue::String(value)) => Some(value),
        _ => None,
    }
}

proptest! {
    // L-1: every export is a well-formed OTLP-JSON document with one
    // resource block, whatever the spans; the empty journey is the
    // degenerate case, never a malformed one.
    #[test]
    fn l1_export_is_well_formed(spans in spans_strategy(), trace in trace_strategy()) {
        let export = export_journey(&spans, trace);
        let Ok(text) = export.to_json() else {
            prop_assert!(false, "serialization failed");
            return Ok(());
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            prop_assert!(false, "export is not valid JSON");
            return Ok(());
        };
        prop_assert!(value.get("resource").is_some(), "missing resource");
        let spans_array = value
            .get("scopeSpans")
            .and_then(serde_json::Value::as_array)
            .and_then(|scopes| scopes.first())
            .and_then(|scope| scope.get("spans"))
            .and_then(serde_json::Value::as_array);
        prop_assert!(spans_array.is_some(), "missing spans array");
        if let Some(spans_array) = spans_array {
            prop_assert_eq!(spans_array.len(), spans.len());
        }
    }

    // L-1: an empty journey exports an empty resource block with zeroed
    // counts, one scope, and an empty span array.
    #[test]
    fn l1_empty_journey_is_empty_not_malformed(trace in trace_strategy()) {
        let export = export_journey(&[], trace);
        prop_assert_eq!(export.scope_spans.len(), 1);
        if let Some(scope) = export.scope_spans.first() {
            prop_assert!(scope.spans.is_empty());
        }
        prop_assert_eq!(int_attr(&export.resource.attributes, ATTR_JOURNEY_SPANS), Some(0));
        prop_assert_eq!(str_attr(&export.resource.attributes, ATTR_JOURNEY_TIER), Some("under_sampled"));
        prop_assert!(export.to_json().is_ok());
    }

    // L-2: merge of exports equals export of the merged journey.
    #[test]
    fn l2_merge_of_exports_equals_export_of_merge(
        left in spans_strategy(),
        right in spans_strategy(),
        trace in trace_strategy(),
    ) {
        let merged = export_journey(&left, trace).merge(export_journey(&right, trace));
        let whole = export_journey(&[left, right].concat(), trace);
        prop_assert_eq!(merged, whole);
    }

    // L-2: merge is commutative.
    #[test]
    fn l2_merge_is_commutative(
        left in spans_strategy(),
        right in spans_strategy(),
        trace in trace_strategy(),
    ) {
        let forward = export_journey(&left, trace).merge(export_journey(&right, trace));
        let backward = export_journey(&right, trace).merge(export_journey(&left, trace));
        prop_assert_eq!(forward, backward);
    }

    // L-2: span order in the input never changes the export.
    #[test]
    fn l2_export_is_order_independent(
        spans in spans_strategy(),
        picks in prop::collection::vec(any::<prop::sample::Index>(), 0..10),
    ) {
        let mut shuffled = spans.clone();
        let length = shuffled.len();
        if length > 0 {
            for (position, pick) in picks.iter().enumerate() {
                shuffled.swap(position % length, pick.index(length));
            }
        }
        let trace = TraceId::from_u64(2);
        prop_assert_eq!(export_journey(&spans, trace), export_journey(&shuffled, trace));
    }

    // L-3: nanosecond units are preserved: for a measured total the
    // exported end minus start equals it, every phase attribute is the
    // read's ns value unchanged, and scaling every mark by k scales every
    // exported timestamp and phase by k.
    #[test]
    fn l3_units_are_nanoseconds(span in span_strategy(), factor in 1u64..64) {
        let trace = TraceId::from_u64(9);
        let read = span_read(span);
        let exported = span_data(span, trace, None);
        if read.total_ns.is_some() {
            prop_assert_eq!(exported.end_ns - exported.start_ns, read.total_ns.unwrap_or(0));
        }
        prop_assert_eq!(int_attr(&exported.attributes, ATTR_QUEUE_NS), read.queue_ns.map(ns_to_int));
        prop_assert_eq!(int_attr(&exported.attributes, ATTR_SERVICE_NS), read.service_ns.map(ns_to_int));
        prop_assert_eq!(int_attr(&exported.attributes, ATTR_TOTAL_NS), read.total_ns.map(ns_to_int));

        let scaled = Span::new(
            span.id,
            span.enqueue_ns.map(|mark| mark * factor),
            span.service_start_ns.map(|mark| mark * factor),
            span.done_ns.map(|mark| mark * factor),
        );
        let scaled_export = span_data(scaled, trace, None);
        prop_assert_eq!(scaled_export.start_ns, exported.start_ns * factor);
        prop_assert_eq!(scaled_export.end_ns, exported.end_ns * factor);
        let factor = i64::try_from(factor).unwrap_or(1);
        for key in [ATTR_QUEUE_NS, ATTR_SERVICE_NS, ATTR_TOTAL_NS] {
            let expected = int_attr(&exported.attributes, key).map(|value| value * factor);
            prop_assert_eq!(int_attr(&scaled_export.attributes, key), expected);
        }
    }

    // L-4: every journey count and the disclosure tier is on the resource.
    #[test]
    fn l4_counts_are_disclosed(spans in spans_strategy()) {
        let read = journey_read(&spans);
        let export = export_journey(&spans, TraceId::from_u64(5));
        let attributes = &export.resource.attributes;
        prop_assert_eq!(int_attr(attributes, ATTR_JOURNEY_SPANS), Some(count_to_int(read.spans)));
        prop_assert_eq!(int_attr(attributes, ATTR_JOURNEY_SPLITTABLE), Some(count_to_int(read.splittable)));
        prop_assert_eq!(int_attr(attributes, ATTR_JOURNEY_UNSPLITTABLE), Some(count_to_int(read.unsplittable)));
        prop_assert_eq!(int_attr(attributes, ATTR_JOURNEY_REGRESSED), Some(count_to_int(read.regressed)));
        prop_assert_eq!(int_attr(attributes, ATTR_JOURNEY_QUEUE_COUNT), Some(count_to_int(read.queue_count)));
        prop_assert_eq!(int_attr(attributes, ATTR_JOURNEY_SERVICE_COUNT), Some(count_to_int(read.service_count)));
        prop_assert_eq!(int_attr(attributes, ATTR_JOURNEY_TOTAL_COUNT), Some(count_to_int(read.total_count)));
        let expected_tier = match SampleTier::of(read.spans) {
            SampleTier::UnderSampled => "under_sampled",
            SampleTier::Disclosed => "disclosed",
        };
        prop_assert_eq!(str_attr(attributes, ATTR_JOURNEY_TIER), Some(expected_tier));
    }

    // L-8: queue and processing are separate attributes, each only when
    // measured at its own boundary; they appear together only for an
    // exact split, and then they sum to the independently measured total.
    #[test]
    fn l8_queue_and_service_stay_separate(spans in spans_strategy()) {
        let trace = TraceId::from_u64(6);
        let export = export_journey(&spans, trace);
        let exported = export
            .scope_spans
            .first()
            .map(|scope| scope.spans.clone())
            .unwrap_or_default();
        prop_assert_eq!(exported.len(), spans.len());
        let mut expected: Vec<(SpanData, SpanRead)> = spans
            .iter()
            .map(|span| (span_data(*span, trace, None), span_read(*span)))
            .collect();
        expected.sort_by(|left, right| left.0.cmp(&right.0));
        for (record, (expected_record, read)) in exported.iter().zip(&expected) {
            prop_assert_eq!(record, expected_record);
            prop_assert_eq!(int_attr(&record.attributes, ATTR_QUEUE_NS), read.queue_ns.map(ns_to_int));
            prop_assert_eq!(int_attr(&record.attributes, ATTR_SERVICE_NS), read.service_ns.map(ns_to_int));
            prop_assert_eq!(int_attr(&record.attributes, ATTR_TOTAL_NS), read.total_ns.map(ns_to_int));
            let queue = int_attr(&record.attributes, ATTR_QUEUE_NS);
            let service = int_attr(&record.attributes, ATTR_SERVICE_NS);
            if queue.is_some() && service.is_some() {
                prop_assert_eq!(read.split, SplitDisclosure::Exact);
                prop_assert_eq!(
                    queue.zip(service).map(|(queue, service)| queue + service),
                    int_attr(&record.attributes, ATTR_TOTAL_NS)
                );
            }
        }
    }
}
