# obs-kit

Observability analytics plane for the WyattAu estate (ADR-0027, layer L1):
timestamped samples and the analytics that run over recorded windows.

This repo is in the kit-freeze discipline: one crate, fully done, before the
next one is founded. The plane's planned crates are `obs-sample`,
`obs-window`, `obs-slo`, and `obs-journey`; only `obs-sample` exists today.

## Crates

| Crate | Concern | Depends on |
|-------|---------|------------|
| `obs-sample` | timestamped sample records (value + ns + optional label/session), fixed-capacity ring views | ds-kit (`ds-ring`), percentile-kit (`nearest_rank`) |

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

## Laws

The observability law harness (ADR-0028) dispositions live in
`crates/obs-sample/REQUIREMENTS.md`, with the measurement tier declaration
(MS-1). Property-tested today: L-1, L-2, L-3, L-4, L-9, L-18. L-8 is honored
by construction: one timestamp per record, no wait/service merge.

## Build

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

## Layout

```
crates/obs-sample/   the crate (src, tests, REQUIREMENTS.md)
```

## License

MIT OR Apache-2.0.
