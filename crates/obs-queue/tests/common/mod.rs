//! Shared proptest strategies for the obs-queue law and differential
//! suites.

#![allow(dead_code)]

#[cfg(not(target_family = "wasm"))]
use obs_queue::{CurveSample, QueueSample, Response, TtfbMarks};
#[cfg(not(target_family = "wasm"))]
use proptest::prelude::*;

/// Relative float comparison: exact for `None`, tolerant for `Some`.
#[cfg(not(target_family = "wasm"))]
pub fn approx_opt(actual: Option<f64>, expected: Option<f64>) -> bool {
    match (actual, expected) {
        (None, None) => true,
        (Some(actual), Some(expected)) => approx_eq(actual, expected),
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

/// Arbitrary queue record with small ids and optional marks.
#[cfg(not(target_family = "wasm"))]
pub fn queue_sample_strategy() -> impl Strategy<Value = QueueSample> {
    (0u64..4, mark_strategy(), mark_strategy(), mark_strategy()).prop_map(
        |(id, enqueue, service_start, done)| QueueSample::new(id, enqueue, service_start, done),
    )
}

/// Arbitrary queue record series.
#[cfg(not(target_family = "wasm"))]
pub fn queue_samples_strategy() -> impl Strategy<Value = Vec<QueueSample>> {
    prop::collection::vec(queue_sample_strategy(), 0..12)
}

/// Scale every present mark by `factor`.
#[cfg(not(target_family = "wasm"))]
pub fn scaled(sample: QueueSample, factor: u64) -> QueueSample {
    QueueSample::new(
        sample.id,
        sample.enqueue_ns.map(|mark| mark * factor),
        sample.service_start_ns.map(|mark| mark * factor),
        sample.done_ns.map(|mark| mark * factor),
    )
}

/// Arbitrary TTFB/TTLB write marks.
#[cfg(not(target_family = "wasm"))]
pub fn ttfb_marks_strategy() -> impl Strategy<Value = TtfbMarks> {
    (0u64..1_000, mark_strategy(), mark_strategy()).prop_map(
        |(start_ns, first_byte_ns, last_byte_ns)| TtfbMarks {
            start_ns,
            first_byte_ns,
            last_byte_ns,
        },
    )
}

/// Cumulative curve over a shared horizon: strictly increasing times and
/// non-decreasing values from non-negative rates.
#[cfg(not(target_family = "wasm"))]
pub fn curve(rates: &[u16], horizon: f64) -> Vec<CurveSample> {
    let count = rates.len();
    let step = horizon / count as f64;
    let mut points = vec![CurveSample::new(0.0, 0.0)];
    let mut value = 0.0;
    for (index, rate) in rates.iter().enumerate() {
        value += f64::from(*rate);
        let time = if index + 1 == count {
            horizon
        } else {
            step * (index + 1) as f64
        };
        points.push(CurveSample::new(time, value));
    }
    points
}

/// A pair of cumulative curves on the same horizon, so every arrival time is
/// inside the sampled service axis.
#[cfg(not(target_family = "wasm"))]
pub fn curve_pair_strategy() -> impl Strategy<Value = (Vec<CurveSample>, Vec<CurveSample>)> {
    (
        1u16..100,
        prop::collection::vec(0u16..20, 1..8),
        prop::collection::vec(0u16..20, 1..8),
    )
        .prop_map(|(horizon, arrival_rates, service_rates)| {
            let horizon = f64::from(horizon);
            (
                curve(&arrival_rates, horizon),
                curve(&service_rates, horizon),
            )
        })
}

/// Arbitrary demand-record response.
#[cfg(not(target_family = "wasm"))]
pub fn response_strategy() -> impl Strategy<Value = Response> {
    (0u64..1_000, 0u64..1_000).prop_map(|(sent_ns, latency_ns)| Response::new(sent_ns, latency_ns))
}

/// Arbitrary response series.
#[cfg(not(target_family = "wasm"))]
pub fn responses_strategy() -> impl Strategy<Value = Vec<Response>> {
    prop::collection::vec(response_strategy(), 0..8)
}

/// Arbitrary non-decreasing demand schedule.
#[cfg(not(target_family = "wasm"))]
pub fn demand_strategy() -> impl Strategy<Value = Vec<u64>> {
    prop::collection::vec(0u64..1_000, 0..8).prop_map(|mut slots| {
        slots.sort_unstable();
        slots
    })
}

/// Variability parameters around and outside the Kingman domain.
#[cfg(not(target_family = "wasm"))]
pub fn kingman_strategy() -> impl Strategy<Value = (f64, f64, f64, f64)> {
    (-0.5f64..1.5, -0.5f64..5.0, -0.5f64..5.0, 0.0f64..1_000.0)
}
