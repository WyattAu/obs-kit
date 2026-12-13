# REQUIREMENTS.md - obs-window

Proof tiers and law dispositions for the observability windowed
aggregator (ADR-0027, ADR-0028). This file is the MS-1 declaration and
the MS-8 law harness record for this crate.

## Measurement tier (MS-1)

| Crate | Tier | Why | MS items N/A |
|-------|------|-----|--------------|
| obs-window | T1 | Pure aggregation library: deterministic arithmetic over recorded samples, no runtime consumers yet, no lock-free or I/O path | MS-2 (no bench target: one pass over the input with a map keyed by bucket; there is no kernel to measure), MS-4 (allocation is the returned output, bounded by the number of occupied buckets, not a hidden per-sample cost), MS-5 (no iai target), MS-6 (no service or percentile budget), MS-7 (no distributed binary) |

All items not listed N/A apply at the T1 column of the measurement
standard. MS-3: the evidence class is `recorded` throughout. MS-8: this
file's law table. MS-9: `src/oracle.rs` plus `tests/differential.rs`.
MS-12: every bucket read carries its sample count and disclosure tier
(L-4).

## Layer

`obs-window` is L2: it depends on `obs-sample`, which is L2 (see that
crate's REQUIREMENTS.md for the percentile-kit reconciliation). The
dependency is an intra-workspace path dependency. ADR-0027 assigned L1
to the plane; the layer rule is applied to the actual dependency chain.

## Law harness (ADR-0028 L-1..L-19)

| Law | Disposition | Evidence |
|-----|-------------|----------|
| L-1 zero denominator resilience | APPLIES: empty inputs yield empty reads; a zero-width span is one bucket (no division by zero); `ViolationRead::rate` is `None` at zero volume | property: `l1_empty_inputs_are_defined`, `l1_zero_width_is_one_bucket`; semantics: `zero_width_span_is_one_bucket`, `violation_rate_is_none_at_zero_denominator`, `empty_ring_yields_no_reads` |
| L-2 additivity / aggregatability | APPLIES: bucket counts add across shards merged with `obs_sample::merge_sorted`; counts and extremes are order independent | property: `l2_bucket_counts_add_across_shards`, `l2_counts_are_order_independent` |
| L-3 scale invariance | APPLIES: scaling timestamps and width together preserves bucket assignment; violation verdicts are invariant under positive power-of-two value scaling with a scaled threshold | property: `l3_width_scaling_preserves_assignment`, `l3_violation_verdicts_scale` |
| L-4 distributional honesty | APPLIES: `BucketRead`, `ViolationRead`, `BadMinuteMark`, and `HeatCell` all carry their count and `SampleTier` | property: `l4_reads_carry_count_and_tier`; semantics: `nan_is_counted_but_not_summarized`, `all_nan_bucket_has_count_but_no_summary` |
| L-5 causal isolation | N/A: no pluggable dependency or external input to toggle; the crate is pure computation over its arguments | - |
| L-6 graceful degradation fidelity | N/A: no dependency-loss path (no I/O, no fallible resource) | - |
| L-7 user impact coupling | N/A: no SLI is defined here; the SLI registry is obs-slo | - |
| L-8 queue-vs-processing separation | N/A BY CONSTRUCTION: one timestamp per record and each timestamp lands in exactly one bucket (and one heatmap cell), so no view merges two timestamps into one number. The dual-timestamp shape is obs-journey's | - |
| L-9 counter delta integrity | APPLIES: violation and total counts are exact integers; per-bucket violations never exceed the bucket volume and telescope to the single-bucket total; the rate stays in `0.0..=1.0` | property: `l9_violation_counts_are_exact`, `l9_violations_telescope` |
| L-10 observer effect bound | APPLIES (construction): one pass over the samples, no syscall, no lock, no I/O; allocation is bounded by the number of occupied buckets | documented in `lib.rs`; no iai target (MS-2 N/A) |
| L-11 Simpson guard | N/A: no aggregate-versus-segment reporting; buckets are the segments and each is reported with its own count | L-4 evidence |
| L-12 survivorship and denominator reconciliation | APPLIES: empty buckets are omitted, never silently zero-filled, and every read carries its count, so truncation is disclosed | L-4 evidence; documented in `lib.rs` |
| L-13 Goodhart resistance | N/A: no objective is optimized or gated | - |
| L-14 risk measure coherence | N/A: no risk measure is defined | - |
| L-15 arrival-regime disclosure | N/A: no SLI; violation rates are per-record, and no time-average versus arrival-average claim is made | - |
| L-16 hysteresis and recovery | N/A: no state machine; cluster runs are a deterministic decomposition, not a hysteresis state | - |
| L-17 Little's law consistency | N/A: no queue decomposition; obs-queue and obs-journey own it | - |
| L-18 sampling adequacy | N/A: no sampling declaration; obs-sample owns `SamplingDecl` | - |
| L-19 estimator efficiency disclosure | N/A: no sampling-based estimator; every read is an exact count over the recorded buckets | - |

## Property tier (`tests/laws.rs`, `tests/semantics.rs`)

Sampled over random inputs with proptest: empty-input totality for
every aggregator, zero-width span degeneracy, shard additivity of bucket
counts, order independence of counts and extremes, width and value
scaling, count-tier agreement on every read, violation exactness and
telescoping. Concrete semantics: inclusive/exclusive bucket boundaries,
origin clamping and start saturation, empty ring and empty slice, single
wide bucket, zero-width span, ring wrap-around, NaN summarization,
strict violation threshold, zero-denominator rate, inclusive
minimum-volume gate, heatmap assignment and clamping, cluster gap
merging.

## Differential tier (MS-9, `tests/differential.rs`)

Every aggregator (`bucket_reads`, `violation_reads`, `bad_minutes`,
`heatmap`, `clusters`) is compared bitwise against the forever-oracle
(`src/oracle.rs`, naive filter-and-recompute) over arbitrary samples
including NaN and infinities, arbitrary spans including zero width,
arbitrary thresholds, and degenerate value axes.

## Model-checking tier (kani)

Not claimed. The crate has no unsafe code and no arithmetic that kani
would exhaust better than the property suite; add harnesses only if a
bit-level bucket-index proof is needed.

## Lean tier

Not claimed. The statements here are finite-window bookkeeping; a Lean
statement would restate the property tests.
