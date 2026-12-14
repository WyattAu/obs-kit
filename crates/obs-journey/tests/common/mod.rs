//! Shared proptest strategies for the obs-journey law and differential
//! suites.

#![allow(dead_code)]

#[cfg(not(target_family = "wasm"))]
use obs_journey::{ByteMarks, Span, TraceSpan};
#[cfg(not(target_family = "wasm"))]
use obs_sample::SampleTier;
#[cfg(not(target_family = "wasm"))]
use obs_window::BucketRead;
#[cfg(not(target_family = "wasm"))]
use proptest::prelude::*;

/// Relative float comparison: exact for `None`, tolerant for `Some`.
#[cfg(not(target_family = "wasm"))]
pub fn approx_opt(actual: Option<f64>, expected: Option<f64>) -> bool {
    match (actual, expected) {
        (None, None) => true,
        (Some(actual), Some(expected)) => {
            (actual - expected).abs() <= 1e-9 * expected.abs().max(1.0)
        }
        _ => false,
    }
}

/// Relative float comparison with an absolute floor of 1.
pub fn approx_eq(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() <= 1e-9 * expected.abs().max(1.0)
}

/// Optional mark: absent or a small timestamp (small so scaled sums stay
/// far from `u64` saturation).
#[cfg(not(target_family = "wasm"))]
pub fn mark_strategy() -> impl Strategy<Value = Option<u64>> {
    prop_oneof![Just(None), (0u64..1_000).prop_map(Some)]
}

/// Arbitrary span with small ids and optional marks.
#[cfg(not(target_family = "wasm"))]
pub fn span_strategy() -> impl Strategy<Value = Span> {
    (0u64..4, mark_strategy(), mark_strategy(), mark_strategy())
        .prop_map(|(id, enqueue, start, done)| Span::new(id, enqueue, start, done))
}

/// Arbitrary span series.
#[cfg(not(target_family = "wasm"))]
pub fn spans_strategy() -> impl Strategy<Value = Vec<Span>> {
    prop::collection::vec(span_strategy(), 0..12)
}

/// Scale every present mark by `factor`.
#[cfg(not(target_family = "wasm"))]
pub fn scaled(span: Span, factor: u64) -> Span {
    Span::new(
        span.id,
        span.enqueue_ns.map(|mark| mark * factor),
        span.service_start_ns.map(|mark| mark * factor),
        span.done_ns.map(|mark| mark * factor),
    )
}

/// Arbitrary byte markers.
#[cfg(not(target_family = "wasm"))]
pub fn byte_marks_strategy() -> impl Strategy<Value = ByteMarks> {
    (0u64..1_000, mark_strategy(), mark_strategy()).prop_map(
        |(start_ns, first_byte_ns, last_byte_ns)| ByteMarks {
            start_ns,
            first_byte_ns,
            last_byte_ns,
        },
    )
}

/// Arbitrary commit and sync marker arrays.
#[cfg(not(target_family = "wasm"))]
pub fn markers_strategy() -> impl Strategy<Value = (Vec<u64>, Vec<u64>)> {
    (
        prop::collection::vec(0u64..1_000, 0..6),
        prop::collection::vec(0u64..1_000, 0..6),
    )
}

/// Arbitrary trace span: small id, short duration.
#[cfg(not(target_family = "wasm"))]
pub fn trace_span_strategy() -> impl Strategy<Value = TraceSpan> {
    (0u64..3, 0u64..1_000).prop_map(|(id, duration_ns)| TraceSpan { id, duration_ns })
}

/// Arbitrary trace: a short span series.
#[cfg(not(target_family = "wasm"))]
pub fn trace_strategy() -> impl Strategy<Value = Vec<TraceSpan>> {
    prop::collection::vec(trace_span_strategy(), 0..5)
}

/// Arbitrary trace set.
#[cfg(not(target_family = "wasm"))]
pub fn traces_strategy() -> impl Strategy<Value = Vec<Vec<TraceSpan>>> {
    prop::collection::vec(trace_strategy(), 0..8)
}

/// Optional finite value for a bucket summary field.
#[cfg(not(target_family = "wasm"))]
pub fn value_strategy() -> impl Strategy<Value = Option<f64>> {
    prop_oneof![Just(None), (-100.0f64..100.0f64).prop_map(Some)]
}

/// Arbitrary bucket read (summary shape from obs-window).
#[cfg(not(target_family = "wasm"))]
pub fn bucket_strategy() -> impl Strategy<Value = BucketRead> {
    (
        0u64..100,
        0u64..1_000,
        0usize..50,
        value_strategy(),
        value_strategy(),
        value_strategy(),
    )
        .prop_map(|(index, start_ns, count, mean, min, max)| BucketRead {
            index,
            start_ns,
            count,
            tier: SampleTier::of(count),
            mean,
            min,
            max,
        })
}

/// Arbitrary bucket series.
#[cfg(not(target_family = "wasm"))]
pub fn buckets_strategy() -> impl Strategy<Value = Vec<BucketRead>> {
    prop::collection::vec(bucket_strategy(), 0..8)
}
