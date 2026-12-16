//! Run a typed Request through a Tokio application and collect its terminal Response.

use std::{borrow::Cow, cell::RefCell, convert::Infallible, rc::Rc, sync::Arc};

use ganzir::{
    Answer, App, Contains, Logic, LogicDefinition, Message, Messages as MessageSet, Out, RequestId,
    ShutdownRequested, Started, Wiring,
};
use ganzir_github::{
    Access, Allowable, Github, Login, Operation, Repositories, Request, Response, Settings,
};
use ganzir_github_app::TokenSource;
use ganzir_github_pull_requests::*;
use ganzir_github_push::{Progress, PushBundle};
use ganzir_github_tokio::GithubLogins;
use ganzir_http_client::{
    Outcome as HttpOutcome, Request as HttpRequest, Response as HttpResponse,
};
use ganzir_http_client_tokio::Reqwest;
use ganzir_run::{InstanceId, NoWitness};
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested};

use crate::{Result, operation_runtime};

pub(crate) struct Adapters {
    pub(crate) tokens: Arc<dyn TokenSource>,
    pub(crate) client: Arc<Reqwest>,
    pub(crate) api: String,
}

type ResponseSlot<R> = Rc<RefCell<Option<<R as ganzir::Request>::Response>>>;

struct Once<R: ganzir::Request> {
    request: R,
    response: ResponseSlot<R>,
}

impl<R: ganzir::Request + Clone> Once<R> {
    fn new(request: R) -> (Self, ResponseSlot<R>) {
        let response = Rc::default();
        (
            Self {
                request,
                response: Rc::clone(&response),
            },
            response,
        )
    }
}

impl<R: ganzir::Request> LogicDefinition for Once<R> {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "live-check-request".into()
    }
}

impl<R, M> Logic<M> for Once<R>
where
    R: ganzir::Request + Clone,
    R::Response: Message + Clone,
    M: MessageSet + Contains<R> + Contains<R::Response>,
{
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(|this: &mut Self, _: &Started, out: &mut Out<M, Self>| {
            let _ = out.request(this.request.clone());
        })
        .on(
            |this: &mut Self, answer: Answer<'_, R>, _: RequestId<R>, out: &mut Out<M, Self>| {
                if let Answer::Response(response) = answer {
                    this.response.replace(Some(response.clone()));
                }
                out.send(ShutdownRequested);
            },
        );
    }
}

type OperationCall<O> = (Once<Request<O>>, ResponseSlot<Request<O>>);

impl Adapters {
    fn request<O: Allowable>(&self, operation: O) -> Result<OperationCall<O>> {
        let request = Access::full()
            .limited(Repositories::Only(vec![operation.repository().clone()]))
            .allow::<O>()
            .map_err(|_| "could not allow the operation")?
            .build()
            .request(operation)
            .map_err(|_| "could not form the Request")?;
        Ok(Once::new(request))
    }

    fn http(&self) -> Result<ganzir_http_client_tokio::Plugin<Login, Arc<Reqwest>, GithubLogins>> {
        let logins = GithubLogins::new(Arc::clone(&self.tokens), &self.api)
            .map_err(|_| "could not configure GitHub logins")?;
        let settings = ganzir_http_client::Settings {
            max_body_bytes: 32 * 1024 * 1024,
            ..Default::default()
        };
        Ok(ganzir_http_client_tokio::plugin(
            Arc::clone(&self.client),
            logins,
            settings,
        ))
    }
}

pub(crate) trait LiveOperation: Allowable {
    fn run(self, adapters: &Adapters) -> Result<Response<Self>>;
}

macro_rules! run {
    ($app:expr, $response:expr) => {{
        let _ = ganzir_tokio::run(
            operation_runtime()?,
            $app,
            Default::default(),
            &(),
            InstanceId::from_seed(0),
            &mut NoWitness,
        );
        $response
            .take()
            .ok_or_else(|| "no terminal Response received".into())
    }};
}

macro_rules! operations {
    ($($operation:ident => $response:ident),+ $(,)?) => {
        ganzir_macros::messages! {
            enum Messages {
                $($operation(Request<$operation>), $response(Response<$operation>),)+
                AwaitChecks(ChecksAwaited),
                ChecksConcluded(ChecksConcluded),
                CheckReadsFailing(CheckReadsFailing),
                CheckReadsRecovered(CheckReadsRecovered),
                PushBundle(Request<PushBundle>),
                BundlePushed(Response<PushBundle>),
                PushProgress(Progress),
                HttpRequest(HttpRequest<Login>),
                HttpResponse(HttpResponse<Login>),
                HttpOutcome(HttpOutcome<Login>),
                TimerRequested(TimerRequested),
                TimerFired(TimerFired),
                TimeIs(TimeIs),
                TimeOutcome(TimeOutcome),
            }
        }

        $(
            impl LiveOperation for $operation {
                fn run(self, adapters: &Adapters) -> Result<Response<Self>> {
                    let (actor, response) = adapters.request(self)?;
                    let app = App::<_, Messages>::builder()
                        .add_plugin(adapters.http()?)
                        .add_plugin(ganzir_time::plugin(ganzir_time_tokio::TokioTime::default()))
                        .add_plugin(Github::<Self>::new(Settings::new(&adapters.api, "plugins-live-check")))
                        .add_plugin(actor)
                        .build()
                        .map_err(|_| "could not wire the GitHub operation")?;
                    run!(app, response)
                }
            }
        )+

        pub(crate) fn permission_sets() -> Vec<(&'static str, &'static [ganzir_github::Permissions])> {
            vec![
                $((<$operation as Operation>::REQUEST_NAME, <$operation as Operation>::PERMISSION_SETS),)+
                (PushBundle::REQUEST_NAME, PushBundle::PERMISSION_SETS),
            ]
        }
    }
}

operations! {
    OpenPullRequest => Opened,
    ReadPullRequest => PullRead,
    ListPullRequests => PullsListed,
    ListFiles => FilesListed,
    ListCommits => CommitsListed,
    EditPullRequest => Edited,
    ChangeBase => BaseChanged,
    ConvertToDraft => Drafted,
    MarkReady => Ready,
    Comment => Commented,
    SubmitCommentReview => CommentReviewSubmitted,
    ApprovePullRequest => ApprovalSubmitted,
    RequestChanges => ChangesRequested,
    ListComments => CommentsListed,
    ListReviews => ReviewsListed,
    ListReviewComments => ReviewCommentsListed,
    RequestReviewers => ReviewersRequested,
    RemoveReviewerRequests => ReviewerRequestsRemoved,
    AddLabels => LabelsAdded,
    RemoveLabel => LabelRemoved,
    AddAssignees => AssigneesAdded,
    RemoveAssignees => AssigneesRemoved,
    UpdateBranch => BranchUpdated,
    ReadChecks => ChecksRead,
    ChecksWithoutContents => NarrowChecksRead,
    ClosePullRequest => Closed,
    ReopenPullRequest => Reopened,
    EnableAutoMerge => AutoMergeEnabled,
    DisableAutoMerge => AutoMergeDisabled,
    MergePullRequest => Merged,
}

impl LiveOperation for PushBundle {
    fn run(self, adapters: &Adapters) -> Result<Response<Self>> {
        let (actor, response) = adapters.request(self)?;
        let settings = ganzir_github_push::Settings::new("https://github.com")
            .map_err(|_| "could not configure the push Adapter")?;
        let app = App::<_, Messages>::builder()
            .add_plugin(ganzir_github_push_tokio::plugin(
                Arc::clone(&adapters.tokens),
                ganzir_github_push_tokio::Git::default(),
                settings,
            ))
            .add_plugin(actor)
            .build()
            .map_err(|_| "could not wire the push operation")?;
        run!(app, response)
    }
}

// The control uses the same HTTP steps with a distinct, verified token grant.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct ChecksWithoutContents(pub(crate) ReadChecks);

impl Operation for ChecksWithoutContents {
    const REQUEST_NAME: &'static str = "github-read-checks-without-contents";
    const RESPONSE_NAME: &'static str = "github-checks-without-contents-read";
    const PERMISSION_SETS: &'static [ganzir_github::Permissions] = &[ganzir_github::permissions![
        (
            ganzir_github::Permission::ACTIONS,
            ganzir_github::Level::Read
        ),
        (
            ganzir_github::Permission::CHECKS,
            ganzir_github::Level::Read
        ),
        (
            ganzir_github::Permission::PULL_REQUESTS,
            ganzir_github::Level::Read
        ),
        (
            ganzir_github::Permission::STATUSES,
            ganzir_github::Level::Read
        ),
    ]];
    type Mode = ganzir_github::Read;
    type Output = Checks;
    type Refusal = ReadChecksRefusal;
    type State = <ReadChecks as Operation>::State;

    fn repository(&self) -> &ganzir_github::Repository {
        &self.0.repo
    }
    fn permissions(&self) -> ganzir_github::Permissions {
        <Self as Operation>::PERMISSION_SETS[0]
    }
    fn start(&self) -> (Self::State, ganzir_github::Step<Self>) {
        let (state, step) = self.0.start();
        (state, narrow_step(step))
    }
    fn advance(
        &self,
        state: &mut Self::State,
        answer: &ganzir_github::HttpAnswer,
    ) -> ganzir_github::Step<Self> {
        narrow_step(self.0.advance(state, answer))
    }
    fn on_read_refusal(
        &self,
        state: &mut Self::State,
        answer: &ganzir_github::HttpAnswer,
    ) -> Option<ganzir_github::Step<Self>> {
        self.0.on_read_refusal(state, answer).map(narrow_step)
    }
}

fn narrow_step(
    step: ganzir_github::Step<ReadChecks>,
) -> ganzir_github::Step<ChecksWithoutContents> {
    use ganzir_github::Step;
    match step {
        Step::Read(call) => Step::Read(call),
        Step::Complete(checks) => Step::Complete(checks),
        Step::Fail(error) => Step::Fail(error),
        _ => Step::Fail(ganzir_github::Failure::InvalidStep),
    }
}

pub(crate) fn wait(adapters: &Adapters, request: ChecksAwaited) -> Result<ChecksConcluded> {
    let access = Access::full()
        .limited(Repositories::Only(vec![request.repo.clone()]))
        .allow::<ReadChecks>()
        .map_err(|_| "could not allow reading checks")?
        .build();
    let (actor, response) = Once::new(request);
    let app = App::<_, Messages>::builder()
        .add_plugin(adapters.http()?)
        .add_plugin(ganzir_time::plugin(ganzir_time_tokio::TokioTime::default()))
        .add_plugin(Github::<ReadChecks>::new(Settings::new(
            &adapters.api,
            "plugins-live-check",
        )))
        .add_plugin(WaitForChecks::new(
            access,
            AllChecksPass::default(),
            std::num::NonZeroU64::new(1_000).ok_or("invalid check poll interval")?,
        ))
        .add_plugin(actor)
        .build()
        .map_err(|_| "could not wire WaitForChecks")?;
    run!(app, response)
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Write},
        net::{TcpListener, TcpStream},
        thread,
        time::Duration,
    };

    use ganzir_github::Repository;
    use ganzir_github_app::StubTokens;
    use serde_json::json;

    use super::*;

    fn answer(listener: TcpListener) -> thread::JoinHandle<()> {
        thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut headers = BufReader::new(&socket).lines();
            assert_eq!(
                headers.next().unwrap().unwrap(),
                "GET /repos/octo/scratchpad/pulls/42 HTTP/1.1"
            );
            let headers: Vec<_> = headers
                .map(|line| line.unwrap().to_ascii_lowercase())
                .take_while(|line| !line.is_empty())
                .collect();
            assert!(
                headers
                    .iter()
                    .any(|line| line == "authorization: bearer ghs_live_check_stub")
            );
            send_pull(&mut socket);
        })
    }

    fn send_pull(socket: &mut TcpStream) {
        let body = json!({
            "number": 42, "node_id": "PR_42", "html_url": "https://example.invalid/42",
            "title": "Stub fixture", "body": null, "state": "open", "draft": false,
            "head": {"ref": "head", "sha": "a".repeat(40)},
            "base": {"ref": "base", "sha": "b".repeat(40)},
        })
        .to_string();
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    }

    #[test]
    fn live_check_reads_a_pull_request_through_tokio_with_a_stub_token() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let adapters = Adapters {
            api: format!("http://{}", listener.local_addr().unwrap()),
            client: Arc::new(
                Reqwest::new(
                    reqwest::Client::builder()
                        .no_proxy()
                        .timeout(Duration::from_secs(5)),
                )
                .unwrap(),
            ),
            tokens: Arc::new(StubTokens::new("ghs_live_check_stub")),
        };
        let server = answer(listener);
        let response = ReadPullRequest {
            repo: Repository {
                owner: "octo".into(),
                name: "scratchpad".into(),
            },
            number: 42,
        }
        .run(&adapters)
        .unwrap();
        let pull = response.0.unwrap();
        assert_eq!(pull.number, 42);
        assert_eq!(pull.head.sha, "a".repeat(40));
        server.join().unwrap();
    }
}
