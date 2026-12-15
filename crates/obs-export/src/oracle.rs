//! Naive reference implementations: the forever-oracle (MS-9).
//!
//! The oracle rebuilds each export field by field with explicit matches
//! and a selection sort instead of the real sort, and formats the
//! exposition text character by character instead of using the escape
//! chains. Differential tests in `tests/differential.rs` prove the real
//! implementations agree. The oracle is never deleted and never
//! optimized (the only survivor of any retirement).

use std::collections::BTreeMap;

use obs_journey::{Span, SplitDisclosure, journey_read, span_read};
use obs_sample::SampleTier;

use crate::{
    ATTR_JOURNEY_QUEUE_COUNT, ATTR_JOURNEY_REGRESSED, ATTR_JOURNEY_SERVICE_COUNT,
    ATTR_JOURNEY_SPANS, ATTR_JOURNEY_SPLITTABLE, ATTR_JOURNEY_TIER, ATTR_JOURNEY_TOTAL_COUNT,
    ATTR_JOURNEY_UNSPLITTABLE, ATTR_QUEUE_NS, ATTR_REGRESSED, ATTR_SERVICE_NAME, ATTR_SERVICE_NS,
    ATTR_SPLIT, ATTR_TOTAL_NS, AttributeValue, InstrumentationScope, MetricKind, MetricPoint,
    Resource, ResourceSpans, ScopeSpans, SpanData, SpanId, Status, StatusCode, TraceId,
};

/// Naive `usize` to `i64` attribute conversion.
fn int_of(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// Naive `u64` to `i64` attribute conversion.
fn int_of_ns(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// Selection sort: repeatedly pull the minimum out of the remaining
/// vector.
fn selection_sort(values: &mut Vec<SpanData>) {
    let mut sorted = Vec::new();
    loop {
        let next = values
            .iter()
            .enumerate()
            .min_by(|(_, left), (_, right)| left.cmp(right))
            .map(|(index, _)| index);
        match next {
            Some(index) => sorted.push(values.remove(index)),
            None => break,
        }
    }
    *values = sorted;
}

/// Naive [`crate::export_journey`].
#[must_use]
pub fn export_journey(spans: &[Span], trace: TraceId) -> ResourceSpans {
    let mut exported = Vec::new();
    for span in spans {
        exported.push(exported_span(*span, trace));
    }
    selection_sort(&mut exported);
    ResourceSpans {
        resource: journey_resource(spans),
        scope_spans: vec![ScopeSpans {
            scope: InstrumentationScope {
                name: String::from("obs-export"),
                version: String::from(env!("CARGO_PKG_VERSION")),
            },
            spans: exported,
        }],
    }
}

/// One span, mapped with explicit field-by-field matches.
fn exported_span(span: Span, trace: TraceId) -> SpanData {
    let read = span_read(span);
    let mut attributes = BTreeMap::new();
    let split = match read.split {
        SplitDisclosure::Exact => String::from("exact"),
        SplitDisclosure::Unsplit => String::from("unsplit"),
        SplitDisclosure::QueueOnly => String::from("queue_only"),
        SplitDisclosure::ServiceOnly => String::from("service_only"),
        SplitDisclosure::Empty => String::from("empty"),
    };
    attributes.insert(ATTR_SPLIT.to_string(), AttributeValue::String(split));
    attributes.insert(
        ATTR_REGRESSED.to_string(),
        AttributeValue::Bool(read.regressed),
    );
    if let Some(queue_ns) = read.queue_ns {
        attributes.insert(
            ATTR_QUEUE_NS.to_string(),
            AttributeValue::Int(int_of_ns(queue_ns)),
        );
    }
    if let Some(service_ns) = read.service_ns {
        attributes.insert(
            ATTR_SERVICE_NS.to_string(),
            AttributeValue::Int(int_of_ns(service_ns)),
        );
    }
    if let Some(total_ns) = read.total_ns {
        attributes.insert(
            ATTR_TOTAL_NS.to_string(),
            AttributeValue::Int(int_of_ns(total_ns)),
        );
    }
    let start_ns = match (span.enqueue_ns, span.service_start_ns, span.done_ns) {
        (Some(enqueue), _, _) => enqueue,
        (None, Some(start), _) => start,
        (None, None, Some(done)) => done,
        (None, None, None) => 0,
    };
    let end_ns = match (span.done_ns, span.service_start_ns, span.enqueue_ns) {
        (Some(done), _, _) => done,
        (None, Some(start), _) => start,
        (None, None, Some(enqueue)) => enqueue,
        (None, None, None) => 0,
    };
    let status = if read.regressed {
        Status {
            code: StatusCode::Error,
            message: Some(String::from("regressed marks")),
        }
    } else {
        Status {
            code: StatusCode::Unset,
            message: None,
        }
    };
    SpanData {
        trace_id: trace,
        span_id: SpanId::from_u64(span.id),
        parent_span_id: None,
        name: format!("span.{}", span.id),
        start_ns,
        end_ns,
        attributes,
        status,
    }
}

/// Resource attributes, assembled one insert at a time.
fn journey_resource(spans: &[Span]) -> Resource {
    let journey = journey_read(spans);
    let mut attributes = BTreeMap::new();
    attributes.insert(
        ATTR_SERVICE_NAME.to_string(),
        AttributeValue::String(String::from("obs-journey")),
    );
    attributes.insert(
        ATTR_JOURNEY_SPANS.to_string(),
        AttributeValue::Int(int_of(journey.spans)),
    );
    attributes.insert(
        ATTR_JOURNEY_SPLITTABLE.to_string(),
        AttributeValue::Int(int_of(journey.splittable)),
    );
    attributes.insert(
        ATTR_JOURNEY_UNSPLITTABLE.to_string(),
        AttributeValue::Int(int_of(journey.unsplittable)),
    );
    attributes.insert(
        ATTR_JOURNEY_REGRESSED.to_string(),
        AttributeValue::Int(int_of(journey.regressed)),
    );
    attributes.insert(
        ATTR_JOURNEY_QUEUE_COUNT.to_string(),
        AttributeValue::Int(int_of(journey.queue_count)),
    );
    attributes.insert(
        ATTR_JOURNEY_SERVICE_COUNT.to_string(),
        AttributeValue::Int(int_of(journey.service_count)),
    );
    attributes.insert(
        ATTR_JOURNEY_TOTAL_COUNT.to_string(),
        AttributeValue::Int(int_of(journey.total_count)),
    );
    attributes.insert(
        ATTR_JOURNEY_TIER.to_string(),
        AttributeValue::String(match journey.tier {
            SampleTier::UnderSampled => String::from("under_sampled"),
            SampleTier::Disclosed => String::from("disclosed"),
        }),
    );
    Resource { attributes }
}

/// Naive float rendering.
fn naive_value(value: f64) -> String {
    if value.is_infinite() {
        if value > 0.0 {
            return String::from("+Inf");
        }
        return String::from("-Inf");
    }
    if value.is_nan() {
        return String::from("NaN");
    }
    format!("{value}")
}

/// Naive [`crate::prometheus_text`]: character-by-character escaping and
/// a linear scan for already-typed metric names.
#[must_use]
pub fn prometheus_text(points: &[MetricPoint]) -> String {
    let mut out = String::new();
    let mut seen: Vec<String> = Vec::new();
    for point in points {
        if !seen.iter().any(|name| name == &point.name) {
            seen.push(point.name.clone());
            if let Some(help) = &point.help {
                out.push_str("# HELP ");
                out.push_str(&point.name);
                out.push(' ');
                for ch in help.chars() {
                    match ch {
                        '\\' => out.push_str("\\\\"),
                        '\n' => out.push_str("\\n"),
                        other => out.push(other),
                    }
                }
                out.push('\n');
            }
            out.push_str("# TYPE ");
            out.push_str(&point.name);
            out.push(' ');
            match point.kind {
                MetricKind::Counter => out.push_str("counter"),
                MetricKind::Gauge => out.push_str("gauge"),
            }
            out.push('\n');
        }
        out.push_str(&point.name);
        if !point.labels.is_empty() {
            out.push('{');
            let mut first = true;
            for (key, value) in &point.labels {
                if first {
                    first = false;
                } else {
                    out.push(',');
                }
                out.push_str(key);
                out.push_str("=\"");
                for ch in value.chars() {
                    match ch {
                        '\\' => out.push_str("\\\\"),
                        '"' => out.push_str("\\\""),
                        '\n' => out.push_str("\\n"),
                        other => out.push(other),
                    }
                }
                out.push('"');
            }
            out.push('}');
        }
        out.push(' ');
        out.push_str(&naive_value(point.value));
        out.push('\n');
    }
    out
}
