# REQUIREMENTS.md - obs-queue

Proof tiers and law dispositions for the queueing decomposition and bounds
crate (ADR-0027, ADR-0028). This file is the MS-1 declaration and the MS-8
law harness record for this crate.

## Measurement tier (MS-1)

| Crate | Tier | Why | MS items N/A |
|-------|------|-----|--------------|
| obs-queue | T1 | Pure queueing arithmetic library: deterministic math over recorded marks, curves, variability parameters, and demand records, no runtime consumers yet, no lock-free or I/O path | MS-2 (no bench target: linear passes over records and curves; there is no kernel to measure), MS-4 (allocation is bounded by the demand record length, not by event volume), MS-5 (no iai target), MS-6 (no service or percentile budget), MS-7 (no distributed binary) |

All items not listed N/A apply at the T1 column of the measurement standard.
MS-3: the evidence class is `recorded` (the demand record's issue times are
captured by the load generator; the correction is deterministic over them).
MS-8: this file's law table. MS-9: `src/oracle.rs` plus
`tests/differential.rs`. MS-12: every aggregate and corrected-sample read
carries its count and disclosure tier (L-4).

## Layer

`obs-queue` is L2: it depends on `obs-sample` (L2) through an intra-workspace
path dependency. ADR-0028 assigned L1 to the `obs-kit` plane; the layer rule
is applied to the actual dependency chain. The queue/service split discipline
mirrors `obs-journey` (L-8), but the record shape is owned locally so the two
crates' public APIs stay independent.

## IO lane (io-lanes contract)

`obs-queue` is **wasm lane**: pure logic over `u64` marks and demand slots
and `f64` curve and variability arithmetic. It needs no threads, processes,
signals, hardware, or privileged kernel interface, and it is not a
kernel-IO loop (there is no ring, no server, no event loop); it only reads
slices. It therefore builds for `wasm32-unknown-unknown` and `wasm32-wasip1`,
and is natively usable for free.

Wasm proof: both targets build, and the semantics suite runs under wasmtime
(`wasm32-wasip1`) with the `wasmtime` runner. `proptest` is native-only
(`rusty-fork` -> `wait-timeout` does not compile for wasm), so the property
and differential suites are `cfg`-gated. Commands are recorded in the
README's "Wasm lane proof" section.

## Law harness (ADR-0028 L-1..L-19)

| Law | Disposition | Evidence |
|-----|-------------|----------|
| L-1 zero denominator resilience | APPLIES: `kingman_vut` at zero load is exactly `0`; negative or supercritical load and non-finite parameters are `None`; empty curves give no min-plus bound; an empty aggregate has no means; an empty demand record gives an empty read | property: `l1_kingman_domain_edges`, `l1_zero_load_is_zero_wait`, `l1_degenerate_kingman_is_undefined`, `l1_markless_sample_is_empty`; semantics: `empty_aggregate_is_defined`, `min_plus_empty_or_invalid_curves_have_no_bound`, `coo_empty_record_is_defined` |
| L-2 additivity / aggregatability | APPLIES: `QueueAggregate::merge` equals the monolithic aggregate and is commutative and associative with the empty aggregate as identity | property: `l2_aggregate_merge_across_shards`, `l2_aggregate_merge_is_associative` |
| L-3 scale invariance | APPLIES: scaling every mark by `k` scales every phase by `k` and preserves the disclosure and the regression flag; the Kingman wait is homogeneous of degree one in the service time; scaling both axes of both curves scales the min-plus bound; scaling the demand record scales every corrected sample | property: `l3_mark_scaling_preserves_disclosure`, `l3_kingman_service_scaling`, `l3_min_plus_scales_with_axes`, `l3_coo_scales` |
| L-4 distributional honesty | APPLIES: `QueueAggregate` carries its record count, tier, and per-phase counts; `CooRead` carries slot/response/paired/unpaired counts, the corrected-sample tier, and the raw and corrected maxima | property: `l4_reads_carry_counts`, `l4_coo_reads_carry_counts` |
| L-5 causal isolation | N/A: no pluggable dependency or external input to toggle; the crate is pure computation over its arguments | - |
| L-6 graceful degradation fidelity | N/A: no dependency-loss path (no I/O, no fallible resource) | - |
| L-7 user impact coupling | N/A: no SLI registry; the SLI side lives in `obs-slo` | - |
| L-8 queue-vs-processing separation | APPLIES: queue wait and service time are measured at distinct marked boundaries; the split is disclosed (`Exact`/`Unsplit`/`QueueOnly`/`ServiceOnly`/`Empty`); an `Exact` split satisfies `queue + service == total`, and a non-exact split never reports both phases; a total is never split by imputation | property: `l8_split_is_disclosed_never_merged`; semantics: `split_arithmetic_sums_to_total`, `done_without_start_is_unsplit_never_imputed`, `single_mark_pairs_are_disclosed` |
| L-9 counter delta integrity | APPLIES: every phase is the exact checked difference of its marks; a regressed pair yields `None`, never a negative or saturated value; sums saturate at `u64::MAX` by documented policy; counts partition (`total_count == exact + unsplit`); the CoO delay saturates at zero and the corrected maximum bounds every recorded sample | property: `l9_deltas_are_exact_and_counts_partition`, `l9_coo_bounds_are_consistent`; semantics: `regressed_marks_yield_no_negative_duration`, `coo_regressed_send_never_underflows` |
| L-10 observer effect bound | APPLIES (construction): no syscall, no lock, no I/O; one linear pass per record set, one pass per arrival sample over the service samples, and one pass per demand record, with allocation bounded by the demand record length | documented in `lib.rs`; no iai target (MS-2 N/A) |
| L-11 Simpson guard | N/A: no treatment/control or group comparison | - |
| L-12 survivorship and denominator reconciliation | APPLIES: only responses paired with a demand slot are corrected; unpaired responses and unanswered slots are counted, never imputed | property: `l4_coo_reads_carry_counts`; semantics: `coo_counts_unpaired_work_without_imputing` |
| L-13 Goodhart resistance | N/A: no objective is optimized or gated; the crate reports measurements and chooses no action | - |
| L-14 risk measure coherence | N/A: no risk measure (VaR/ES) is defined | - |
| L-15 arrival-regime disclosure | N/A: no time-averaged statistic over a sample stream is computed; the Kingman approximation's stationarity assumption is disclosed in its doc contract (the catalog T-7 caveat) | - |
| L-16 hysteresis and recovery | N/A: no state machine | - |
| L-17 Little's law consistency | N/A: no occupancy or arrival-rate input is recorded; the queue wait is measured directly from marks, so no `L = lambda W` decomposition is offered (catalog Q-18 is a later entry) | - |
| L-18 sampling adequacy | N/A: no sampling period is declared; the read's tier is the `obs-sample` disclosure convention (L-4) | - |
| L-19 estimator efficiency disclosure | N/A: no sampling-based estimator; the reads are exact over the record, and the Kingman value is a closed-form approximation whose validity domain is stated, not a sampled estimator | - |

## Property tier (`tests/laws.rs`, `tests/semantics.rs`)

Sampled over random inputs with proptest: the Kingman domain edges, zero-load
exactness, degenerate parameters, markless records, aggregate shard merge
(commutativity, associativity, identity), mark/curve/demand scaling, count and
tier agreement on every read, split disclosure (exact sum, no imputed phase),
exact deltas, count partitioning, and CoO maximum consistency. Concrete
semantics: split arithmetic, done-without-start policy, regressed marks,
single mark pairs, empty aggregate, TTFB/TTLB ordering and unordered marks,
the Kingman domain edges, the analytic min-plus bound, the overload and
invalid-curve cases, the scripted stall correction, saturating CoO delay,
unpaired counting, and the empty demand record.

## Differential tier (MS-9, `tests/differential.rs`)

Every read (`queue_read`, `queue_aggregate`, `ttfb_read`, `kingman_vut`,
`min_plus_delay_bound`, `coo_corrected`) is compared against the
forever-oracle (`src/oracle.rs`) over arbitrary records, marks, curve pairs,
variability parameters, and demand records. Integer fields, flags, and
corrected sample vectors compare exactly; `f64` fields compare within a
relative tolerance because the oracle takes a deliberately different
arithmetic path (a different association for the VUT product, a full rescan
for the min-plus crossing).

## Model-checking tier (kani)

Not claimed. The crate has no unsafe code and no bit-level arithmetic that
kani would exhaust better than the property suite; add harnesses only if a
division site needs a bit-level proof.

## Lean tier

Not claimed. The statements here are finite record bookkeeping and
piecewise-linear interpolation; a Lean statement would restate the property
tests.
