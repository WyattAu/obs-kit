# REQUIREMENTS.md - obs-journey

Proof tiers and law dispositions for the session/journey span crate
(ADR-0027, ADR-0028). This file is the MS-1 declaration and the MS-8 law
harness record for this crate.

## Measurement tier (MS-1)

| Crate | Tier | Why | MS items N/A |
|-------|------|-----|--------------|
| obs-journey | T1 | Pure span arithmetic library: deterministic math over recorded marks, no runtime consumers yet, no lock-free or I/O path | MS-2 (no bench target: linear passes over spans and traces; there is no kernel to measure), MS-4 (allocation is bounded by the span-identity set and the trace count, not by event volume), MS-5 (no iai target), MS-6 (no service or percentile budget), MS-7 (no distributed binary) |

All items not listed N/A apply at the T1 column of the measurement
standard. MS-3: the evidence class is `recorded` (commit-wait durations
are `feed`, carried as supplied). MS-8: this file's law table. MS-9:
`src/oracle.rs` plus `tests/differential.rs`. MS-12: every journey,
summary, commit, and variance read carries its count and disclosure tier
(L-4).

## Layer

`obs-journey` is L2: it depends on `obs-window` (L2) and `obs-sample`
(L2) through intra-workspace path dependencies. ADR-0027 assigned L1 to
the plane; the layer rule is applied to the actual dependency chain.

## IO lane (io-lanes contract)

`obs-journey` is **wasm lane**: pure logic over `u64` marks, integer
counts, and `f64` attribution arithmetic. It needs no threads, processes,
signals, hardware, or privileged kernel interface, and it is not a
kernel-IO loop (there is no ring, no server, no event loop); it only
reads slices. It therefore builds for `wasm32-unknown-unknown` and
`wasm32-wasip1`, and is natively usable for free.

Wasm proof is build-only (the workspace has no wasm test runner):

```bash
CARGO_TARGET_DIR=$HOME/.cache/cargo-target-p1 \
  cargo build --workspace --target wasm32-unknown-unknown
CARGO_TARGET_DIR=$HOME/.cache/cargo-target-p1 \
  cargo build --workspace --target wasm32-wasip1
```

Both targets build; the exact commands and results are recorded in the
README's "Wasm lane proof" section.

## Law harness (ADR-0028 L-1..L-19)

| Law | Disposition | Evidence |
|-----|-------------|----------|
| L-1 zero denominator resilience | APPLIES: `mean_queue_ns` and `mean_service_ns` are `Option<f64>` and are `None` at an empty journey; `share` is `None` below two traces or at zero total variance; an empty trace set, bucket set, and marker set are all defined | property: `l1_markless_span_is_empty`, `l1_degenerate_variance_is_undefined`; semantics: `empty_journey_is_defined` |
| L-2 additivity / aggregatability | APPLIES: `JourneyRead::merge` equals the monolithic read and is commutative and associative with the empty read as identity; the bucket bridge of a concatenation equals the merge of the bridges; the per-span contributions decompose the total variance and the shares sum to one when it is positive | property: `l2_journey_merge_across_shards`, `l2_journey_merge_is_associative`, `l2_summary_bridge_merge_across_shards`, `l2_variance_contributions_sum_to_total` |
| L-3 scale invariance | APPLIES: scaling every mark by `k` scales every phase by `k` and preserves the disclosure and the regression flag; byte deltas scale; scaling durations by `k` scales variances by `k^2` and preserves the shares | property: `l3_mark_scaling_preserves_disclosure`, `l3_byte_deltas_scale`, `l3_variance_scaling` |
| L-4 distributional honesty | APPLIES: `JourneyRead` carries its span count, tier, and per-phase counts; `SummaryRead` carries its bucket count, sample count, and tier; `VarianceRead` carries retained/excluded trace counts, per-attribution samples, and tier; `CommitRead` carries both marker counts | property: `l4_journey_reads_carry_counts`, `l4_summary_carries_count`; semantics: `commit_counts_are_deterministic_and_wait_is_carried` |
| L-5 causal isolation | N/A: no pluggable dependency or external input to toggle; the crate is pure computation over its arguments | - |
| L-6 graceful degradation fidelity | N/A: no dependency-loss path (no I/O, no fallible resource) | - |
| L-7 user impact coupling | N/A: no SLI registry; a journey read is already keyed to one journey's spans, and the journey x SLI inventory lives in `obs-slo` | - |
| L-8 queue-vs-processing separation | APPLIES: queue and service are measured at distinct marked boundaries; the split is disclosed (`Exact`/`Unsplit`/`QueueOnly`/`ServiceOnly`/`Empty`); an `Exact` split satisfies `queue + service == total`, and a non-exact split never reports both phases; a total is never split by imputation | property: `l8_split_is_disclosed_never_merged`; semantics: `split_arithmetic_sums_to_total`, `done_without_start_is_unsplit_never_imputed`, `single_mark_pairs_are_disclosed` |
| L-9 counter delta integrity | APPLIES: every phase is the exact checked difference of its marks; a regressed pair yields `None`, never a negative or saturated value; sums saturate at `u64::MAX` by documented policy; counts partition (`total_count == splittable + unsplittable`); commit pending never wraps | property: `l9_deltas_are_exact_and_counts_partition`, `l9_commit_counts`; semantics: `regressed_marks_yield_no_negative_duration` |
| L-10 observer effect bound | APPLIES (construction): no syscall, no lock, no I/O; one linear pass per span set, per trace set, and per bucket set, with allocation bounded by the span-identity and trace counts | documented in `lib.rs`; no iai target (MS-2 N/A) |
| L-11 Simpson guard | N/A: no treatment/control or group comparison; the attribution reports every span segment next to the journey total, so a span effect is never averaged away | - |
| L-12 survivorship and denominator reconciliation | APPLIES: a trace missing a span or repeating one is excluded from attribution and counted in `excluded`, never imputed; the retained count is disclosed | semantics: `variance_attribution_excludes_incomplete_traces`; L-4 evidence |
| L-13 Goodhart resistance | N/A: no objective is optimized or gated; the crate reports measurements and chooses no action | - |
| L-14 risk measure coherence | N/A: no risk measure (VaR/ES) is defined | - |
| L-15 arrival-regime disclosure | N/A: no SLI weighting is offered; every aggregate is an exact integer sum over recorded spans, not a time average, so no PASTA claim is made | - |
| L-16 hysteresis and recovery | N/A: no state machine | - |
| L-17 Little's law consistency | N/A: no occupancy or arrival-rate input; the crate measures span durations only, so no `L = lambda W` decomposition is offered (queueing bounds belong to `obs-queue`) | - |
| L-18 sampling adequacy | N/A: no sampling period is declared; the read's tier is the `obs-sample` disclosure convention (L-4) | - |
| L-19 estimator efficiency disclosure | N/A: no sampling-based estimator; the attribution is the exact sample covariance over fully recorded traces | - |

## Property tier (`tests/laws.rs`, `tests/semantics.rs`)

Sampled over random inputs with proptest: markless spans, degenerate
variance, journey and summary shard merge (commutativity,
associativity, identity), the variance decomposition identity, mark and
duration scaling, count and tier agreement on every read, split
disclosure (exact sum, no imputed phase), exact deltas, count
partitioning, and saturating commit counts. Concrete semantics: split
arithmetic, done-without-start policy, regressed marks, single mark
pairs, empty journey, TTFB/TTLB ordering and unordered marks, commit
marker counts, the variance attribution identity and trace exclusion,
and the bucket bridge.

## Differential tier (MS-9, `tests/differential.rs`)

Every read (`span_read`, `journey_read`, `byte_read`, `commit_read`,
`summary_from_buckets`, `variance_attribution`) is compared against the
forever-oracle (`src/oracle.rs`) over arbitrary spans, marks, traces, and
bucket summaries. Integer fields and flags compare exactly; `f64` fields
compare within a relative tolerance because the oracle takes a
deliberately different arithmetic path (one-pass `E[XY] - E[X]E[Y]`
against two-pass centered sums).

## Model-checking tier (kani)

Not claimed. The crate has no unsafe code and no bit-level arithmetic
that kani would exhaust better than the property suite; add harnesses
only if a division site needs a bit-level proof.

## Lean tier

Not claimed. The statements here are finite span bookkeeping; a Lean
statement would restate the property tests.
