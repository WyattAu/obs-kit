# REQUIREMENTS.md - obs-sample

Proof tiers and law dispositions for the observability sample plane
(ADR-0027, ADR-0028). This file is the MS-1 declaration and the MS-8 law
harness record for this crate.

## Measurement tier (MS-1)

| Crate | Tier | Why | MS items N/A |
|-------|------|-----|--------------|
| obs-sample | T1 | Pure record and view library: deterministic arithmetic over recorded samples, no runtime consumers yet, no lock-free or I/O path | MS-2 (no bench target: push is O(1) moves with no allocation, there is no kernel to measure), MS-4 (the ring allocates nothing, so the allocation budget is structurally zero and needs no alloc-kit harness), MS-5 (no iai target), MS-6 (no service or percentile budget), MS-7 (no distributed binary) |

All items not listed N/A apply at the T1 column of the measurement
standard. MS-3: the evidence class is `recorded` throughout. MS-8: this
file's law table. MS-9: `src/oracle.rs` plus `tests/differential.rs`.
MS-12: sampling adequacy is carried by `SamplingDecl` (L-18) and
distribution reads carry their sample-count tier (L-4).

## Layer

`obs-sample` is L2. ADR-0027 assigned L1, but its dependency
`percentile-kit` is registered L2 in `estate-tiers.json` and the layer rule
(L(n) never depends on L(n+1)+) forbids the L1 edge; the registry is
authoritative (docs/layers.md), so the crate, the registry entry, and the
ADR amendment all say L2 (reconciled 2026-12-13). `ds-ring` is L0.

## Law harness (ADR-0028 L-1..L-19)

| Law | Disposition | Evidence |
|-----|-------------|----------|
| L-1 zero denominator resilience | APPLIES: `mean` and `quantile` return `None` on an empty window; no divide by zero | property: `l1_empty_reads_are_defined`, `l1_nonempty_quantile_is_defined`; semantics: `mean_is_none_on_empty_ring` |
| L-2 additivity / aggregatability | APPLIES: `merge_sorted` is the shard merge; stable on equal timestamps | property: `l2_merge_equals_sorted_union`, `l2_window_commutes_with_merge` |
| L-3 scale invariance | APPLIES: positive value scaling commutes with the quantile read | property: `l3_value_scaling_commutes_with_quantile` |
| L-4 distributional honesty | APPLIES: every read is a `DistributionRead` carrying count and `SampleTier`; below `DISCLOSURE_MIN_SAMPLES` it is marked `UnderSampled` | property: `l4_reads_carry_count_and_tier`; semantics: `disclosure_tier_tracks_the_floor`, `quantile_excludes_nan_from_value_and_count` |
| L-5 causal isolation | N/A: no pluggable dependency or external input to toggle; the crate is pure computation over its arguments | - |
| L-6 graceful degradation fidelity | N/A: no dependency-loss path (no I/O, no fallible resource) | - |
| L-7 user impact coupling | N/A: no SLI is defined here; the SLI registry is obs-slo | - |
| L-8 queue-vs-processing separation | N/A BY CONSTRUCTION: one timestamp per record, and no view merges two timestamps into one number. The dual-timestamp shape is obs-journey's | - |
| L-9 counter delta integrity | APPLIES: `counter_deltas` yields non-negative deltas for non-negative counters and flags exactly the drops as resets | property: `l9_counter_deltas_are_non_negative_and_flag_drops`; semantics: `counter_delta_flags_resets` |
| L-10 observer effect bound | APPLIES (construction): `push` is O(1) moves with no allocation, no syscall, no lock; there is no instrumentation inside a measured path | documented in `lib.rs`; no iai target (MS-2 N/A) |
| L-11 Simpson guard | N/A: no aggregate-versus-segment reporting; windows are caller-composed | - |
| L-12 survivorship and denominator reconciliation | N/A beyond L-4: the ring is a bounded window and every read reports its count, so truncation is disclosed, never silent | L-4 evidence |
| L-13 Goodhart resistance | N/A: no objective is optimized or gated | - |
| L-14 risk measure coherence | N/A: no risk measure is defined | - |
| L-15 arrival-regime disclosure | N/A: no SLI; the quantile is over recorded values, not arrival-weighted | - |
| L-16 hysteresis and recovery | N/A: no state machine | - |
| L-17 Little's law consistency | N/A: no queue decomposition; obs-queue and obs-journey own it | - |
| L-18 sampling adequacy | APPLIES: `SamplingDecl` declares the sampling period and marks signal periods below twice it as aliased | property: `l18_aliasing_is_downward_closed`; semantics: `sampling_declaration_bounds_observability` |
| L-19 estimator efficiency disclosure | N/A: no sampling-based estimator; reads are exact order statistics over the recorded window, with no variance claim | - |

## Property tier (`tests/laws.rs`, `tests/semantics.rs`)

Sampled over random inputs with proptest: empty-window denominator
behavior, merge additivity and window/merge commutation, positive-scale
invariance, count-tier agreement on every read, counter delta integrity
and telescoping on monotone counters, aliasing monotonicity, window
subsequence bounds, ring retention and eviction return, latest-tail
exactness, inclusive window bounds, nearest-rank values, NaN exclusion.

## Differential tier (MS-9, `tests/differential.rs`)

The real `SampleRing<N>` is compared against the forever-oracle
(`src/oracle.rs`, naive `Vec`) after every push for N in {0, 1, 2, 7}:
iteration order, length, last, window, latest, quantile, mean, and counter
deltas, over arbitrary samples including NaN and infinities.

## Model-checking tier (kani)

Not claimed. The crate has no unsafe code and no arithmetic that kani would
exhaust better than the property suite; add harnesses only if a bit-level
counter proof is needed.

## Lean tier

Not claimed. The statements here are finite-window bookkeeping; a Lean
statement would restate the property tests.
