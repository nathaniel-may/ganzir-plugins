//! File and Document loading, driver settings, and errors in typed values.
#![allow(clippy::unwrap_used, clippy::panic, reason = "tests")]

use std::time::Duration;

use ganzir::Ecosystem;
use ganzir_ecosystem_sim::{Sim, VirtualDuration};
use ganzir_ecosystem_tokio::Tokio;

use super::*;
use crate::typed::{Registration, Registrations, TypedLoader, plugin_as};

struct Log;
config_section! {
    plugin Log;
    restart struct LogConfig: Default {
        level: String => "level",
        sink: Sink => "sink",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
struct Sink {
    max_lines: u32,
    limit: u32,
}

impl Default for Sink {
    fn default() -> Self {
        Self {
            max_lines: 1_000,
            limit: 5,
        }
    }
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            level: "info".into(),
            sink: Sink::default(),
        }
    }
}

struct Github;
config_section! {
    plugin Github;
    restart struct GithubConfig {
        repository: String => "repository",
        page_size: u32 => "page-size" default = u32::default,
    }
}

fn log_only() -> TypedLoader<Sim, Registration<Log>> {
    TypedLoader::new(plugin_as::<Log>("log")).unwrap()
}

fn dotted(path: &[String]) -> String {
    path.join(".")
}

#[test]
fn a_partial_section_overrides_the_given_keys_and_defaults_the_rest() {
    let config = log_only()
        .load_document(Document::parse(Some("[log.sink]\nmax-lines = 9\n")).unwrap())
        .unwrap()
        .into_sections()
        .config;
    assert_eq!(config.level, "info");
    assert_eq!(
        config.sink,
        Sink {
            max_lines: 9,
            limit: 5
        }
    );
}

#[test]
fn nested_fields_that_deny_unknown_keys_report_a_located_error() {
    let err = log_only()
        .load_document(Document::parse(Some("[log.sink]\nlimitx = 9\n")).unwrap())
        .unwrap_err();
    assert!(matches!(err, LoadError::Invalid { .. }));
    let message = err.to_string();
    assert!(message.starts_with("[log.sink.limitx]: "), "{message}");
    assert!(message.contains("unknown field"), "{message}");
}

#[test]
fn startup_error_reports_the_rejected_ordinary_value_and_expected_type() {
    let document = Document::parse(Some("[log.sink]\nlimit = 'unlimited'\n")).unwrap();
    let error = log_only().load_document(document).unwrap_err();
    let displayed = error.to_string();
    assert!(displayed.starts_with("[log.sink.limit]: "), "{displayed}");
    assert!(displayed.contains("\"unlimited\""), "{displayed}");
    assert!(displayed.contains("expected u32"), "{displayed}");
}

#[test]
fn a_path_to_no_file_gives_every_default() {
    let missing = std::env::temp_dir().join("ganzir-config-no-such-dir/app.toml");
    let cfg = log_only().load(Some(&missing)).unwrap();
    assert_eq!(cfg.sections().config, LogConfig::default());
}

#[test]
fn a_file_is_read_from_disk() {
    let dir = std::env::temp_dir().join(format!("ganzir-config-read-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("app.toml");
    std::fs::write(&path, "[log]\nlevel = \"debug\"\n").unwrap();
    let cfg = log_only().load(Some(&path)).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(cfg.sections().config.level, "debug");
}

#[test]
fn a_path_that_cannot_be_read_is_a_read_error() {
    // A directory exists but is not a readable file.
    let dir = std::env::temp_dir();
    assert!(matches!(
        log_only().load(Some(&dir)),
        Err(LoadError::Read { .. })
    ));
}

#[test]
fn loading_a_document_matches_loading_the_file() {
    let dir = std::env::temp_dir().join(format!("ganzir-config-parity-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let fixtures = [
        ("absent", None),
        ("empty", Some("")),
        ("valid with defaults", Some("[log]\nlevel = \"debug\"\n")),
        ("unknown section", Some("[unknown]\n")),
        ("unknown key", Some("[log]\nunknown = true\n")),
        ("invalid value", Some("[log]\nlevel = 3\n")),
        ("missing required field", Some("[github]\npage-size = 10\n")),
        ("bad TOML", Some("[log\n")),
        ("unreadable", None),
    ];
    fn check<R: Registrations>(
        loader: TypedLoader<Sim, R>,
        path: &Path,
        name: &str,
        text: Option<&str>,
    ) {
        fn describe(
            result: Result<impl fmt::Debug, LoadError>,
        ) -> Result<String, (String, RejectReason)> {
            result
                .map(|config| format!("{config:?}"))
                .map_err(|error| (error.to_string(), error.reject_reason()))
        }

        let direct = describe(loader.load(Some(path)));
        let snapshot = Document::read(Some(path)).and_then(|doc| loader.load_document(doc));
        assert_eq!(direct, describe(snapshot), "{name}");
        if name != "unreadable" {
            let parsed = Document::parse(text).and_then(|doc| loader.load_document(doc));
            assert_eq!(direct, describe(parsed), "{name}");
        }
    }

    for (name, text) in fixtures {
        let path = dir.join(name);
        if let Some(text) = text {
            std::fs::write(&path, text).unwrap();
        }
        if name == "unreadable" {
            std::fs::create_dir(&path).unwrap();
        }

        if name == "missing required field" {
            let loader = TypedLoader::new(plugin_as::<Github>("github")).unwrap();
            check(loader, &path, name, text);
        } else {
            check(log_only(), &path, name, text);
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn loading_a_document_uses_the_revision_before_the_file_was_overwritten() {
    let dir = std::env::temp_dir().join(format!("ganzir-config-snapshot-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("app.toml");

    std::fs::write(&path, "[log]\nlevel = \"debug\"\n").unwrap();
    let doc = Document::read(Some(&path)).unwrap();
    std::fs::write(&path, "[log]\nlevel = \"warn\"\n").unwrap();

    assert_eq!(
        doc.table()
            .get("log")
            .and_then(toml::Value::as_table)
            .map(toml::Table::len),
        Some(1)
    );
    let snapshot = log_only().load_document(doc).unwrap();
    let current = log_only().load(Some(&path)).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();

    assert_eq!(snapshot.sections().config.level, "debug");
    assert_eq!(current.sections().config.level, "warn");
}

#[test]
fn an_absent_document_loads_every_default() {
    let missing = std::env::temp_dir().join("ganzir-config-no-such-dir/app.toml");
    let expected = log_only().load(None).unwrap();
    for document in [
        Document::read(None).unwrap(),
        Document::read(Some(&missing)).unwrap(),
        Document::parse(None).unwrap(),
        Document::default(),
    ] {
        assert!(document.table().is_empty());
        let loaded = log_only().load_document(document).unwrap();
        assert_eq!(format!("{loaded:?}"), format!("{expected:?}"));
    }
}

#[test]
fn document_read_reports_a_read_error_for_a_directory() {
    assert!(matches!(
        Document::read(Some(&std::env::temp_dir())),
        Err(LoadError::Read { .. })
    ));
}

#[test]
fn document_parse_reports_the_location_without_echoing_the_line() {
    let literal = "ghp_example_secret";
    let text = format!("[log]\nlevel = \"{literal}\n");
    let Err(LoadError::Parse {
        line,
        column,
        message,
    }) = Document::parse(Some(&text))
    else {
        panic!("expected a parse error");
    };

    assert_eq!(line, Some(2));
    assert!(column.is_some());
    assert!(!message.contains(literal));
}

/// `settings`' fields, to compare: `DriverSettings` has no `PartialEq`.
fn fields<E: Ecosystem>(
    settings: &DriverSettings<E>,
) -> (Option<E::Duration>, Option<E::Duration>, u32) {
    (
        settings.starting_deadline,
        settings.stopping_deadline,
        settings.quantum.get(),
    )
}

#[test]
fn each_ecosystem_supplies_its_driver_defaults() {
    let sim = TypedLoader::<Sim, _>::new(())
        .unwrap()
        .load(None)
        .unwrap()
        .driver();
    assert_eq!(
        fields(&sim),
        (
            Some(VirtualDuration(10_000)),
            Some(VirtualDuration(10_000)),
            1,
        )
    );
    assert_eq!(fields(&sim), fields(&Sim::default_settings()));

    let tokio = TypedLoader::<Tokio, _>::new(())
        .unwrap()
        .load(None)
        .unwrap()
        .driver();
    assert_eq!(fields(&tokio), (None, Some(Duration::from_secs(25)), 1,));
    assert_eq!(fields(&tokio), fields(&Tokio::default_settings()));
}

#[test]
fn a_file_that_sets_one_driver_key_changes_exactly_that_key() {
    fn with<E: DriverDefaults>(line: &str) -> DriverSettings<E> {
        TypedLoader::<E, _>::new(())
            .unwrap()
            .load_document(Document::parse(Some(&format!("[driver]\n{line}\n"))).unwrap())
            .unwrap()
            .driver()
    }
    let d = fields(&Sim::default_settings());
    let ms = |n| Some(VirtualDuration(n));
    assert_eq!(fields(&with::<Sim>("quantum = 4")), (d.0, d.1, 4));
    assert_eq!(
        fields(&with::<Sim>("starting-deadline = \"3 seconds\"")),
        (ms(3_000), d.1, d.2)
    );
    assert_eq!(
        fields(&with::<Sim>("starting-deadline = \"none\"")),
        (None, d.1, d.2)
    );
    assert_eq!(
        fields(&with::<Sim>("stopping-deadline = \"2 minutes\"")),
        (d.0, ms(120_000), d.2)
    );
    assert_eq!(
        fields(&with::<Sim>("stopping-deadline = \"none\"")),
        (d.0, None, d.2)
    );

    let d = fields(&Tokio::default_settings());
    let secs = |n| Some(Duration::from_secs(n));
    assert_eq!(fields(&with::<Tokio>("quantum = 4")), (d.0, d.1, 4));
    assert_eq!(
        fields(&with::<Tokio>("starting-deadline = \"3 seconds\"")),
        (secs(3), d.1, d.2)
    );
    assert_eq!(
        fields(&with::<Tokio>("stopping-deadline = \"2 minutes\"")),
        (d.0, secs(120), d.2)
    );
    assert_eq!(
        fields(&with::<Tokio>("stopping-deadline = \"none\"")),
        (d.0, None, d.2)
    );
}

#[test]
fn each_rejected_time_limit_is_invalid_listing_the_accepted_forms() {
    let loader = TypedLoader::<Sim, _>::new(()).unwrap();
    for value in [
        "\"25s\"",
        "\"25 sec\"",
        "\"0\"",
        "25000",
        "false",
        "\"18446744073709551615 days\"",
    ] {
        let text = format!("[driver]\nstopping-deadline = {value}\n");
        match loader.load_document(Document::parse(Some(&text)).unwrap()) {
            Err(LoadError::Invalid {
                section,
                path,
                message,
                ..
            }) => {
                assert_eq!(
                    (section.as_str(), dotted(&path).as_str()),
                    ("driver", "stopping-deadline"),
                    "{value}"
                );
                assert!(
                    message.contains("\"none\"") || message.contains("u64 milliseconds"),
                    "{value}: {message}"
                );
            }
            other => panic!("{value}: {other:?}"),
        }
    }
}

#[test]
fn a_missing_nested_field_names_the_table_missing_it() {
    struct Nested;
    config_section! {
        plugin Nested;
        restart struct NestedConfig { inner: Inner => "inner" default = Inner::default }
    }
    #[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
    struct Inner {
        required: u32,
    }
    let loader = TypedLoader::<Sim, _>::new(plugin_as::<Nested>("nested")).unwrap();
    match loader.load_document(Document::parse(Some("[nested.inner]\n")).unwrap()) {
        Err(LoadError::Invalid {
            section,
            path,
            message,
            ..
        }) => {
            assert_eq!(
                (section.as_str(), path),
                ("nested", vec!["inner".to_owned()])
            );
            assert!(message.contains("required"), "{message}");
        }
        other => panic!("{other:?}"),
    }
}

struct Shapes;
config_section! {
    plugin Shapes;
    restart struct ShapesConfig {
        note: Option<String> => "note" default = Option::default,
        ports: Vec<u16> => "ports" default = Vec::new,
        mode: Mode => "mode" default = Mode::default,
        retry: Option<Retry> => "retry" default = Option::default,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Mode {
    #[default]
    Fast,
    Careful,
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Retry {
    Never,
    Times(u32),
    Backoff { attempts: u32, limit: TimeLimit },
}
fn shapes(text: &str) -> Result<ShapesConfig, LoadError> {
    TypedLoader::<Sim, _>::new(plugin_as::<Shapes>("shapes"))
        .unwrap()
        .load_document(Document::parse(Some(text))?)
        .map(|snapshot| snapshot.into_sections().config)
}

#[test]
fn every_shape_of_value_deserializes() {
    assert_eq!(
        shapes(
            "[shapes]\nnote = \"hi\"\nports = [80, 443]\nmode = \"careful\"\n\
             retry = { backoff = { attempts = 3, limit = \"2 seconds\" } }\n"
        )
        .unwrap(),
        ShapesConfig {
            note: Some("hi".into()),
            ports: vec![80, 443],
            mode: Mode::Careful,
            retry: Some(Retry::Backoff {
                attempts: 3,
                limit: TimeLimit::After(2_000),
            }),
        }
    );
    assert_eq!(
        shapes("[shapes]\nretry = { times = 2 }\n").unwrap().retry,
        Some(Retry::Times(2))
    );
    assert_eq!(
        shapes("[shapes]\nretry = \"never\"\n").unwrap().retry,
        Some(Retry::Never)
    );
    assert_eq!(
        shapes("").unwrap(),
        ShapesConfig {
            note: None,
            ports: Vec::new(),
            mode: Mode::Fast,
            retry: None,
        }
    );
}

#[test]
fn errors_inside_arrays_and_variants_name_their_path() {
    for (text, key) in [
        ("[shapes]\nports = [80, 70000]\n", "ports.1"),
        ("[shapes]\nmode = \"slow\"\n", "mode"),
        ("[shapes]\nretry = { times = \"x\" }\n", "retry.times"),
        (
            "[shapes]\nretry = { backoff = { attempts = 1, limit = \"1s\" } }\n",
            "retry.backoff.limit",
        ),
    ] {
        match shapes(text) {
            Err(LoadError::Invalid { section, path, .. }) => {
                assert_eq!(
                    (section.as_str(), dotted(&path).as_str()),
                    ("shapes", key),
                    "{text}"
                );
            }
            other => panic!("{text}: {other:?}"),
        }
    }
    match shapes("[shapes]\nretry = { backoff = { attempts = 1 } }\n") {
        Err(LoadError::Invalid { section, path, .. }) => {
            assert_eq!(
                (section.as_str(), dotted(&path).as_str()),
                ("shapes", "retry.backoff")
            );
        }
        other => panic!("{other:?}"),
    }
}
