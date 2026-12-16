# Read, wait and merge

This application waits up to ten minutes for the checks on a pull request's
head before requesting a squash merge. It requires the `company/ci` commit
status and refuses workflow file changes. Decide who may approve a merge
before your application issues the Request.

Register and install the App using the setup guide in the GitHub App crate
(`cargo doc --open -p ganzir-github-app`). This example requires Actions,
Checks, Commit statuses, and Pull requests at read level, and Contents at
write level. GitHub also grants Metadata read.

Save the example as `src/main.rs`. Use the plugin versions from this
workspace. In a separate project, add the dependencies matching the imports
below, including `ganzir-time-tokio` and `ganzir-tokio`. Enable Tokio's
`rt`, `net` and `time` features. Run
`cargo run -- APP_ID INSTALLATION_ID KEY_PEM OWNER REPO NUMBER` on a pull
request you intend to merge. Set `GITHUB_API_URL` for GitHub Enterprise and
replace `company/ci` with your CI's status context.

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

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    ganzir_tokio::run(
        ganzir_tokio::MultiThread::try_from(runtime)?,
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
