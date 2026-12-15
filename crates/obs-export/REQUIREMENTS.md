# REQUIREMENTS.md - obs-export

Proof tiers and law dispositions for the export path (OTLP-JSON spans,
Prometheus text metrics) of the observability plane (ADR-0027, ADR-0028).
This file is the MS-1 declaration and the MS-8 law harness record for
this crate.

## Measurement tier (MS-1)

| Crate | Tier | Why | MS items N/A |
|-------|------|-----|--------------|
| obs-export | T1 | Pure serialization library: deterministic encoding of recorded spans and metric reads, no runtime consumers yet, no lock-free or I/O path | MS-2 (no bench target: one linear pass per export; there is no kernel to measure), MS-4 (allocation is bounded by the produced text, not by event volume), MS-5 (no iai target), MS-6 (no service or percentile budget), MS-7 (no distributed binary) |

All items not listed N/A apply at the T1 column of the measurement
standard. MS-3: the evidence class is `recorded` (deterministic
serialization of recorded spans and metric reads). MS-8: this file's law
table. MS-9: `src/oracle.rs` plus `tests/differential.rs`. MS-12: every
export carries the journey counts and disclosure tier on the resource
(L-4).

## Layer

`obs-export` is L2: it depends on `obs-journey` (L2) and `obs-sample`
(L2) through intra-workspace path dependencies, and `obs-slo` (L2) only
as a dev-dependency for the metric bridge test. ADR-0027 assigned L1 to
the plane; the layer rule is applied to the actual dependency chain, as
for `obs-sample` and `obs-journey`.

## IO lane (io-lanes contract)

`obs-export` is **wasm lane**: pure logic over recorded marks, integer
counts, and text building. It needs no threads, processes, signals,
hardware, or privileged kernel interface, and it is not a kernel-IO loop
(there is no ring, no server, no event loop); it only reads slices and
writes strings. The transport that carries the produced bytes is a
separate adapter and is not in this crate. It therefore builds for
`wasm32-unknown-unknown` and `wasm32-wasip1`, and is natively usable for
free.

Wasm proof: both targets build, and the semantics suite runs under
wasmtime (`wasm32-wasip1`) with the `wasmtime` runner. `proptest` is
native-only (`rusty-fork` -> `wait-timeout`), so the law and differential
suites are `cfg`-gated and the semantics suite runs on wasm:

```bash
CARGO_TARGET_DIR=$HOME/.cache/cargo-target-cc2 \
  cargo build --workspace --target wasm32-unknown-unknown
CARGO_TARGET_DIR=$HOME/.cache/cargo-target-cc2 \
  cargo build --workspace --target wasm32-wasip1
CARGO_TARGET_DIR=$HOME/.cache/cargo-target-cc2 \
  CARGO_TARGET_WASM32_WASIP1_RUNNER=wasmtime \
  cargo test --workspace --target wasm32-wasip1
```

## Law harness (ADR-0028 L-1..L-19)

| Law | Disposition | Evidence |
|-----|-------------|----------|
| L-1 zero denominator resilience | APPLIES: an empty journey exports one well-formed resource block with an empty span list and zeroed counts, never a malformed document; an empty metric set renders the empty string, never a dangling `TYPE`; `NaN` and infinities render as `NaN`/`+Inf`/`-Inf` | property: `l1_export_is_well_formed`, `l1_empty_journey_is_empty_not_malformed`; semantics: `empty_journey_exports_empty_resource_block`, `values_render_prometheus_style` |
| L-2 additivity / aggregatability | APPLIES: `ResourceSpans::merge` equals exporting the merged journey and is commutative (associative with the empty export as identity by construction); spans are sorted by full record, so input order never changes the export; attributes are a `BTreeMap` serialized in key order | property: `l2_merge_of_exports_equals_export_of_merge`, `l2_merge_is_commutative`, `l2_export_is_order_independent`; semantics: `json_is_deterministic_across_input_order` |
| L-3 scale invariance | APPLIES: units are nanoseconds end to end - the exported timestamp delta equals the exported total, phase attributes are the read's ns values unchanged, and scaling every mark by `k` scales every exported timestamp and phase by `k` | property: `l3_units_are_nanoseconds` |
| L-4 distributional honesty | APPLIES: the resource carries the journey span count, the splittable/unsplittable/regressed counts, the per-phase contributing counts, and the disclosure tier; a metric point carries the value and count context of the read it exposes | property: `l4_counts_are_disclosed`; semantics: `slo_reads_map_to_metric_points` |
| L-5 causal isolation | N/A: no pluggable dependency or external input to toggle; the crate is pure encoding over its arguments | - |
| L-6 graceful degradation fidelity | N/A: no dependency-loss path (no I/O, no fallible resource); serialization errors are typed, not degraded | - |
| L-7 user impact coupling | N/A: no SLI registry; the SLO inventory lives in `obs-slo` | - |
| L-8 queue-vs-processing separation | APPLIES: queue wait and processing time are separate span attributes, each only when measured at its own boundary; they appear together only for an exact split, and then sum to the independently measured total; a total is never split by imputation | property: `l8_queue_and_service_stay_separate`; semantics: `complete_span_phases_are_separate_and_exact`, `done_without_start_is_unsplit_never_imputed` |
| L-9 counter delta integrity | APPLIES (carried): duration attributes are copied from the read unchanged, never recomputed; resource counts add with saturating arithmetic on merge and never wrap; `intValue` saturation above `i64::MAX` is documented | property: `l2_merge_of_exports_equals_export_of_merge`; semantics: `regressed_span_is_disclosed_never_repaired` |
| L-10 observer effect bound | APPLIES (construction): no syscall, no lock, no I/O; one linear pass per export and per text render, with allocation bounded by the produced text | documented in `lib.rs`; no iai target (MS-2 N/A) |
| L-11 Simpson guard | N/A: no treatment/control or group comparison | - |
| L-12 survivorship and denominator reconciliation | APPLIES: every input span appears in the export (the span array length equals the input length), including markless and regressed ones; nothing is dropped, and the resource count is the full count | property: `l1_export_is_well_formed`; semantics: `markless_span_is_unset` |
| L-13 Goodhart resistance | N/A: no objective is optimized or gated; the crate reports measurements and chooses no action | - |
| L-14 risk measure coherence | N/A: no risk measure (VaR/ES) is defined | - |
| L-15 arrival-regime disclosure | N/A: no time average; every count is an exact integer over recorded spans | - |
| L-16 hysteresis and recovery | N/A: no state machine | - |
| L-17 Little's law consistency | N/A: no occupancy or arrival-rate input | - |
| L-18 sampling adequacy | N/A: no sampling period is declared; the tier is the `obs-sample` disclosure convention carried through (L-4) | - |
| L-19 estimator efficiency disclosure | N/A: no sampling-based estimator | - |

## Property tier (`tests/laws.rs`, `tests/semantics.rs`)

Sampled over random spans, span series, trace identities, and metric
points with proptest: well-formed JSON for every export, the empty
journey, shard merge (commutativity and export-of-merge), input-order
independence, nanosecond unit preservation under mark scaling, count and
tier disclosure, and the queue/service separation with the exact-split
sum identity. Concrete semantics: the empty resource block, deterministic
golden snapshots (JSON and Prometheus text), JSON string escaping with
round-trip, parent span ids, span phases, done-without-start, regressed
marks, markless spans, label ordering, help/type deduplication, value
rendering, and the `obs-slo` metric bridge.

## Differential tier (MS-9, `tests/differential.rs`)

`export_journey` is compared with the forever-oracle
(`src/oracle.rs`), which rebuilds the resource attributes one insert at a
time and sorts by selection instead of using the derived order, and
`prometheus_text` is compared with the oracle's character-by-character
escaping and linear name scan. Whole structures and exact strings compare
equal over arbitrary spans, traces, and metric points.

## Model-checking tier (kani)

Not claimed. The crate has no unsafe code and no bit-level arithmetic
that kani would exhaust better than the property suite.

## Lean tier

Not claimed. The statements here are finite serialization bookkeeping; a
Lean statement would restate the property tests.
