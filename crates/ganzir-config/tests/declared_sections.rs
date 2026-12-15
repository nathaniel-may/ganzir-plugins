//! Declared sections in both default styles in use today, loaded with the
//! typed loader, and their per-key restart changes.
//!
//! `missing_docs` is denied here, so this crate stops compiling if
//! `config_section!` drops a field's doc comment.
#![deny(missing_docs)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests"
)]

use ganzir_config::typed::{TypedLoader, plugin_as};
use ganzir_config::{Document, LoadError, SectionSchema, TimeLimit, config_section};
use ganzir_ecosystem_sim::Sim;

/// Shaped like the example application's client: a required key, a key with a
/// per-field default, and `Copy`.
pub struct Client;
config_section! {
    plugin Client;
    /// The client's startup settings.
    #[derive(Copy)]
    restart pub struct ClientConfig {
        /// How many runs to ask for. Required.
        pub runs: u32 => "runs",
        /// How many steps each run takes. Defaults to 1.
        pub steps: u32 => "steps" default = one_step,
        /// How long a run may take. Defaults to a minute.
        pub timeout: TimeLimit => "timeout" default = one_minute,
    }
    /// The client's live values.
    #[derive(Copy)]
    live pub struct ClientLive {
        /// Whether to cancel open runs on Stopping. Defaults to `false`.
        pub cancel_on_stop: bool => "cancel-on-stop" default = bool::default,
    }
}

/// [`ClientConfig::steps`]' default.
fn one_step() -> u32 {
    1
}

/// [`ClientConfig::timeout`]'s default.
fn one_minute() -> TimeLimit {
    TimeLimit::After(60_000)
}

/// Shaped like the log's config: every key defaults to its struct's own
/// `Default`.
pub struct Log;
config_section! {
    plugin Log;
    /// The log's startup settings.
    restart pub struct LogConfig: Default {
        /// Append to this file when present.
        pub file: Option<String> => "file",
        /// Replace longer strings with a digest.
        pub digest_over: Option<usize> => "digest-over",
    }
    /// The log's live levels.
    #[derive(Copy)]
    live pub struct LogLive: Default {
        /// Standard output's level, 0 to 3. Defaults to 2.
        pub level: u8 => "level",
        /// The file's level. Defaults to 3.
        pub file_level: u8 => "file-level",
    }
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            file: None,
            digest_over: Some(256),
        }
    }
}

impl Default for LogLive {
    fn default() -> Self {
        Self {
            level: 2,
            file_level: 3,
        }
    }
}

fn load(text: Option<&str>) -> Result<(ClientConfig, ClientLive, LogConfig, LogLive), LoadError> {
    let loader =
        TypedLoader::<Sim, _>::new((plugin_as::<Client>("client"), plugin_as::<Log>("log")))
            .unwrap();
    let (client, log) = loader
        .load_document(Document::parse(text)?)?
        .into_sections();
    Ok((client.config, client.live, log.config, log.live))
}

#[test]
fn the_client_style_loads_its_defaults_given_only_its_required_key() {
    let (config, live, ..) = load(Some("[client]\nruns = 2\n")).unwrap();
    assert_eq!(
        config,
        ClientConfig {
            runs: 2,
            steps: 1,
            timeout: TimeLimit::After(60_000)
        }
    );
    assert_eq!(
        live,
        ClientLive {
            cancel_on_stop: false
        }
    );

    // `Copy` survives: the value is still usable after a copy moves out.
    let copied = config;
    assert_eq!(copied.runs, config.runs);
}

#[test]
fn the_client_style_without_its_required_key_is_invalid() {
    match load(None).unwrap_err() {
        LoadError::Invalid {
            section, message, ..
        } => {
            assert_eq!(section, "client");
            assert!(message.contains("runs"), "{message}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_log_style_loads_its_defaults_with_no_section() {
    let (.., config, live) = load(Some("[client]\nruns = 1\n")).unwrap();
    assert_eq!(config, LogConfig::default());
    assert_eq!(live, LogLive::default());
}

#[test]
fn the_log_style_takes_each_key_it_is_given_and_defaults_the_rest() {
    let (.., config, live) = load(Some(
        "[client]\nruns = 1\n[log]\nfile = 'f.log'\nfile-level = 1\n",
    ))
    .unwrap();
    assert_eq!(
        config,
        LogConfig {
            file: Some("f.log".into()),
            digest_over: Some(256)
        }
    );
    assert_eq!(
        live,
        LogLive {
            level: 2,
            file_level: 1
        }
    );
}

/// Every restart-only key whose value differs, by TOML name.
fn restart_changes(old: &ClientConfig, new: &ClientConfig) -> Vec<&'static str> {
    let mut changed = Vec::new();
    Client::restart_changes(old, new, |key| changed.push(key));
    changed
}

#[test]
fn a_restart_change_names_exactly_the_key_that_differs() {
    let old = ClientConfig {
        runs: 2,
        steps: 1,
        timeout: TimeLimit::After(1_000),
    };
    assert_eq!(restart_changes(&old, &old), Vec::<&str>::new());
    assert_eq!(
        restart_changes(&old, &ClientConfig { steps: 3, ..old }),
        ["steps"]
    );
    assert_eq!(
        restart_changes(&old, &ClientConfig { runs: 1, ..old }),
        ["runs"]
    );
}

#[test]
fn two_spellings_of_one_time_limit_are_not_a_restart_change() {
    let (old, ..) = load(Some("[client]\nruns = 1\ntimeout = '60 seconds'\n")).unwrap();
    let (new, ..) = load(Some("[client]\nruns = 1\ntimeout = '1 minute'\n")).unwrap();
    assert_eq!(restart_changes(&old, &new), Vec::<&str>::new());
    let (other, ..) = load(Some("[client]\nruns = 1\ntimeout = '61 seconds'\n")).unwrap();
    assert_eq!(restart_changes(&old, &other), ["timeout"]);
}
