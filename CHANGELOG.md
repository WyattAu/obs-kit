# Changelog

All notable changes to this project are documented here. Format:
[Keep a Changelog](https://keepachangelog.com/); versions follow
[semver](https://semver.org).

## [Unreleased]

### Added

- `obs-export`: export path for the observability plane (encoding only, no
  transport). `export_journey` maps `obs-journey` spans to OTLP-shaped
  `ResourceSpans` with typed `SpanData` records and serializes OTLP-JSON
  (JSON only, no protobuf in v1); resource attributes carry the journey
  counts and disclosure tier (L-4) and span attributes keep queue wait and
  processing time separate (L-8). `MetricPoint` / `prometheus_text` render
  metric reads as Prometheus text exposition.
- `obs-export` law harness (MS-8) property tests for L-1, L-2, L-3, L-4,
  L-8 in `crates/obs-export/tests/laws.rs`; oracle (`src/oracle.rs`) and
  differential suite in `crates/obs-export/tests/differential.rs`; golden
  JSON/text snapshots and escaping tests in
  `crates/obs-export/tests/semantics.rs`.
- Wasm lane proof extended to `obs-export`: both wasm targets build and its
  semantics suite runs under wasmtime.
- `obs-queue`: queueing decomposition and bounds (ADR-0028 family F1) with
  `QueueSample` triple-timestamp records and the disclosed queue/service
  split (catalog Q-1, L-8), `QueueAggregate` with per-phase counts and shard
  merge (L-2, L-4), TTFB/TTLB write marks (Q-2), the validity-bounded Kingman
  VUT wait approximation (Q-3), the min-plus vertical deviation delay bound
  over sampled curves (Q-4), and Tene coordinated-omission correction over a
  demand record (Q-8).
- `obs-queue` law harness (MS-8) property tests for L-1, L-2, L-3, L-4, L-8,
  L-9 in `crates/obs-queue/tests/laws.rs`; oracle (`src/oracle.rs`) and
  differential suite in `crates/obs-queue/tests/differential.rs`.
- Wasm lane proof extended to `obs-queue`: both wasm targets build and its
  semantics suite runs under wasmtime.

## [0.1.0] - 2026-12-13

### Added

- Workspace founded (ADR-0027): `obs-kit`, observability analytics plane,
  layer L1.
- `obs-sample`: timestamped sample records (`Sample`: value, ns, optional
  label and session ids) and fixed-capacity ring views (`SampleRing<N>` over
  `ds_ring::SampleRing`) with inclusive time-window selection, newest-tail
  views, nearest-rank quantiles via percentile-kit, means, and
  cumulative-counter deltas with reset flags.
- `DistributionRead` / `SampleTier`: every distribution read carries its
  sample count and disclosure tier (L-4).
- `SamplingDecl`: sampling-period declaration with Nyquist aliasing checks
  (L-18).
- `merge_sorted`: stable merge of timestamp-ascending shards (L-2).
- `oracle`: forever-reference naive `Vec` implementation for differential
  testing (MS-9).
- Law harness (MS-8) property tests for L-1, L-2, L-3, L-4, L-9, L-18 in
  `crates/obs-sample/tests/laws.rs`; differential suite in
  `crates/obs-sample/tests/differential.rs`.
- `obs-window`: time-bucket aggregation over recorded samples (ADR-0027)
  with `BucketSpan` (inclusive start, exclusive end, zero-width
  degeneracy), per-bucket summaries (`BucketRead`), threshold violation
  counters (catalog W-1), bad-minute marks with an inclusive
  minimum-volume gate (W-2), time-x-value heatmap cells (W-3), and
  deterministic temporal-cluster runs (W-15 pre-processing).
- `obs-window` law harness (MS-8) property tests for L-1, L-2, L-3, L-4,
  L-9 in `crates/obs-window/tests/laws.rs`; oracle (`src/oracle.rs`) and
  differential suite in `crates/obs-window/tests/differential.rs`.
- `obs-slo`: SLI/SLO bookkeeping (ADR-0027, ADR-0028) with
  `WindowRead` (volume + bad count + tier, bridged from `obs-window`
  violation buckets), error-budget state (`budget_read`) and a monotone
  replay ledger (`BudgetLedger`), burn rate and per-second
  `d(burn)/dt` acceleration (catalog W-5), paired fast/slow multi-window
  multi-burn-rate conditions (W-4), the composite dependency ceiling
  with serial/redundant composition (W-7), and the journey x SLI
  coverage ratio (W-6).
- `obs-slo` law harness (MS-8) property tests for L-1, L-2, L-3, L-4,
  L-9 in `crates/obs-slo/tests/laws.rs`; oracle (`src/oracle.rs`) and
  differential suite in `crates/obs-slo/tests/differential.rs`.
- `obs-journey`: session and journey spans (ADR-0027, ADR-0028) with
  the dual-timestamp queue/service split and its disclosure
  (`SplitDisclosure`: exact, unsplit, queue-only, service-only, empty),
  journey aggregation with per-phase counts and shard merge (L-2),
  TTFB/TTLB byte markers with an ordering disclosure (catalog Q-2),
  commit-wait marker counts with externally supplied (`feed`)
  durations (Q-7), per-span variance attribution of the journey total
  (Q-11), and the exact bucket-summary bridge from `obs-window`.
- `obs-journey` law harness (MS-8) property tests for L-1, L-2, L-3,
  L-4, L-8, L-9 in `crates/obs-journey/tests/laws.rs`; oracle
  (`src/oracle.rs`) and differential suite in
  `crates/obs-journey/tests/differential.rs`.
- Wasm lane proof: the whole workspace builds for
  `wasm32-unknown-unknown` and `wasm32-wasip1` (build-only; no wasm test
  runner). Commands and results recorded in the README.
