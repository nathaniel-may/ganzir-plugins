---
kind: product
parents: [ganzir-config/configure-without-rebuilding, ganzir-config/give-a-plugin-settings, ganzir-config/see-a-past-runs-config]
related: [ganzir-config/config-file, ganzir-config/live-config-contract]
evidence:
  - claim: loaded-defaults
    tier: test
    at: crates/ganzir-config/src/typed/tests.rs::no_file_gives_every_default
    asserts: "The driver and registered sections receive their declared defaults without a file."
  - claim: effective-config
    tier: test
    at: crates/ganzir-config/src/typed/tests.rs::loading_runs_no_command_and_the_debug_shows_every_command_and_section
    asserts: "Snapshot Debug includes each section and unresolved command reference while command counts remain zero."
---

# Config provides typed bootstrap inputs

## Scope

Covers bootstrap config staging with the `ganzir-config` loader.

## Decision

The application loads bootstrap config before Building and gives each plugin its typed startup config and initial live values through its constructor. The loader builds complete `DriverSettings` from Ecosystem defaults and supplied overrides. The application passes the effective bootstrap config to the runtime for its Witness to [record](https://github.com/nathaniel-may/ganzir/blob/v0.5.0/docs/design-basis/stories/record-and-replay.md). Load errors surface before the instance runs.

## Not promised

- Live updates from bootstrap loading alone.

## Stability

The constructor boundary and the effective bootstrap config supplied to the Witness are part of the `ganzir-config` startup contract.

## Rejected

Bootstrap Facts would make plugin startup depend on a config provider.

## Test

Can the loader supply typed constructor inputs and the effective bootstrap config without running an application? A dependency on a running plugin fails.

## Cases

- Pass — An absent file resolves a defaulted section.
- Fail — A plugin waits for a watcher to obtain startup values.

## Evidence

- **Loaded defaults** (test). Driver and section getters return their declared defaults without a file. [Source](../../../src/typed/tests.rs)
- **Effective config** (test). Snapshot Debug includes every section and unresolved reference without executing commands. [Source](../../../src/typed/tests.rs)
