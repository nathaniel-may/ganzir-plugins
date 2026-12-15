# ganzir-config

Give your application a settings file. Each plugin declares its own typed section with defaults, a mistake in the file stops the application at startup with the setting named, and secrets stay out of the file. With the live plugin, edits reach your plugins while the application runs.

| Crate | What it holds | `no_std` |
| --- | --- | --- |
| `ganzir-config` | The TOML loader, and the commands that print secrets and derived values. | No |
| `ganzir-configurable` | `config_section!` and the types a plugin declares its settings with. | Yes |
| `ganzir-config-live` | The plugin that reports file edits and watch failures as Facts. | Yes |
| `ganzir-config-live-tokio` | Tokio adapter that watches the file. | No |
| `ganzir-config-live-sim` | Scripted edits on virtual time. | No |

## Getting started

These crates are first released here in `v0.5.0`.

```toml
[dependencies]
ganzir-config = { git = "https://github.com/nathaniel-may/ganzir-plugins", tag = "v0.5.0" }
ganzir-ecosystem-tokio = { git = "https://github.com/nathaniel-may/ganzir", tag = "v0.4.0" }
```

Declare a plugin's settings, then load them in `main` before you build the application.

```rust
use ganzir_config::typed::{TypedLoader, plugin_as};
use ganzir_config::{Document, config_section};
use ganzir_ecosystem_tokio::Tokio;

struct Mirror;
config_section! {
    plugin Mirror;
    restart struct MirrorConfig {
        repository: String => "repository",
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let document = Document::parse(Some("[mirror]\nrepository = 'octo/widgets'\n"))?;
    let config = TypedLoader::<Tokio, _>::new(plugin_as::<Mirror>("mirror"))?
        .load_document(document)?;
    assert_eq!(config.sections().config.repository, "octo/widgets");
    Ok(())
}
```

## What you can rely on

- [How the file is read](docs/design-basis/product/config-file.md)
- [What a plugin is given at startup](docs/design-basis/product/config-contract.md)
- [How secrets stay out of the config](docs/design-basis/product/secrets-from-commands.md)
- [What an edit does while running](docs/design-basis/product/live-config-contract.md)

Applications using live config must include `ConfigWatchDegraded` in `messages!`. The Fact names the first watch or reload thread failure. A later failure that ends reloading produces another Fact so the application can update what it tells operators. After a watch failure, the Tokio Adapter's periodic reads still pick up stable edits. The last accepted values stay in effect until a revision succeeds. With polling disabled, or if the reload thread fails to start or panics, tell operators that edits may require an instance restart. The Tokio Adapter logs the failure and reports a reload panic during unwinding. A build with `panic = "abort"` aborts before that report.

`FileWatcher::new` re-reads the config path every 30 seconds by default. To expose the restart-only setting, main registers `FileWatcherSection` with `typed::restart_only` under a name it chooses, reads `FileWatcherConfig::poll_interval()` at startup and passes it to `FileWatcher::with_poll_interval`. Use a positive duration or `"none"` to disable periodic reads. For example, an application that chooses the name `config-watch` can accept:

```toml
[config-watch]
poll-interval = "none"
```

## Test without the real service

Load settings from text with `Document::parse`, as above. To test edits while running, use `SimFile` from `ganzir-config-live-sim` in place of the Tokio adapter and script the revisions on virtual time. Use `SimFile::with_watch_failure` to test the application’s response at a chosen time.

## Further reading

- Rustdoc with `cargo doc --open -p ganzir-config`.
- [Design basis](docs/design-basis/).
