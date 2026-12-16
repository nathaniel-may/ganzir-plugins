//! Push a new branch from a bundle with a GitHub App's installation token.
//!
//! Make a bundle of a branch with `git bundle create fix.bundle fix`. Then run
//! `cargo run -p ganzir-github-push-tokio --example push_bundle -- APP_ID INSTALLATION_ID KEY_PEM OWNER REPO BUNDLE BRANCH COMMIT STARTS_FROM`,
//! with the bundle's absolute path and full commit IDs.

use std::{borrow::Cow, cell::RefCell, convert::Infallible, error::Error, rc::Rc, sync::Arc};

use ganzir::{
    Answer, App, Logic, LogicDefinition, Out, RequestId, ShutdownRequested, Started, Wiring,
};
use ganzir_config::Secret;
use ganzir_github::{
    Access, Repositories, Repository, Request, Response, WorkflowChanges, WriteAnswer,
};
use ganzir_github_app::{
    AppAuth, AppKey, CONNECT_TIMEOUT, GithubApp, Installation, READ_TIMEOUT, system_clock,
};
use ganzir_github_push::{Expected, Progress, PushBundle, Settings};
use ganzir_github_push_tokio::{Git, plugin};
use ganzir_http_client_tokio::{Reqwest, reqwest};
use ganzir_run::{InstanceId, NoWitness};

ganzir_macros::messages! {
    enum Messages {
        PushBundle(Request<PushBundle>),
        BundlePushed(Response<PushBundle>),
        PushProgress(Progress),
    }
}

struct Publish {
    request: Request<PushBundle>,
    result: Rc<RefCell<Option<Result<(), String>>>>,
}

impl LogicDefinition for Publish {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "publish".into()
    }
}

impl Logic<Messages> for Publish {
    fn wire(w: &mut Wiring<Self, Messages>) {
        w.on(
            |this: &mut Self, _: &Started, out: &mut Out<Messages, Self>| {
                let _ = out.request(this.request.clone());
            },
        )
        .on(
            |this: &mut Self,
             answer: Answer<'_, Request<PushBundle>>,
             _: RequestId<Request<PushBundle>>,
             out: &mut Out<Messages, Self>| {
                let result = match answer {
                    Answer::Response(Response(WriteAnswer::Done(()))) => Ok(()),
                    Answer::Response(Response(WriteAnswer::Unknown)) => {
                        Err("GitHub's reply was lost. Run this again to find out.".into())
                    }
                    answer => Err(format!("not pushed: {answer:?}")),
                };
                this.result.replace(Some(result));
                out.send(ShutdownRequested);
            },
        );
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let [
        app_id,
        installation_id,
        key_path,
        owner,
        name,
        bundle,
        branch,
        commit,
        starts_from,
    ] = std::env::args()
        .skip(1)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(
            |_| "supply APP_ID INSTALLATION_ID KEY_PEM OWNER REPO BUNDLE BRANCH COMMIT STARTS_FROM",
        )?;
    let key = AppKey::from_pem(Secret::new(std::fs::read_to_string(key_path)?))?;
    let auth = AppAuth::new(
        key,
        app_id.parse()?,
        Reqwest::new(
            reqwest::Client::builder()
                .connect_timeout(CONNECT_TIMEOUT)
                .read_timeout(READ_TIMEOUT),
        )?,
        "https://api.github.com",
        system_clock(),
    );
    let tokens = Arc::new(GithubApp::new(
        auth,
        Installation {
            id: installation_id.parse()?,
            account: owner.clone(),
        },
    ));

    let repo = Repository { owner, name };
    let access = Access::full()
        .limited(Repositories::Only(vec![repo.clone()]))
        .allow::<PushBundle>()?
        .build();
    let request = access.request(PushBundle {
        repo,
        bundle,
        branch,
        commit,
        expected: Expected::Absent {
            starts_from: Some(starts_from),
        },
        workflow_changes: WorkflowChanges::Refuse,
    })?;
    let result = Rc::default();
    let app = App::builder()
        .add_plugin(plugin(
            tokens,
            Git::default(),
            Settings::new("https://github.com")?,
        ))
        .add_plugin(Publish {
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

    result.take().ok_or("no Response received")??;
    println!("pushed");
    Ok(())
}
