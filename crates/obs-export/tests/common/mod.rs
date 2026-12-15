//! Shared proptest strategies for the obs-export law and differential
//! suites.

#![allow(dead_code)]

#[cfg(not(target_family = "wasm"))]
use obs_export::{MetricKind, MetricPoint, TraceId};
#[cfg(not(target_family = "wasm"))]
use obs_journey::Span;
#[cfg(not(target_family = "wasm"))]
use proptest::prelude::*;

/// Arithmetic helpers shared with the semantics suite.
pub mod convert {
    /// `u64` to the OTLP `intValue` carrier, saturating like the library.
    #[must_use]
    pub fn ns_to_int(value: u64) -> i64 {
        i64::try_from(value).unwrap_or(i64::MAX)
    }

    /// `usize` count to the OTLP `intValue` carrier.
    #[must_use]
    pub fn count_to_int(value: usize) -> i64 {
        i64::try_from(value).unwrap_or(i64::MAX)
    }
}

/// Optional mark: absent or a small timestamp (small so scaled sums stay
/// far from `u64` saturation and `i64` attribute limits).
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

/// Arbitrary trace identity.
#[cfg(not(target_family = "wasm"))]
pub fn trace_strategy() -> impl Strategy<Value = TraceId> {
    any::<u128>().prop_map(TraceId::from_u128)
}

/// Text that exercises the escaping paths: printable ASCII (quotes and
/// backslashes included), a newline case, and non-ASCII.
#[cfg(not(target_family = "wasm"))]
pub fn text_strategy() -> impl Strategy<Value = String> {
    prop_oneof![
        "[ -~]{0,12}",
        Just(String::from("a \"quoted\" \\ value\nsecond line")),
        Just(String::from("unicode \u{2713} label")),
    ]
}

/// Arbitrary metric point: repeated names, optional help, both kinds,
/// ordered-label maps, and any float (NaN and infinities included).
#[cfg(not(target_family = "wasm"))]
pub fn metric_strategy() -> impl Strategy<Value = MetricPoint> {
    (
        "[a-z_][a-z0-9_]{0,8}",
        prop::option::of(text_strategy()),
        any::<bool>(),
        prop::collection::btree_map("[a-zA-Z_][a-zA-Z0-9_]{0,6}", text_strategy(), 0..4),
        any::<f64>(),
    )
        .prop_map(|(name, help, counter, labels, value)| MetricPoint {
            name,
            help,
            kind: if counter {
                MetricKind::Counter
            } else {
                MetricKind::Gauge
            },
            labels,
            value,
        })
}
