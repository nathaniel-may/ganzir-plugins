//! The typed loader: declared ownership, unknown keys at every depth,
//! registration errors, named tables, defaults, and loading running
//! nothing.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests"
)]

use std::convert::Infallible;
use std::path::PathBuf;

use ganzir_ecosystem_sim::Sim;

use super::*;
use crate::{Derived, LiveConfigurable, ResolveSecret, SecretRef, TimeLimit, config_section};

fn load<R: Registrations>(
    registrations: R,
    text: Option<&str>,
) -> Result<Snapshot<Sim, R::Snapshot>, LoadError> {
    TypedLoader::<Sim, _>::new(registrations)
        .unwrap()
        .load_document(Document::parse(text)?)
}

/// A section with a restart-only secret reference and table, and live
/// keys: a flag and a table.
pub struct Github;
config_section! {
    plugin Github;
    /// Startup.
    restart pub struct GithubConfig {
        /// A secret reference: restart-only.
        pub token: Option<SecretRef> => "token" default = Option::default,
        /// A table read whole at startup.
        pub a: Option<Literal> => "a.b" default = Option::default,
    }
    /// Live.
    live pub struct GithubLive {
        /// A flag.
        pub enabled: bool => "enabled" default = bool::default,
        /// A table-valued live key.
        pub limits: Limits => "limits" default = Limits::default,
        /// A table under `a`.
        pub nested: Option<Limits> => "a" default = Option::default,
    }
}

/// A plain value under a quoted key.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(transparent)]
pub struct Literal(u32);

/// A table-valued key's value.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
pub struct Limits {
    b: u8,
}

impl LogicDefinition for Github {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> std::borrow::Cow<'static, str> {
        "github".into()
    }
}

fn unknown(err: LoadError) -> (String, String, String) {
    match err {
        LoadError::UnknownKey { section, key, at } => {
            let reason = LoadError::UnknownKey {
                section: section.clone(),
                key: key.clone(),
                at: at.clone(),
            }
            .reject_reason();
            assert_eq!(
                format!("{reason:?}"),
                format!(
                    "UnknownKey {{ section: SectionName({section:?}), key: {:?} }}",
                    at
                )
            );
            (section, key, at.to_string())
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn each_key_goes_to_the_half_that_declares_it() {
    let snapshot = load(
        plugin::<Github>(),
        Some("[github]\ntoken = { secret = \"echo t\" }\nenabled = true\n"),
    )
    .unwrap();
    let github = snapshot.sections();
    assert_eq!(github.name, "github");
    assert_eq!(
        github.config.token.as_ref().map(SecretRef::command),
        Some("echo t")
    );
    assert!(github.live.enabled);
}

#[test]
fn a_quoted_dotted_key_and_a_nested_key_are_different_keys() {
    let snapshot = load(plugin::<Github>(), Some("[github]\n'a.b' = 1\na.b = 2\n")).unwrap();
    let github = snapshot.sections();
    assert_eq!(github.config.a, Some(Literal(1)));
    assert_eq!(github.live.nested, Some(Limits { b: 2 }));
}

#[test]
fn an_extra_key_inside_a_live_table_is_unknown_at_its_path() {
    let err = load(
        plugin::<Github>(),
        Some("[github]\nlimits = { b = 1, extra = 2 }\n"),
    )
    .unwrap_err();
    assert_eq!(
        unknown(err),
        (
            "github".into(),
            "limits.extra".into(),
            "limits.extra".into()
        )
    );
}

#[test]
fn a_misspelt_defaulted_key_is_unknown() {
    let err = load(plugin::<Github>(), Some("[github]\nenabeld = true\n")).unwrap_err();
    assert_eq!(
        unknown(err),
        ("github".into(), "enabeld".into(), "enabeld".into())
    );
}

#[test]
fn a_misspelt_key_inside_an_optional_table_is_unknown() {
    let err = load(plugin::<Github>(), Some("[github]\na = { bb = 1 }\n")).unwrap_err();
    let (section, key, at) = unknown(err);
    assert_eq!((section.as_str(), key.as_str()), ("github", "a.bb"));
    // Cut at the `Option`, as every reload's rejection is.
    assert_eq!(at, "a");
}

#[test]
fn an_unknown_section_is_a_load_error() {
    let err = load(plugin::<Github>(), Some("[gihtub]\n")).unwrap_err();
    assert!(
        matches!(&err, LoadError::UnknownSection { section } if section == "gihtub"),
        "{err:?}"
    );
}

#[test]
fn a_declared_section_given_as_anything_but_a_table_is_invalid_at_the_section() {
    for text in ["github = [1]\n", "[[github]]\n", "github = 5\n"] {
        match load(plugin::<Github>(), Some(text)).unwrap_err() {
            LoadError::Invalid {
                section,
                path,
                message,
                at,
            } => {
                assert_eq!(section, "github", "{text}");
                assert!(path.is_empty(), "{text}");
                assert!(at.is_empty(), "{text}");
                assert!(message.contains("`[github]`"), "{text}: {message}");
            }
            other => panic!("{text}: {other:?}"),
        }
    }
}

/// A section with a required field.
pub struct Required;
config_section! {
    plugin Required;
    /// Startup.
    restart pub struct RequiredConfig {
        /// Required.
        pub repository: String => "repository",
    }
    /// Live.
    live pub struct RequiredLive {
        /// Required too.
        pub level: String => "level",
    }
}

#[test]
fn a_misspelt_required_key_is_reported_as_unknown() {
    let err = load(
        plugin_as::<Required>("r"),
        Some("[r]\nreposotory = 'octo/r'\n"),
    )
    .unwrap_err();
    assert_eq!(err.to_string(), "[r] has no key `reposotory`");
}

#[test]
fn a_missing_required_field_is_invalid() {
    for (text, missing) in [
        ("[r]\nlevel = 'info'\n", "repository"),
        ("[r]\nrepository = 'octo/r'\n", "level"),
    ] {
        match load(plugin_as::<Required>("r"), Some(text)).unwrap_err() {
            LoadError::Invalid {
                section, message, ..
            } => {
                assert_eq!(section, "r");
                assert!(message.contains(missing), "{message}");
            }
            other => panic!("{other:?}"),
        }
    }
    // With no file at all, too.
    assert!(matches!(
        load(plugin_as::<Required>("r"), None),
        Err(LoadError::Invalid { .. })
    ));
}

#[test]
fn an_invalid_array_or_table_is_located_at_its_key() {
    for value in ["['verbose']", "{ name = 'verbose' }"] {
        let text = format!("[r]\nrepository = 'octo/r'\nlevel = {value}\n");
        match load(plugin_as::<Required>("r"), Some(&text)).unwrap_err() {
            LoadError::Invalid { section, path, .. } => {
                assert_eq!(section, "r");
                assert_eq!(path, ["level"]);
            }
            other => panic!("{other:?}"),
        }
    }
}

/// Display and Debug of the error name the key and leave the value out. A
/// wrong scalar is different: the error quotes it on purpose, which
/// `startup_error_reports_the_rejected_ordinary_value_and_expected_type`
/// covers.
#[test]
fn an_array_or_table_where_text_belongs_is_not_quoted_in_the_error() {
    for value in ["['ghp_value']", "{ x = 'ghp_value' }"] {
        let text = format!("[r]\nrepository = 'octo/r'\nlevel = {value}\n");
        let err = load(plugin_as::<Required>("r"), Some(&text)).unwrap_err();
        match &err {
            LoadError::Invalid { section, path, .. } => {
                assert_eq!((section.as_str(), path), ("r", &vec!["level".to_owned()]));
            }
            other => panic!("{value}: {other:?}"),
        }
        assert!(!err.to_string().contains("ghp_value"), "{value}: {err}");
        assert!(
            !format!("{err:?}").contains("ghp_value"),
            "{value}: {err:?}"
        );
    }
}

#[test]
fn no_file_gives_every_default() {
    let snapshot = load((plugin::<Github>(),), None).unwrap();
    let (github,) = snapshot.sections();
    assert_eq!(
        github.config,
        GithubConfig {
            token: None,
            a: None
        }
    );
    assert_eq!(
        github.live,
        GithubLive {
            enabled: false,
            limits: Limits::default(),
            nested: None
        }
    );
    assert_eq!(snapshot.driver_config().quantum, Sim::QUANTUM);
}

#[test]
fn the_driver_section_reads_overrides_and_rejects_unknown_keys() {
    let text = "[driver]\nquantum = 4\nstopping-deadline = '5 seconds'\n";
    let snapshot = load((), Some(text)).unwrap();
    assert_eq!(snapshot.driver_config().quantum.get(), 4);
    assert_eq!(
        snapshot.driver_config().starting_deadline,
        TimeLimit::After(10_000)
    );
    assert_eq!(
        snapshot.driver_config().stopping_deadline,
        TimeLimit::After(5_000)
    );
    assert!(matches!(
        load((), Some("[driver]\nquantm = 4\n")),
        Err(LoadError::UnknownKey { .. })
    ));
}

#[test]
fn a_section_registered_twice_is_a_registration_error() {
    let err = TypedLoader::<Sim, _>::new((plugin::<Github>(), plugin_as::<Required>("github")))
        .unwrap_err();
    assert_eq!(
        err,
        RegistrationError::SectionTwice {
            section: "github".into()
        }
    );
}

#[test]
fn a_section_named_driver_is_a_registration_error() {
    let err = TypedLoader::<Sim, _>::new(plugin_as::<Required>(DRIVER_SECTION)).unwrap_err();
    assert!(
        matches!(err, RegistrationError::DriverSection { .. }),
        "{err:?}"
    );
}

/// A `SectionSchema` written by hand that owns `level` twice, which
/// `config_section!` can't express.
struct Twice;
impl crate::Configurable for Twice {
    type Config = RequiredConfig;
}
impl LiveConfigurable for Twice {
    type Live = RequiredLive;
}
impl SectionSchema for Twice {
    const KEYS: &'static [&'static str] = &["repository", "level", "level"];
    fn deserialize_section<'de, D: serde::Deserializer<'de>>(
        input: D,
    ) -> Result<(RequiredConfig, RequiredLive), D::Error> {
        Required::deserialize_section(input)
    }
    fn restart_changes(_: &RequiredConfig, _: &RequiredConfig, _: impl FnMut(&'static str)) {}
}

#[test]
fn a_key_owned_twice_is_a_registration_error() {
    let err = TypedLoader::<Sim, _>::new(plugin_as::<Twice>("twice")).unwrap_err();
    assert_eq!(
        err,
        RegistrationError::KeyOwnedTwice {
            section: "twice".into(),
            key: "level"
        }
    );
}

#[test]
fn two_registrations_of_one_plugin_load_their_own_values() {
    let snapshot = load(
        (plugin_as::<Github>("upstream"), plugin_as::<Github>("fork")),
        Some("[upstream]\nenabled = true\n[fork]\nlimits = { b = 3 }\n"),
    )
    .unwrap();
    let (upstream, fork) = snapshot.sections();
    assert_eq!(
        (upstream.name.as_str(), fork.name.as_str()),
        ("upstream", "fork")
    );
    assert!(upstream.live.enabled && !fork.live.enabled);
    assert_eq!((upstream.live.limits.b, fork.live.limits.b), (0, 3));
}

#[test]
fn registrations_nest() {
    let snapshot = load(
        (plugin::<Github>(), (plugin_as::<Required>("r"), ())),
        Some("[r]\nrepository = 'octo/r'\nlevel = 'info'\n"),
    )
    .unwrap();
    let (github, (required, ())) = snapshot.sections();
    assert_eq!(github.name, "github");
    assert_eq!(required.config.repository, "octo/r");
}

/// A section whose restart-only keys are commands.
pub struct Commands;
config_section! {
    plugin Commands;
    /// Startup.
    restart pub struct CommandsConfig {
        /// A secret reference.
        pub token: SecretRef => "token",
        /// A derived port.
        pub port: Derived<u16> => "port",
    }
    /// Live.
    live pub struct CommandsLive {}
}

/// A file unique to this test, removed first, for a command to append to.
fn counter(name: &str) -> PathBuf {
    let path =
        std::env::temp_dir().join(format!("ganzir-config-typed-{name}-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

/// How many times a command that appends a line to `path` ran.
fn runs(path: &PathBuf) -> usize {
    std::fs::read_to_string(path).map_or(0, |s| s.lines().count())
}

#[test]
fn loading_runs_no_command_and_the_debug_shows_every_command_and_section() {
    let ran = counter("commands");
    let token = format!("echo x >> {}; echo ghp_x", ran.display());
    let port = format!("echo x >> {}; echo 8080", ran.display());
    let text = format!(
        "[commands]\ntoken = {{ secret = {token:?} }}\nport = {{ command = {port:?} }}\n\
         [github]\nenabled = true\n"
    );
    let snapshot = load(
        (plugin_as::<Commands>("commands"), plugin::<Github>()),
        Some(&text),
    )
    .unwrap();
    assert_eq!(runs(&ran), 0, "loading ran a command");

    let debug = format!("{snapshot:?}");
    for shown in [
        "driver",
        "name: \"commands\"",
        "name: \"github\"",
        &format!("{token:?}"),
        &format!("{port:?}"),
        "enabled: true",
    ] {
        assert!(debug.contains(shown), "{shown} not in {debug}");
    }

    // The counter works: resolving the reference once appends one line.
    let (commands, _) = snapshot.sections();
    let secret = commands.config.token.resolve::<String>().unwrap();
    assert_eq!(secret.expose_secret(), "ghp_x");
    assert_eq!(runs(&ran), 1);
    let _ = std::fs::remove_file(&ran);
}

/// A restart-only and a live field with the same Rust name, under
/// different TOML names.
enum SameName<'a> {
    Live {
        _marker: std::marker::PhantomData<&'a ()>,
    },
}
config_section! {
    plugin SameName<'_>;
    /// Startup.
    restart pub struct __Live {
        /// The level at startup.
        pub level: u32 => "start-level" default = u32::default,
    }
    /// Live.
    live pub struct SameNameLive {
        /// The live level.
        pub level: u32 => "level" default = u32::default,
    }
}

#[test]
fn a_field_name_in_both_halves_reads_each_halfs_own_key() {
    let _ = SameName::Live {
        _marker: std::marker::PhantomData,
    };
    let text = "[p]\nstart-level = 1\nlevel = 2\n";
    let snapshot = load(plugin_as::<SameName<'_>>("p"), Some(text)).unwrap();
    let p = snapshot.sections();
    assert_eq!((p.config.level, p.live.level), (1, 2));
}
