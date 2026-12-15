//! Differential test against the forever-oracle (MS-9): the export and the
//! exposition text are compared with the naive reference on arbitrary
//! spans, trace identities, and metric points.

#![cfg(not(target_family = "wasm"))]

mod common;

use common::{metric_strategy, spans_strategy, trace_strategy};
use obs_export::{export_journey, oracle, prometheus_text};
use proptest::prelude::*;

proptest! {
    #[test]
    fn differential_export_journey(spans in spans_strategy(), trace in trace_strategy()) {
        prop_assert_eq!(export_journey(&spans, trace), oracle::export_journey(&spans, trace));
    }

    #[test]
    fn differential_prometheus_text(points in prop::collection::vec(metric_strategy(), 0..8)) {
        prop_assert_eq!(prometheus_text(&points), oracle::prometheus_text(&points));
    }
}
