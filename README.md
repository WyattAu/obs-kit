# obs-kit

Observability analytics plane for the WyattAu estate (ADR-0027, layer L1):
timestamped samples and the analytics that run over recorded windows.

This repo is in the kit-freeze discipline: one crate, fully done, before the
next one is founded. The plane's planned crates are `obs-sample`,
`obs-window`, `obs-slo`, and `obs-journey`; all four exist today.

## Crates

| Crate | Concern | Depends on |
|-------|---------|------------|
| `obs-sample` | timestamped sample records (value + ns + optional label/session), fixed-capacity ring views | ds-kit (`ds-ring`), percentile-kit (`nearest_rank`) |
| `obs-window` | time-bucket aggregation over recorded samples: bucket summaries, violation counters, bad-minute marks, heatmaps, temporal clusters | `obs-sample` |
| `obs-slo` | SLI/SLO bookkeeping: error-budget state, burn rate and acceleration, multi-window multi-burn-rate conditions, composite dependency ceiling, SLI coverage | `obs-sample`, `obs-window` |
| `obs-journey` | session/journey spans: queue/service split with dual timestamps, TTFB/TTLB, trace variance attribution, commit-wait markers, bucket-summary bridge | `obs-sample`, `obs-window` |

## obs-sample

`obs-sample` is the record shape every later analytics crate reads.

- `Sample`: a `f64` value at a monotonic `u64` nanosecond timestamp, with
  optional interned label id and session id. `Copy`, fixed size, no allocation.
- `SampleRing<N>`: fixed-capacity ring of the newest samples, oldest first,
  built on `ds_ring::SampleRing`. Window selection by inclusive time range,
  newest-tail view, nearest-rank quantiles, means, and cumulative-counter
  deltas.
- `DistributionRead`: every statistic carries its sample count and the
  count's disclosure tier (`SampleTier`), so no number is consumed without
  its volume context.
- `SamplingDecl`: declares a telemetry source's sampling period and answers
  whether a signal period is aliased (Nyquist adequacy).
- `merge_sorted`: merges timestamp-ascending shards into one ascending
  stream, stable on equal timestamps.
- `oracle`: the forever-reference naive `Vec` implementation used by the
  differential tests (MS-9).

Evidence class: `recorded` (deterministic arithmetic over recorded samples).
No wall-clock threshold is claimed or gated.

## obs-window

`obs-window` is the windowed aggregator over recorded samples (ADR-0027).

- `BucketSpan`: fixed-width time buckets in nanoseconds, with an origin.
  Bucket starts are inclusive and ends exclusive; a zero width degenerates
  to one bucket (no division by zero).
- `bucket_reads`: per-bucket count, disclosure tier, mean, min, and max over
  any `IntoIterator<Item = &Sample>` (a slice or a `SampleRing`).
- `violation_reads`: threshold violation counters per bucket (catalog W-1),
  with a `rate()` that is `None` at zero volume.
- `bad_minutes`: bad-minute marks with an inclusive minimum-volume gate and
  a caller predicate (catalog W-2).
- `heatmap`: time-x-value 2D histogram cells with a `ValueAxis` (catalog W-3).
- `clusters`: deterministic runs of occupied buckets with a bounded gap
  tolerance (the deterministic part of catalog W-15).
- `oracle`: the forever-reference naive implementation used by the
  differential tests (MS-9).

Evidence class: `recorded` (deterministic arithmetic over recorded samples).

## obs-slo

`obs-slo` is the SRE budget formalism over recorded windows (ADR-0027,
ADR-0028).

- `WindowRead`: one evaluation interval with its event volume, its bad-event
  count, and the volume's disclosure tier. `window_reads` bridges
  `obs-window` threshold-violation buckets into window reads.
- `budget_read` / `BudgetLedger`: error-budget state (allowed-bad versus
  consumed-bad, remaining budget, exhausted flag); the ledger replays windows
  with monotone consumed budget.
- `burn_read` / `burn_series` / `burn_acceleration`: burn rate
  (consumed over allowed) and its per-second derivative `d(burn)/dt` over
  recorded windows (catalog W-5).
- `multi_window_read`: paired fast/slow lookbacks with threshold pairs; the
  policy fires only when both legs clear their thresholds (catalog W-4).
- `composite_ceiling`: system SLO ceiling composed from dependency
  availabilities, serial (product) or redundant (any-of), with the binding
  dependency (catalog W-7).
- `coverage_ratio`: journey registry x SLI registry inventory math, with
  per-journey requirements deduplicated and uncovered requirements counted
  (catalog W-6).
- `oracle`: the forever-reference naive implementation used by the
  differential tests (MS-9).

Evidence class: `recorded` (deterministic arithmetic over recorded windows).

## obs-journey

`obs-journey` is the session/journey span crate (ADR-0027, ADR-0028).

- `Span` / `span_read`: enqueue, service-start, and done marks with the
  dual-timestamp split (catalog Q-1). Queue wait and processing time are
  measured at distinct boundaries and never merged without disclosure:
  `SplitDisclosure` is `Exact` (queue + service == total), `Unsplit`
  (total measured, no exact split), `QueueOnly`, `ServiceOnly`, or
  `Empty`. A regressed mark pair yields no duration and is flagged, never
  saturated or made negative.
- `JourneyRead` / `journey_read`: span aggregate with per-phase counts,
  the span-count disclosure tier, and an associative, commutative merge
  with the empty read as identity (L-2).
- `ByteMarks` / `byte_read`: TTFB and TTLB from first-byte and last-byte
  write markers, with an `ordered` disclosure (catalog Q-2).
- `CommitRead` / `commit_read`: deterministic commit-start and sync-done
  marker counts with the externally supplied (`feed`) wait duration
  carried as given (catalog Q-7).
- `variance_attribution`: per-span ANOVA decomposition of the journey
  total variance; each span's contribution is its covariance with the
  total, so contributions sum to the total variance and shares sum to one
  when it is positive. Incomplete or duplicated traces are excluded and
  counted (catalog Q-11, L-12).
- `summary_from_buckets`: exact bridge from `obs-window` bucket
  summaries - total count and tier, value envelope, and a mean only when
  a single non-empty bucket carries one (a weighted mean across buckets
  is not reconstructible from summaries and is reported as `None`).
- `oracle`: the forever-reference naive implementation used by the
  differential tests (MS-9).

Evidence class: `recorded` (commit-wait durations are `feed`, carried as
supplied).

## Laws

The observability law harness (ADR-0028) dispositions live in each crate's
`REQUIREMENTS.md`, with the measurement tier declaration (MS-1).
`obs-sample` property-tests L-1, L-2, L-3, L-4, L-9, L-18; `obs-window`
property-tests L-1, L-2, L-3, L-4, L-9; `obs-slo` property-tests L-1, L-2,
L-3, L-4, L-9 and declares L-15 N/A (no SLI weighting is offered);
`obs-journey` property-tests L-1, L-2, L-3, L-4, L-8, L-9 and declares
L-17 N/A (no occupancy or arrival-rate input). L-8 is honored by
construction in the first three (one timestamp per record, no wait/service
merge) and is the central disclosure of `obs-journey`.

## Build

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

### Wasm lane proof

`obs-sample`, `obs-window`, `obs-slo`, and `obs-journey` are wasm-lane
crates (pure logic, no threads or kernel interfaces). The whole workspace
builds for both wasm targets and the unit tests run under wasmtime
(`wasm32-wasip1`). `proptest` is native-only (`rusty-fork` -> `wait-timeout`
does not compile for wasm), so the property suites are `cfg`-gated and the
semantics suites run on wasm:

```bash
rustup target add wasm32-unknown-unknown wasm32-wasip1   # once
CARGO_TARGET_DIR=$HOME/.cache/cargo-target-q2 cargo build --workspace --target wasm32-unknown-unknown
CARGO_TARGET_DIR=$HOME/.cache/cargo-target-q2 CARGO_TARGET_WASM32_WASIP1_RUNNER=wasmtime \
  cargo test --workspace --target wasm32-wasip1
```

All commands finish with exit code 0 (re-recorded 2026-12-14: 53 tests +
4 doc-tests under wasmtime). The target directory is private to this lane
and never committed.

## Layout

```
crates/obs-sample/    the crate (src, tests, REQUIREMENTS.md)
crates/obs-window/    the crate (src, tests, REQUIREMENTS.md)
crates/obs-slo/       the crate (src, tests, REQUIREMENTS.md)
crates/obs-journey/   the crate (src, tests, REQUIREMENTS.md)
```

## License

MIT OR Apache-2.0.
