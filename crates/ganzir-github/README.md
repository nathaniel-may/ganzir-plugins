# GitHub plugins

These Ganzir plugins read and change pull requests on GitHub and push
branches from git bundles. Your application decides who can ask for a
change, which checks must pass, and whether a merge or push may change
workflow files. Each Request gets a token for one repository and its
selected permissions. A check wait only passes with a complete read of
the head it was asked to check. A write tells you whether the change is
known to have landed, was refused, or is still uncertain.

## Read, wait and merge

Read a pull request, wait for the checks your application requires, and merge
the exact head whose checks passed. In this example, the application waits up
to ten minutes. It requires the `company/ci` commit status to succeed as well
as the default checks rule. It requests a squash merge and refuses changed
workflow files.

Set up and install a GitHub App as described in the
[GitHub App setup guide](../ganzir-github-app/README.md#set-up-github-first). Give
its installation access to the repository. For this example the App needs
Actions, Checks, Commit statuses and Pull requests at read, and Contents at
write. GitHub includes Metadata read. Each Request gets a token for its
repository and its own permissions.

```rust,no_run
use std::{
    borrow::Cow, cell::RefCell, convert::Infallible, error::Error, num::NonZeroU64, rc::Rc,
    sync::Arc,
};

use ganzir::{
    Answer, App, Logic, LogicDefinition, Out, RequestId, ShutdownRequested, Started, Wiring,
};
use ganzir_config::Secret;
use ganzir_run::{InstanceId, NoWitness};
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested};
use ganzir_github::{
    Access, Github, Login, Repositories, Repository, Request, Response, Settings, WriteAnswer,
};
use ganzir_github_app::{
    AppAuth, AppKey, CONNECT_TIMEOUT, GithubApp, Installation, READ_TIMEOUT, system_clock,
};
use ganzir_github_pull_requests::{
    AllChecksPass, CheckPoster, CheckReadsFailing, CheckReadsRecovered, ChecksAwaited,
    ChecksConcluded, Conclusion, MergeMethod, MergePullRequest, ReadChecks, ReadPullRequest,
    RequiredCheck, WaitForChecks, WorkflowChanges,
};
use ganzir_github_tokio::GithubLogins;
use ganzir_http_client::{Outcome as HttpOutcome, Request as HttpRequest, Response as HttpResponse};
use ganzir_http_client_tokio::{Reqwest, reqwest};

ganzir_macros::messages! {
    enum Messages {
        ReadPullRequest(Request<ReadPullRequest>),
        PullRequestRead(Response<ReadPullRequest>),
        ReadChecks(Request<ReadChecks>),
        ChecksRead(Response<ReadChecks>),
        ChecksAwaited(ChecksAwaited<AllChecksPass>),
        ChecksConcluded(ChecksConcluded<AllChecksPass>),
        CheckReadsFailing(CheckReadsFailing<AllChecksPass>),
        CheckReadsRecovered(CheckReadsRecovered<AllChecksPass>),
        MergePullRequest(Request<MergePullRequest>),
        PullRequestMerged(Response<MergePullRequest>),
        HttpRequest(HttpRequest<Login>),
        HttpResponse(HttpResponse<Login>),
        HttpOutcome(HttpOutcome<Login>),
        TimerRequested(TimerRequested),
        TimerFired(TimerFired),
        TimeIs(TimeIs),
        TimeOutcome(TimeOutcome),
    }
}

/// Fits a page of 100 changed files with their diffs.
///
/// The HTTP adapter uses this default for GitHub operation calls, which leave
/// the body limit unset. A read over the limit fails as `Failure::TooLarge`.
const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;

struct MergeWhenReady {
    read: Request<ReadPullRequest>,
    access: Access,
    result: Rc<RefCell<Option<Result<(), String>>>>,
}

impl MergeWhenReady {
    fn finish(&self, result: Result<(), String>, out: &mut Out<Messages, Self>) {
        self.result.replace(Some(result));
        out.send(ShutdownRequested);
    }
}

impl LogicDefinition for MergeWhenReady {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "merge-when-ready".into()
    }
}

impl Logic<Messages> for MergeWhenReady {
    fn wire(w: &mut Wiring<Self, Messages>) {
        w.on(
            |this: &mut Self, _: &Started, out: &mut Out<Messages, Self>| {
                let _ = out.request(this.read.clone());
            },
        )
        .on(
            |this: &mut Self,
             answer: Answer<'_, Request<ReadPullRequest>>,
             _: RequestId<Request<ReadPullRequest>>,
             out: &mut Out<Messages, Self>| {
                match answer {
                    Answer::Response(Response(Ok(pull))) => {
                        let repo = this.read.operation().repo.clone();
                        let wait =
                            ChecksAwaited::<AllChecksPass>::new(repo, pull.number, &pull.head.sha)
                                .with_limit_ms(600_000);
                        let _ = out.request(wait);
                    }
                    other => {
                        this.finish(Err(format!("pull request read ended with {other:?}")), out)
                    }
                }
            },
        )
        .on(
            |this: &mut Self,
             answer: Answer<'_, ChecksAwaited<AllChecksPass>>,
             _: RequestId<ChecksAwaited<AllChecksPass>>,
             out: &mut Out<Messages, Self>| {
                match answer {
                    Answer::Response(ChecksConcluded(Conclusion::GoodEnough(checks))) => {
                        let merge = MergePullRequest {
                            repo: checks.repo.clone(),
                            number: checks.pull.number,
                            head_sha: checks.pull.head.sha.clone(),
                            methods: vec![MergeMethod::Squash],
                            commit_title: None,
                            commit_message: None,
                            workflow_changes: WorkflowChanges::Refuse,
                        };
                        match this.access.request(merge) {
                            Ok(request) => {
                                let _ = out.request(request);
                            }
                            Err(error) => this.finish(Err(error.to_string()), out),
                        }
                    }
                    other => this.finish(Err(format!("checks wait ended with {other:?}")), out),
                }
            },
        )
        .on(
            |this: &mut Self,
             answer: Answer<'_, Request<MergePullRequest>>,
             _: RequestId<Request<MergePullRequest>>,
             out: &mut Out<Messages, Self>| {
                let result = match answer {
                    Answer::Response(Response(WriteAnswer::Done(merge))) => {
                        println!("Merged at {}", merge.commit_sha);
                        Ok(())
                    }
                    Answer::Response(Response(WriteAnswer::Unknown)) => {
                        Err("merge outcome unknown; inspect the pull request".into())
                    }
                    other => Err(format!("merge ended with {other:?}")),
                };
                this.finish(result, out);
            },
        );
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let [app_id, installation_id, key_path, owner, name, number] = std::env::args()
        .skip(1)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| "supply APP_ID INSTALLATION_ID KEY_PEM OWNER REPO NUMBER")?;
    let base_url =
        std::env::var("GITHUB_API_URL").unwrap_or_else(|_| "https://api.github.com".into());
    let key = AppKey::from_pem(Secret::new(std::fs::read_to_string(key_path)?))?;
    let client = Arc::new(Reqwest::new(
        reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT),
    )?);
    let auth = AppAuth::new(
        key,
        app_id.parse()?,
        Arc::clone(&client),
        &base_url,
        system_clock(),
    );
    let tokens = Arc::new(GithubApp::new(
        auth,
        Installation {
            id: installation_id.parse()?,
            account: owner.clone(),
        },
    ));

    let http_settings = ganzir_http_client::Settings {
        max_body_bytes: MAX_BODY_BYTES,
        ..ganzir_http_client::Settings::default()
    };
    let http = ganzir_http_client_tokio::plugin(
        client,
        GithubLogins::new(tokens, &base_url)?,
        http_settings,
    );
    let repo = Repository { owner, name };
    let boundary = || Access::full().limited(Repositories::Only(vec![repo.clone()]));
    let reads = boundary().allow::<ReadPullRequest>()?.build();
    let checks = boundary().allow::<ReadChecks>()?.build();
    let merges = boundary().allow::<MergePullRequest>()?.build();
    let read = reads.request(ReadPullRequest {
        repo: repo.clone(),
        number: number.parse()?,
    })?;
    let interval = NonZeroU64::try_from(15_000_u64)?;
    let settings = Settings::new(base_url, "merge-when-ready");
    let result = Rc::default();
    let app = App::builder()
        .add_plugin(http)
        .add_plugin(ganzir_time::plugin(ganzir_time_tokio::TokioTime::default()))
        .add_plugin(Github::<ReadPullRequest>::new(settings.clone()))
        .add_plugin(Github::<ReadChecks>::new(settings.clone()))
        .add_plugin(Github::<MergePullRequest>::new(settings))
        .add_plugin(WaitForChecks::new(
            checks,
            AllChecksPass {
                required: vec![RequiredCheck {
                    name: "company/ci".into(),
                    poster: Some(CheckPoster::App(12345)),
                }],
                ..AllChecksPass::default()
            },
            interval,
        ))
        .add_plugin(MergeWhenReady {
            read,
            access: merges,
            result: Rc::clone(&result),
        })
        .build()
        .map_err(|report| format!("{report:?}"))?;

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    ganzir_tokio::run(
        runtime,
        app,
        Default::default(),
        &(),
        InstanceId::from_seed(0),
        &mut NoWitness,
    );

    result
        .take()
        .ok_or("application ended before the merge outcome was known")??;
    Ok(())
}
```

The merge pins the pull request head and GitHub still enforces repository
rules. Decide who may ask your application to merge and how they approve it
before issuing `MergePullRequest`. If the write outcome is unknown, inspect
the pull request before reporting success.

The example shares one HTTP client between App authentication and the HTTP
plugin. The App reports redirects without following them. Each operation call
sets its HTTP timeout to the smaller of `Timing::call_ms` and the time
remaining for the operation. That timeout overrides the HTTP adapter default,
whether higher or lower. The calls leave their body limit unset, so they use
the example's 32 MiB adapter default.

Save the example as `src/main.rs` and add these Cargo dependencies.

- Use the workspace versions of `ganzir`, `ganzir-config`, `ganzir-macros`,
  `ganzir-run`, `ganzir-time`, `ganzir-time-tokio` and `ganzir-tokio`. In a
  separate project, copy their entries from the [root Cargo.toml](../../Cargo.toml)
  into `[dependencies]`.
- Use `ganzir-github`, `ganzir-github-pull-requests`, `ganzir-github-tokio`, `ganzir-http-client` and
  `ganzir-http-client-tokio` from this repository. In a separate project, point each
  dependency at its crate directory, for example
  `ganzir-github = { path = "../checkout/crates/ganzir-github" }`.
- Add `ganzir-github-app`. In a separate project, use
  `ganzir-github-app = { path = "../checkout/crates/ganzir-github-app" }`.
- Use `ganzir_http_client_tokio::reqwest` for the bundled client's builder.
- Use Tokio 1 with `rt`, `net` and `time`.

Run `cargo run -- APP_ID INSTALLATION_ID KEY_PEM OWNER REPO NUMBER` against a
pull request you want to merge. Set `GITHUB_API_URL` for a GitHub Enterprise
API. Replace `company/ci` with the commit status context your CI integration
reports. See [Judge the checks](#judge-the-checks) if your CI publishes
a check run instead of a commit status.

## Act on a write answer

- `Done(value)` means the plugin has evidence that the requested change
  happened. Use the returned value and move on.
- For an HTTP write, `NotDone(failure)` means no mutation was applied or
  GitHub definitely refused all or part of it. The plugin may already have
  performed preparatory reads. Read the failure details, check which
  changes still need to happen, and fix the cause before asking again.
  For `PushBundle`, see [how to interpret a refusal](#push-a-branch-from-a-bundle).
- `Unknown` means the write may have landed or may still land. Read GitHub
  before sending anything else. For a merge, read the pull request and check
  whether it merged at the expected head. For a comment, inspect the
  conversation. An empty read can mean the first write is still in flight,
  so keep the result unknown if you cannot establish what happened. A second
  comment Request can post a duplicate.

A cancellation before dispatch can end the Request with `Canceled::Stopped`,
outside `WriteAnswer`. If the process dies during a write, read GitHub
when the application starts again. See each operation’s rustdoc for when
it is safe to repeat that Request.

## Give each part just the operations it needs

Build a handle at startup and pass that handle to the part that will make
Requests. This handle can read and comment on one repository. It refuses
merge and approval Requests. Its children can narrow it further.

```rust
use ganzir_github::{Access, AccessError, Repositories, Repository};
use ganzir_github_pull_requests::{Comment, ReadPullRequest};

fn review_handle(repo: Repository) -> Result<Access, AccessError> {
    let handle = Access::full()
        .limited(Repositories::Only(vec![repo]))
        .allow::<ReadPullRequest>()?
        .allow::<Comment>()?
        .build();
    Ok(handle)
}
```

Call `handle.request(operation)` to turn an allowed operation into a
Request. For a check wait, give `WaitForChecks` its own handle allowing
`ReadChecks`. These handles limit Requests made through them. Code that can
create its own full handle or reach a token source can act independently,
so keep the token source with the part of the application you trust.

## Judge the checks

Pass `AllChecksPass` to `WaitForChecks`. It accepts success, skipped and
neutral by default, requires at least one success, and accounts for
superseded workflow runs. The example also requires a successful
`company/ci` check run from GitHub App ID `12345`.

```rust
use ganzir_github_pull_requests::{AllChecksPass, CheckPoster, RequiredCheck};

let rule = AllChecksPass {
    required: vec![RequiredCheck {
        name: "company/ci".into(),
        poster: Some(CheckPoster::App(12345)),
    }],
    ..AllChecksPass::default()
};
```

To find the ID, read the `id` in [Get an app](https://docs.github.com/en/rest/apps/apps#get-an-app)
using the trusted App's slug. For a commit status, use
`CheckPoster::StatusAccount` with the `creator.id` from
[List commit statuses](https://docs.github.com/en/rest/commits/statuses#list-commit-statuses-for-a-reference).
A status from an App's bot uses the bot account ID. The rule compares IDs
because slugs and logins can be renamed and reused. A matching name with
an unknown or different poster leaves the requirement unsatisfied.
`poster: None` requires the name alone.

The wait can report the names and posters it still needs through
`NotPassedYet::Required` or `DidNotPass::Required`, together with any other
reason the checks are still waiting or were refused.
Implement `Rule` for policies beyond the options on `AllChecksPass`.
Return `GoodEnough` when the checks meet your policy, `NotYet` when more time
could help, or `Never` when this wait should end in refusal.

A wait independently checks completeness. If your Rule would accept an
incomplete read, the wait ends with `Conclusion::Incomplete` instead of
`GoodEnough`. A moved head ends the wait, so read the pull request again
and start a new wait on the new head if your application still wants to
merge it. If you call `ReadChecks` directly, call `Checks::incomplete()`
yourself before using the result as approval.

## Choose what happens to workflow files

`MergePullRequest`, `EnableAutoMerge` and `PushBundle` take a
`workflow_changes` field.
The example sets it to `WorkflowChanges::Refuse`. The plugin checks for
workflow changes before writing and leaves Workflows write out of the
token. A merge under Refuse also stops if it cannot read the complete list of
changed files. For a push, a change later reverted within the pushed history still
counts. A new branch needs a trusted starting commit for this comparison.

Use `WorkflowChanges::Allow` when your application has approved changes
under `.github/workflows`. This adds Workflows write to the Request's
permissions. GitHub still applies its branch and repository rules. If you
enable auto-merge, later heads are subject to GitHub's own rules.

## Add an operation

Implement `ganzir_github::Operation` on a type holding the input. Give it distinct
Request and Response names, declare its permission sets, and implement its
steps using `HttpCall` and `HttpAnswer`. If it writes, decide which
read-back evidence is sufficient after a lost answer. Add
`Request<YourOperation>` and `Response<YourOperation>` to your Messages,
install `Github::<YourOperation>::new(settings)`, and allow that type on
the handle that will issue its Requests.

The [compiled custom operation example](src/example.md) implements a
conversation lock and runs it against a simulated server.

## Push a branch from a bundle

Create a full bundle from a branch with its complete history. For example,
`git bundle create fix.bundle fix` includes the local branch `fix` without
excluding any of its ancestors. Use an absolute path to the bundle and full
commit IDs. The [runnable push example](../ganzir-github-push-tokio/examples/push_bundle.rs)
shows how to wire the Tokio adapter and create a branch with
`Expected::Absent { starts_from: Some(...) }`. Use the answer-handling
guidance below when incorporating that example into an application.
Use a starting commit you trust and know is already in the destination
repository. To update an existing branch, use `Expected::At(old_commit)`
with the full remote commit you intend to fast-forward.

The adapter checks the bundle before sending the push. If the answer is
`Unknown`, read the branch. The exact same `PushBundle` can be sent
again with the same branch, expected old state and target commit. If the
branch already equals the target, the plugin answers `Done`. If the branch now
has a different commit from both the target and the expected old commit,
the old expectation protects that update. If someone restored the old
commit or removed a branch that was expected absent, the same push can
apply again. Check that repeating it still fits your application’s policy.
Changing the expectation is a new decision by your application.

If curl resends a small push after an unannounced connection close, the
server can refuse the second copy because the first changed the ref.
The plugin reads the branch and retries failed reads within its limits,
and answers `Unknown` if every read fails. `BranchMoved { now: None }`
means the read failed before any push was sent. When the branch is at
another commit, the plugin fetches it and looks for the target in its
history. Done means the commit was in the branch's history when the
plugin read it. If the history lacks the commit or can't be read, the
plugin reports `BranchMoved { now: Some(..) }`, or `Rejected` if the ref
was restored to its expected old value, even though the first copy may
have landed. Check the ref and available history before treating either
refusal as final or changing the expected old ref.

## List permissions at startup

Every installed operation exposes `Allowable::PERMISSION_SETS`, including
the custom types you install. Print every set to see what Requests can ask
for. Your App needs the highest level of each permission your application can
select, plus access to each repository you use. The startup list also shows
optional sets. For example, it prints the merge set with Workflows write,
but this application always uses Refuse and its App needs no Workflows
write. Each token gets only the set selected by its Request.

```rust
use ganzir_github::Allowable;
use ganzir_github_pull_requests::{MergePullRequest, ReadChecks, ReadPullRequest};

for (operation, sets) in [
    (ReadPullRequest::REQUEST_NAME, ReadPullRequest::PERMISSION_SETS),
    (ReadChecks::REQUEST_NAME, ReadChecks::PERMISSION_SETS),
    (MergePullRequest::REQUEST_NAME, MergePullRequest::PERMISSION_SETS),
] {
    for permissions in sets {
        println!("{operation}: {permissions}");
    }
}
```

## Test without GitHub

Keep your application logic, operation plugins and Rule. Run them on
Ganzir's simulator with the HTTP and time simulation adapters. Script the
HTTP route and body for each expected exchange and assert both the answer
your application receives and the writes the server saw. The
[custom operation example](src/example.md) shows the Message wiring,
the network plan and the simulation run. To exercise a merge policy,
script a moved head or a lost write response and check that your
application sends no second mutation on its own.

For bundle pushes, use the [push simulator](../ganzir-github-push-sim/README.md)
to script the branch state and push outcome. Use the
[Tokio push tests](../ganzir-github-push-tokio/tests/pushes/answers.rs) as a model
when you want to run real git against a local server.

## Choose the crates you need

| Crate | Use it for |
| --- | --- |
| `ganzir-github` | Typed operations, access handles and the shared HTTP operation plugin. |
| [`ganzir-github-pull-requests`](../ganzir-github-pull-requests/README.md) | Pull request operations and the `WaitForChecks` plugin. |
| [`ganzir-github-tokio`](../ganzir-github-tokio/README.md) | GitHub App logins for the Tokio HTTP adapter. |
| [`ganzir-github-sim`](../ganzir-github-sim/README.md) | Simulated HTTP for the same operation logic. |
| [`ganzir-github-push`](../ganzir-github-push/README.md) | Optional branch pushes from git bundles. |
| [`ganzir-github-push-tokio`](../ganzir-github-push-tokio/README.md) | Run bundle pushes with git and GitHub App credentials. |
| [`ganzir-github-push-sim`](../ganzir-github-push-sim/README.md) | Simulate bundle pushes. |
| [`ganzir-github-app`](../ganzir-github-app/README.md) and [`ganzir-github-permissions`](../ganzir-github-permissions/README.md) | Set up scoped tokens and permission declarations. |

Use the [family design basis](docs/design-basis/README.md) for what you can
rely on and the [`ganzir-http-client` rustdoc](../ganzir-http-client/src/lib.rs) for the
HTTP interface.
