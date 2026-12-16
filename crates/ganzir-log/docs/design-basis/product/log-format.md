---
kind: product
parents: [ganzir-log/follow-a-running-application, ganzir-log/find-out-what-went-wrong, ganzir-log/send-logs-to-existing-tools, ganzir-log/compare-two-runs, ganzir-log/readable-plugins-without-logging-code, ganzir-config/change-settings-while-running]
related: []
evidence:
  - claim: line-shape
    tier: test
    at: crates/ganzir-log/tests/snapshots.rs::json_carries_the_instance_and_text_does_not
    asserts: "The written text and JSON are compared with complete expected lines."
  - claim: late-line
    tier: test
    at: crates/ganzir-log/tests/snapshots.rs::late_answer_has_no_took
    asserts: "The Late line retains the RID without a duration."
  - claim: no-debug
    tier: test
    at: crates/ganzir-log/tests/no_rust.rs::the_check_catches_debug_output
    asserts: "The negative control demonstrates the generated-payload checker rejects Debug-formatted text."
  - claim: installed-witness-output
    tier: test
    at: crates/ganzir-log-sim/tests/app.rs::real_app_snapshots_both_formats
    asserts: "A simulated application's text and JSON output match the complete text and JSONL fixtures."
  - claim: distinct-members
    tier: test
    at: crates/ganzir-log/tests/map_keys.rs::no_rendered_object_repeats_a_member_name
    asserts: "Generated maps mixing string, integer, bool and char keys render no JSON object with a repeated member name and no text line with a repeated payload path, and fail with DuplicateField exactly when two keys share a name."
  - claim: string-names
    tier: test
    at: crates/ganzir-log/tests/map_keys.rs::a_key_renders_as_its_string_form
    asserts: "A generated map renders the same text and JSON lines as the same map with every key replaced by its string form, and fails with the same error."
  - claim: lexical-order
    tier: test
    at: crates/ganzir-log/tests/snapshots.rs::fields_render_in_lexical_order
    asserts: "Fields supplied as b then a render as a then b, in text and JSON, from a hand-built map and from a struct."
  - claim: repeated-tracing-field
    tier: test
    at: crates/ganzir-log-tokio/tests/repeated_fields.rs::a_repeated_field_keeps_its_last_value
    asserts: "A tracing event that repeats a field name renders one field with the last value recorded, in text and JSON."
  - claim: live-levels
    tier: test
    at: crates/ganzir-log/tests/live.rs::live_edits_update_stdout_and_file_independently
    asserts: "The stdout and file captures admit debug lines at different times after live edits."
---

# The deterministic log line format

## Scope

Covers the Ganzir log family's line format, level selection and Witness wiring. The serialization requirement applies to the Messages and Commands recorded by this Witness.

## Decision

| Format or behaviour | Stories served |
| --- | --- |
| [Text head](#the-text-head), [RID](#rid-from-a-reply), and [Cancel and Late lines](#cancel-and-late-lines) | [Follow a running application](../stories/follow-a-running-application.md) and [find out what went wrong](../stories/find-out-what-went-wrong.md) by following a Request and its cause across lines. |
| [Serialized payloads](#serialized-payloads), [NAME](#name), [tail](#the-tail), and [Result](#result) | [Readable plugins without logging code](../stories/readable-plugins-without-logging-code.md) and [find out what went wrong](../stories/find-out-what-went-wrong.md). The log displays readable Message and Command payloads without requiring a log call for each one. |
| [Digests](#digest-over), [startup lines](#the-startup-lines), and [Witness routing](#running-the-log) | [Find out what went wrong](../stories/find-out-what-went-wrong.md) by identifying the instance and plugin, and recovering long values when digesting is enabled. |
| [JSON](#json) and [format versioning](#defaults-and-versioning) | [Send logs to existing tools](../stories/send-logs-to-existing-tools.md) with structured records, instance ids, and a versioned schema. |
| [Output defaults](#defaults-and-versioning) and [separate thresholds](#output-levels) | [Follow a running application](../stories/follow-a-running-application.md) with readable terminal output and [find out what went wrong](../stories/find-out-what-went-wrong.md) using a more detailed file. |
| [Deterministic rendering](#deterministic-rendering) | [Compare two runs](../stories/compare-two-runs.md) using the same inputs to the renderer. |
| [Live level changes](#output-levels) | [Change settings while running](../../../../ganzir-config/docs/design-basis/stories/change-settings-while-running.md) by adjusting stdout and file thresholds during a run. |

### Serialized payloads

The renderer produces the versioned text and JSON representations from serde data and has no Rust `Debug` fallback. Adapters can record primitives or use `%` through tracing. The `?` formatter passes Debug text to the subscriber, which records it as a quoted string.

### Deterministic rendering

With the same record inputs, format, and digest history, the renderer produces the same output. Simulation captures use a clock that starts at zero and advances one millisecond per read, so repeated simulations with the same records and clock reads can be compared byte for byte.

### The text head

Eight positional fields, separated by single spaces, with no padding, and `-` for a field that doesn't apply:

```
TIME LEVEL SEQ CAUSE PLUGIN GLYPH NAME RID
```

- `TIME` is UTC with milliseconds (`2026-11-22T06:10:37.882Z`), formatted from Unix milliseconds with integer arithmetic.
- `LEVEL` is `T`, `D`, `I`, `W` or `E`.
- `SEQ` is `#85` for a delivery.
- `CAUSE` is the bare number of the Message being handled.
- `PLUGIN` is `<order>:<name>`, such as `3:demo`, or `-` for the kernel's flow. The order keeps duplicate names distinct ([plugin names](https://github.com/nathaniel-may/ganzir/blob/v0.5.0/docs/design-basis/product/plugin-names.md)). A name that isn't bare by the string rule below is JSON-quoted after the colon: `3:"my plugin"`.
- `NAME` is the innermost variant reached through the wrappers (below), or `-`. An adapter line's NAME is its message text, JSON-quoted.
- `RID` is the Request's number, `r22`.
- `GLYPH` is one of nine:

  | Glyph | Kind |
  |---|---|
  | `→` | Request |
  | `←` | Response (a Cancellation included) |
  | `⊘` (U+2298) | Cancel |
  | `⇠` (U+21E0) | Late answer |
  | `↓` | Command (logic to its adapter) |
  | `↑` | Outcome (adapter back to its logic) |
  | `•` | Fact |
  | `✓` (U+2713) | Confirmation ([fact-confirmation](https://github.com/nathaniel-may/ganzir/blob/v0.5.0/docs/design-basis/product/fact-confirmation.md)) |
  | `¶` | Adapter line, and the log's own lines |

**Text identifies the instance in the run line.** JSON includes the instance id in each instance record. Give each instance its own text destination or use JSON to distinguish instances sharing a destination.

**A quoted plugin name contains a space** (`3:"my plugin"`). A reader splits the head with the same quote-aware rule it uses for the tail, not on every space.

### NAME

Descent starts at the top of the payload and passes through every newtype variant, newtype struct and `Some`. NAME is the last variant passed or reached, or the last struct's name if there was no variant. The payload's fields from that point on are the tail.

- `Msg::TimerRequested(TimerRequested { when })` gives NAME `TimerRequested` and the tail `when.After=60000`.
- `Msg::ProbeOutcome(ProbeOutcome::Checked { .. })` gives `Checked`.
- `TimeCommand::ReadClock` gives `ReadClock`, with no tail.
- Descent never passes into a `Result`'s `Ok` or `Err`. `Msg::Done(Done(Ok(x)))` gives NAME `Done`, and the tail is `x`'s fields. `Err(e)` gives NAME `Done` with the tail under `err`.

The Message enum's own type name never appears.

### RID from a `Reply`

A payload value encoded as the newtype struct `ganzir::REPLY_TOKEN` represents a `Reply` ([Witness contract](https://github.com/nathaniel-may/ganzir/blob/v0.5.0/docs/design-basis/product/witness-command-type.md)). When there is exactly one such value and the head has no RID, the Reply number becomes the RID and the field leaves the tail. For example, the Sleep Command may render as `2026-11-22T06:10:37.882Z D - 85 0:time ↓ Sleep r22 when.After=60000`. A lone `Reply` inside a list is written `-` (`null` in JSON) instead, so the list keeps its indices. With more than one, RID is `-` and each stays in the tail as a bare number. A RID given in the head, from the route of a Request, Response, Cancel or Late answer, wins. A `Reply` whose number differs from the head's stays in the tail. A map key encoded as a `Reply` stays in the tail as a field name, the Request number's decimal string, quoted in text like any name that reads as an integer (`"22"=7`, and `{"22":7}` in JSON), and does not count toward RID extraction.

### The tail

The tail represents the normalized payload as `key=value` pairs separated by single spaces. The payload's fields, and the fields of every object inside it, come in their names' lexical order: byte order of the UTF-8 name, so `B` sorts before `a` and `10` before `9`. The supplied order is not kept.

1. Newtypes unwrap: `BatchNumber(7)` is `7`.
2. Struct fields become dotted keys. A unit variant is a value (`result=Merged`). A variant with data becomes a path segment (`when.After=60000`, `write.Close.batch=3`).
3. `Ok` and `Some` are transparent. `None` and `()` are left out. `Err(e)` becomes the segment `err`: `<path>.err="…"`, or `<path>.err.<field>=…` when `e` has fields.
4. A list of scalars is `[a,b]`, and `[]` when empty. Any other list or tuple takes index segments (`items.0.key=…`). An absent element in a list is `-`, so the other elements keep their indices.
5. A string is bare if it matches `[A-Za-z0-9_.:/@+-]+`, and JSON-quoted otherwise, so every line stays one line. The empty string is `""`.
6. Integers stay raw. The computed fields come first in the tail: `of=<seq>` on a confirmation, naming the Fact it confirms, and `took=<n>ms` on a Response, a Cancellation included. A record with both, which only a caller building a `Head` directly can make, has `of` first.

Beyond those:

- **Strings that read as other values are quoted,** so `id="42"` and `id=42` stay distinct. That covers anything that parses as a number (`NaN`, `inf` and `-inf` included), `true`, `false`, `-`, and anything shaped like a digest (`sha:<8 hex>/<n>B`).
- **Every field name is a string.** A supported map key becomes its string form once, when the payload is built, as `serde_json` writes it: a string, `char` or unit variant is itself, a bool is `true` or `false`, and an integer is its decimal form. Newtypes and `Some` unwrap, and a `Reply` key becomes its Request number. Any other key type, a float included, is not a supported key and produces `MapKey` when building the payload. So the integer key `1` and the string key `"1"` give byte-identical lines in both outputs.
- **Each name is one path segment**, quoted by the string rule: a name is JSON-quoted when it isn't bare, contains a `.`, or reads as an integer or a bool. That holds for struct fields, map keys and variant segments alike: `m."a.b"=5`, `m."x=1"=5`, `m."1"=1`, `m."true"=2`.
- **Each name identifies one value.** An object holds at most one field per name. `from_serialize` fails with `DuplicateField`, naming it, when two keys of one map share a name after conversion, such as the integer `1` and the string `"1"`, or `true` and `"true"`. Two struct fields with the same name, as `#[serde(flatten)]` or `#[serde(rename)]` can make, fail the same way. A hand-built `Value::Map` is a `BTreeMap<String, Value>`, which holds one value per name by construction.
- **The promise covers the payload's own paths.** No object in `msg` repeats a member, and no two payload fields share a text path. Text can show a payload field beside one of the renderer's own fields with the same name, such as a Response's `took=12ms` and a payload field `took=3`. JSON keeps the renderer's fields (`took_ms`) outside `msg`, so the two never collide there. Use JSON to parse.
- **`bool`** is `true`/`false`. **A float** uses its shortest round-trip decimal form, with no exponent, and an integral float keeps `.0` (`1.0`), so it never reads as an integer. NaN and the infinities are bare `NaN`, `inf` and `-inf` in text. **Bytes** are a list of integers.
- **A struct, map or `Err(())` left empty** after dropping is `<path>={}`, so the field doesn't vanish.
- **A bare scalar at the top**, after descent, is `value=<v>`.

### `Result`

A `Result` is recognised by serde's own shape: a newtype variant named `Ok` or `Err` of an enum named `Result`. A payload's own enum named `Result` with those variants is treated the same way. The crate docs say so.

### `digest-over`

`digest-over` is opt-in and absent by default. When a limit is set, a string value longer than it is written `sha:<first 8 hex digits of its SHA-256>/<len in bytes>B`, in both outputs. The first time a digest appears, rendering also returns it with the full value. The caller logs these once, at info, as a line with kind `log`, the triggering line's PLUGIN, NAME `"digest"` and the tail `digest=sha:…/…B value="…"`. That line is exempt from `digest-over`, since its point is the full value. The "seen" set is the caller's and is passed in, so the crate stays pure. Two values with the same first 8 hex digits and the same length share a digest, and the second is never reported. That risk is accepted.

### The startup lines

A destination whose threshold admits info receives two startup lines of kind `log`, in the following order.

- The run line has NAME `"run"` and the tail `instance=<uuid> log-format=2`.
- The roster line has NAME `"roster"` and the tail `plugins=[0:time,1:demo,…]`. Plugins appear by order and name, never by type path.

### JSON

The keys are `ts level seq cause plugin kind name rid of took_ms instance msg`, in that order.

- `ts` is the same string as `TIME`.
- `level` is a word (`debug`), and so is `kind` (`command`).
- `plugin` is `<order>:<name>` with the raw name, such as `"3:my plugin"`. The name is quoted only in text, where the head is split on spaces. A JSON string is already delimited, and the order is the digits before the first `:`, so the raw name is unambiguous. The roster line's `plugins` list uses the same form.
- `seq`, `cause`, `rid`, `of` and `took_ms` are numbers. `of` is the `seq` of the Fact a confirmation confirms, and `cause` is the last delivery it waited for.
- `instance` is the UUID in hyphenated form for records associated with an instance. Events outside an instance omit this key.
- `msg` is a nested object built by the tail's rules: newtypes unwrap, data variants become keys (`{"when":{"After":60000}}`), `Ok` and `Some` are transparent, `None` and `()` are left out, and `Err` becomes `"err"`.
- JSON follows the same NAME, RID and `digest-over` rules as text.
- Absent fields are left out, never `null`. The one `null` is an absent element inside a list.
- `msg`'s members, and those of every object inside it, come in their names' lexical order, as in text. Each field name is written as a JSON member name, and no object repeats one.
- Nonfinite floats render as the strings `"NaN"`, `"inf"`, or `"-inf"` and share their JSON representation with those strings.

An adapter line's `name` holds its message text, and its `msg` holds its fields.

### Defaults and versioning

The defaults are text on stdout and JSON in a file. `--json` on `main`'s command line switches stdout to JSON (`format_from_args`). `log-format=2` versions the format. Any change to the text head, the glyphs, the tail rules or the JSON shape bumps it.

### Cancel and Late lines

Cancel and Cancellation lines carry the Request type's name in the `request` field. A Late provider answer has its own line with its RID and no `took=` after Detached. A Cancel alone cannot tell a reader whether the provider completed its work.

### Running the log

Installing the Tokio log sets the process tracing subscriber.

The log Witness attaches through the existing runtime interface. It registers
the plugin roster with its sink before the first delivery and writes the run
and roster lines to each destination that admits info. The first-party runtimes carry the instance id in a tracing
span. Their Ecosystems add the plugin's order to each adapter invocation
and carry that span into tasks spawned through `TokioCx::spawn`. The subscriber
routes each event by its nearest instance span and resolves its plugin from
that instance's roster. Events outside an instance go to the default sink.
Routing spans remain available at every configured level.

The Tokio and simulation sinks share this layer and renderer. A sink writes
each destination in its chosen format and keeps that destination's digest
history. The run and roster lines are exempt from `digest-over` so the
instance id and plugin roster are available at startup. A digest report
follows the first successful reference written when the destination admits info.
Tracing fields recorded through the formatting interface are quoted in text,
including values made entirely of bare characters. Tracing lets an event
repeat a field name (`info!(a = 1, a = 3)`); the line keeps one field for it,
with the last value recorded (`a=3`). `message` follows the same rule: its
last value alone decides the line, as its NAME when it is text and as a
`message` field otherwise.

### Output levels

Each destination has its own live level. `[log] level` controls stdout and
`file-level` controls the file. The log filters Witness lines and tracing
events by level alone, within its own layer and outputs. It avoids
tracing-subscriber's per-layer filtering, `reload` and `EnvFilter`. Clippy
enforces these restrictions through [`clippy.toml`](../../../../../clippy.toml), where
the lint reasons cite the tracing issues. The log ignores the value of
`RUST_LOG` and checks for its presence only to warn at startup.

## Not promised

- A log is not a recording. It need not hold everything a run needs to be reproduced; reconstructing a run from a log is best effort. Use a [recording](https://github.com/nathaniel-may/ganzir/blob/v0.5.0/docs/design-basis/stories/record-and-replay.md) to reproduce a run exactly.
- Concurrent Adapters may emit records in different orders across runs.
- Digest reports can collide when distinct values have the same recorded prefix and byte length.
- Text identifies an instance through its run line and destination. A stream that mixes instances needs JSON to identify the instance of each record.

## Stability

Format 2 fixes the text head, glyphs, tail rules and JSON shape described here. A change to those rules requires a new format version. Format 2 differs from format 1 in field names and order, and in confirmations. Every name is a string, so a name that reads as an integer or a bool is quoted in text (`"1"`, where format 1 wrote an integer key as `1`); payload fields come in their names' lexical order, where format 1 kept the supplied order; a map or struct that repeats a name fails to build; and a tracing event that repeats a field name renders that field once. A confirmation has its own kind, `confirmation`, and glyph, `✓`, and names the Fact it confirms with `of`: the `of` key in JSON, and `of=<seq>` first in the text tail. Other changes made for the same release join format 2 instead of bumping it again, and this contract describes them under that one version. The tracing implementation and sink internals may change.

## Test

Do the full line snapshots and generated payload checks still match format 2, does every payload name each JSON member and each text path once, in lexical order, does a key render the same as its string form, and does a confirmation carry its glyph and `of`? A shape change without a format bump, a Debug fallback, ambiguous RID extraction, or a payload that renders a repeated JSON member or a repeated payload text path fails.

## Cases

- Pass — JSON includes an instance id on each instance record. Each instance uses a separate destination for text.
- Fail — A Debug fallback would emit Rust punctuation and implementation names for an unencodable payload.
- Pass — A map keyed by the integer `1` alone and one keyed by the string `"1"` alone write byte-identical lines in each output: `"1"=one` in text and `{"1":"one"}` in JSON.
- Pass — A map with the keys `1` and `"1"` fails to build with `DuplicateField("1")`, so neither output writes `"1"` twice. A tracing event that repeats a field name renders that field once.
- Pass — Fields supplied as `b`, `a` render as `a=… b=…` in text and `{"a":…,"b":…}` in JSON.
- Fail — Writing both entries of such a map would give JSON two members named `"1"`, and a reader may keep only one.
- Fail — A tracing event `info!(a = 1, a = 3)` written as `a=1 a=3`, a repeated text path.

## Rejected

- **Stock `tracing` fmt with `Debug`.** Rejected: it can't be parsed and it leaks Rust.
- **JSON only.** Rejected: it costs two to three times the tokens to read.
- **A separate human format.** Rejected: it is a second thing to maintain.
- **A log-wide `Debug` fallback for values that won't serialize.** Rejected: it would leak exactly what the log exists to hide.
- **An instance id on every text line**, instead of only in JSON. Rejected: a UUID costs its tokens on every read, and one instance per sink is the usual case.
- **`took=` on a Late answer**, measured to its arrival. Rejected: the Request was already closed by `Detached`, so a duration would describe a Request that no longer exists.
- **The plugin as `PluginId` or `PluginLabel` in the head**, instead of plain values. Rejected: those can't be built outside the kernel, and the snapshot tests build heads directly.
- **Bare plugin names always**, splitting the head on spaces. Rejected: The kernel accepts arbitrary plugin names, so a name may hold a space and would shift every later field.
- **A RID from every `Reply`**, such as the first one. Rejected: with two, the line would name one Request and hide the other. RID `-`, with both in the tail, says nothing false.
- **Index segments for every list**, instead of `[a,b]` for scalars. Rejected: `tags.0=a tags.1=b` costs more tokens for the common case, and loses that the value was one list.
- **A custom map that keeps the supplied order and each key's kind**, so an integer key stays a bare `1` in text and format 1's lines hold. Rejected: it needs its own map type, key type and index to keep insertion order and spot repeats. String names in a `BTreeMap` give each name one rendered form and one value with a standard type, at the cost of a format bump.
- **The supplied field order.** Rejected: keeping it needs an ordered map beside the name index. Lexical order is deterministic, so two runs still compare byte for byte.
- **Leaving map keys unquoted**, as logfmt does. Rejected: `m.a.b=5` would read as two levels, and `m.x=1=5` can't be split.
- **Dropping an absent list element.** Rejected: it would renumber the other elements. `-` and `null` keep their places.
- **Writing a float NaN as `null` in JSON**, as `serde_json` does. Rejected: `null` would read as "absent". A string is lossy only against the same string.
- **A collision-free digest (more hex digits).** Rejected: 8 hex digits plus the length make a collision unlikely in one log, and each extra digit costs a token on every digested value. The cost of a collision is one unreported value, and it is accepted above.
- **Digesting keys and NAMEs too.** Rejected: they are identifiers a reader needs to see, and long data lives in values.

## Evidence

- **Line shape** (test). The written text and JSON are compared with complete expected lines. [Source](../../../tests/snapshots.rs)
- **Late line** (test). The Late line retains the RID without a duration. [Source](../../../tests/snapshots.rs)
- **No debug** (test). The negative control demonstrates the generated-payload checker rejects Debug-formatted text. [Source](../../../tests/no_rust.rs)
- **Installed Witness output** (test). A simulated application’s text and JSON output match the complete text and JSONL fixtures. [Source](../../../../ganzir-log-sim/tests/app.rs)
- **Distinct members** (test). Generated maps mixing string, integer, bool and char keys render no JSON object with a repeated member name and no text line with a repeated payload path, and fail with `DuplicateField` exactly when two keys share a name. [Source](../../../tests/map_keys.rs)
- **String names** (test). A generated map renders the same text and JSON lines as the same map with every key replaced by its string form, and fails with the same error. [Source](../../../tests/map_keys.rs)
- **Lexical order** (test). Fields supplied as b then a render as a then b, in text and JSON, from a hand-built map and from a struct. [Source](../../../tests/snapshots.rs)
- **Repeated tracing field** (test). A tracing event that repeats a field name renders one field with the last value recorded, in text and JSON. [Source](../../../../ganzir-log-tokio/tests/repeated_fields.rs)
- **Live levels** (test). The stdout and file captures admit debug lines at different times after live edits. [Source](../../../tests/live.rs)
