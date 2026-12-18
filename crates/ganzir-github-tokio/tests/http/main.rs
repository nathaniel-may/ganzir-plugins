use std::borrow::Cow;
use std::cell::RefCell;
use std::convert::Infallible;
use std::io;
use std::rc::Rc;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use ganzir::{
    Answer, App, ChoicePoint, Contains, Envelope, ExitReason, Logic, LogicDefinition, Messages,
    Out, PluginId, RequestId, ShutdownRequested, Start, Started, Wiring, Witness,
};
use ganzir_github::{
    Access, Failure, Github, HttpCall, Level, Login, Mode, Operation, Permission, Permissions,
    Repository, Request, Response, Settings, Timing, WriteAnswer, permissions,
};
use ganzir_github_app::{StubTokens, TokenFuture};
use ganzir_github_pull_requests::{
    Comment, ListFiles, MarkReady, OpenPullRequest, ReadPullRequest,
};
use ganzir_github_tokio::{GithubLogins, InstallationToken, TokenSource};
use ganzir_http_client::{
    Outcome as HttpOutcome, Request as HttpRequest, Response as HttpResponse,
};
use ganzir_http_client_tokio::reqwest_plugin;
use ganzir_run::{InstanceId, RunStart, RunWitness};
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested};
use ganzir_time_tokio::TokioTime;
use ganzir_tokio::{MultiThread, TokioConfig, run};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

const TOKEN: &str = "ghs_installation_token_for_test";
const READ: Permissions = permissions![(Permission::PULL_REQUESTS, Level::Read)];
const WRITE: Permissions = permissions![(Permission::PULL_REQUESTS, Level::Write)];
const OPEN: Permissions = permissions![
    (Permission::PULL_REQUESTS, Level::Write),
    (Permission::CONTENTS, Level::Read),
];
const READY: Permissions = permissions![
    (Permission::PULL_REQUESTS, Level::Write),
    (Permission::CONTENTS, Level::Write),
];

macro_rules! operation_messages {
    ($($messages:ident: $operation:ty),* $(,)?) => {$(
        ganzir_macros::messages! {
            #[derive(serde::Serialize)]
            enum $messages {
                Request(Request<$operation>),
                Response(Response<$operation>),
                HttpRequest(HttpRequest<Login>),
                HttpResponse(HttpResponse<Login>),
                HttpOutcome(HttpOutcome<Login>),
                TimerRequested(TimerRequested),
                TimerFired(TimerFired),
                TimeIs(TimeIs),
                TimeOutcome(TimeOutcome),
            }
        }
    )*};
}

operation_messages! {
    ReadMessages: ReadPullRequest,
    ListMessages: ListFiles,
    OpenMessages: OpenPullRequest,
    CommentMessages: Comment,
    ReadyMessages: MarkReady,
}

mod operations;

type Output<O> =
    <<O as Operation>::Mode as Mode>::Answer<<O as Operation>::Output, <O as Operation>::Refusal>;

struct Caller<O: Operation>(Request<O>, Rc<RefCell<Option<Output<O>>>>);
impl<O: Operation> LogicDefinition for Caller<O> {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "http-test-caller".into()
    }
}
impl<O: Operation, M: Messages + Contains<Request<O>> + Contains<Response<O>>> Logic<M>
    for Caller<O>
{
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(|this: &mut Self, _: &Started, out: &mut Out<M, Self>| {
            let _ = out.request(this.0.clone());
        });
        w.on(
            |this: &mut Self,
             answer: Answer<'_, Request<O>>,
             _: RequestId<Request<O>>,
             out: &mut Out<M, Self>| {
                let Answer::Response(response) = answer else {
                    panic!("unexpected {answer:?}")
                };
                assert!(this.1.borrow_mut().replace(response.0.clone()).is_none());
                out.send(ShutdownRequested);
            },
        );
    }
}

struct Tokens {
    stub: StubTokens,
    asked: Mutex<Vec<(Repository, Permissions)>>,
}
impl Tokens {
    fn new() -> Self {
        Self {
            stub: StubTokens::new(TOKEN),
            asked: Mutex::default(),
        }
    }
}
impl TokenSource for Tokens {
    fn token<'a>(&'a self, repo: &'a Repository, permissions: Permissions) -> TokenFuture<'a> {
        self.asked.lock().unwrap().push((repo.clone(), permissions));
        self.stub.token(repo, permissions)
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

enum Reply {
    Json(u16, Value, Vec<(&'static str, &'static str)>),
    Raw(u16, String),
    Silent,
    Drop,
}

fn json_response(status: u16, body: Value) -> Reply {
    Reply::Json(status, body, Vec::new())
}
fn get(path: &str, body: Value) -> (HttpCall, Reply) {
    (HttpCall::get(path), json_response(200, body))
}

struct Site {
    listener: TcpListener,
    origin: String,
}
impl Site {
    async fn bind() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        Self { listener, origin }
    }

    async fn serve(self, script: Vec<(HttpCall, Reply)>, matched: Arc<AtomicUsize>) {
        for (expected, response) in script {
            let (mut socket, _) = self.listener.accept().await.unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let method = match expected.method {
                ganzir_github::Method::Get => "GET",
                ganzir_github::Method::Post => "POST",
                ganzir_github::Method::Put => "PUT",
                ganzir_github::Method::Patch => "PATCH",
                ganzir_github::Method::Delete => "DELETE",
            };
            assert_eq!(
                line.trim_end(),
                format!("{method} {} HTTP/1.1", expected.path)
            );
            let mut length = 0usize;
            let mut authenticated = false;
            let mut user_agent = false;
            loop {
                line.clear();
                assert_ne!(
                    reader.read_line(&mut line).await.unwrap(),
                    0,
                    "truncated HTTP headers"
                );
                if line == "\r\n" {
                    break;
                }
                let (name, value) = line.trim_end().split_once(':').unwrap();
                if name.eq_ignore_ascii_case("content-length") {
                    length = value.trim().parse().unwrap();
                }
                if name.eq_ignore_ascii_case("user-agent") {
                    user_agent = value.trim() == "integration-tests";
                }
                if name.eq_ignore_ascii_case("authorization") {
                    authenticated = value.trim() == format!("Bearer {TOKEN}");
                }
            }
            assert!(authenticated, "installation credential missing");
            assert!(user_agent, "configured User-Agent missing");
            let mut body = vec![0; length];
            reader.read_exact(&mut body).await.unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&body).ok(), expected.body);
            matched.fetch_add(1, Ordering::Relaxed);
            match response {
                Reply::Json(status, body, headers) => {
                    let body = body.to_string();
                    let mut response = format!(
                        "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n",
                        body.len()
                    );
                    for (name, value) in headers {
                        use std::fmt::Write;
                        write!(response, "{name}: {value}\r\n").unwrap();
                    }
                    response.push_str("\r\n");
                    response.push_str(&body);
                    socket.write_all(response.as_bytes()).await.unwrap();
                }
                Reply::Raw(status, body) => {
                    let response = format!(
                        "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    socket.write_all(response.as_bytes()).await.unwrap();
                }
                Reply::Silent => {
                    let mut extra = [0];
                    let _ = socket.read(&mut extra).await;
                }
                Reply::Drop => {}
            }
        }
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);
impl io::Write for Logs {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Default)]
struct Recording {
    debug: Vec<String>,
    serialized: Vec<String>,
}

impl<M: Messages + serde::Serialize + std::fmt::Debug> Witness<M> for Recording {
    fn started(&mut self, _: &Start<'_>) {}

    fn delivered(&mut self, envelope: &Envelope<M>) {
        self.debug.push(format!("{:?}", envelope.msg));
        self.serialized
            .push(serde_json::to_string(&envelope.msg).unwrap());
    }

    fn commanded<C: std::fmt::Debug + std::any::Any>(&mut self, _: PluginId, command: &C) {
        self.debug.push(format!("{command:?}"));
    }

    fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {}
}

impl<M: Messages + serde::Serialize + std::fmt::Debug> RunWitness<M> for Recording {
    fn run_started(&mut self, _: &RunStart<'_>) {}
}

fn execute<O, M>(
    operation: O,
    permissions: Permissions,
    script: Vec<(HttpCall, Reply)>,
    timeout_ms: u64,
    base_path: &str,
) -> (Output<O>, usize, String)
where
    O: Operation,
    M: Messages
        + Send
        + std::fmt::Debug
        + serde::Serialize
        + Contains<Request<O>>
        + Contains<Response<O>>
        + Contains<HttpRequest<Login>>
        + Contains<HttpResponse<Login>>
        + Contains<HttpOutcome<Login>>
        + Contains<TimerRequested>
        + Contains<TimerFired>
        + Contains<TimeIs>
        + Contains<TimeOutcome>,
{
    let logs = Logs::default();
    let output = logs.clone();
    let dispatch = tracing::Dispatch::new(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .without_time()
            .with_ansi(false)
            .with_writer(move || output.clone())
            .finish(),
    );
    let on_worker = dispatch.clone();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        // The adapters log from the workers, and a default subscriber covers one thread.
        .on_thread_start(move || std::mem::forget(tracing::dispatcher::set_default(&on_worker)))
        .enable_all()
        .build()
        .unwrap();
    let site = rt.block_on(Site::bind());
    let count = script.len();
    let base_url = format!("{}{base_path}", site.origin);
    let tokens = Arc::new(Tokens::new());
    let logins = GithubLogins::new(tokens.clone(), &base_url).unwrap();
    let http = reqwest_plugin(
        reqwest::Client::builder().no_proxy(),
        logins,
        ganzir_http_client::Settings::default(),
    )
    .unwrap();
    let settings = Settings::new(base_url, "integration-tests").with_timing(Timing {
        request_ms: 2_000,
        call_ms: timeout_ms,
        probes_ms: vec![0, 5, 10],
    });
    let matched = Arc::new(AtomicUsize::new(0));
    rt.spawn(site.serve(script, matched.clone()));
    let repo = operation.repository().clone();
    let result = Rc::default();
    let app = App::builder()
        .add_plugin(http)
        .add_plugin(ganzir_time::plugin(TokioTime::default()))
        .add_plugin(Github::<O>::new(settings))
        .add_plugin(Caller(
            Access::full().request(operation).unwrap(),
            Rc::clone(&result),
        ));

    let mut recording = Recording::default();
    let run = tracing::dispatcher::with_default(&dispatch, || {
        run::<M, _, _, _>(
            MultiThread::try_from(rt).expect("multi-thread runtime"),
            app.build().expect("valid wiring"),
            TokioConfig::default(),
            &(),
            InstanceId::from_seed(0),
            &mut recording,
        )
    });
    assert_eq!(run.exit, ExitReason::Clean);
    assert!(
        recording
            .serialized
            .iter()
            .any(|line| line.contains("HttpOutcome")),
        "the witness captured HTTP Messages"
    );
    assert!(!recording.debug.join("\n").contains(TOKEN));
    assert!(!recording.serialized.join("\n").contains(TOKEN));
    assert_eq!(
        matched.load(Ordering::Relaxed),
        count,
        "HTTP requests matched the script"
    );
    assert_eq!(
        *tokens.asked.lock().unwrap(),
        vec![(repo, permissions); count]
    );
    let answer = result.borrow_mut().take().unwrap();
    let logs = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("hyper_util"),
        "the capture includes the runtime's workers"
    );
    assert!(!logs.contains(TOKEN), "credential reached tracing output");
    (answer, tokens.stub.rejections(), logs)
}

fn repo() -> Repository {
    Repository {
        owner: "octo".into(),
        name: "widgets".into(),
    }
}
const PULL: &str = "/repos/octo/widgets/pulls/3";
const FILES: &str = "/repos/octo/widgets/pulls/3/files?per_page=100&page=1";
const COMMENTS: &str = "/repos/octo/widgets/issues/3/comments";
const PULLS: &str = "/repos/octo/widgets/pulls";
const BASELINE_PULLS: &str =
    "/repos/octo/widgets/pulls?state=all&head=octo%3Achange&per_page=100&page=1";
fn pull() -> Value {
    json!({"number":3,"node_id":"PR_3","html_url":"https://example.com/3","title":"Example","body":"Body",
        "state":"open","draft":true,"head":{"ref":"change","sha":"head","repo":{"full_name":"octo/widgets"}},
        "base":{"ref":"main","sha":"base"},"changed_files":2})
}

#[test]
fn rest_read_and_file_pagination_use_exact_scope_and_paths() {
    let read = ReadPullRequest {
        repo: repo(),
        number: 3,
    };
    let (answer, _, _) = execute::<_, ReadMessages>(read, READ, vec![get(PULL, pull())], 400, "");
    assert_eq!(answer.unwrap().number, 3);

    let list = ListFiles {
        repo: repo(),
        number: 3,
        head_sha: "head".into(),
    };
    let script = vec![
        get(PULL, pull()),
        (
            HttpCall::get(FILES),
            Reply::Json(
                200,
                json!([{"filename":"one","status":"added"}]),
                vec![("Link", "<https://example.invalid/page2>; rel=\"next\"")],
            ),
        ),
        get(
            "/repos/octo/widgets/pulls/3/files?per_page=100&page=2",
            json!([{"filename":"two","status":"added"}]),
        ),
        get(PULL, pull()),
    ];
    let (answer, _, _) = execute::<_, ListMessages>(list, READ, script, 400, "");
    assert_eq!(answer.unwrap().len(), 2);
}

#[test]
fn repeated_json_keys_are_rejected_over_http() {
    let body = format!(
        r#"{{"ignored":[{{"id":1,"id":2}}],{}"#,
        &pull().to_string()[1..]
    );
    let refusal = r#"{"message":"first","message":"second"}"#.into();
    for (reply, expected) in [
        (Reply::Raw(200, body), Failure::RepeatedJsonKey),
        (
            Reply::Raw(422, refusal),
            Failure::Refused {
                status: 422,
                message: "JSON contains a repeated object key".into(),
            },
        ),
    ] {
        let (answer, _, _) = execute::<_, ReadMessages>(
            ReadPullRequest {
                repo: repo(),
                number: 3,
            },
            READ,
            vec![(HttpCall::get(PULL), reply)],
            400,
            "",
        );
        assert_eq!(answer, Err(expected));
    }
}

#[test]
fn write_operations_send_their_json_and_exact_permissions() {
    let open = OpenPullRequest {
        repo: repo(),
        head: "change".into(),
        base: "main".into(),
        title: "Example".into(),
        body: "Body".into(),
        draft: true,
    };
    let (answer, _, _) = execute::<_, OpenMessages>(
        open,
        OPEN,
        vec![
            get(BASELINE_PULLS, json!([])),
            (
                HttpCall::post(
                    PULLS,
                    json!({"head":"change","base":"main","title":"Example","body":"Body","draft":true}),
                ),
                json_response(201, json!({"number":3})),
            ),
            get(PULL, pull()),
        ],
        400,
        "",
    );
    assert!(matches!(answer, WriteAnswer::Done(pr) if pr.number == 3));

    let comment = Comment {
        repo: repo(),
        number: 3,
        body: "hello".into(),
        bot_id: 7,
    };
    let (answer, _, _) = execute::<_, CommentMessages>(
        comment,
        WRITE,
        vec![
            get(PULL, pull()),
            (
                HttpCall::post(COMMENTS, json!({"body":"hello"})),
                json_response(201, json!({"id":33,"html_url":"https://example.com/c"})),
            ),
        ],
        400,
        "",
    );
    assert!(matches!(answer, WriteAnswer::Done(comment) if comment.id == 33));

    let (answer, _, _) = execute::<_, ReadyMessages>(
        MarkReady {
            repo: repo(),
            number: 3,
        },
        READY,
        vec![
            get(&format!("/api/v3{PULL}"), pull()),
            (
                HttpCall::post(
                    "/api/graphql",
                    json!({
                        "query": "mutation($id: ID!) { markPullRequestReadyForReview(input: { pullRequestId: $id }) { pullRequest { id isDraft } } }",
                        "variables":{"id":"PR_3"}
                    }),
                ),
                json_response(
                    200,
                    json!({"data":{"markPullRequestReadyForReview":{"pullRequest":{"id":"PR_3","isDraft":false}}}}),
                ),
            ),
        ],
        400,
        "/api/v3",
    );
    assert_eq!(answer, WriteAnswer::Done(()));
}

#[test]
fn unauthorized_write_invalidates_the_token_and_does_not_resend() {
    let comment = Comment {
        repo: repo(),
        number: 3,
        body: "hello".into(),
        bot_id: 7,
    };
    let script = vec![
        get(PULL, pull()),
        (
            HttpCall::post(COMMENTS, json!({"body":"hello"})),
            json_response(401, json!({"message":TOKEN})),
        ),
    ];
    let (answer, rejects, _) = execute::<_, CommentMessages>(comment, WRITE, script, 400, "");
    assert_eq!(answer, WriteAnswer::NotDone(Failure::AccessDenied));
    assert_eq!(rejects, 1);
}

#[test]
fn rate_limit_and_refusal_data_are_typed_and_credentials_are_redacted() {
    let read = ReadPullRequest {
        repo: repo(),
        number: 3,
    };
    let limited = Reply::Json(
        403,
        json!({"message":TOKEN}),
        vec![
            ("Date", "Fri, 11 Dec 2026 00:00:10 GMT"),
            ("Retry-After", "30"),
        ],
    );
    let (answer, rejects, _) = execute::<_, ReadMessages>(
        read.clone(),
        READ,
        vec![(HttpCall::get(PULL), limited)],
        400,
        "",
    );
    assert_eq!(
        answer,
        Err(Failure::RateLimited {
            retry_at: Some(1796947240)
        })
    );
    assert_eq!(rejects, 0);
    let throttled = json_response(
        403,
        json!({"message":"You have exceeded a secondary rate limit."}),
    );
    let (answer, _, _) = execute::<_, ReadMessages>(
        read.clone(),
        READ,
        vec![(HttpCall::get(PULL), throttled)],
        400,
        "",
    );
    assert_eq!(answer, Err(Failure::RateLimited { retry_at: None }));
    for (retry_after, expected) in [
        ("invalid", Failure::AccessDenied),
        ("40", Failure::RateLimited { retry_at: None }),
    ] {
        let (answer, _, _) = execute::<_, ReadMessages>(
            read.clone(),
            READ,
            vec![(
                HttpCall::get(PULL),
                Reply::Json(403, json!({}), vec![("retry-after", retry_after)]),
            )],
            400,
            "",
        );
        assert_eq!(answer, Err(expected));
    }
    let refusal = json_response(
        422,
        json!({"message":format!("echoed {TOKEN} and other-secret"), "token":"other-secret"}),
    );
    let (answer, _, _) =
        execute::<_, ReadMessages>(read, READ, vec![(HttpCall::get(PULL), refusal)], 400, "");
    assert_eq!(
        answer,
        Err(Failure::Refused {
            status: 422,
            message: "<redacted>".into()
        })
    );
}

#[test]
fn a_deadline_or_connection_loss_is_reported_by_the_actual_transport() {
    let read = ReadPullRequest {
        repo: repo(),
        number: 3,
    };
    let (answer, _, _) = execute::<_, ReadMessages>(
        read.clone(),
        READ,
        vec![(HttpCall::get(PULL), Reply::Silent)],
        60,
        "",
    );
    assert_eq!(answer, Err(Failure::Deadline));
    let (answer, _, _) = execute::<_, ReadMessages>(
        read,
        READ,
        vec![(HttpCall::get(PULL), Reply::Drop)],
        400,
        "",
    );
    assert_eq!(answer, Err(Failure::Unavailable));
}

#[test]
fn see_other_does_not_report_a_moved_repository_on_a_read() {
    for headers in [vec![("Location", "/elsewhere")], vec![]] {
        let read = ReadPullRequest {
            repo: repo(),
            number: 3,
        };
        let script = vec![(HttpCall::get(PULL), Reply::Json(303, Value::Null, headers))];
        let (answer, _, _) = execute::<_, ReadMessages>(read, READ, script, 400, "");
        assert_eq!(answer, Err(Failure::Unavailable));
    }
}

#[test]
fn a_redirected_write_reports_a_moved_repository_without_observation() {
    for status in [301, 302, 307, 308] {
        let comment = Comment {
            repo: repo(),
            number: 3,
            body: "hello".into(),
            bot_id: 7,
        };
        let script = vec![
            get(PULL, pull()),
            (
                HttpCall::post(COMMENTS, json!({"body":"hello"})),
                Reply::Json(status, Value::Null, vec![("Location", "/elsewhere")]),
            ),
        ];
        let (answer, _, _) = execute::<_, CommentMessages>(comment, WRITE, script, 400, "");
        assert_eq!(answer, WriteAnswer::NotDone(Failure::RepositoryMoved));
    }
}

#[test]
fn lost_comment_observation_uses_the_servers_date_and_comment_creation_time() {
    let comment = Comment {
        repo: repo(),
        number: 3,
        body: "hello".into(),
        bot_id: 7,
    };
    let script = vec![
        (
            HttpCall::get(PULL),
            Reply::Json(200, pull(), vec![("Date", "Fri, 11 Dec 2026 00:00:10 GMT")]),
        ),
        (
            HttpCall::post(COMMENTS, json!({"body":"hello"})),
            Reply::Drop,
        ),
        get(
            "/repos/octo/widgets/issues/3/comments?since=2026-12-11T00%3A00%3A09Z&per_page=100&page=1",
            json!([
                {"id":32,"html_url":"https://example.com/old","body":"hello","user":{"id":7},
                    "created_at":"2026-12-10T00:00:00Z","updated_at":"2026-12-11T00:00:12Z"},
                {"id":33,"html_url":"https://example.com/new","body":"hello","user":{"id":7},
                    "created_at":"2026-12-11T00:00:11Z","updated_at":"2026-12-11T00:00:11Z"}
            ]),
        ),
    ];
    let (answer, _, _) = execute::<_, CommentMessages>(comment, WRITE, script, 400, "");
    assert!(matches!(answer, WriteAnswer::Done(comment) if comment.id == 33));
}

#[test]
fn login_does_not_resolve_credentials_for_another_origin() {
    use ganzir_http_client::Exchange;
    use ganzir_http_client_tokio::{LoginError, Logins};

    runtime().block_on(async {
        let tokens = Arc::new(Tokens::new());
        let logins = GithubLogins::new(tokens.clone(), "https://api.example.com/v3").unwrap();
        let login = Login {
            repo: repo(),
            permissions: READ,
        };
        let exchange = Exchange::new(
            HttpRequest::get("https://another.example.com/repos/octo/widgets")
                .with_login(login.clone()),
            ganzir_http_client::Settings::default(),
        );
        let mut wire = exchange.wire().unwrap();
        assert!(matches!(
            logins
                .complete(&login, exchange.login_request(&mut wire))
                .await,
            Err(LoginError::Refused)
        ));
        assert!(tokens.asked.lock().unwrap().is_empty());
    });
}

#[test]
fn a_late_401_cannot_evict_a_replacement_token() {
    use ganzir_http_client::Exchange;
    use ganzir_http_client_tokio::Logins;

    runtime().block_on(async {
        let tokens = Arc::new(StubTokens::new(TOKEN));
        let logins = GithubLogins::new(tokens.clone(), "https://api.example.com/v3").unwrap();
        let login = Login {
            repo: repo(),
            permissions: READ,
        };
        let build_exchange = || {
            Exchange::new(
                HttpRequest::get("https://api.example.com/v3/repos/octo/widgets")
                    .with_login(login.clone()),
                ganzir_http_client::Settings::default(),
            )
        };
        let first = build_exchange();
        let second = build_exchange();
        let mut first_wire = first.wire().unwrap();
        let mut second_wire = second.wire().unwrap();
        let rejected_first = logins
            .complete(&login, first.login_request(&mut first_wire))
            .await
            .unwrap()
            .unwrap();
        let rejected_second = logins
            .complete(&login, second.login_request(&mut second_wire))
            .await
            .unwrap()
            .unwrap();

        rejected_second();
        let replacement = tokens.token(&login.repo, login.permissions).await.unwrap();
        rejected_first();
        let cached = tokens.token(&login.repo, login.permissions).await.unwrap();
        assert!(Arc::ptr_eq(&replacement, &cached));
    });
}
