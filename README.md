# ganzir-plugins

Plugins for [Ganzir](https://github.com/nathaniel-may/ganzir) applications. Each plugin is a family of crates: the plugin's logic, plus a Tokio adapter and a simulation where the family has them.

| Plugin | What it does for an application | README |
| --- | --- | --- |
| Config | Loads the application's settings from a TOML file, takes secrets from commands, and reports edits and watch failures while the application runs. | [`ganzir-config`](crates/ganzir-config/README.md) |
| Log | Writes every Message, Command and adapter event as a readable line or as JSON. | [`ganzir-log`](crates/ganzir-log/README.md) |
| HTTP client | Lets the application call web services: any method, headers and body, through an HTTP client you choose. | [`ganzir-http-client`](crates/ganzir-http-client/README.md) |
| GitHub | Reads and changes pull requests on GitHub and pushes branches from git bundles. | [`ganzir-github`](crates/ganzir-github/README.md) |
| GitHub App tokens | Lets the application act on GitHub as a GitHub App, with a token for each operation that allows only what that operation needs. | [`ganzir-github-app`](crates/ganzir-github-app/README.md) |
| Suspend | Coordinates a quiet period across the application's plugins. | [`ganzir-suspend`](crates/ganzir-suspend/README.md) |

`ganzir-exec-file` is a helper for the plugins' Tokio adapters, not a plugin.

## Getting started

Depend on the crates you need through the repository's Git tag, for example:

```toml
[dependencies]
ganzir-http-client = { git = "https://github.com/nathaniel-may/ganzir-plugins", tag = "v0.6.0" }
ganzir-http-client-tokio = { git = "https://github.com/nathaniel-may/ganzir-plugins", tag = "v0.6.0" }
```

The config and log crates are first released here in `v0.5.0`.

ganzir-plugins `v0.6.0` builds on Ganzir `v0.5.0`. The two repositories version their releases independently. Use the same Ganzir version throughout your application.

```toml
ganzir = { git = "https://github.com/nathaniel-may/ganzir", tag = "v0.5.0" }
```

Applications with live config can handle `ConfigWatchDegraded` using its reason and the polling setting. The Tokio Adapter re-reads the config path every 30 seconds by default, including after a watch failure. With polling disabled or the reload thread stopped, edits may require a restart. [Live config contract](crates/ganzir-config/docs/design-basis/product/live-config-contract.md)

## Design basis

The [plugin design basis](docs/plugins/design-basis/README.md) holds the goals, principles and risk budget shared by every plugin.

## License and maintenance

**License.** Licensed under either of

- Apache License, Version 2.0 (`LICENSE-APACHE` or <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license (`LICENSE-MIT` or <https://opensource.org/licenses/MIT>)

at your option.

**Maintainer and reports.** ganzir-plugins is maintained by [@nathaniel-may](https://github.com/nathaniel-may).
Report bugs and ask questions in [GitHub issues](https://github.com/nathaniel-may/ganzir-plugins/issues).
Report a security problem, or anything that should not be public, privately through [GitHub's private vulnerability reporting](https://github.com/nathaniel-may/ganzir-plugins/security/advisories/new).

**LLM authorship.** All of ganzir-plugins' code, tests and documentation were written by LLM coding agents at the direction of the maintainer.

**Further reading.**

- [Changelog](CHANGELOG.md)
- [Glossary](docs/plugins/design-basis/glossary.md)
- [Design basis](docs/plugins/design-basis/README.md)
- [Contributing](CONTRIBUTING.md)
- API docs for a revision: run `cargo doc --open -p ganzir-http-client` (or any crate's name) in a checkout of its tag.
