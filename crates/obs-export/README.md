# obs-export

OTLP-JSON span export and Prometheus text metric exposition for the
observability plane. Encoding only: no network, no transport.

Part of [obs-kit](https://github.com/WyattAu/obs-kit) (ADR-0027), the
observability analytics plane for the WyattAu estate.

## What it does

- `export_journey`: maps `obs-journey` spans to OTLP-shaped
  `ResourceSpans` (typed `SpanData` records: trace/span/parent ids, name,
  start/end ns, attributes, status) and serializes them as OTLP-JSON
  (JSON only, no protobuf in v1).
- `Resource::journey` / `merge`: the journey counts and disclosure tier
  ride on the resource attributes; merging exports is associative and
  commutative.
- `MetricPoint` / `prometheus_text`: name, value, and labels in the
  Prometheus text exposition format (`# HELP`, `# TYPE`, sample lines),
  ready for `obs-slo` reads.

## Install

```sh
cargo add obs-export
```

## Documentation

API reference: <https://docs.rs/obs-export>

## License

MIT OR Apache-2.0
