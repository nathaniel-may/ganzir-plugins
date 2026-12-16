# ganzir-suspend

Bring your application to a quiet state before suspending it. Plugins can finish work they already started, and your application can show what it is waiting for. The same coordination supports resuming and recovery after the host sleeps.

| Crate | What it holds | `no_std` |
| --- | --- | --- |
| `ganzir-suspend` | Suspend and resume coordination, progress, and recovery Messages. | Yes |
| [`ganzir-suspend-sim`](../ganzir-suspend-sim/README.md) | Virtual time that models a sleeping host. | Yes |

## Getting started

```toml
[dependencies]
ganzir-suspend = { git = "https://github.com/nathaniel-may/ganzir-plugins", tag = "v0.6.0" }
ganzir-time = { git = "https://github.com/nathaniel-may/ganzir", tag = "v0.5.0" }
```

Add this logic alongside the time plugin and include the `SuspendMessages` in your application’s Message enum.

```rust
use ganzir_suspend::{Decisions, plugin};
use ganzir_time::TimeLogic;

fn main() {
    let _suspend = plugin(Decisions::default().keeps_running::<TimeLogic>());
}
```

## What you can rely on

- [Which plugins participate](docs/design-basis/product/participants-from-the-roster.md)
- [When suspend completes](docs/design-basis/product/suspend-waits-for-participants.md)
- [What progress reports](docs/design-basis/product/status-reports-what-it-waits-for.md)
- [When recovery runs](docs/design-basis/product/recovery-triggers-and-step.md)

## Test without the real service

Keep the suspend plugin and run the time plugin with `SleepingSimTime` from [`ganzir-suspend-sim`](../ganzir-suspend-sim/README.md). Schedule periods of host sleep in virtual time to exercise recovery.

## Further reading

- Rustdoc with `cargo doc --open -p ganzir-suspend`.
- [Design basis](docs/design-basis/).
