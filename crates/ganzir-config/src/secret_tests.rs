//! Secret references (design-basis:ganzir-config/secrets-from-commands): parsed as a `SecretRef`, never resolved
//! by the loader, and resolved where they are used into a `Secret<T>`. And
//! a reload's rejection, which carries only locations.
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

/// A plugin with a secret reference, a number and a plain string.
struct Github;
config_section! {
    plugin Github;
    restart struct GithubConfig {
        token: SecretRef => "token",
        threads: u32 => "threads" default = u32::default,
        owner: String => "owner" default = String::new,
    }
}

fn load(text: &str) -> Result<Snapshot<Sim, Declared<Github>>, LoadError> {
    TypedLoader::<Sim, _>::new(plugin_as::<Github>("github"))
        .unwrap()
        .load_document(Document::parse(Some(text))?)
}

fn bound<P: SectionSchema<Live = NoLive>>(
    name: &str,
    text: &str,
) -> BoundFile<Sim, RestartOnly<P, ()>>
where
    P::Config: Send,
{
    TypedLoader::<Sim, _>::new(restart_only::<P, ()>(name))
        .unwrap()
        .start_document(Document::parse(Some(text)).unwrap())
        .unwrap()
        .assemble(|_| Ok::<_, Infallible>(()))
        .unwrap()
        .1
}

/// A file unique to this test, removed first, for a command to append to.
fn counter(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("ganzir-config-{name}-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

/// How many times a command that appends a line to `path` ran.
fn runs(path: &PathBuf) -> usize {
    std::fs::read_to_string(path).map_or(0, |s| s.lines().count())
}

/// The section, key and message of an `Invalid` error.
fn invalid_at(err: LoadError) -> (String, String, String) {
    match err {
        LoadError::Invalid {
            section,
            path,
            message,
            ..
        } => (section, path.join("."), message),
        other => panic!("{other:?}"),
    }
}

const TOKEN: &str = "[github]\ntoken = { secret = \"echo t\" }\n";

// Secret references: parsed, never resolved, by the loader.

#[test]
fn a_secret_field_reads_the_reference_and_the_loader_runs_nothing() {
    let secret_runs = counter("secret-runs");
    let text = format!(
        "[github]\ntoken = {{ secret = \"echo x >> {}; echo ghp_x\" }}\n",
        secret_runs.display()
    );
    let cfg = load(&text).unwrap();
    assert_eq!(
        cfg.sections().config.token.command(),
        format!("echo x >> {}; echo ghp_x", secret_runs.display())
    );
    let mut file = bound::<Github>("github", &text);
    file.reload(Document::parse(Some(&format!("{text}owner = \"octo\"\n"))))
        .unwrap();
    assert_eq!(runs(&secret_runs), 0);
    let _ = std::fs::remove_file(&secret_runs);
}

#[test]
fn a_secret_ref_refuses_every_value_that_is_not_a_reference_without_echoing_it() {
    for value in [
        "\"ghp_bare\"",
        "5",
        "true",
        "[\"ghp_list\"]",
        "{ token = \"ghp_table\" }",
        "{ secret = 5 }",
        "{ secret = [\"ghp_nested\"] }",
        "{ secret = \"echo t\", extra = \"ghp_extra\" }",
        // A `{ command = … }` table is ordinary data, refused like any other.
        "{ command = \"printf '%s%s' ghp_ derived\" }",
    ] {
        let text = format!("[github]\ntoken = {value}\n");
        let error = load(&text).unwrap_err();
        let display = error.to_string();
        let debug = format!("{error:?}");
        let (section, key, _) = invalid_at(error);
        // At the field, or at its `secret` key when that holds a non-string.
        assert_eq!(section, "github", "{value}");
        assert!(key == "token" || key == "token.secret", "{value}: {key}");
        assert!(
            display.contains("{ secret = \"<command>\" }"),
            "{value}: {display}"
        );
        assert!(!display.contains("ghp_"), "{value}: {display}");
        assert!(!debug.contains("ghp_"), "{value}: {debug}");
    }
}

#[test]
fn the_recorded_config_shows_a_secret_reference_as_its_command() {
    let cfg = load("[github]\ntoken = { secret = \"printenv GH_TOKEN\" }\n").unwrap();
    let shown = format!("{cfg:?}");
    assert!(
        shown.contains("token: SecretRef { secret: \"printenv GH_TOKEN\" }"),
        "{shown}"
    );
}

/// Whether `T` implements a trait, decided at compile time: the inherent
/// constant wins when the bound holds, the trait's default otherwise.
macro_rules! implements {
    ($t:ty: $($bound:tt)+) => {{
        #[allow(dead_code, reason = "only read when the bound fails")]
        trait No {
            const YES: bool = false;
        }
        impl<T: ?Sized> No for T {}
        struct Probe<T: ?Sized>(std::marker::PhantomData<T>);
        #[allow(dead_code, reason = "only read when the bound holds")]
        impl<T: ?Sized + $($bound)+> Probe<T> {
            const YES: bool = true;
        }
        <Probe<$t>>::YES
    }};
}

#[test]
fn a_secret_is_not_clone_eq_serialize_or_deserialize_so_it_cannot_be_a_message_or_config() {
    assert!(!implements!(Secret<String>: Clone));
    assert!(!implements!(Secret<String>: PartialEq));
    assert!(!implements!(Secret<String>: serde::Serialize));
    assert!(!implements!(Secret<String>: serde::de::DeserializeOwned));
    assert!(!implements!(Secret<String>: ganzir::Message));
    // A reference is an ordinary value.
    assert!(implements!(SecretRef: Clone));
    assert!(implements!(SecretRef: Eq));
    assert!(implements!(SecretRef: serde::Serialize));
}

#[test]
fn resolving_gives_the_trimmed_stdout_as_a_secret() {
    let secret = SecretRef::new("printf '%s\\n' ghp_abc")
        .resolve::<String>()
        .unwrap();
    assert_eq!(secret.expose_secret(), "ghp_abc");
    assert_eq!(secret.reference(), Some("printf '%s\\n' ghp_abc"));
    assert_eq!(
        format!("{secret:?}"),
        "Secret(<redacted> from `printf '%s\\n' ghp_abc`)"
    );
    // Other `Wipe` types resolve too.
    let boxed = SecretRef::new("echo b").resolve::<Box<str>>().unwrap();
    assert_eq!(&**boxed.expose_secret(), "b");
    let bytes = SecretRef::new("echo c").resolve::<Vec<u8>>().unwrap();
    assert_eq!(bytes.expose_secret(), b"c");
}

#[test]
fn a_secrets_debug_is_a_redaction() {
    let secret = Secret::new(String::from("ghp_abc"));
    assert_eq!(format!("{secret:?}"), "Secret(<redacted>)");
    assert_eq!(secret.reference(), None);
}

/// Checks that neither form of `err` holds `values`, and that it names
/// `command`.
fn holds_no_output(err: &ResolveError, command: &str, values: &[&str]) {
    let shown = err.to_string();
    assert!(shown.contains(&format!("`{command}`")), "{shown}");
    for form in [shown, format!("{err:?}")] {
        for value in values {
            assert!(!form.contains(value), "{form}");
        }
    }
}

#[test]
fn a_failing_reference_gives_its_status_and_none_of_its_output() {
    // Both outputs are assembled at run time.
    let command = "printf '%s%s' ghp_ out; printf '%s%s' ghp_ err >&2; exit 4";
    let err = SecretRef::new(command).resolve::<String>().unwrap_err();
    assert!(
        matches!(err.failure, ResolveFailure::Exit { code: Some(4) }),
        "{err:?}"
    );
    let shown = err.to_string();
    assert!(shown.contains("exited with status 4"), "{shown}");
    assert!(shown.contains("run the command by hand"), "{shown}");
    holds_no_output(&err, command, &["ghp_out", "ghp_err"]);
}

#[test]
fn a_signalled_reference_says_so_and_keeps_none_of_its_output() {
    let command = "printf '%s%s' ghp_ out; printf '%s%s' ghp_ err >&2; kill -9 $$";
    let err = SecretRef::new(command).resolve::<String>().unwrap_err();
    assert!(
        matches!(err.failure, ResolveFailure::Exit { code: None }),
        "{err:?}"
    );
    assert!(err.to_string().contains("was ended by a signal"), "{err}");
    holds_no_output(&err, command, &["ghp_out", "ghp_err"]);
}

/// A validating secret type whose error repeats its input in plain prose.
#[derive(Debug)]
struct Echoing(String);
impl Wipe for Echoing {
    fn wipe(&mut self) {
        self.0.wipe();
    }
}
impl TryFrom<&str> for Echoing {
    type Error = String;
    fn try_from(s: &str) -> Result<Self, String> {
        if s.starts_with("ok") {
            Ok(Echoing(s.to_owned()))
        } else {
            Err(format!("the key {s} is not one this service issues"))
        }
    }
}

#[test]
fn output_that_is_not_utf8_is_refused_without_it() {
    let err = SecretRef::new("printf '\\377'")
        .resolve::<String>()
        .unwrap_err();
    assert!(matches!(err.failure, ResolveFailure::NotUtf8), "{err:?}");
}

#[test]
fn output_its_type_rejects_gets_a_fixed_error_without_the_value() {
    let command = "printf '%s%s' ghp_ prose";
    let err = SecretRef::new(command).resolve::<Echoing>().unwrap_err();
    assert!(
        matches!(err.failure, ResolveFailure::Invalid { .. }),
        "{err:?}"
    );
    assert!(err.to_string().contains("is not a valid"), "{err}");
    holds_no_output(&err, command, &["ghp_prose"]);
    // And a value the type accepts resolves.
    let ok = SecretRef::new("echo ok_1").resolve::<Echoing>().unwrap();
    assert_eq!(ok.expose_secret().0, "ok_1");
}

#[test]
fn resolving_converts_a_string_and_other_types_from_a_borrowed_str() {
    let s = SecretRef::new("printf 'abc\\r\\n'")
        .resolve::<String>()
        .unwrap();
    assert_eq!(s.expose_secret(), "abc");
    let v = SecretRef::new("echo xyz").resolve::<Vec<u8>>().unwrap();
    assert_eq!(v.expose_secret(), b"xyz");
    let e = SecretRef::new("echo ok_2").resolve::<Echoing>().unwrap();
    assert_eq!(e.expose_secret().0, "ok_2");
}

// A `{ command = … }` table is ordinary data: the loader runs no command.

#[test]
fn a_command_table_is_ordinary_data_and_runs_nothing() {
    struct Job;
    config_section! {
        plugin Job;
        restart struct JobConfig { step: Step => "step" }
    }
    #[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
    struct Step {
        command: String,
    }
    let ran = counter("command-table");
    let command = format!("echo x >> {}; echo 8", ran.display());
    // A field whose type is such a table takes it as written.
    let cfg = TypedLoader::<Sim, _>::new(plugin_as::<Job>("job"))
        .unwrap()
        .load_document(
            Document::parse(Some(&format!(
                "[job]\nstep = {{ command = \"{command}\" }}\n"
            )))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(cfg.sections().config.step.command, command);
    // A field of another type refuses it, as any table.
    let err = load(&format!("{TOKEN}threads = {{ command = \"{command}\" }}\n")).unwrap_err();
    let (section, key, _) = invalid_at(err);
    assert_eq!((section.as_str(), key.as_str()), ("github", "threads"));
    assert_eq!(runs(&ran), 0);
    let _ = std::fs::remove_file(&ran);
}

// A reload reads the file as written, and runs nothing.

#[test]
fn a_reload_with_a_changed_secret_ref_is_restart_only_and_runs_nothing() {
    let ran = counter("changed-reference");
    let file = |n: u32| {
        format!(
            "[github]\ntoken = {{ secret = \"echo x >> {}; echo {n}\" }}\n",
            ran.display()
        )
    };
    let mut bound = bound::<Github>("github", &file(1));
    let changes = bound.reload(Document::parse(Some(&file(2)))).unwrap();
    assert_eq!(changes.restart, [("github".into(), "token".into())]);
    assert!(changes.live.is_empty());
    assert_eq!(runs(&ran), 0);
    let _ = std::fs::remove_file(&ran);
}

// A reload's rejection, as `ConfigRejected` carries it, holds no value.

/// What a rejected reload sends: the config plugin copies its Outcome's
/// reason into the Fact.
fn config_rejected(reason: RejectReason) -> ganzir_config_live::ConfigRejected {
    ganzir_config_live::ConfigRejected { reason }
}

/// Every form of the Fact: its reason's `Display`, its `Debug`, and its
/// serialization.
fn fact_forms(fact: &ganzir_config_live::ConfigRejected) -> [String; 3] {
    [
        fact.reason.to_string(),
        format!("{fact:?}"),
        toml::to_string(fact).unwrap(),
    ]
}

#[test]
fn a_reload_rejected_by_a_time_limit_carries_no_value() {
    struct Timed;
    config_section! {
        plugin Timed;
        restart struct TimedConfig { wait: TimeLimit => "wait" default = none }
    }
    fn none() -> TimeLimit {
        TimeLimit::None
    }
    let mut file = bound::<Timed>("timed", "");
    // A multiline pasted secret, which a time limit's error quotes as is.
    let edit = "[timed]\nwait = \"\"\"ghp_line_one\n\"ghp_line_two\"\"\"\"\n";
    let Err(err) = file.reload(Document::parse(Some(edit))) else {
        panic!("accepted");
    };
    let fact = config_rejected(err);
    assert_eq!(
        fact.reason.to_string(),
        "[timed.wait]: the value at or under `timed.wait` is not valid for its field"
    );
    for form in fact_forms(&fact) {
        assert!(!form.contains("ghp_line"), "{form}");
    }
}

#[test]
fn a_reload_rejected_by_an_echoing_deserializer_carries_no_value() {
    /// Repeats whatever it was given, in plain prose.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Echo;
    impl<'de> Deserialize<'de> for Echo {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            let s = String::deserialize(d)?;
            Err(serde::de::Error::custom(format!("cannot use {s} here")))
        }
    }
    /// An enum whose variant label is the TOML string it is given, and
    /// whose payload is then refused, so the label is in serde's path.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Labelled;
    impl<'de> Deserialize<'de> for Labelled {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct V;
            impl<'de> serde::de::Visitor<'de> for V {
                type Value = Labelled;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("a labelled value")
                }
                fn visit_enum<A: serde::de::EnumAccess<'de>>(
                    self,
                    data: A,
                ) -> Result<Labelled, A::Error> {
                    use serde::de::VariantAccess;
                    let (_label, variant): (String, _) = data.variant()?;
                    variant.newtype_variant::<u32>().map(|_| Labelled)
                }
            }
            d.deserialize_enum("Labelled", &[], V)
        }
    }
    struct Loud;
    config_section! {
        plugin Loud;
        restart struct LoudConfig {
            echo: Option<Echo> => "echo" default = Option::default,
            kind: Option<Labelled> => "kind" default = Option::default,
        }
    }
    let mut file = bound::<Loud>("loud", "");
    for (edit, value, at) in [
        ("[loud]\necho = \"ghp_echoed\"\n", "ghp_echoed", "loud.echo"),
        ("[loud]\nkind = \"ghp_label\"\n", "ghp_label", "loud.kind"),
    ] {
        let Err(err) = file.reload(Document::parse(Some(edit))) else {
            panic!("{edit} accepted");
        };
        let fact = config_rejected(err);
        assert!(
            fact.reason.to_string().starts_with(&format!("[{at}]: ")),
            "{}",
            fact.reason
        );
        for form in fact_forms(&fact) {
            assert!(!form.contains(value), "{form}");
        }
    }
    // The operator's startup error still names the label, in its path.
    match TypedLoader::<Sim, _>::new(plugin_as::<Loud>("loud"))
        .unwrap()
        .load_document(Document::parse(Some("[loud]\nkind = \"ghp_label\"\n")).unwrap())
        .unwrap_err()
    {
        LoadError::Invalid { path, .. } => assert_eq!(path, ["kind", "ghp_label"]),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_reload_rejected_by_bad_toml_gives_only_where() {
    let mut file = bound::<Github>("github", TOKEN);
    let document = Document::parse(Some("[github]\ntoken = ghp_unquoted\n"));
    let Err(ref error) = document else {
        panic!("accepted");
    };
    assert!(!error.to_string().contains("ghp_unquoted"), "{error}");
    let err = file.reload(document).unwrap_err();
    let fact = config_rejected(err);
    assert_eq!(
        fact.reason.to_string(),
        "config file is not valid TOML: line 2, column 9"
    );
    for form in fact_forms(&fact) {
        assert!(!form.contains("ghp_unquoted"), "{form}");
    }
}

#[test]
fn an_unknown_keys_reject_reason_holds_only_structural_steps() {
    struct Nested;
    config_section! {
        plugin Nested;
        restart struct NestedConfig {
            maybe: Option<Inner> => "maybe" default = Option::default,
            list: Vec<Inner> => "list" default = Vec::new,
        }
    }
    #[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
    struct Inner {
        #[serde(default)]
        x: u32,
    }
    let loader = TypedLoader::<Sim, _>::new(plugin_as::<Nested>("nested")).unwrap();
    for (text, key) in [
        // Under an `Option`, whose step isn't a key or index: the path ends
        // before it.
        ("[nested]\nmaybe = { typo = 1 }\n", "maybe"),
        // Under an array element: the index stays an index.
        (
            "[nested]\nlist = [{ x = 1 }, { typo = 1 }]\n",
            "list.1.typo",
        ),
    ] {
        let err = loader
            .load_document(Document::parse(Some(text)).unwrap())
            .unwrap_err();
        assert!(matches!(err, LoadError::UnknownKey { .. }), "{err:?}");
        match err.reject_reason() {
            RejectReason::UnknownKey { section, key: got } => {
                assert_eq!(section.as_str(), "nested");
                assert_eq!(got.to_string(), key, "{text}");
            }
            other => panic!("{other:?}"),
        }
    }
}
