use std::borrow::Cow;
use std::fs;
use std::process::{Command, Output};

use ganzir::{
    Adapter, App, ExitReason, Logic, LogicDefinition, Out, ShutdownRequested, Started, Wiring,
};
use ganzir_config::typed::{TypedLoader, plugin_as};
use ganzir_ecosystem_tokio::{Tokio, TokioCx};
use ganzir_log::{Format, Level, Log, LogConfig, LogWitness, format_from_args};
use ganzir_log_tokio::{InstallError, Logging, install};
use ganzir_run::InstanceId;
use ganzir_tokio::{MultiThread, TokioConfig, run};
use serde::Serialize;
use serde_json::Value;

ganzir_macros::messages! {
    #[derive(Serialize)]
    enum Msg { Done(Done) }
}

#[derive(Debug, Serialize)]
struct ProbeCommand;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Done;
ganzir_macros::outcome!(Done);

struct Probe;
impl LogicDefinition for Probe {
    type Command = ProbeCommand;
    type Outcome = Done;
    fn name() -> Cow<'static, str> {
        "probe".into()
    }
}
impl Logic<Msg> for Probe {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started).on(Self::on_done);
    }
}
impl Probe {
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        out.command(ProbeCommand);
    }
    fn on_done(&mut self, _: &Done, out: &mut Out<Msg, Self>) {
        out.send(ShutdownRequested);
    }
}

struct TokioProbe {
    marker: u64,
}

impl Adapter for TokioProbe {
    type Ecosystem = Tokio;
    type Command = ProbeCommand;
    type Outcome = Done;

    fn execute(&mut self, _: ProbeCommand, cx: &mut TokioCx<Done>) {
        let marker = self.marker;
        let detail = "repeated value for digestion";
        tracing::debug!(target: "adapter_target", marker, "adapter detail");
        tracing::info!(target: "adapter_target", marker, detail, "executing");
        let reporter = cx.reporter();
        cx.spawn(async move {
            tracing::info!(target: "adapter_target", marker, detail, "spawned");
            reporter.report(Done);
        });
    }
}

fn run_one(logging: &Logging, config: &LogConfig, seed: u64) {
    let app = App::<Tokio, Msg>::builder()
        .add_plugin((Probe, TokioProbe { marker: seed }))
        .build()
        .expect("preflight");
    let instance = InstanceId::from_seed(seed);
    let mut witness = LogWitness::for_app(
        &app,
        |_| Level::Info,
        logging.sink(config).expect("instance sink"),
    );
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("runtime");
    let exit = run(
        MultiThread::try_from(runtime).expect("multi-thread runtime"),
        app,
        TokioConfig::default(),
        &(),
        instance,
        &mut witness,
    );
    assert_eq!(exit.exit, ExitReason::Clean);
}

// A separate process keeps RUST_LOG and the global subscriber isolated.
#[test]
fn production_child() {
    let Some(path) = std::env::var_os("FACTORY_TEST_LOG_CONFIG") else {
        return;
    };
    let config = TypedLoader::<Tokio, _>::new(plugin_as::<Log>("log"))
        .expect("register log")
        .load(Some(path.as_ref()))
        .expect("load [log]");
    let mut log = config.into_sections().config;
    if std::env::var_os("FACTORY_TEST_LOG_JSON_FLAG").is_some() {
        log.stdout = format_from_args(["app", "--json"]).expect("--json");
    }
    let logging = install(&log).expect("install");
    assert!(matches!(
        install(&LogConfig::default()),
        Err(InstallError::Subscriber(_))
    ));
    tracing::info!("default output");
    tracing::trace!("developer detail");
    tracing::debug!(detail = %Nested, "outer debug event");
    std::thread::scope(|scope| {
        scope.spawn(|| run_one(&logging, &log, 1));
        scope.spawn(|| run_one(&logging, &log, 2));
    });
}

struct Nested;

impl std::fmt::Display for Nested {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        tracing::debug!("nested debug event");
        f.write_str("outer field")
    }
}

fn child_command(test: &str, rust_log: Option<&str>) -> Command {
    let mut child = Command::new(std::env::current_exe().expect("test executable"));
    child.args(["--exact", test, "--nocapture"]);
    match rust_log {
        Some(filter) => child.env("RUST_LOG", filter),
        None => child.env_remove("RUST_LOG"),
    };
    child
}

fn run_child(config: &std::path::Path, flag: bool, rust_log: Option<&str>) -> Output {
    let mut child = child_command("production_child", rust_log);
    child
        .env("FACTORY_TEST_LOG_CONFIG", config)
        .env_remove("FACTORY_TEST_LOG_JSON_FLAG");
    if flag {
        child.env("FACTORY_TEST_LOG_JSON_FLAG", "1");
    }
    checked_output(&mut child)
}

fn checked_output(child: &mut Command) -> Output {
    let output = child.output().expect("run subprocess");
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn records(json: &str) -> Vec<Value> {
    json.lines()
        .filter(|line| line.starts_with('{'))
        .map(|line| serde_json::from_str(line).expect("JSON record"))
        .collect()
}

#[test]
fn file_stdout_digests_and_spawned_events() {
    let temp = tempfile::tempdir().expect("test directory");
    let config = temp.path().join("app.toml");
    let file = temp.path().join("log.jsonl");
    fs::write(
        &config,
        format!("[log]\nfile = '{}'\ndigest-over = 16\n", file.display()),
    )
    .expect("write config");
    let output = run_child(&config, false, None);
    let stdout = String::from_utf8(output.stdout).expect("stdout");
    assert!(stdout.contains("0:probe ¶ \"spawned\""));
    assert!(stdout.contains("¶ \"digest\""));
    assert!(stdout.lines().any(|line| line.contains("log-format=2")));
    assert!(!stdout.contains(" ↓ "));
    assert!(!stdout.contains("adapter detail"));

    let file = fs::read_to_string(file).expect("log file");
    let lines = records(&file);
    assert_eq!(lines.len(), file.lines().count());
    let default = lines
        .iter()
        .find(|line| line["name"] == "default output")
        .expect("default event");
    assert!(default.get("instance").is_none());
    assert!(default.get("plugin").is_none());

    for seed in [1, 2] {
        let instance = InstanceId::from_seed(seed).to_string();
        let instance_lines: Vec<_> = lines
            .iter()
            .filter(|line| line["instance"] == instance)
            .collect();
        assert_eq!(instance_lines[0]["name"], "run");
        assert_eq!(instance_lines[1]["name"], "roster");
        for name in ["ProbeCommand", "adapter detail"] {
            let line = instance_lines
                .iter()
                .find(|line| line["name"] == name)
                .expect(name);
            assert_eq!(line["level"], "debug");
        }
        for name in ["executing", "spawned"] {
            let line = instance_lines
                .iter()
                .find(|line| line["name"] == name)
                .expect(name);
            assert_eq!(line["plugin"], "0:probe");
            assert_eq!(line["msg"]["marker"], seed);
            assert!(
                line["msg"]["detail"]
                    .as_str()
                    .expect("digest")
                    .starts_with("sha:")
            );
        }
        let reports: Vec<_> = instance_lines
            .iter()
            .filter(|line| line["name"] == "digest")
            .collect();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0]["msg"]["value"], "repeated value for digestion");
        assert_eq!(reports[0]["plugin"], "0:probe");
    }
}

#[test]
fn nested_events_respect_both_output_levels() {
    let temp = tempfile::tempdir().expect("test directory");
    let config = temp.path().join("log.toml");
    let file = temp.path().join("log.jsonl");
    fs::write(
        &config,
        format!("[log]\nlevel = 'error'\nfile = '{}'\n", file.display()),
    )
    .expect("write config");
    let output = run_child(&config, false, None);
    let stdout = String::from_utf8(output.stdout).expect("stdout");
    let file = fs::read_to_string(file).expect("log file");
    let lines = records(&file);
    assert!(!lines.iter().any(|line| line["name"] == "developer detail"));
    for name in ["nested debug event", "outer debug event"] {
        assert!(!stdout.contains(name));
        assert!(
            lines
                .iter()
                .any(|line| line["name"] == name && line["level"] == "debug")
        );
    }
}

#[test]
fn rust_log_does_not_override_configured_levels() {
    let temp = tempfile::tempdir().expect("test directory");
    let config = temp.path().join("log.toml");
    fs::write(&config, "[log]\nstdout = 'json'\nlevel = 'warn'\n").expect("config");
    let output = run_child(&config, false, Some("trace"));
    let stdout = String::from_utf8(output.stdout).expect("stdout");
    let lines = records(&stdout);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["level"], "warn");
    let message = lines[0]["name"].as_str().expect("warning");
    for term in ["RUST_LOG", "[log] level", "file-level"] {
        assert!(message.contains(term));
    }
}

#[test]
fn rust_log_warning_is_visible_when_stdout_only_admits_errors() {
    let temp = tempfile::tempdir().expect("test directory");
    let config = temp.path().join("log.toml");
    fs::write(&config, "[log]\nlevel = 'error'\n").expect("config");
    let output = run_child(&config, false, Some(""));
    let stdout = String::from_utf8(output.stdout).expect("stdout");
    let stderr = String::from_utf8(output.stderr).expect("stderr");
    assert!(!stdout.contains("RUST_LOG"));
    assert_eq!(
        stderr
            .lines()
            .filter(|line| line.contains("RUST_LOG"))
            .collect::<Vec<_>>(),
        ["WARN RUST_LOG is ignored. Set [log] level and file-level."]
    );
}

#[test]
fn stdout_json_can_be_set_in_config_or_by_cli() {
    let temp = tempfile::tempdir().expect("test directory");
    let config = temp.path().join("app.toml");
    for (contents, flag) in [("[log]\nstdout = 'json'\n", false), ("[log]\n", true)] {
        fs::write(&config, contents).expect("write config");
        let output = run_child(&config, flag, None);
        let stdout = String::from_utf8(output.stdout).expect("stdout");
        let lines = records(&stdout);
        assert!(lines.iter().any(|line| line["name"] == "default output"));
        assert!(
            lines
                .iter()
                .any(|line| line["name"] == "spawned" && line["plugin"] == "0:probe")
        );
        assert!(lines.iter().all(|line| line["level"] == "info"));
    }
}

#[test]
fn unknown_config_and_unopenable_files_return_errors() {
    let temp = tempfile::tempdir().expect("test directory");
    let config = temp.path().join("app.toml");
    for line in [
        "unknown = true",
        "stdout = 'xml'",
        "digest-over = -1",
        "file-level = 'invalid'",
    ] {
        fs::write(&config, format!("[log]\n{line}\n")).expect("write config");
        assert!(
            TypedLoader::<Tokio, _>::new(plugin_as::<Log>("log"))
                .expect("register log")
                .load(Some(&config))
                .is_err(),
            "{line}"
        );
    }
    let bad = LogConfig {
        file: Some(temp.path().display().to_string()),
        ..LogConfig::default()
    };
    assert!(matches!(install(&bad), Err(InstallError::File(_))));
    assert_eq!(LogConfig::default().stdout, Format::Text);
    assert_eq!(LogConfig::default().file_format, Format::Json);
}

mod interest {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;

    use ganzir_log::{LogConfig, LogLevel, LogLevels};
    use ganzir_log_tokio::install;
    use tracing_core::callsite::{Callsite, register};
    use tracing_core::{Interest, Metadata};

    use super::{checked_output, child_command};

    static CALLSITE: Registering = Registering {
        admitted: AtomicBool::new(false),
        pause: OnceLock::new(),
        first: AtomicBool::new(true),
    };

    static META: Metadata<'static> = tracing::metadata! {
        name: "racing registration",
        target: "log_test",
        level: tracing::Level::DEBUG,
        fields: &[],
        callsite: &CALLSITE,
        kind: tracing::metadata::Kind::EVENT,
    };

    struct Registering {
        admitted: AtomicBool,
        pause: OnceLock<(Sender<()>, Mutex<Receiver<()>>)>,
        first: AtomicBool,
    }

    impl Callsite for Registering {
        fn set_interest(&self, interest: Interest) {
            if self.first.swap(false, SeqCst) {
                let (sampled, resume) = self.pause.get().expect("registration controls");
                sampled.send(()).expect("announce cached interest");
                resume
                    .lock()
                    .expect("resume lock")
                    .recv_timeout(Duration::from_secs(5))
                    .expect("resume registration");
            }
            self.admitted.store(!interest.is_never(), SeqCst);
        }

        fn metadata(&self) -> &Metadata<'_> {
            &META
        }
    }

    #[test]
    fn registration_child() {
        if std::env::var_os("FACTORY_TEST_LOG_REGISTRATION").is_none() {
            return;
        }
        let logging = install(&LogConfig::default()).expect("install");
        let levels = logging.levels();
        let (sampled, waiting) = channel();
        let (resume, paused) = channel();
        CALLSITE
            .pause
            .set((sampled, Mutex::new(paused)))
            .expect("set controls");
        let registration = std::thread::spawn(|| register(&CALLSITE));
        waiting
            .recv_timeout(Duration::from_secs(5))
            .expect("registration sampled the old level");

        levels.set(LogLevels {
            level: LogLevel::Debug,
            ..LogLevels::default()
        });
        assert!(CALLSITE.admitted.load(SeqCst));
        resume.send(()).expect("resume registration");
        registration.join().expect("register callsite");
        assert!(
            CALLSITE.admitted.load(SeqCst),
            "registration restored stale disabled interest"
        );

        levels.set(LogLevels::default());
        assert!(
            !CALLSITE.admitted.load(SeqCst),
            "lowering levels did not cache a skip"
        );
    }

    #[test]
    fn first_registration_can_overlap_a_live_change() {
        checked_output(
            child_command("interest::registration_child", None)
                .env("FACTORY_TEST_LOG_REGISTRATION", "1"),
        );
    }
}
