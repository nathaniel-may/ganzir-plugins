# ganzir-log

See what your application is doing. Every Message and Command becomes one readable line, or one JSON object, without a log call in any plugin, and lines from your adapters land in the same log.

| Crate | What it holds | `no_std` |
| --- | --- | --- |
| `ganzir-log` | The log Witness, the line format, and the plugin that changes levels while running. | Yes |
| `ganzir-log-tokio` | Standard output and file logs for a Tokio application. | No |
| `ganzir-log-sim` | Log lines captured in memory, with a repeatable clock. | No |

## Getting started

These crates are first released here in `v0.5.0`.

```toml
[dependencies]
ganzir-log = { git = "https://github.com/nathaniel-may/ganzir-plugins", tag = "v0.6.0" }
ganzir-log-tokio = { git = "https://github.com/nathaniel-may/ganzir-plugins", tag = "v0.6.0" }
```

[The wiring example](https://github.com/nathaniel-may/ganzir-plugins/blob/v0.6.0/crates/ganzir-log/src/wiring.md) is a complete `main`: it loads the log's settings, installs the log and passes a `LogWitness` to the Tokio runtime. It also needs the config crates from this repository, `serde`, `tokio`, and Ganzir's `ganzir`, `ganzir-ecosystem-tokio`, `ganzir-macros`, `ganzir-run` (with its `random` feature), `ganzir-signal` (with its `serde` feature), `ganzir-signal-tokio` and `ganzir-tokio`. Every Message and Command type needs `serde::Serialize`.

## What you can rely on

- [The line format](docs/design-basis/product/log-format.md)

## Test without the real service

Use `ganzir-log-sim` to capture the lines of a simulated run and compare them with a snapshot.

## Further reading

- Rustdoc with `cargo doc --open -p ganzir-log`.
- [Design basis](docs/design-basis/).
