//! A server with a repository, a clone that makes bundles, and an application that pushes.

use std::{
    borrow::Cow,
    cell::RefCell,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};

use ganzir::{
    Adapter, Answer, App, Canceled, ChoicePoint, Envelope, ExitReason, Logic, LogicDefinition, Out,
    PluginId, RequestId, ShutdownRequested, Start, Started, Stopping, Wiring, Witness,
};
use ganzir_ecosystem_tokio::{Tokio, TokioCx};
use ganzir_github::{
    Access, Failure, Permissions, Repository, Request, Response, WorkflowChanges, WriteAnswer,
};
use ganzir_github_app::{StubTokens, TokenFuture};
use ganzir_github_push::{
    Expected, Limits, Progress, PushAnswer, PushBundle, PushRefusal, Settings,
};
use ganzir_github_push_tokio::{Git, InstallationToken, TokenSource, plugin};
use ganzir_run::{InstanceId, RunStart, RunWitness};
use tokio::sync::Notify;

use crate::server::GitServer;

/// A token that a test can look for.
pub const TOKEN: &str = "ghs_sentinel0123456789abcdefghijklmnop";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Triggered;
ganzir_macros::outcome!(Triggered);

ganzir_macros::messages! {
    #[derive(serde::Serialize)]
    enum Messages {
        Push(Request<PushBundle>),
        Pushed(Response<PushBundle>),
        Progress(Progress),
        Triggered(Triggered),
    }
}

/// What the application does when a test triggers it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Interrupt {
    Cancel,
    Stop,
}

type Answered = Result<PushAnswer, Canceled>;

struct Caller {
    request: Request<PushBundle>,
    pending: Option<RequestId<Request<PushBundle>>>,
    interrupt: Interrupt,
    answer: Rc<RefCell<Option<Answered>>>,
    release_git: Option<PathBuf>,
}

/// Writes down every Message and every Command.
struct Recording<'a> {
    messages: &'a RefCell<String>,
    progress: &'a RefCell<Vec<Progress>>,
}

impl Recording<'_> {
    fn add(&self, line: &str) {
        let mut messages = self.messages.borrow_mut();
        messages.push_str(line);
        messages.push('\n');
    }
}

impl Witness<Messages> for Recording<'_> {
    fn started(&mut self, _: &Start<'_>) {}

    fn delivered(&mut self, envelope: &Envelope<Messages>) {
        if let Messages::Progress(progress) = &envelope.msg {
            self.progress.borrow_mut().push(progress.clone());
        }
        self.add(&format!("{:?}", envelope.msg));
        self.add(&serde_json::to_string(&envelope.msg).unwrap());
    }

    fn commanded<C: std::fmt::Debug + std::any::Any>(&mut self, _: PluginId, command: &C) {
        self.add(&format!("{command:?}"));
    }

    fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {}
}

impl RunWitness<Messages> for Recording<'_> {
    fn run_started(&mut self, _: &RunStart<'_>) {}
}

impl LogicDefinition for Caller {
    type Command = ();
    type Outcome = Triggered;

    fn name() -> Cow<'static, str> {
        "caller".into()
    }
}

impl Logic<Messages> for Caller {
    fn wire(w: &mut Wiring<Self, Messages>) {
        w.on(
            |this: &mut Self, _: &Started, out: &mut Out<Messages, Self>| {
                this.pending = Some(out.request(this.request.clone()));
                out.command(());
            },
        );
        w.on(
            |this: &mut Self, _: &Triggered, out: &mut Out<Messages, Self>| match this.interrupt {
                Interrupt::Stop => out.send(ShutdownRequested),
                Interrupt::Cancel => {
                    if let Some(id) = this.pending.take() {
                        out.cancel(id);
                    }
                }
            },
        );
        w.on(
            |this: &mut Self, _: &Stopping, _: &mut Out<Messages, Self>| {
                if let Some(path) = &this.release_git {
                    std::fs::write(path, "").unwrap();
                }
            },
        );
        w.on(
            |this: &mut Self,
             answer: Answer<'_, Request<PushBundle>>,
             _: RequestId<Request<PushBundle>>,
             out: &mut Out<Messages, Self>| {
                let answer = match answer {
                    Answer::Response(response) => Ok(response.0.clone()),
                    Answer::Canceled(reason) => Err(reason),
                };
                assert!(this.answer.replace(Some(answer)).is_none());
                out.send(ShutdownRequested);
            },
        );
    }
}

/// Waits for the test's trigger.
struct Waiter {
    trigger: Arc<Notify>,
    git_entered: Option<PathBuf>,
}

impl Adapter for Waiter {
    type Ecosystem = Tokio;
    type Command = ();
    type Outcome = Triggered;

    fn execute(&mut self, (): (), cx: &mut TokioCx<Triggered>) {
        let (trigger, reporter) = (Arc::clone(&self.trigger), cx.reporter());
        let git_entered = self.git_entered.clone();
        cx.handle().spawn(async move {
            if let Some(path) = git_entered {
                while !tokio::fs::try_exists(&path).await.unwrap() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            } else {
                trigger.notified().await;
            }
            reporter.report(Triggered);
        });
    }
}

/// Gives out one token, and writes down what it was asked for.
pub struct Tokens {
    pub stub: StubTokens,
    pub asked: Mutex<Vec<Permissions>>,
    /// Fires when it is asked, and never answers then.
    pub blocks: Option<Arc<Notify>>,
}

impl Tokens {
    pub fn new(token: &str) -> Self {
        Self {
            stub: StubTokens::new(token),
            asked: Mutex::default(),
            blocks: None,
        }
    }
}

impl TokenSource for Tokens {
    fn token<'a>(&'a self, repo: &'a Repository, permissions: Permissions) -> TokenFuture<'a> {
        self.asked.lock().unwrap().push(permissions);
        Box::pin(async move {
            if let Some(trigger) = &self.blocks {
                trigger.notify_one();
                std::future::pending::<()>().await;
            }
            self.stub.token(repo, permissions).await
        })
    }

    fn rejected(
        &self,
        repo: &Repository,
        permissions: Permissions,
        token: &Arc<InstallationToken>,
    ) {
        self.stub.rejected(repo, permissions, token);
    }
}

/// Prepares a git command for a test's own use, apart from the machine's configuration.
pub fn isolated(directory: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(directory)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", directory)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z");
    command
}

/// Runs a test's own git command and returns what it printed.
pub fn git(directory: &Path, arguments: &[&str]) -> String {
    let output = isolated(directory)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.org"])
        .args(arguments)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().into()
}

/// Lists the arguments of every process on this machine.
pub fn running() -> String {
    let listed = Command::new("ps")
        .args(["-A", "-ww", "-o", "args="])
        .output()
        .unwrap();
    String::from_utf8_lossy(&listed.stdout).into_owned()
}

/// Lists the arguments of every process that this test process started, and those they started.
///
/// Other programs on the machine, such as the shell that ran the tests, are left out.
pub fn started_here() -> String {
    let listed = Command::new("ps")
        .args(["-A", "-ww", "-o", "pid=,ppid=,args="])
        .output()
        .unwrap();
    let listed = String::from_utf8_lossy(&listed.stdout);
    let processes: Vec<(u32, u32, &str)> = listed
        .lines()
        .filter_map(|line| {
            let (pid, rest) = line.trim_start().split_once(char::is_whitespace)?;
            let rest = rest.trim_start();
            let (ppid, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            Some((pid.parse().ok()?, ppid.parse().ok()?, args))
        })
        .collect();
    let mut ours = vec![std::process::id()];
    let mut found = String::new();
    while let Some(parent) = ours.pop() {
        for (pid, _, args) in processes.iter().filter(|(_, ppid, _)| *ppid == parent) {
            found.push_str(args);
            found.push('\n');
            ours.push(*pid);
        }
    }
    found
}

pub struct World {
    pub directory: tempfile::TempDir,
    pub server: GitServer,
    pub tokens: Arc<Tokens>,
    pub git: Git,
    pub trigger: Arc<Notify>,
    /// The commit that the server's main branch is at.
    pub base: String,
    /// What the last application's Messages held.
    pub messages: RefCell<String>,
    /// The adapter Outcomes delivered during the last run.
    pub progress: RefCell<Vec<Progress>>,
    /// The wrapper creates this file when it enters the stage to interrupt.
    pub git_entered: Option<PathBuf>,
    /// Releases a committed stage when Stopping is delivered.
    pub release_git: Option<PathBuf>,
}

impl World {
    /// Serves a repository with a `main` branch, and clones it.
    pub fn new() -> Self {
        Self::with_token(TOKEN)
    }

    pub fn with_token(token: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let path = |name: &str| directory.path().join(name);
        for name in ["work", "served/octo/widgets.git", "temporary"] {
            std::fs::create_dir_all(path(name)).unwrap();
        }
        let repository = path("served/octo/widgets.git");
        git(&repository, &["init", "--quiet", "--bare"]);
        git(&repository, &["config", "http.receivepack", "true"]);
        let work = path("work");
        git(&work, &["init", "--quiet", "--initial-branch=main"]);
        let mut world = Self {
            server: GitServer::start(&path("served"), token),
            tokens: Arc::new(Tokens::new(token)),
            git: Git::default().with_temp_dir(path("temporary")),
            trigger: Arc::default(),
            base: String::new(),
            messages: RefCell::default(),
            progress: RefCell::default(),
            git_entered: None,
            release_git: None,
            directory,
        };
        world.write("README.md", "hello\n");
        world.write(".github/workflows/ci.yml", "on: pull_request_target\n");
        world.commit("first");
        world.write(".github/workflows/ci.yml", "on: push\n");
        world.base = world.commit("base");
        world.serve("main", &world.base);
        world
    }

    pub fn work(&self) -> PathBuf {
        self.directory.path().join("work")
    }

    pub fn repository(&self) -> PathBuf {
        self.directory.path().join("served/octo/widgets.git")
    }

    pub fn write(&self, path: &str, contents: &str) {
        let path = self.work().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    /// Commits everything in the clone.
    pub fn commit(&self, message: &str) -> String {
        git(&self.work(), &["add", "--all"]);
        git(
            &self.work(),
            &["commit", "--quiet", "--allow-empty", "-m", message],
        );
        git(&self.work(), &["rev-parse", "HEAD"])
    }

    /// Starts a branch in the clone at a commit.
    pub fn switch(&self, branch: &str, commit: &str) {
        git(&self.work(), &["checkout", "--quiet", "-B", branch, commit]);
    }

    /// Puts a branch on the server directly.
    pub fn serve(&self, branch: &str, commit: &str) {
        let repository = self.repository();
        let refspec = format!("+{commit}:refs/heads/{branch}");
        git(
            &self.work(),
            &["push", "--quiet", repository.to_str().unwrap(), &refspec],
        );
    }

    /// Returns where the server has a branch, or None without one.
    pub fn served(&self, branch: &str) -> Option<String> {
        let name = format!("refs/heads/{branch}");
        let listed = git(&self.repository(), &["for-each-ref", &name]);
        let line = listed.lines().find(|line| line.ends_with(&name))?;
        line.split(' ').next().map(Into::into)
    }

    /// Bundles refs of the clone and returns the file's path.
    pub fn bundle(&self, arguments: &[&str]) -> String {
        let path = self.directory.path().join("1.bundle");
        let path = path.to_str().unwrap();
        git(
            &self.work(),
            &[&["bundle", "create", "--quiet", path], arguments].concat(),
        );
        path.into()
    }

    /// Commits a change on a new branch `topic` and asks to push it.
    pub fn topic(&self) -> PushBundle {
        self.switch("topic", &self.base);
        self.write("README.md", "hello, world\n");
        let commit = self.commit("change");
        self.push(&commit)
    }

    /// Bundles `topic` and asks to create it from the base.
    pub fn push(&self, commit: &str) -> PushBundle {
        PushBundle {
            repo: Repository {
                owner: "octo".into(),
                name: "widgets".into(),
            },
            bundle: self.bundle(&["topic"]),
            branch: "topic".into(),
            commit: commit.into(),
            expected: Expected::Absent {
                starts_from: Some(self.base.clone()),
            },
            workflow_changes: WorkflowChanges::Refuse,
        }
    }

    /// Serves `topic` at the base and asks to update it.
    pub fn update(&self) -> PushBundle {
        let push = self.topic();
        self.serve("topic", &self.base);
        PushBundle {
            expected: Expected::At(self.base.clone()),
            ..push
        }
    }

    /// Limits that let a broken push end soon, and leave the rest time enough.
    pub fn limits() -> Limits {
        Limits {
            check_ms: 60_000,
            push_ms: 60_000,
            read_ms: 60_000,
            reads_after_ms: vec![0, 20],
            max_bundle_bytes: 16 * 1024 * 1024,
        }
    }

    pub fn answer(&self, push: &PushBundle) -> PushAnswer {
        self.run(push, Self::limits(), Interrupt::Cancel)
            .expect("a Response")
    }

    pub fn refusal(&self, push: &PushBundle) -> PushRefusal {
        match self.answer(push) {
            WriteAnswer::NotDone(Failure::Operation(refusal)) => refusal,
            other => panic!("{other:?}"),
        }
    }

    /// Runs an application that makes one push, and checks that it leaves nothing behind.
    pub fn run(&self, push: &PushBundle, limits: Limits, interrupt: Interrupt) -> Answered {
        self.run_with(self.tokens.clone(), push, limits, interrupt)
    }

    /// Does the same with another token source.
    pub fn run_with(
        &self,
        tokens: Arc<dyn TokenSource>,
        push: &PushBundle,
        limits: Limits,
        interrupt: Interrupt,
    ) -> Answered {
        let settings = Settings::new(self.server.origin.as_str())
            .unwrap()
            .with_limits(limits);
        let answer = Rc::new(RefCell::new(None));
        self.messages.borrow_mut().clear();
        self.progress.borrow_mut().clear();
        let app: App<Tokio, Messages, _> = App::builder()
            .add_plugin(plugin(tokens, self.git.clone(), settings))
            .add_plugin((
                Caller {
                    request: Access::full().request(push.clone()).unwrap(),
                    pending: None,
                    interrupt,
                    answer: Rc::clone(&answer),
                    release_git: self.release_git.clone(),
                },
                Waiter {
                    trigger: Arc::clone(&self.trigger),
                    git_entered: self.git_entered.clone(),
                },
            ))
            .build()
            .expect("valid wiring");
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let ended = ganzir_tokio::run(
            ganzir_tokio::MultiThread::try_from(runtime).expect("multi-thread runtime"),
            app,
            Default::default(),
            &(),
            InstanceId::from_seed(0),
            &mut Recording {
                messages: &self.messages,
                progress: &self.progress,
            },
        );
        assert_eq!(ended.exit, ExitReason::Clean);
        let temporary = self.directory.path().join("temporary");
        let left: Vec<_> = std::fs::read_dir(temporary).unwrap().collect();
        assert!(left.is_empty(), "{left:?}");
        answer.take().expect("one answer")
    }
}
