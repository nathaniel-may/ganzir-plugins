---
kind: product
parents: [ganzir-config/use-a-service-that-needs-a-secret, ganzir-config/see-a-past-runs-config]
related: [ganzir-config/config-file, ganzir-config/live-config-contract, a-secret-gets-out]
evidence:
  - claim: redacted-value
    tier: test
    at: crates/ganzir-config/src/secret_tests.rs::a_secrets_debug_is_a_redaction
    asserts: "Formatting a resolved value yields a redaction and excludes the secret."
  - claim: inert-reload
    tier: test
    at: crates/ganzir-config/src/typed/bound_tests.rs::assembly_resolves_each_reference_once_and_reloads_run_nothing
    asserts: "Startup assembly resolves each reference once and subsequent edits execute neither command."
---

# Config holds command references

## Scope

Covers reference parsing in `ganzir-configurable` and startup resolution and reloads in `ganzir-config`.

## Decision

A `SecretRef` accepts a table such as `{ secret = "<command>" }`. A `Derived<T>` accepts a table such as `{ command = "<command>" }`. The parsed config stores the command text. Keep references under restart-only keys because the loader applies a live key as a whole. Reloads read the file as written and execute no commands.

The application resolves a secret at startup where its Adapter needs the value. The resulting `Secret<T>` redacts its value in Debug and has no Clone, Eq or Serde implementation. Recorded bootstrap config shows the reference. A literal in command text can appear in that recording, so keep the secret value in the referenced source.

Explicit resolution runs through `sh -c`. Command failures report the command and its failure without stdout or stderr. Secret parse errors omit the output, while an ordinary derived value's parser can quote its input. Live rejection Facts carry typed reasons with structural locations and omit deserializer text.

## Not promised

- Hiding a secret written into an ordinary setting. A secret belongs in a `{ secret = "<command>" }` reference, whose command output never appears in errors. A value written directly into an ordinary setting is ordinary input, and a config loading error may quote it.
- Secret rotation through reloads.
- Redaction of values the application explicitly exposes or embeds in command text or structural keys.
- A shell on every host.

## Stability

Parsing and reloading stay inert. Resolved `Secret<T>` values stay out of Debug output and serde.

## Rejected

Untyped substitution would lose section and typed-field context. Live secrets would require a rotation contract.

## Test

Could first-party parsing, recording, reload or reporting of a secret resolution failure reveal the resolved value? A path that carries it fails.

## Cases

- Pass — An edit to a restart-only reference reports a restart location and executes no command.
- Fail — An application places a literal credential in the command text that its Witness records.

## Evidence

- **Redacted value** (test). Debug redacts the resolved secret. [Source](../../../src/secret_tests.rs)
- **Inert reload** (test). Startup resolves references once and reloads execute neither command. [Source](../../../src/typed/bound_tests.rs)
