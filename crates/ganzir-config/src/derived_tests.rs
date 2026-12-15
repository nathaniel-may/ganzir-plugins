//! Derived values (design-basis:ganzir-config/secrets-from-commands): parsed as a `Derived<T>`, never run by the
//! loader, and resolved where they are used.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "tests"
)]

use std::convert::Infallible;
use std::path::PathBuf;

use ganzir_ecosystem_sim::Sim;

use super::*;
use crate::typed::{
    BoundFile, Declared, RestartOnly, Snapshot, TypedLoader, plugin_as, restart_only,
};

/// A plugin with a derived port, a derived list of hosts and a plain
/// string.
struct Server;
config_section! {
    plugin Server;
    restart struct ServerConfig {
        port: Derived<u16> => "port",
        hosts: Option<Derived<Vec<String>>> => "hosts" default = Option::default,
        owner: String => "owner" default = String::new,
    }
}

fn load(text: &str) -> Result<Snapshot<Sim, Declared<Server>>, LoadError> {
    TypedLoader::<Sim, _>::new(plugin_as::<Server>("server"))
        .unwrap()
        .load_document(Document::parse(Some(text))?)
}

fn bound(text: &str) -> BoundFile<Sim, RestartOnly<Server, ()>> {
    TypedLoader::<Sim, _>::new(restart_only::<Server, ()>("server"))
        .unwrap()
        .start_document(Document::parse(Some(text)).unwrap())
        .unwrap()
        .assemble(|_| Ok::<_, Infallible>(()))
        .unwrap()
        .1
}

/// A file unique to this test, removed first, for a command to append to.
fn counter(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "ganzir-config-derived-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    path
}

/// How many times a command that appends a line to `path` ran.
fn runs(path: &PathBuf) -> usize {
    std::fs::read_to_string(path).map_or(0, |s| s.lines().count())
}

// Parsed, never run, by the loader.

#[test]
fn a_derived_field_reads_the_command_and_the_loader_runs_nothing() {
    let ran = counter("load");
    let command = format!("echo x >> {}; echo 8080", ran.display());
    let text = format!("[server]\nport = {{ command = \"{command}\" }}\n");
    let cfg = load(&text).unwrap();
    assert_eq!(cfg.sections().config.port.command(), command);
    let mut file = bound(&text);
    file.reload(Document::parse(Some(&format!("{text}owner = \"octo\"\n"))))
        .unwrap();
    assert_eq!(runs(&ran), 0);
    // It runs when the plugin resolves it, and only then.
    assert_eq!(cfg.sections().config.port.resolve().unwrap(), 8080);
    assert_eq!(runs(&ran), 1);
    let _ = std::fs::remove_file(&ran);
}

#[test]
fn a_derived_value_refuses_every_value_that_is_not_a_command_without_echoing_it() {
    for value in [
        // A literal, of the field's type or any other.
        "8080",
        "\"val_bare\"",
        "true",
        "[\"val_list\"]",
        // A secret reference.
        "{ secret = \"printf '%s' val_secret\" }",
        // Another table.
        "{ port = \"val_table\" }",
        // A command that isn't a string.
        "{ command = 5 }",
        "{ command = [\"val_nested\"] }",
        "{ command = { run = \"val_inner\" } }",
        // An extra key.
        "{ command = \"echo 1\", extra = \"val_extra\" }",
    ] {
        let text = format!("[server]\nport = {value}\n");
        let err = load(&text).unwrap_err();
        let LoadError::Invalid {
            section,
            path,
            message,
            ..
        } = err
        else {
            panic!("{value}: {err:?}");
        };
        let key = path.join(".");
        assert_eq!(section, "server", "{value}");
        // At the field, or at its `command` key when that holds a non-string.
        assert!(key == "port" || key == "port.command", "{value}: {key}");
        assert!(
            message.contains("{ command = \"<command>\" }"),
            "{value}: {message}"
        );
        assert!(message.contains("SecretRef"), "{value}: {message}");
        for echoed in ["val_", "8080"] {
            assert!(!message.contains(echoed), "{value}: {message}");
        }
    }
}

#[test]
fn the_recorded_config_shows_a_derived_value_as_its_command() {
    let cfg = load("[server]\nport = { command = \"printenv PORT\" }\n").unwrap();
    let shown = format!("{cfg:?}");
    assert!(
        shown.contains("port: Derived { command: \"printenv PORT\" }"),
        "{shown}"
    );
    // And it serializes as the table it was written as, which reads back
    // as the same value.
    let port = &cfg.sections().config.port;
    let written = toml::to_string(&std::collections::BTreeMap::from([("port", port)])).unwrap();
    let read: std::collections::BTreeMap<String, Derived<u16>> = toml::from_str(&written).unwrap();
    assert_eq!(read.get("port"), Some(port), "{written}");
}

// A reload reads the file as written, and runs nothing.

#[test]
fn a_reload_with_a_changed_command_is_restart_only_and_runs_nothing() {
    let ran = counter("reload");
    let file = |n: u32| {
        format!(
            "[server]\nport = {{ command = \"echo x >> {}; echo {n}\" }}\n",
            ran.display()
        )
    };
    let mut bound = bound(&file(1));
    let changes = bound.reload(Document::parse(Some(&file(2)))).unwrap();
    assert_eq!(changes.restart, [("server".into(), "port".into())]);
    assert!(changes.live.is_empty());
    assert_eq!(runs(&ran), 0);
    let _ = std::fs::remove_file(&ran);
}

// Resolving, where the value is used.

/// Checks that neither form of `err` holds `values`, and that it names
/// `command`.
fn holds_no_output<E: fmt::Display + fmt::Debug>(
    err: &DeriveError<E>,
    command: &str,
    values: &[&str],
) {
    let shown = err.to_string();
    assert!(shown.contains(&format!("`{command}`")), "{shown}");
    for form in [shown, format!("{err:?}")] {
        for value in values {
            assert!(!form.contains(value), "{form}");
        }
    }
}

#[test]
fn resolving_parses_the_trimmed_stdout_with_from_str() {
    assert_eq!(Derived::<u16>::new("echo 8080").resolve().unwrap(), 8080);
    assert_eq!(
        Derived::<String>::new("printf 'abc\\r\\n'")
            .resolve()
            .unwrap(),
        "abc"
    );
    // One trailing newline only.
    assert_eq!(
        Derived::<String>::new("printf 'a\\n\\n'")
            .resolve()
            .unwrap(),
        "a\n"
    );
}

#[test]
fn a_failing_command_gives_its_status_and_none_of_its_output() {
    // Both outputs are assembled at run time.
    let command = "printf '%s%s' val_ out; printf '%s%s' val_ err >&2; exit 4";
    let err = Derived::<u16>::new(command).resolve().unwrap_err();
    assert!(
        matches!(err.failure, DeriveFailure::Exit { code: Some(4) }),
        "{err:?}"
    );
    let shown = err.to_string();
    assert!(shown.contains("exited with status 4"), "{shown}");
    assert!(shown.contains("run the command by hand"), "{shown}");
    holds_no_output(&err, command, &["val_out", "val_err"]);
}

#[test]
fn a_signalled_command_says_so_and_keeps_none_of_its_output() {
    let command = "printf '%s%s' val_ out; printf '%s%s' val_ err >&2; kill -9 $$";
    let err = Derived::<u16>::new(command).resolve().unwrap_err();
    assert!(
        matches!(err.failure, DeriveFailure::Exit { code: None }),
        "{err:?}"
    );
    let shown = err.to_string();
    assert!(shown.contains("was ended by a signal"), "{shown}");
    assert!(shown.contains("run the command by hand"), "{shown}");
    holds_no_output(&err, command, &["val_out", "val_err"]);
}

#[test]
fn output_that_is_not_utf8_is_refused_without_it() {
    let err = Derived::<String>::new("printf '\\377'")
        .resolve()
        .unwrap_err();
    assert!(matches!(err.failure, DeriveFailure::NotUtf8), "{err:?}");
}

#[test]
fn a_from_str_failure_carries_the_types_error_and_the_command() {
    let command = "printf '%s%s' val_ 12x; printf '%s%s' val_ err >&2";
    let err = Derived::<u16>::new(command).resolve().unwrap_err();
    let DeriveFailure::Parse(parse) = &err.failure else {
        panic!("{err:?}");
    };
    assert!(err.to_string().ends_with(&parse.to_string()), "{err}");
    holds_no_output(&err, command, &["val_12x", "val_err"]);
}

/// A list parser: one host per line, none blank.
fn hosts(out: &str) -> Result<Vec<String>, &'static str> {
    out.lines()
        .map(|line| {
            if line.trim().is_empty() {
                Err("a blank line is not a host")
            } else {
                Ok(line.to_owned())
            }
        })
        .collect()
}

#[test]
fn resolve_with_reads_a_list_and_reports_its_parsers_error() {
    let list = Derived::<Vec<String>>::new("printf 'a.example\\nb.example\\n'");
    assert_eq!(
        list.resolve_with(hosts).unwrap(),
        ["a.example", "b.example"]
    );
    let command = "printf '%s%s\\n\\n' val_ host; printf '%s%s' val_ err >&2; echo";
    let err = Derived::<Vec<String>>::new(command)
        .resolve_with(hosts)
        .unwrap_err();
    assert!(
        matches!(
            err.failure,
            DeriveFailure::Parse("a blank line is not a host")
        ),
        "{err:?}"
    );
    assert!(
        err.to_string().ends_with("a blank line is not a host"),
        "{err}"
    );
    holds_no_output(&err, command, &["val_host", "val_err"]);
}

/// An enum over a finite set of strings.
#[derive(Debug, PartialEq, Eq)]
enum Tier {
    Free,
    Pro,
}

/// Its parser, whose error names the accepted values, never the given one.
fn tier(out: &str) -> Result<Tier, &'static str> {
    match out {
        "free" => Ok(Tier::Free),
        "pro" => Ok(Tier::Pro),
        _ => Err("expected `free` or `pro`"),
    }
}

#[test]
fn resolve_with_reads_an_enum_and_reports_its_parsers_error() {
    assert_eq!(
        Derived::<Tier>::new("echo free")
            .resolve_with(tier)
            .unwrap(),
        Tier::Free
    );
    assert_eq!(
        Derived::<Tier>::new("printf pro")
            .resolve_with(tier)
            .unwrap(),
        Tier::Pro
    );
    let command = "printf '%s%s' val_ gold; printf '%s%s' val_ err >&2";
    let err = Derived::<Tier>::new(command)
        .resolve_with(tier)
        .unwrap_err();
    assert!(
        matches!(
            err.failure,
            DeriveFailure::Parse("expected `free` or `pro`")
        ),
        "{err:?}"
    );
    holds_no_output(&err, command, &["val_gold", "val_err"]);
}

#[test]
fn every_run_failure_of_a_derived_value_holds_no_stdout_or_stderr() {
    // Every way the command itself can fail, with dummy stdout and stderr.
    for command in [
        "printf '%s%s' val_ out; printf '%s%s' val_ err >&2; exit 1",
        "printf '%s%s' val_ out; printf '%s%s' val_ err >&2; kill -15 $$",
        "printf '\\377%s%s' val_ out; printf '%s%s' val_ err >&2",
    ] {
        let err = Derived::<Tier>::new(command)
            .resolve_with(tier)
            .unwrap_err();
        holds_no_output(&err, command, &["val_out", "val_err"]);
    }
}

#[test]
fn a_derived_value_is_an_ordinary_value_whatever_its_type() {
    /// A type with no `Clone`, `Eq`, `Debug` or `Serialize`.
    struct Opaque;
    let a = Derived::<Opaque>::new("echo a");
    assert_eq!(a.clone(), a);
    assert_ne!(a, Derived::new("echo b"));
    assert_eq!(format!("{a:?}"), "Derived { command: \"echo a\" }");
}
