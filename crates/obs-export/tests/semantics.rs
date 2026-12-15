//! Concrete semantics: the empty journey, deterministic JSON and text
//! snapshots, escaping, label ordering, value rendering, span status, and
//! the obs-slo metric bridge.

use std::collections::BTreeMap;
use std::error::Error;

use obs_export::{
    ATTR_JOURNEY_SPANS, ATTR_JOURNEY_TIER, ATTR_QUEUE_NS, ATTR_REGRESSED, ATTR_SERVICE_NS,
    ATTR_SPLIT, ATTR_TOTAL_NS, AttributeValue, InstrumentationScope, MetricPoint, Resource,
    ResourceSpans, ScopeSpans, SpanData, SpanId, Status, StatusCode, TraceId, export_journey,
    prometheus_text, span_data,
};
use obs_journey::Span;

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

/// Boolean attribute, if present.
fn bool_attr(attributes: &BTreeMap<String, AttributeValue>, key: &str) -> Option<bool> {
    match attributes.get(key) {
        Some(AttributeValue::Bool(value)) => Some(*value),
        _ => None,
    }
}

/// The fixed journey used by the JSON snapshot: exact, unsplit,
/// queue-only, markless, and regressed spans.
fn journey() -> Vec<Span> {
    vec![
        Span::complete(1, 100, 150, 400),
        Span::new(2, Some(0), None, Some(30)),
        Span::new(3, Some(10), Some(20), None),
        Span::new(4, None, None, None),
        Span::new(5, Some(50), Some(40), Some(30)),
    ]
}

/// The fixed metric points used by the text snapshot.
fn metric_points() -> Vec<MetricPoint> {
    vec![
        MetricPoint::counter("obs_slo_bad_events_total", 5.0)
            .with_help("SLI-failing events recorded.")
            .with_label("window", "fast")
            .with_label("tier", "under_sampled"),
        MetricPoint::gauge("obs_slo_burn_rate", 2.5)
            .with_help("Burn rate against the allowed error budget.")
            .with_label("window", "fast"),
        MetricPoint::gauge("obs_slo_burn_rate", f64::NAN).with_label("window", "slow"),
    ]
}

#[test]
fn empty_journey_exports_empty_resource_block() -> Result<(), Box<dyn Error>> {
    let export = export_journey(&[], TraceId::from_u64(7));
    assert_eq!(export.scope_spans.len(), 1);
    let scoped = export.scope_spans.first().ok_or("missing scope")?;
    assert!(
        scoped.spans.is_empty(),
        "empty journey must export no spans"
    );
    assert_eq!(
        int_attr(&export.resource.attributes, ATTR_JOURNEY_SPANS),
        Some(0)
    );
    assert_eq!(
        str_attr(&export.resource.attributes, ATTR_JOURNEY_TIER),
        Some("under_sampled")
    );
    assert_eq!(
        export.to_json_pretty()?,
        include_str!("snapshots/empty.json")
    );
    Ok(())
}

#[test]
fn journey_json_snapshot() -> Result<(), Box<dyn Error>> {
    let export = export_journey(&journey(), TraceId::from_u64(0x0102_0304_0506_0708));
    assert_eq!(
        export.to_json_pretty()?,
        include_str!("snapshots/journey.json")
    );
    assert_eq!(export.to_json_bytes()?, export.to_json()?.into_bytes());
    Ok(())
}

#[test]
fn metrics_text_snapshot() {
    assert_eq!(
        prometheus_text(&metric_points()),
        include_str!("snapshots/metrics.prom")
    );
}

#[test]
fn json_is_deterministic_across_input_order() -> Result<(), Box<dyn Error>> {
    let forward = journey();
    let mut backward = forward.clone();
    backward.reverse();
    let trace = TraceId::from_u64(1);
    assert_eq!(
        export_journey(&forward, trace).to_json()?,
        export_journey(&backward, trace).to_json()?
    );
    Ok(())
}

#[test]
fn attribute_strings_escape_in_json() -> Result<(), Box<dyn Error>> {
    let note = "a \"quoted\" value \\ and\nsecond line";
    let mut attributes = BTreeMap::new();
    attributes.insert(
        String::from("obs.note"),
        AttributeValue::String(String::from(note)),
    );
    let span = SpanData {
        trace_id: TraceId::from_u64(1),
        span_id: SpanId::from_u64(1),
        parent_span_id: None,
        name: String::from("span.1"),
        start_ns: 0,
        end_ns: 1,
        attributes,
        status: Status {
            code: StatusCode::Unset,
            message: None,
        },
    };
    let export = ResourceSpans {
        resource: Resource {
            attributes: BTreeMap::new(),
        },
        scope_spans: vec![ScopeSpans {
            scope: InstrumentationScope {
                name: String::from("test"),
                version: String::from("0"),
            },
            spans: vec![span],
        }],
    };
    let text = export.to_json()?;
    assert!(text.contains(r#""stringValue":"a \"quoted\" value \\ and\nsecond line""#));
    let parsed: serde_json::Value = serde_json::from_str(&text)?;
    let round_trip = parsed
        .pointer("/scopeSpans/0/spans/0/attributes/0/value/stringValue")
        .and_then(serde_json::Value::as_str);
    assert_eq!(round_trip, Some(note));
    Ok(())
}

#[test]
fn parent_span_id_serializes_when_present() -> Result<(), Box<dyn Error>> {
    let span = span_data(
        Span::complete(1, 0, 1, 2),
        TraceId::from_u64(1),
        Some(SpanId::from_u64(9)),
    );
    let export = ResourceSpans {
        resource: Resource {
            attributes: BTreeMap::new(),
        },
        scope_spans: vec![ScopeSpans {
            scope: InstrumentationScope {
                name: String::from("test"),
                version: String::from("0"),
            },
            spans: vec![span],
        }],
    };
    assert!(
        export
            .to_json()?
            .contains(r#""parentSpanId":"0000000000000009""#)
    );
    Ok(())
}

#[test]
fn complete_span_phases_are_separate_and_exact() {
    let exported = span_data(Span::complete(1, 100, 150, 400), TraceId::from_u64(3), None);
    assert_eq!(exported.start_ns, 100);
    assert_eq!(exported.end_ns, 400);
    assert_eq!(int_attr(&exported.attributes, ATTR_QUEUE_NS), Some(50));
    assert_eq!(int_attr(&exported.attributes, ATTR_SERVICE_NS), Some(250));
    assert_eq!(int_attr(&exported.attributes, ATTR_TOTAL_NS), Some(300));
    assert_eq!(str_attr(&exported.attributes, ATTR_SPLIT), Some("exact"));
    assert_eq!(bool_attr(&exported.attributes, ATTR_REGRESSED), Some(false));
    assert_eq!(exported.status.code, StatusCode::Unset);
}

#[test]
fn done_without_start_is_unsplit_never_imputed() {
    let exported = span_data(
        Span::new(2, Some(10), None, Some(50)),
        TraceId::from_u64(3),
        None,
    );
    assert_eq!((exported.start_ns, exported.end_ns), (10, 50));
    assert_eq!(int_attr(&exported.attributes, ATTR_QUEUE_NS), None);
    assert_eq!(int_attr(&exported.attributes, ATTR_SERVICE_NS), None);
    assert_eq!(int_attr(&exported.attributes, ATTR_TOTAL_NS), Some(40));
    assert_eq!(str_attr(&exported.attributes, ATTR_SPLIT), Some("unsplit"));
}

#[test]
fn regressed_span_is_disclosed_never_repaired() {
    let exported = span_data(
        Span::new(5, Some(50), Some(40), Some(30)),
        TraceId::from_u64(3),
        None,
    );
    // The recorded order is kept: the end may precede the start.
    assert_eq!(exported.start_ns, 50);
    assert_eq!(exported.end_ns, 30);
    assert_eq!(int_attr(&exported.attributes, ATTR_QUEUE_NS), None);
    assert_eq!(int_attr(&exported.attributes, ATTR_SERVICE_NS), None);
    assert_eq!(int_attr(&exported.attributes, ATTR_TOTAL_NS), None);
    assert_eq!(bool_attr(&exported.attributes, ATTR_REGRESSED), Some(true));
    assert_eq!(exported.status.code, StatusCode::Error);
}

#[test]
fn markless_span_is_unset() {
    let exported = span_data(Span::new(9, None, None, None), TraceId::from_u64(3), None);
    assert_eq!((exported.start_ns, exported.end_ns), (0, 0));
    assert_eq!(str_attr(&exported.attributes, ATTR_SPLIT), Some("empty"));
}

#[test]
fn labels_are_ordered_by_key() {
    let point = MetricPoint::gauge("queue_depth", 3.0)
        .with_label("zone", "b")
        .with_label("app", "api")
        .with_label("method", "GET");
    assert_eq!(
        prometheus_text(&[point]),
        "# TYPE queue_depth gauge\nqueue_depth{app=\"api\",method=\"GET\",zone=\"b\"} 3\n"
    );
}

#[test]
fn prometheus_escapes_labels_and_help() {
    let point = MetricPoint::gauge("requests", 1.0)
        .with_help("line one\\path\nline two")
        .with_label("path", "a \"quoted\" \\ value\nnext");
    assert_eq!(
        prometheus_text(&[point]),
        "# HELP requests line one\\\\path\\nline two\n# TYPE requests gauge\nrequests{path=\"a \\\"quoted\\\" \\\\ value\\nnext\"} 1\n"
    );
}

#[test]
fn empty_metric_set_renders_nothing() {
    assert_eq!(prometheus_text(&[]), "");
}

#[test]
fn values_render_prometheus_style() {
    let cases = [
        (f64::NAN, "NaN"),
        (f64::INFINITY, "+Inf"),
        (f64::NEG_INFINITY, "-Inf"),
        (42.0, "42"),
        (0.5, "0.5"),
        (-0.25, "-0.25"),
    ];
    for (value, expected) in cases {
        let text = prometheus_text(&[MetricPoint::gauge("m", value)]);
        assert_eq!(text, format!("# TYPE m gauge\nm {expected}\n"));
    }
}

#[test]
fn help_and_type_are_emitted_once_per_name() {
    let points = [
        MetricPoint::gauge("m", 1.0)
            .with_help("first")
            .with_label("a", "1"),
        MetricPoint::gauge("m", 2.0)
            .with_help("second")
            .with_label("a", "2"),
        MetricPoint::counter("n", 3.0),
    ];
    assert_eq!(
        prometheus_text(&points),
        "# HELP m first\n# TYPE m gauge\nm{a=\"1\"} 1\nm{a=\"2\"} 2\n# TYPE n counter\nn 3\n"
    );
}

#[test]
fn slo_reads_map_to_metric_points() {
    let slo = obs_slo::Slo::new(0.999);
    let window = obs_slo::WindowRead::new(0, 60_000_000_000, 1_000, 5);
    let burn = obs_slo::burn_read(window, slo);
    let budget = obs_slo::budget_read(window, slo);

    let point = MetricPoint::gauge("obs_slo_burn_rate", burn.burn.unwrap_or(f64::NAN))
        .with_help("Burn rate of the fast window against the allowed error budget.")
        .with_label("window", "fast")
        .with_label(
            "tier",
            if burn.tier.is_disclosed() {
                "disclosed"
            } else {
                "under_sampled"
            },
        );
    let text = prometheus_text(&[point]);
    let mut lines = text.lines();
    assert_eq!(
        lines.next(),
        Some(
            "# HELP obs_slo_burn_rate Burn rate of the fast window against the allowed error budget."
        )
    );
    assert_eq!(lines.next(), Some("# TYPE obs_slo_burn_rate gauge"));
    let sample = lines.next().unwrap_or("");
    let series = sample.split_once(' ').map(|(series, _)| series);
    assert_eq!(
        series,
        Some("obs_slo_burn_rate{tier=\"disclosed\",window=\"fast\"}")
    );

    // The budget is a separate series: burn and remaining budget are never folded.
    let remaining = MetricPoint::gauge("obs_slo_budget_remaining", budget.remaining_bad)
        .with_label("window", "fast");
    let remaining_text = prometheus_text(&[remaining]);
    assert!(!remaining_text.contains("burn"));
    assert!(remaining_text.contains("obs_slo_budget_remaining{window=\"fast\"} "));
}
