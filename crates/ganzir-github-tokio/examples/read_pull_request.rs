//! Read one pull request with a GitHub App's installation token.
//!
//! Run with `cargo run -p ganzir-github-tokio --example read_pull_request -- APP_ID INSTALLATION_ID KEY_PEM OWNER REPO NUMBER`.
//! Set `GITHUB_API_URL` to select a GitHub Enterprise API.

use std::{borrow::Cow, cell::RefCell, convert::Infallible, error::Error, rc::Rc, sync::Arc};

use ganzir::{
    Answer, App, Logic, LogicDefinition, Out, RequestId, ShutdownRequested, Started, Wiring,
};
use ganzir_config::Secret;
use ganzir_github::{Access, Github, Login, Repository, Request, Response, Settings};
use ganzir_github_app::{
    AppAuth, AppKey, CONNECT_TIMEOUT, GithubApp, Installation, READ_TIMEOUT, system_clock,
};
use ganzir_github_pull_requests::ReadPullRequest;
use ganzir_github_tokio::GithubLogins;
use ganzir_http_client::{
    Outcome as HttpOutcome, Request as HttpRequest, Response as HttpResponse,
};
use ganzir_http_client_tokio::{Reqwest, reqwest};
use ganzir_run::{InstanceId, NoWitness};
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested};

ganzir_macros::messages! {
    enum Messages {
        ReadPullRequest(Request<ReadPullRequest>),
        PullRequestRead(Response<ReadPullRequest>),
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
/// GitHub decides how large a page is. An answer over this limit fails as
/// `Failure::TooLarge`.
const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;

struct Read {
    request: Request<ReadPullRequest>,
    result: Rc<RefCell<Option<Result<(), String>>>>,
}

impl LogicDefinition for Read {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "read-pull-request".into()
    }
}

impl Logic<Messages> for Read {
    fn wire(w: &mut Wiring<Self, Messages>) {
        w.on(
            |this: &mut Self, _: &Started, out: &mut Out<Messages, Self>| {
                let _ = out.request(this.request.clone());
            },
        )
        .on(
            |this: &mut Self,
             answer: Answer<'_, Request<ReadPullRequest>>,
             _: RequestId<Request<ReadPullRequest>>,
             out: &mut Out<Messages, Self>| {
                let result = match answer {
                    Answer::Response(Response(Ok(pull))) => {
                        println!("#{} {}", pull.number, pull.title);
                        Ok(())
                    }
                    answer => Err(format!("{answer:?}")),
                };
                this.result.replace(Some(result));
                out.send(ShutdownRequested);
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
    // One client for the App's own requests and for the HTTP plugin.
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
    let logins = GithubLogins::new(tokens, &base_url)?;
    let http = ganzir_http_client_tokio::plugin(client, logins, http_settings);
    let request = Access::full().request(ReadPullRequest {
        repo: Repository { owner, name },
        number: number.parse()?,
    })?;
    let result = Rc::default();
    let app = App::builder()
        .add_plugin(http)
        .add_plugin(ganzir_time::plugin(ganzir_time_tokio::TokioTime::default()))
        .add_plugin(Github::<ReadPullRequest>::new(Settings::new(
            base_url,
            "pull-request-example",
        )))
        .add_plugin(Read {
            request,
            result: Rc::clone(&result),
        })
        .build()
        .map_err(|report| format!("{report:?}"))?;

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let _ = ganzir_tokio::run(
        ganzir_tokio::MultiThread::try_from(runtime)?,
        app,
        Default::default(),
        &(),
        InstanceId::from_seed(0),
        &mut NoWitness,
    );

    result.take().ok_or("no pull request Response received")??;
    Ok(())
}
