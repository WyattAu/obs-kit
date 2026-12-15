//! OTLP-JSON span export and Prometheus text metric exposition.
//!
//! `obs-export` is the export path of the observability plane (ADR-0027,
//! ADR-0028): it turns recorded [`obs_journey::Span`] records into
//! OTLP-shaped [`ResourceSpans`] and [`MetricPoint`] reads into the
//! Prometheus text exposition format. It encodes only: there is no
//! network, no transport, no retry, and no queue in this crate; a
//! transport adapter consumes the strings this crate produces.
//!
//! # OTLP-JSON subset (v1)
//!
//! Spans are exported as OTLP/JSON matching the `ResourceSpans` message of
//! `opentelemetry-proto`
//! (`opentelemetry/proto/trace/v1/trace.proto`) under the proto3 JSON
//! mapping:
//!
//! - JSON only; protobuf encoding is not offered in v1;
//! - `traceId`/`spanId`/`parentSpanId` are lowercase hex strings (32/16
//!   characters);
//! - 64-bit integers (`startTimeUnixNano`, `endTimeUnixNano`, `intValue`)
//!   are decimal strings;
//! - `status.code` is an integer (`0` unset, `1` ok, `2` error);
//! - attributes use the `stringValue`, `boolValue`, and `intValue` arms
//!   only; `doubleValue`, arrays, and key-value lists are not emitted in
//!   v1;
//! - the message fields emitted are `resource.attributes`,
//!   `scopeSpans[].scope.{name,version}`, and `scopeSpans[].spans[]` with
//!   `traceId`, `spanId`, `parentSpanId`, `name`, `startTimeUnixNano`,
//!   `endTimeUnixNano`, `attributes`, and `status`.
//!
//! [`ResourceSpans::to_json`] emits one `ResourceSpans` message, the
//! element of `ExportTraceServiceRequest.resourceSpans`; wrap it as
//! `{"resourceSpans": [ ... ]}` to form a complete OTLP export request.
//!
//! Attribute keys and span names are deterministic: attributes are a
//! [`BTreeMap`] serialized in key order, and an interned span identity is
//! rendered as `span.<id>` (the registry mapping lives outside this
//! crate). Spans are sorted by their full record, so the same span
//! multiset always serializes to the same bytes (L-2).
//!
//! # Prometheus text subset
//!
//! [`prometheus_text`] emits the text exposition format:
//! `# HELP`, `# TYPE`, and one sample line per point
//! (`name{label="value",...} value`). `HELP` and `TYPE` are emitted once
//! per metric name, from the first point carrying that name; labels are
//! serialized in key order; label values escape `\\`, `"`, and newline,
//! and help text escapes `\\` and newline. Non-finite values are rendered
//! as `NaN`, `+Inf`, and `-Inf`, and finite values use Rust's shortest
//! round-trip decimal rendering.
//!
//! # Law harness
//!
//! The observability law harness (ADR-0028) applies where a law has a
//! shape here; `REQUIREMENTS.md` records the per-law disposition. In
//! short: L-1 (an empty journey exports a well-formed empty resource
//! block), L-2 (merge of exports equals export of the merged journey,
//! order independent), L-3 (nanosecond units are preserved), L-4 (counts
//! and the disclosure tier ride on the resource attributes), and L-8
//! (queue and processing stay separate attributes, never summed) are
//! property-tested.
//!
//! # Example
//!
//! ```
//! use obs_export::{MetricPoint, TraceId, export_journey, prometheus_text};
//! use obs_journey::Span;
//!
//! let export = export_journey(&[Span::complete(1, 100, 150, 400)], TraceId::from_u64(7));
//! let json = export.to_json().unwrap_or_default();
//! assert!(json.contains("\"traceId\":\"00000000000000000000000000000007\""));
//!
//! let point = MetricPoint::gauge("burn_rate", 2.5).with_label("window", "fast");
//! assert_eq!(prometheus_text(&[point]), "# TYPE burn_rate gauge\nburn_rate{window=\"fast\"} 2.5\n");
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod oracle;

use std::collections::BTreeMap;

use obs_journey::{JourneyRead, Span, SpanRead, SplitDisclosure, journey_read, span_read};
use obs_sample::SampleTier;
use serde::{
    Serialize, Serializer,
    ser::{SerializeMap, SerializeSeq},
};

/// Resource attribute: the producing service.
pub const ATTR_SERVICE_NAME: &str = "service.name";
/// Resource attribute: spans in the journey (L-4).
pub const ATTR_JOURNEY_SPANS: &str = "obs.journey.spans";
/// Resource attribute: spans with an exact queue/service split (L-4).
pub const ATTR_JOURNEY_SPLITTABLE: &str = "obs.journey.splittable";
/// Resource attribute: spans with a measured total but no exact split
/// (L-4).
pub const ATTR_JOURNEY_UNSPLITTABLE: &str = "obs.journey.unsplittable";
/// Resource attribute: spans with a regressed mark pair (L-4).
pub const ATTR_JOURNEY_REGRESSED: &str = "obs.journey.regressed";
/// Resource attribute: disclosure tier of the journey span count (L-4).
pub const ATTR_JOURNEY_TIER: &str = "obs.journey.tier";
/// Resource attribute: spans that measured a queue wait (L-4).
pub const ATTR_JOURNEY_QUEUE_COUNT: &str = "obs.journey.queue_count";
/// Resource attribute: spans that measured processing time (L-4).
pub const ATTR_JOURNEY_SERVICE_COUNT: &str = "obs.journey.service_count";
/// Resource attribute: spans that measured an end-to-end time (L-4).
pub const ATTR_JOURNEY_TOTAL_COUNT: &str = "obs.journey.total_count";
/// Span attribute: queue wait in nanoseconds, measured at its own
/// boundary (L-8).
pub const ATTR_QUEUE_NS: &str = "obs.queue_ns";
/// Span attribute: processing time in nanoseconds, measured at its own
/// boundary (L-8).
pub const ATTR_SERVICE_NS: &str = "obs.service_ns";
/// Span attribute: end-to-end time in nanoseconds.
pub const ATTR_TOTAL_NS: &str = "obs.total_ns";
/// Span attribute: the queue/service split disclosure.
pub const ATTR_SPLIT: &str = "obs.split";
/// Span attribute: whether any present mark pair is out of order.
pub const ATTR_REGRESSED: &str = "obs.regressed";

/// OTLP trace identity: 16 bytes, exported as 32 lowercase hex
/// characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TraceId([u8; 16]);

impl TraceId {
    /// Trace id from raw bytes.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    /// Trace id carrying `value` in the low 8 bytes (big-endian), zero
    /// above.
    #[must_use]
    pub const fn from_u128(value: u128) -> Self {
        Self(value.to_be_bytes())
    }

    /// Trace id carrying `seed` in the low 8 bytes (big-endian), zero
    /// above.
    #[must_use]
    pub const fn from_u64(seed: u64) -> Self {
        Self::from_u128(seed as u128)
    }

    /// Raw bytes.
    #[must_use]
    pub const fn as_bytes(self) -> [u8; 16] {
        self.0
    }

    /// Lowercase hex rendering (32 characters).
    #[must_use]
    pub fn to_hex(self) -> String {
        format!("{:032x}", u128::from_be_bytes(self.0))
    }
}

impl Serialize for TraceId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

/// OTLP span identity: 8 bytes, exported as 16 lowercase hex characters.
///
/// The interned identity is carried big-endian. An interned identity of
/// `0` yields the all-zero span id, which OTLP reserves for an invalid
/// span; producers should not intern `0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SpanId([u8; 8]);

impl SpanId {
    /// Span id from raw bytes.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 8]) -> Self {
        Self(bytes)
    }

    /// Span id carrying the interned identity big-endian.
    #[must_use]
    pub const fn from_u64(id: u64) -> Self {
        Self(id.to_be_bytes())
    }

    /// Raw bytes.
    #[must_use]
    pub const fn as_bytes(self) -> [u8; 8] {
        self.0
    }

    /// Lowercase hex rendering (16 characters).
    #[must_use]
    pub fn to_hex(self) -> String {
        format!("{:016x}", u64::from_be_bytes(self.0))
    }
}

impl Serialize for SpanId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

/// OTLP span status code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StatusCode {
    /// No status recorded (`0`).
    Unset,
    /// The operation completed successfully (`1`).
    Ok,
    /// The operation failed (`2`).
    Error,
}

impl StatusCode {
    /// The OTLP integer code.
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Unset => 0,
            Self::Ok => 1,
            Self::Error => 2,
        }
    }
}

impl Serialize for StatusCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(self.as_u8())
    }
}

/// OTLP span status.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Status {
    /// The status code, exported as an integer.
    pub code: StatusCode,
    /// Human-readable status message; omitted when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// OTLP attribute value: the `AnyValue` arms exported in v1.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AttributeValue {
    /// `stringValue`.
    String(String),
    /// `boolValue`.
    Bool(bool),
    /// `intValue`, a signed 64-bit integer exported as a decimal string.
    Int(i64),
}

impl Serialize for AttributeValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(1))?;
        match self {
            Self::String(value) => map.serialize_entry("stringValue", value)?,
            Self::Bool(value) => map.serialize_entry("boolValue", value)?,
            Self::Int(value) => map.serialize_entry("intValue", &value.to_string())?,
        }
        map.end()
    }
}

/// One OTLP attribute: a key and its value.
#[derive(Serialize)]
struct AttributeRef<'a> {
    key: &'a str,
    value: &'a AttributeValue,
}

/// Serialize an attribute map as the OTLP key/value array, in key order.
fn serialize_attributes<S: Serializer>(
    attributes: &BTreeMap<String, AttributeValue>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let mut seq = serializer.serialize_seq(Some(attributes.len()))?;
    for (key, value) in attributes {
        seq.serialize_element(&AttributeRef { key, value })?;
    }
    seq.end()
}

/// OTLP resource: the attributes describing the exported entity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Resource {
    /// Resource attributes, serialized in key order.
    #[serde(serialize_with = "serialize_attributes")]
    pub attributes: BTreeMap<String, AttributeValue>,
}

impl Resource {
    /// Resource for a journey read: service identity plus the disclosed
    /// journey counts and tier (L-4).
    #[must_use]
    pub fn journey(read: JourneyRead) -> Self {
        let mut attributes = BTreeMap::new();
        attributes.insert(
            ATTR_SERVICE_NAME.to_string(),
            AttributeValue::String(String::from("obs-journey")),
        );
        attributes.insert(ATTR_JOURNEY_SPANS.to_string(), count_attr(read.spans));
        attributes.insert(
            ATTR_JOURNEY_SPLITTABLE.to_string(),
            count_attr(read.splittable),
        );
        attributes.insert(
            ATTR_JOURNEY_UNSPLITTABLE.to_string(),
            count_attr(read.unsplittable),
        );
        attributes.insert(
            ATTR_JOURNEY_REGRESSED.to_string(),
            count_attr(read.regressed),
        );
        attributes.insert(
            ATTR_JOURNEY_QUEUE_COUNT.to_string(),
            count_attr(read.queue_count),
        );
        attributes.insert(
            ATTR_JOURNEY_SERVICE_COUNT.to_string(),
            count_attr(read.service_count),
        );
        attributes.insert(
            ATTR_JOURNEY_TOTAL_COUNT.to_string(),
            count_attr(read.total_count),
        );
        let mut resource = Self { attributes };
        resource.set_tier();
        resource
    }

    /// Merge two resource blocks (L-2): integer attributes add, the
    /// disclosure tier is recomputed from the merged span count, and any
    /// non-integer attribute keeps the left value.
    pub fn merge(&mut self, other: Self) {
        for (key, value) in other.attributes {
            let merged = match (self.attributes.remove(&key), value) {
                (Some(AttributeValue::Int(existing)), AttributeValue::Int(added)) => {
                    AttributeValue::Int(existing.saturating_add(added))
                }
                (Some(existing), _) => existing,
                (None, value) => value,
            };
            self.attributes.insert(key, merged);
        }
        self.set_tier();
    }

    /// Recompute the tier attribute from the span count.
    fn set_tier(&mut self) {
        let spans = match self.attributes.get(ATTR_JOURNEY_SPANS) {
            Some(AttributeValue::Int(spans)) => usize::try_from(*spans).unwrap_or(0),
            _ => 0,
        };
        let tier = match SampleTier::of(spans) {
            SampleTier::UnderSampled => "under_sampled",
            SampleTier::Disclosed => "disclosed",
        };
        self.attributes.insert(
            ATTR_JOURNEY_TIER.to_string(),
            AttributeValue::String(tier.to_string()),
        );
    }
}

/// Integer attribute from a count.
fn count_attr(value: usize) -> AttributeValue {
    AttributeValue::Int(i64::try_from(value).unwrap_or(i64::MAX))
}

/// Integer attribute from a nanosecond quantity.
///
/// OTLP `intValue` is a signed 64-bit integer, so a duration above
/// [`i64::MAX`] nanoseconds (292 years, unreachable for monotonic
/// nanosecond marks in practice) saturates at [`i64::MAX`].
fn ns_attr(value: u64) -> AttributeValue {
    AttributeValue::Int(i64::try_from(value).unwrap_or(i64::MAX))
}

/// OTLP instrumentation scope: the exporter identity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct InstrumentationScope {
    /// Instrumentation library name.
    pub name: String,
    /// Instrumentation library version.
    pub version: String,
}

impl InstrumentationScope {
    fn obs_export() -> Self {
        Self {
            name: String::from("obs-export"),
            version: String::from(env!("CARGO_PKG_VERSION")),
        }
    }
}

/// One exported OTLP span.
///
/// Field order is the serialization order and the sort order: spans sort
/// by trace id first, so a merged export is canonical (L-2).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpanData {
    /// Trace identity.
    pub trace_id: TraceId,
    /// Span identity.
    pub span_id: SpanId,
    /// Parent span identity; omitted when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_span_id: Option<SpanId>,
    /// Span name (`span.<interned id>`).
    pub name: String,
    /// Start time in nanoseconds, exported as a decimal string.
    #[serde(rename = "startTimeUnixNano", serialize_with = "u64_decimal")]
    pub start_ns: u64,
    /// End time in nanoseconds, exported as a decimal string.
    #[serde(rename = "endTimeUnixNano", serialize_with = "u64_decimal")]
    pub end_ns: u64,
    /// Span attributes, serialized in key order.
    #[serde(serialize_with = "serialize_attributes")]
    pub attributes: BTreeMap<String, AttributeValue>,
    /// Span status.
    pub status: Status,
}

/// Serialize a `u64` as a decimal string (proto3 JSON 64-bit mapping).
// serde's serialize_with contract passes the field by reference.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn u64_decimal<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&value.to_string())
}

/// Spans of one instrumentation scope.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ScopeSpans {
    /// The instrumentation scope.
    pub scope: InstrumentationScope,
    /// Spans in canonical order.
    pub spans: Vec<SpanData>,
}

/// OTLP `ResourceSpans`: one resource and its scoped spans.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceSpans {
    /// The resource.
    pub resource: Resource,
    /// Spans grouped by instrumentation scope.
    pub scope_spans: Vec<ScopeSpans>,
}

impl ResourceSpans {
    /// Merge two exports (L-2).
    ///
    /// Resource integer attributes add, the tier is recomputed, spans
    /// with the same scope are unioned and sorted, and scopes are sorted
    /// by identity. The merge is associative and commutative, so
    /// `export(a ++ b) == export(a).merge(export(b))`.
    #[must_use]
    pub fn merge(mut self, other: Self) -> Self {
        self.resource.merge(other.resource);
        merge_scopes(&mut self.scope_spans, other.scope_spans);
        self
    }

    /// Serialize to compact OTLP-JSON.
    ///
    /// # Errors
    ///
    /// Returns the `serde_json` error if a `Serialize` implementation
    /// fails. The exported types use string map keys and no non-finite
    /// floating point attributes, so a failure is an invariant
    /// violation, not an input error.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Serialize to compact OTLP-JSON bytes: the transport adapter's
    /// input.
    ///
    /// # Errors
    ///
    /// Same as [`ResourceSpans::to_json`].
    pub fn to_json_bytes(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(self)
    }

    /// Serialize to pretty OTLP-JSON (two-space indent).
    ///
    /// # Errors
    ///
    /// Same as [`ResourceSpans::to_json`].
    pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
}

/// Union two scope lists, keeping one entry per scope identity.
fn merge_scopes(left: &mut Vec<ScopeSpans>, right: Vec<ScopeSpans>) {
    for scope in right {
        match left
            .iter_mut()
            .find(|existing| existing.scope == scope.scope)
        {
            Some(existing) => existing.spans.extend(scope.spans),
            None => left.push(scope),
        }
    }
    for scoped in left.iter_mut() {
        scoped.spans.sort();
    }
    left.sort_by(|a, b| a.scope.cmp(&b.scope));
}

/// The split disclosure label.
const fn split_label(split: SplitDisclosure) -> &'static str {
    match split {
        SplitDisclosure::Exact => "exact",
        SplitDisclosure::Unsplit => "unsplit",
        SplitDisclosure::QueueOnly => "queue_only",
        SplitDisclosure::ServiceOnly => "service_only",
        SplitDisclosure::Empty => "empty",
    }
}

/// Status for a span read: a regressed mark pair is the only error signal
/// obs-journey records, so it exports as `Error`; everything else is
/// `Unset` (no success claim is invented).
fn status_of(read: SpanRead) -> Status {
    if read.regressed {
        Status {
            code: StatusCode::Error,
            message: Some(String::from("regressed marks")),
        }
    } else {
        Status {
            code: StatusCode::Unset,
            message: None,
        }
    }
}

/// Map one obs-journey span to one OTLP span record.
///
/// `start_ns` is the first recorded mark in causal order (enqueue,
/// service start, done) and `end_ns` the last; a span with no marks
/// exports `0`/`0` (the OTLP unset timestamp), and a regressed span keeps
/// its recorded order (`end_ns` may precede `start_ns`) with the
/// `obs.regressed` attribute and an `Error` status, never repaired. Queue
/// wait and processing time are separate attributes, each only when
/// measured (L-8).
#[must_use]
pub fn span_data(span: Span, trace: TraceId, parent_span_id: Option<SpanId>) -> SpanData {
    let read = span_read(span);
    let mut attributes = BTreeMap::new();
    attributes.insert(
        ATTR_SPLIT.to_string(),
        AttributeValue::String(split_label(read.split).to_string()),
    );
    attributes.insert(
        ATTR_REGRESSED.to_string(),
        AttributeValue::Bool(read.regressed),
    );
    if let Some(queue_ns) = read.queue_ns {
        attributes.insert(ATTR_QUEUE_NS.to_string(), ns_attr(queue_ns));
    }
    if let Some(service_ns) = read.service_ns {
        attributes.insert(ATTR_SERVICE_NS.to_string(), ns_attr(service_ns));
    }
    if let Some(total_ns) = read.total_ns {
        attributes.insert(ATTR_TOTAL_NS.to_string(), ns_attr(total_ns));
    }
    SpanData {
        trace_id: trace,
        span_id: SpanId::from_u64(span.id),
        parent_span_id,
        name: format!("span.{}", span.id),
        start_ns: span
            .enqueue_ns
            .or(span.service_start_ns)
            .or(span.done_ns)
            .unwrap_or(0),
        end_ns: span
            .done_ns
            .or(span.service_start_ns)
            .or(span.enqueue_ns)
            .unwrap_or(0),
        attributes,
        status: status_of(read),
    }
}

/// Export a journey's spans as one OTLP `ResourceSpans` block.
///
/// Every span shares `trace`, the resource carries the journey counts and
/// tier (L-4), and the spans are sorted by their full record (L-2). An
/// empty journey exports one well-formed resource block with an empty
/// span list (L-1).
#[must_use]
pub fn export_journey(spans: &[Span], trace: TraceId) -> ResourceSpans {
    let mut exported: Vec<SpanData> = spans
        .iter()
        .map(|span| span_data(*span, trace, None))
        .collect();
    exported.sort();
    ResourceSpans {
        resource: Resource::journey(journey_read(spans)),
        scope_spans: vec![ScopeSpans {
            scope: InstrumentationScope::obs_export(),
            spans: exported,
        }],
    }
}

/// Prometheus metric type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetricKind {
    /// Monotonically increasing counter.
    Counter,
    /// Point-in-time gauge.
    Gauge,
}

impl MetricKind {
    /// The Prometheus type name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Counter => "counter",
            Self::Gauge => "gauge",
        }
    }
}

/// One Prometheus metric point: name, optional help, type, labels, value.
///
/// This is the export shape for `obs-slo` reads: a read maps by carrying
/// its disclosed value and count context, for example
/// `MetricPoint::gauge("slo_burn_rate", burn.burn.unwrap_or(f64::NAN))`
/// with a `window` label. Labels are a [`BTreeMap`], so exposition order
/// is key order.
#[derive(Clone, Debug, PartialEq)]
pub struct MetricPoint {
    /// Metric name.
    pub name: String,
    /// Help text; emitted once per metric name when present.
    pub help: Option<String>,
    /// Metric type.
    pub kind: MetricKind,
    /// Labels, serialized in key order.
    pub labels: BTreeMap<String, String>,
    /// Sample value.
    pub value: f64,
}

impl MetricPoint {
    /// Gauge point.
    #[must_use]
    pub fn gauge(name: impl Into<String>, value: f64) -> Self {
        Self {
            name: name.into(),
            help: None,
            kind: MetricKind::Gauge,
            labels: BTreeMap::new(),
            value,
        }
    }

    /// Counter point.
    #[must_use]
    pub fn counter(name: impl Into<String>, value: f64) -> Self {
        Self {
            name: name.into(),
            help: None,
            kind: MetricKind::Counter,
            labels: BTreeMap::new(),
            value,
        }
    }

    /// Same point with help text.
    #[must_use]
    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// Same point with one label.
    #[must_use]
    pub fn with_label(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.labels.insert(key.into(), value.into());
        self
    }
}

/// Escape a label value: `\`, `"`, and newline.
fn escape_label_value(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// Escape help text: `\` and newline.
fn escape_help(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\n', "\\n")
}

/// Render a value the Prometheus way: `NaN`, `+Inf`, `-Inf`, or the
/// shortest round-trip decimal.
fn format_value(value: f64) -> String {
    if value.is_nan() {
        String::from("NaN")
    } else if value == f64::INFINITY {
        String::from("+Inf")
    } else if value == f64::NEG_INFINITY {
        String::from("-Inf")
    } else {
        value.to_string()
    }
}

/// Render points as Prometheus text exposition.
///
/// `# HELP` and `# TYPE` are emitted once per metric name, from the first
/// point carrying it; sample lines follow input order with labels in key
/// order. The output always ends with a newline (empty input renders the
/// empty string).
#[must_use]
pub fn prometheus_text(points: &[MetricPoint]) -> String {
    let mut out = String::new();
    let mut typed: Vec<&str> = Vec::new();
    for point in points {
        if !typed.contains(&point.name.as_str()) {
            typed.push(&point.name);
            if let Some(help) = &point.help {
                out.push_str("# HELP ");
                out.push_str(&point.name);
                out.push(' ');
                out.push_str(&escape_help(help));
                out.push('\n');
            }
            out.push_str("# TYPE ");
            out.push_str(&point.name);
            out.push(' ');
            out.push_str(point.kind.as_str());
            out.push('\n');
        }
        out.push_str(&point.name);
        if !point.labels.is_empty() {
            out.push('{');
            for (index, (key, value)) in point.labels.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(key);
                out.push_str("=\"");
                out.push_str(&escape_label_value(value));
                out.push('"');
            }
            out.push('}');
        }
        out.push(' ');
        out.push_str(&format_value(point.value));
        out.push('\n');
    }
    out
}
