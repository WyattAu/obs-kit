# REQUIREMENTS.md - obs-slo

Proof tiers and law dispositions for the observability SLI/SLO
bookkeeping crate (ADR-0027, ADR-0028). This file is the MS-1 declaration
and the MS-8 law harness record for this crate.

## Measurement tier (MS-1)

| Crate | Tier | Why | MS items N/A |
|-------|------|-----|--------------|
| obs-slo | T1 | Pure bookkeeping library: deterministic arithmetic over recorded window counters, no runtime consumers yet, no lock-free or I/O path | MS-2 (no bench target: one linear pass per window series and one set pass per registry; there is no kernel to measure), MS-4 (allocation is bounded by the journey and SLI registry sizes, not by event volume), MS-5 (no iai target), MS-6 (no service or percentile budget), MS-7 (no distributed binary) |

All items not listed N/A apply at the T1 column of the measurement
standard. MS-3: the evidence class is `recorded` throughout. MS-8: this
file's law table. MS-9: `src/oracle.rs` plus `tests/differential.rs`.
MS-12: every window, budget, burn, and multi-window read carries its
count and disclosure tier (L-4).

## Layer

`obs-slo` is L2: it depends on `obs-window` (L2) and `obs-sample` (L2)
through intra-workspace path dependencies. ADR-0027 assigned L1 to the
plane; the layer rule is applied to the actual dependency chain.

## IO lane (io-lanes contract)

`obs-slo` is **wasm lane**: pure logic over `usize`/`u64` counters,
`f64` ratios, integer interval selection, and set inventory. It needs no
threads, processes, signals, hardware, or privileged kernel interface,
and it is not a kernel-IO loop (there is no ring, no server, no event
loop); it only reads slices. It therefore builds for
`wasm32-unknown-unknown` and `wasm32-wasip1`, and is natively usable for
free.

Wasm proof is build-only (the workspace has no wasm test runner):

```bash
CARGO_TARGET_DIR=$HOME/.cache/cargo-target-o3 \
  cargo build --workspace --target wasm32-unknown-unknown
CARGO_TARGET_DIR=$HOME/.cache/cargo-target-o3 \
  cargo build --workspace --target wasm32-wasip1
```

Both targets build; the exact commands and results are recorded in the
README's "Wasm lane proof" section.

## Law harness (ADR-0028 L-1..L-19)

| Law | Disposition | Evidence |
|-----|-------------|----------|
| L-1 zero denominator resilience | APPLIES: every ratio is `Option<f64>` and is `None` at an empty window, a target of 1.0, a zero lookback, an empty dependency list, or an empty requirement inventory | property: `l1_empty_inputs_are_defined`, `l1_unit_target_has_no_ratio`, `l1_zero_target_allows_everything`, `l1_zero_lookback_selects_nothing`; semantics: `coverage_zero_cases_are_undefined`, `unit_target_exhausts_on_any_bad_event`, `window_bad_saturates_at_total` |
| L-2 additivity / aggregatability | APPLIES: budget counters add across shards; multi-window aggregation is order independent; coverage over a registry union is monotone in the covered count | property: `l2_budget_totals_add_across_shards`, `l2_multi_window_is_order_independent`, `l2_coverage_union_is_monotone` |
| L-3 scale invariance | APPLIES: scaling timestamps, span ends, and lookbacks by the same factor preserves selected windows, burns, and the firing verdict; burn acceleration is per second, so it scales by 1/k | property: `l3_time_scaling_preserves_multi_window`, `l3_burn_acceleration_scales_inverse`; semantics: `burn_acceleration_is_per_second` |
| L-4 distributional honesty | APPLIES: `WindowRead`, `BudgetRead`, `BurnRead`, and `MultiWindowRead` carry their count and `SampleTier`; `CeilingRead` carries its dependency count; `CoverageRead` carries required/covered counts | property: `l4_reads_carry_counts_and_tiers`, `l4_multi_window_carries_counts_and_tiers`; semantics: `ledger_telescopes_windows` |
| L-5 causal isolation | N/A: no pluggable dependency or external input to toggle; the crate is pure computation over its arguments | - |
| L-6 graceful degradation fidelity | N/A: no dependency-loss path (no I/O, no fallible resource) | - |
| L-7 user impact coupling | APPLIES (inventory): `JourneyRequirements` names the journey each required SLI proxies, and `coverage_ratio` counts orphan requirements as uncovered instead of dropping them | semantics: `coverage_deduplicates_requirements_and_counts_journeys`, `coverage_registry_empty_is_zero_not_undefined` |
| L-8 queue-vs-processing separation | N/A BY CONSTRUCTION: a window is one interval of counters; there is no wait/service pair to merge | - |
| L-9 counter delta integrity | APPLIES: `bad` never exceeds `total`; replaying windows only adds counters, so the consumed budget is monotone and telescopes to the direct sum; the remaining budget is the exact complement | property: `l9_consumed_budget_is_monotone_under_replay`, `l9_window_bad_is_bounded`, `l9_remaining_is_exact_complement`; semantics: `ledger_telescopes_windows` |
| L-10 observer effect bound | APPLIES (construction): no syscall, no lock, no I/O; one linear pass per window series and one set pass per registry | documented in `lib.rs`; no iai target (MS-2 N/A) |
| L-11 Simpson guard | N/A: no treatment/control or group comparison; a leg is a ratio of sums (the SRE policy definition), and each contributing window stays separately readable through `burn_series` with its own counters | - |
| L-12 survivorship and denominator reconciliation | APPLIES: the coverage denominator counts every distinct requirement, including uncovered ones, and the journey count is reported beside it; journeys with no requirements are disclosed by exclusion from `journeys_covered`, never counted as covered | semantics: `coverage_zero_cases_are_undefined`, `coverage_deduplicates_requirements_and_counts_journeys`; L-4 evidence |
| L-13 Goodhart resistance | N/A: no objective is optimized or gated; the crate computes policy state and chooses no action | - |
| L-14 risk measure coherence | N/A: no risk measure (VaR/ES) is defined; the ceiling is a composition algebra, not a risk functional | - |
| L-15 arrival-regime disclosure | N/A: no SLI weighting is offered. Every aggregate is an exact integer count over recorded windows (request-weighted by construction), not a time average, so no PASTA claim is made | - |
| L-16 hysteresis and recovery | N/A: no state machine; the multi-window condition is stateless per evaluation | - |
| L-17 Little's law consistency | N/A: no queue decomposition; obs-queue and obs-journey own it | - |
| L-18 sampling adequacy | N/A: no sampling declaration; obs-sample owns `SamplingDecl` | - |
| L-19 estimator efficiency disclosure | N/A: no sampling-based estimator; every read is exact arithmetic over recorded counters | - |

## Property tier (`tests/laws.rs`, `tests/semantics.rs`)

Sampled over random inputs with proptest: empty-input totality, unit and
zero targets, zero lookback, shard additivity of budget counters, order
independence of multi-window aggregation, coverage monotonicity under
registry union, time-unit scaling of selection and acceleration,
count-tier agreement on every read, monotone consumed budget under
replay, and the remaining-budget complement. Concrete semantics: budget
arithmetic, threshold crossing at equality, fast/slow leg edges,
half-open lookback boundaries, serial and redundant ceiling math, NaN
availability binding, coverage zero and duplicate cases, the
`obs-window` violation-bucket bridge, bad saturation, ledger
telescoping, and per-second acceleration definedness.

## Differential tier (MS-9, `tests/differential.rs`)

Every read (`budget_read`, `burn_read`, `burn_acceleration`,
`multi_window_read`, `composite_ceiling`, `coverage_ratio`) is compared
against the forever-oracle (`src/oracle.rs`) over arbitrary windows,
targets including NaN and out-of-range, policies, availabilities
including NaN, and journey/SLI registries. Integer fields and flags
compare exactly; `f64` fields compare within a relative tolerance
because the oracle takes a deliberately different arithmetic path.

## Model-checking tier (kani)

Not claimed. The crate has no unsafe code and no bit-level arithmetic
that kani would exhaust better than the property suite; add harnesses
only if a division site needs a bit-level proof.

## Lean tier

Not claimed. The statements here are finite-window bookkeeping; a Lean
statement would restate the property tests.
