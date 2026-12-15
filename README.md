# obs-kit

Observability analytics plane for the WyattAu estate (ADR-0027, layer L1):
timestamped samples and the analytics that run over recorded windows.

This repo is in the kit-freeze discipline: one crate, fully done, before the
next one is founded. The plane's analytics crates are `obs-sample`,
`obs-window`, `obs-slo`, `obs-journey`, and `obs-queue`; all five exist today,
and `obs-export` carries the export path (OTLP-JSON spans, Prometheus text
metrics) out of the process.

## Crates

| Crate | Concern | Depends on |
|-------|---------|------------|
| `obs-sample` | timestamped sample records (value + ns + optional label/session), fixed-capacity ring views | ds-kit (`ds-ring`), percentile-kit (`nearest_rank`) |
| `obs-window` | time-bucket aggregation over recorded samples: bucket summaries, violation counters, bad-minute marks, heatmaps, temporal clusters | `obs-sample` |
| `obs-slo` | SLI/SLO bookkeeping: error-budget state, burn rate and acceleration, multi-window multi-burn-rate conditions, composite dependency ceiling, SLI coverage | `obs-sample`, `obs-window` |
| `obs-journey` | session/journey spans: queue/service split with dual timestamps, TTFB/TTLB, trace variance attribution, commit-wait markers, bucket-summary bridge | `obs-sample`, `obs-window` |
| `obs-queue` | queueing decomposition and bounds: queue/service split, TTFB/TTLB, Kingman VUT (validity-bounded), min-plus delay bound, coordinated-omission correction | `obs-sample` |
| `obs-export` | export path (encoding only): OTLP-shaped spans as OTLP-JSON, Prometheus text metric exposition | `obs-sample`, `obs-journey` |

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

## obs-queue

`obs-queue` is the queueing decomposition and bounds crate (ADR-0027,
ADR-0028 family F1, catalog Q-1..Q-4 and Q-8).

- `QueueSample` / `queue_read`: enqueue, service-start, and done marks with
  the triple-timestamp split (catalog Q-1). Queue wait, service time, and the
  total are measured independently; `SplitDisclosure` is `Exact`,
  `Unsplit`, `QueueOnly`, `ServiceOnly`, or `Empty`, and a regressed mark
  pair yields no duration and is flagged, never saturated or made negative
  (L-8, L-9).
- `QueueAggregate` / `queue_aggregate`: per-phase sums with contributing
  counts, the record-count disclosure tier, and an associative, commutative
  merge with the empty aggregate as identity (L-2, L-4).
- `TtfbMarks` / `ttfb_read`: TTFB and TTLB from first-byte and last-byte
  write markers, with an `ordered` disclosure (catalog Q-2).
- `kingman_vut`: the VUT wait approximation
  `rho/(1-rho) * (ca2+cs2)/2 * Ts`, returned only inside its documented
  validity domain (`0 <= rho < 1`, finite non-negative parameters) and
  `None` outside it; never a silent approximation (catalog Q-3).
- `min_plus_delay_bound`: the min-plus vertical deviation of an arrival
  curve against a sampled service curve, `None` when the record supports no
  finite bound (overload, invalid curve, no sampled service evidence)
  (catalog Q-4).
- `coo_corrected`: coordinated-omission correction over a demand record
  (Tene): intended issue times against actual sends and measured latencies,
  folding generator delay back into the latency and filling the samples the
  closed loop never issued; unpaired work is counted, never imputed
  (catalog Q-8).
- `oracle`: the forever-reference naive implementation used by the
  differential tests (MS-9).

Evidence class: `recorded` (the demand record's issue times are captured by
the load generator).

## obs-export

`obs-export` is the export path of the plane (ADR-0027, ADR-0028):
encoding only, with no network, transport, retry, or queue in the crate.

- `export_journey`: maps `obs-journey` spans to OTLP-shaped
  `ResourceSpans`. `SpanData` is the typed span record (`traceId`,
  `spanId`, `parentSpanId`, name, start/end ns, attributes, status) and
  `to_json` emits OTLP-JSON (JSON only, no protobuf in v1; the documented
  subset follows the proto3 JSON mapping: hex ids, decimal-string 64-bit
  integers, integer status codes).
- `Resource::journey` / `ResourceSpans::merge`: the journey counts
  (spans, splittable, unsplittable, regressed, per-phase contributing
  counts) and the disclosure tier ride on the resource (L-4); merging
  exports is associative and commutative and equals exporting the merged
  journey (L-2).
- `MetricPoint` / `prometheus_text`: name, value, and labels in the
  Prometheus text exposition format (`# HELP`, `# TYPE`, sample lines) for
  `obs-slo` reads; labels serialize in key order and label values escape
  `\`, `"`, and newline.
- `oracle`: the forever-reference naive implementation used by the
  differential tests (MS-9).

Evidence class: `recorded` (deterministic serialization of recorded spans
and metric reads).

## Laws

The observability law harness (ADR-0028) dispositions live in each crate's
`REQUIREMENTS.md`, with the measurement tier declaration (MS-1).
`obs-sample` property-tests L-1, L-2, L-3, L-4, L-9, L-18; `obs-window`
property-tests L-1, L-2, L-3, L-4, L-9; `obs-slo` property-tests L-1, L-2,
L-3, L-4, L-9 and declares L-15 N/A (no SLI weighting is offered);
`obs-journey` property-tests L-1, L-2, L-3, L-4, L-8, L-9 and declares
L-17 N/A (no occupancy or arrival-rate input). `obs-queue` property-tests
L-1, L-2, L-3, L-4, L-8, L-9 and declares L-17 N/A (the wait is measured
from marks, not decomposed through `L = lambda W`). `obs-export`
property-tests L-1, L-2, L-3, L-4, L-8 and declares L-17 N/A (no
occupancy or arrival-rate input). L-8 is honored by construction in the
sample/window/slo crates (one timestamp per record, no wait/service
merge) and is the central disclosure of `obs-journey`, `obs-queue`, and
`obs-export`.

## Build

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

### Wasm lane proof

`obs-sample`, `obs-window`, `obs-slo`, `obs-journey`, `obs-queue`, and
`obs-export` are wasm-lane crates (pure logic, no threads or kernel
interfaces). The whole
workspace builds for both wasm targets and the unit tests run under wasmtime
(`wasm32-wasip1`). `proptest` is native-only (`rusty-fork` -> `wait-timeout`
does not compile for wasm), so the property suites are `cfg`-gated and the
semantics suites run on wasm:

```bash
rustup target add wasm32-unknown-unknown wasm32-wasip1   # once
CARGO_TARGET_DIR=$HOME/.cache/cargo-target-cc2 cargo build --workspace --target wasm32-unknown-unknown
CARGO_TARGET_DIR=$HOME/.cache/cargo-target-cc2 CARGO_TARGET_WASM32_WASIP1_RUNNER=wasmtime \
  cargo test --workspace --target wasm32-wasip1
```

All commands finish with exit code 0 (re-recorded 2026-12-15: 84 tests +
6 doc-tests under wasmtime). The target directory is private to this lane
and never committed.

## Layout

```
crates/obs-sample/    the crate (src, tests, REQUIREMENTS.md)
crates/obs-window/    the crate (src, tests, REQUIREMENTS.md)
crates/obs-slo/       the crate (src, tests, REQUIREMENTS.md)
crates/obs-journey/   the crate (src, tests, REQUIREMENTS.md)
crates/obs-queue/     the crate (src, tests, REQUIREMENTS.md)
crates/obs-export/    the crate (src, tests, REQUIREMENTS.md)
```

## License

MIT OR Apache-2.0.
