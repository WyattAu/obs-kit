# Changelog

All notable changes to this project are documented here. Format:
[Keep a Changelog](https://keepachangelog.com/); versions follow
[semver](https://semver.org).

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
