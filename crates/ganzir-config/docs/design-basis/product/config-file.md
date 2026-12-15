---
kind: product
parents: [ganzir-config/configure-without-rebuilding, ganzir-config/give-a-plugin-settings]
related: [ganzir-config/config-contract, ganzir-config/live-config-contract, ganzir-config/secrets-from-commands]
evidence:
  - claim: optional-file
    tier: test
    at: crates/ganzir-config/src/typed/tests.rs::no_file_gives_every_default
    asserts: "An absent file resolves the driver and registered sections to their declared defaults."
  - claim: unknown-key
    tier: test
    at: crates/ganzir-config/src/typed/tests.rs::a_misspelt_defaulted_key_is_unknown
    asserts: "The loader identifies the misspelled key even though the intended key has a default."
  - claim: startup-diagnostic
    tier: test
    at: crates/ganzir-config/src/tests.rs::startup_error_reports_the_rejected_ordinary_value_and_expected_type
    asserts: "The startup error identifies the section, key, rejected ordinary value and expected type."
  - claim: reload-diagnostic
    tier: test
    at: crates/ganzir-config-live-tokio/tests/tokio.rs::edits_to_the_file_become_facts
    asserts: "A rejected file edit emits a warning with the full diagnostic and a separate structural rejection Fact."
---

# An optional TOML file overrides declared defaults

## Scope

Covers the TOML loader in `ganzir-config` and the section declarations in `ganzir-configurable`.

## Decision

The loader reads the file once per load and parses the resulting document into typed values. Absent keys use defaults declared in code where supplied. Fields can be required. The application registers expected sections before loading. A section can take its name from the plugin or use an application-selected name. Registration rejects duplicate section claims and the reserved `driver` name. Loading reports unknown sections and keys, missing required fields, and invalid values.

Sections are named TOML tables. Declare each top-level kebab-case key once as live or restart-only. Arrays can occur as field values. Equality compares decoded values, so equivalent spellings of a duration compare equal. The declarations require `Eq` and reject types such as `f64` at compile time. `TimeLimit` accepts finite durations such as `"25 seconds"` or `"none"` for no limit.

A config loading error names the section and key, and may quote the rejected value along with the reason the field's type gave, such as the values a plugin accepts.

## Not promised

- Support for flattened section declarations or arrays as section roots.
- Stable wording for deserialization errors.

## Stability

Optional file loading, explicit defaults and rejection of unknown keys are part of the loader contract. A change to a default is called out in release notes.

## Rejected

Mandatory file entries for every field would make every added setting break existing files.

## Test

Does the declared schema fill in a defaulted field and report a misspelled key at its location? Requiring the defaulted entry or silently accepting the misspelling fails.

## Cases

- Pass — The default-only snapshot supplies driver and plugin values without a file.
- Fail — A typo silently disappears into defaults.

## Evidence

- **Optional file** (test). An absent file supplies driver and registered section defaults. [Source](../../../src/typed/tests.rs)
- **Unknown key** (test). A misspelled defaulted key produces a load error. [Source](../../../src/typed/tests.rs)
- **Startup diagnostic** (test). An invalid ordinary setting reports its location, value and expected type. [Source](../../../src/tests.rs)
- **Reload diagnostic** (test). A rejected edit warns with the loader error and sends a structural Fact. [Source](../../../../ganzir-config-live-tokio/tests/tokio.rs)
