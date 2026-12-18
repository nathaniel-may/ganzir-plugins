use std::{borrow::Cow, cell::RefCell, convert::Infallible, rc::Rc};

use ganzir::{
    Adapter, Answer, App, AppBuilder, Canceled, Contains, ExitReason, Logic, LogicDefinition,
    Messages, Out, Plugins, RequestId, ShutdownRequested, Started, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_github::{
    Access, AccessError, Failure, HttpAnswer, HttpCall, Login, Method, Mode, Operation,
    Repositories, Repository, Request, Response, Step, Timing, WriteAnswer,
};
use ganzir_github_pull_requests::{
    Comment, ListFiles, ListFilesRefusal, MarkReady, OpenPullRequest, ReadPullRequest,
};
use ganzir_http_client::{Header, LoginError};
use ganzir_http_client_sim::{Plan, WireResponse};
use ganzir_sim::{Recorder, SimConfig, SimExit, run};
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested};
use ganzir_time_sim::SimTime;
use script::{Exchange, SimGithub, TOKEN};
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct CancelNow;
ganzir_macros::outcome!(CancelNow);

macro_rules! application_messages {
    ($name:ident, $op:ty) => {
        ganzir_macros::messages! {
            #[derive(serde::Serialize)]
            enum $name {
                Request(Request<$op>),
                Response(Response<$op>),
                HttpRequest(ganzir_http_client::Request<Login>),
                HttpResponse(ganzir_http_client::Response<Login>),
                HttpOutcome(ganzir_http_client::Outcome<Login>),
                TimeIs(TimeIs),
                TimerRequested(TimerRequested),
                TimerFired(TimerFired),
                TimeOutcome(TimeOutcome),
                CancelNow(CancelNow),
            }
        }
    };
}

mod checks;
mod hub;
mod lists;
mod merging;
mod reviews;
mod script;
mod settings;
mod support;

application_messages!(CommentMessages, Comment);
application_messages!(ReadMessages, ReadPullRequest);
application_messages!(ListMessages, ListFiles);
application_messages!(OpenMessages, OpenPullRequest);
application_messages!(ReadyMessages, MarkReady);

type ResultOf<O> =
    <<O as Operation>::Mode as Mode>::Answer<<O as Operation>::Output, <O as Operation>::Refusal>;
type Terminal<O> = Rc<RefCell<Option<Result<ResultOf<O>, Canceled>>>>;

struct Caller<O: Operation> {
    request: Request<O>,
    result: Terminal<O>,
    pending: Option<RequestId<Request<O>>>,
    cancel_at: Option<u64>,
}

impl<O: Operation> LogicDefinition for Caller<O> {
    type Command = u64;
    type Outcome = CancelNow;

    fn name() -> Cow<'static, str> {
        "caller".into()
    }
}

impl<O, M> Logic<M> for Caller<O>
where
    O: Operation,
    M: Messages + Send + Contains<Request<O>> + Contains<Response<O>> + Contains<CancelNow>,
{
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(|this: &mut Self, _: &Started, out: &mut Out<M, Self>| {
            this.pending = Some(out.request(this.request.clone()));
            if let Some(delay) = this.cancel_at {
                out.command(delay);
            }
        });
        w.on(|this: &mut Self, _: &CancelNow, out: &mut Out<M, Self>| {
            if let Some(id) = this.pending.take() {
                out.cancel(id);
            }
        });
        w.on(
            |this: &mut Self,
             answer: Answer<'_, Request<O>>,
             _: RequestId<Request<O>>,
             out: &mut Out<M, Self>| {
                let value = match answer {
                    Answer::Response(response) => Ok(response.0.clone()),
                    Answer::Canceled(reason) => Err(reason),
                };
                assert!(
                    this.result.borrow_mut().replace(value).is_none(),
                    "one terminal answer"
                );
                out.send(ShutdownRequested);
            },
        );
    }
}

struct CancelTimer;
impl Adapter for CancelTimer {
    type Ecosystem = Sim;
    type Command = u64;
    type Outcome = CancelNow;
    fn execute(&mut self, delay: u64, cx: &mut SimCx<CancelNow>) {
        cx.schedule_at(VirtualTime(cx.now().0 + delay), CancelNow);
    }
}

fn app<O, M>(
    o: O,
    client: &SimGithub,
    result: Terminal<O>,
    cancel_at: Option<u64>,
) -> AppBuilder<Sim, M, impl Plugins<Sim, M> + use<O, M>>
where
    O: Operation,
    M: Messages
        + Send
        + Contains<Request<O>>
        + Contains<Response<O>>
        + Contains<CancelNow>
        + Contains<ganzir_http_client::Request<Login>>
        + Contains<ganzir_http_client::Response<Login>>
        + Contains<ganzir_http_client::Outcome<Login>>
        + ganzir_time::TimeMessages,
{
    let request = Access::full().request(o).expect("authorized");
    App::builder()
        .add_plugin(ganzir_time::plugin(SimTime))
        .add_plugin(client.http())
        .add_plugin(client.operation::<O>())
        .add_plugin((
            Caller {
                request,
                result,
                pending: None,
                cancel_at,
            },
            CancelTimer,
        ))
}

fn execute<O, M>(
    o: O,
    client: &SimGithub,
    seed: u64,
    cancel_at: Option<u64>,
    stop_at: Option<u64>,
) -> (Result<ResultOf<O>, Canceled>, u64)
where
    O: Operation,
    M: Messages
        + Send
        + Contains<Request<O>>
        + Contains<Response<O>>
        + Contains<CancelNow>
        + Contains<ganzir_http_client::Request<Login>>
        + Contains<ganzir_http_client::Response<Login>>
        + Contains<ganzir_http_client::Outcome<Login>>
        + ganzir_time::TimeMessages
        + serde::Serialize
        + std::fmt::Debug,
{
    let repository = o.repository().clone();
    let permissions = o.permissions();
    let result = Terminal::<O>::default();
    let config = SimConfig {
        seed,
        shutdown_at: stop_at.map(VirtualTime),
        ..SimConfig::default()
    };
    let mut recorder = Recorder::new();
    let run = run(
        app::<O, M>(o, client, result.clone(), cancel_at)
            .build()
            .expect("valid wiring"),
        config,
        &mut recorder,
    );
    assert_eq!(run.exit, SimExit::Exited(ExitReason::Clean), "{run}");
    client.assert_complete(Login {
        repo: repository,
        permissions,
    });
    assert_messages_keep_token_private(&recorder);
    let answer = result.borrow_mut().take().expect("terminal answer");
    (answer, run.now.0)
}

fn assert_messages_keep_token_private<M: std::fmt::Debug + serde::Serialize>(
    recorder: &Recorder<M>,
) {
    assert!(!format!("{recorder:?}").contains(TOKEN));
    for delivery in recorder.delivered() {
        let recorded = serde_json::to_string(&delivery.msg).expect("serializable Message");
        assert!(!recorded.contains(TOKEN));
    }
}

fn repo() -> Repository {
    Repository {
        owner: "octo".into(),
        name: "widgets".into(),
    }
}
fn comment() -> Comment {
    Comment {
        repo: repo(),
        number: 3,
        body: "hello".into(),
        bot_id: 7,
    }
}
fn read() -> ReadPullRequest {
    ReadPullRequest {
        repo: repo(),
        number: 3,
    }
}
fn pull_path() -> HttpCall {
    HttpCall::get("/repos/octo/widgets/pulls/3")
}
fn list_comments() -> HttpCall {
    HttpCall::get(
        "/repos/octo/widgets/issues/3/comments?since=2026-12-11T00%3A00%3A09Z&per_page=100&page=1",
    )
}
fn post_comment() -> HttpCall {
    HttpCall::post(
        "/repos/octo/widgets/issues/3/comments",
        json!({"body":"hello"}),
    )
}
fn comment_at(id: u64) -> Value {
    let created_at = if id == 1 {
        "2026-12-11T00:00:01Z"
    } else {
        "2026-12-11T00:00:11Z"
    };
    json!({"id":id, "html_url":"https://example.com/c", "user":{"login":"app[bot]", "id":7}, "body":"hello",
        "created_at":created_at, "updated_at":"2026-12-11T00:00:12Z"})
}
fn ok(body: Value) -> HttpAnswer {
    HttpAnswer::new(200, body)
}
fn before_comment() -> [Exchange; 1] {
    let mut answer = ok(readable());
    answer.date = Some(1_796_947_210);
    [Exchange::answer(pull_path(), 0, answer)]
}

fn readable() -> Value {
    json!({
        "number": 3, "node_id": "PR_3", "html_url": "https://example.com/3", "title": "Example", "body": "description",
        "state": "open", "draft": true, "head": {"ref":"change", "sha":"aaa", "repo":{"full_name":"octo/widgets"}},
        "base": {"ref":"main", "sha":"bbb"}, "changed_files": 2
    })
}

fn comment_app() -> AppBuilder<Sim, CommentMessages, impl Plugins<Sim, CommentMessages>> {
    let client =
        SimGithub::scripted(
            before_comment().into_iter().chain([Exchange::answer(
                post_comment(),
                1,
                HttpAnswer::new(201, comment_at(2)),
            )
            .landing_after(0)]),
        );
    app(comment(), &client, Terminal::<Comment>::default(), None)
}

#[test]
fn one_operation_passes_preflight() -> Result<(), ganzir::PreflightReport> {
    let _ = comment_app().build()?;
    Ok(())
}
ganzir_test::determinism_test!(
    one_operation_is_deterministic,
    comment_app(),
    SimConfig::default()
);

#[test]
fn one_operation_declares_only_its_own_messages() {
    let names: Vec<_> = CommentMessages::NAMES
        .iter()
        .filter(|name| name.starts_with("github-"))
        .copied()
        .collect();
    assert_eq!(names, [Comment::REQUEST_NAME, Comment::RESPONSE_NAME]);
}

#[test]
fn lost_writes_land_at_most_once_and_absence_remains_unknown() {
    for seed in 0..64 {
        for (landing, probes, done) in [
            (None, 4, false),
            (Some(0), 1, true),
            (Some(2_500), 3, true),
            (Some(9_000), 4, false),
        ] {
            let client = SimGithub::scripted(
                before_comment()
                    .into_iter()
                    .chain([Exchange::lost(post_comment(), 5, landing)])
                    .chain((0..probes).map(|_| {
                        Exchange::when_landed(
                            list_comments(),
                            0,
                            post_comment(),
                            ok(json!([comment_at(1)])),
                            ok(json!([comment_at(1), comment_at(2)])),
                        )
                    })),
            );
            let (answer, ended_at) =
                execute::<_, CommentMessages>(comment(), &client, seed, None, None);
            let mutations = client.mutations().count();
            assert_eq!(mutations, 1);
            let landings = client.landings();
            assert_eq!(landings.len(), usize::from(landing.is_some()));
            if done {
                assert!(matches!(answer, Ok(WriteAnswer::Done(output)) if output.id == 2));
                assert!(landings.iter().any(|landing| *landing <= ended_at));
            } else {
                assert_eq!(answer, Ok(WriteAnswer::Unknown));
                assert!(landings.iter().all(|landing| *landing > ended_at));
            }
        }
        let mut limited = HttpAnswer::new(429, Value::Null);
        limited.retry_at = Some(10);
        let client = SimGithub::scripted(before_comment().into_iter().chain([Exchange::answer(
            post_comment(),
            2,
            limited,
        )]));
        let (answer, _) = execute::<_, CommentMessages>(comment(), &client, seed, None, None);
        assert_eq!(
            answer,
            Ok(WriteAnswer::NotDone(Failure::RateLimited {
                retry_at: Some(10)
            }))
        );
        assert!(client.landings().is_empty());
    }
}

#[test]
fn stopping_resends_an_interrupted_observation_without_resending_the_write() {
    for seed in 0..16 {
        let observed = json!([comment_at(2)]);
        let client = SimGithub::scripted(before_comment().into_iter().chain([
            Exchange::lost(post_comment(), 1, Some(0)),
            Exchange::answer(list_comments(), 50, ok(observed.clone())),
            Exchange::answer(list_comments(), 0, ok(observed)),
        ]));
        let (answer, _) = execute::<_, CommentMessages>(comment(), &client, seed, None, Some(5));
        assert!(matches!(answer, Ok(WriteAnswer::Done(output)) if output.id == 2));
        assert_eq!(client.mutations().count(), 1);
        assert_eq!(client.landings(), [0]);
        let sent = client.sent();
        assert_eq!(sent[2].at.0, 1);
        assert_eq!(sent[3].at.0, 5);
    }
}

#[test]
fn stopping_keeps_a_scheduled_probe_at_its_original_time() {
    for seed in 0..16 {
        let client = SimGithub::scripted(before_comment().into_iter().chain([
            Exchange::lost(post_comment(), 1, Some(19)),
            Exchange::answer(list_comments(), 0, ok(json!([]))),
            Exchange::answer(list_comments(), 0, ok(json!([comment_at(2)]))),
        ]))
        .with_timing(Timing {
            request_ms: 30,
            call_ms: 30,
            probes_ms: vec![0, 19],
        });
        let (answer, ended_at) =
            execute::<_, CommentMessages>(comment(), &client, seed, None, Some(18));
        assert!(matches!(answer, Ok(WriteAnswer::Done(output)) if output.id == 2));
        assert_eq!(ended_at, 20);
        assert_eq!(client.mutations().count(), 1);
    }
}

#[test]
fn see_other_after_a_write_requires_independent_confirmation() {
    for seed in 0..16 {
        let redirect = WireResponse::new(
            303,
            vec![Header::new("location", "/account/other")],
            Ok(Vec::new()),
        );
        let client = SimGithub::scripted(before_comment().into_iter().chain([
            Exchange::planned(post_comment(), 1, Plan::Answer(redirect)).landing_after(0),
            Exchange::answer(list_comments(), 0, ok(json!([comment_at(2)]))),
        ]));
        let (answer, _) = execute::<_, CommentMessages>(comment(), &client, seed, None, None);
        assert!(matches!(answer, Ok(WriteAnswer::Done(output)) if output.id == 2));
        assert_eq!(client.mutations().count(), 1);
        assert_eq!(client.landings(), [0]);
    }
}

#[test]
fn a_never_sent_write_and_a_redirect_cannot_be_reported_done() {
    for seed in 0..16 {
        for (plan, expected, received) in [
            (Plan::RefuseConnection, Failure::Unavailable, false),
            (
                Plan::Answer(WireResponse::new(
                    302,
                    vec![Header::new("location", "/api/v3/other")],
                    Ok(Vec::new()),
                )),
                Failure::RepositoryMoved,
                true,
            ),
        ] {
            let client = SimGithub::scripted(
                before_comment()
                    .into_iter()
                    .chain([Exchange::planned(post_comment(), 1, plan)]),
            );
            let (answer, _) = execute::<_, CommentMessages>(comment(), &client, seed, None, None);
            assert_eq!(answer, Ok(WriteAnswer::NotDone(expected)));
            assert!(client.landings().is_empty());
            let [attempt]: [_; 1] = client
                .mutations()
                .collect::<Vec<_>>()
                .try_into()
                .expect("only one write attempt");
            assert_eq!(attempt.received, received);
        }
    }
}

#[test]
fn an_unreadable_success_is_observed_and_an_unreadable_refusal_is_definitive() {
    let unreadable = |status| {
        Plan::Answer(WireResponse::new(
            status,
            Vec::new(),
            Err(ganzir_http_client::BodyError::CutOff),
        ))
    };
    let client = SimGithub::scripted(before_comment().into_iter().chain([
        Exchange::planned(post_comment(), 0, unreadable(201)).landing_after(0),
        Exchange::answer(list_comments(), 0, ok(json!([comment_at(2)]))),
    ]));
    let (answer, _) = execute::<_, CommentMessages>(comment(), &client, 0, None, None);
    assert!(matches!(answer, Ok(WriteAnswer::Done(output)) if output.id == 2));
    assert_eq!(client.mutations().count(), 1);
    assert_eq!(client.landings(), [0]);

    let client = SimGithub::scripted(before_comment().into_iter().chain([Exchange::planned(
        post_comment(),
        0,
        unreadable(401),
    )]));
    let (answer, _) = execute::<_, CommentMessages>(comment(), &client, 0, None, None);
    assert_eq!(answer, Ok(WriteAnswer::NotDone(Failure::AccessDenied)));
    assert_eq!(client.mutations().count(), 1);
    assert!(client.landings().is_empty());
}

#[test]
fn a_repeated_json_key_fails_a_simulated_read_and_discards_refusal_text() {
    let pull = format!(
        r#"{{"ignored":[{{"id":1,"id":2}}],{}"#,
        &readable().to_string()[1..]
    );
    for (status, body, expected) in [
        (200, pull.as_str(), Failure::RepeatedJsonKey),
        (
            422,
            r#"{"message":"first","message":"second"}"#,
            Failure::Refused {
                status: 422,
                message: "JSON contains a repeated object key".into(),
            },
        ),
    ] {
        let plan = Plan::Answer(WireResponse::new(
            status,
            Vec::new(),
            Ok(body.as_bytes().to_vec()),
        ));
        let client = SimGithub::scripted([Exchange::planned(pull_path(), 0, plan)]);
        let (answer, _) = execute::<_, ReadMessages>(read(), &client, 0, None, None);
        assert_eq!(answer, Ok(Err(expected)));
    }
}

#[test]
fn a_write_with_a_repeated_json_key_in_its_reply_is_observed() {
    let reply = format!(r#"{{"id":1,{}"#, &comment_at(2).to_string()[1..]);
    let client = SimGithub::scripted(
        before_comment().into_iter().chain([
            Exchange::planned(
                post_comment(),
                0,
                Plan::Answer(WireResponse::new(201, Vec::new(), Ok(reply.into_bytes()))),
            )
            .landing_after(0),
            Exchange::answer(list_comments(), 0, ok(json!([comment_at(3)]))),
        ]),
    );
    let (answer, _) = execute::<_, CommentMessages>(comment(), &client, 0, None, None);
    assert!(matches!(answer, Ok(WriteAnswer::Done(output)) if output.id == 3));
    assert_eq!(client.mutations().count(), 1);
}

#[test]
fn a_read_reports_transport_failures_before_its_body_arrives() {
    for status in [200, 403, 404, 429] {
        for (reason, expected) in [
            (ganzir_http_client::BodyError::Deadline, Failure::Deadline),
            (ganzir_http_client::BodyError::CutOff, Failure::Unavailable),
            (ganzir_http_client::BodyError::TooLarge, Failure::TooLarge),
        ] {
            let plan = Plan::Answer(WireResponse::new(status, Vec::new(), Err(reason)));
            let client = SimGithub::scripted([Exchange::planned(pull_path(), 0, plan)]);
            let (answer, _) = execute::<_, ReadMessages>(read(), &client, 0, None, None);
            assert_eq!(answer, Ok(Err(expected)));
        }
    }
}

#[test]
fn an_api_base_with_a_query_or_fragment_sends_nothing() {
    for url in [
        "https://github.example?mode=1",
        "https://github.example/#api",
    ] {
        let client = SimGithub::default().with_base_url(url);
        let (answer, _) = execute::<_, CommentMessages>(comment(), &client, 0, None, None);
        assert_eq!(answer, Ok(WriteAnswer::NotDone(Failure::Unavailable)));
        assert!(client.sent().is_empty());
    }
}

#[test]
fn login_refusal_and_login_unavailability_have_distinct_answers() {
    for (error, expected) in [
        (LoginError::Refused, Failure::AccessDenied),
        (LoginError::Unavailable, Failure::TokenUnavailable),
    ] {
        let client = SimGithub::default().with_login_failure(error);
        let (answer, _) = execute::<_, ReadMessages>(read(), &client, 0, None, None);
        assert_eq!(answer, Ok(Err(expected)));
        assert!(client.sent().is_empty());
    }
}

#[test]
fn a_token_echo_in_a_refusal_stays_in_the_http_body() {
    let body = json!({"message": format!("Refusing authorization for {TOKEN}")});
    let client = SimGithub::scripted(before_comment().into_iter().chain([Exchange::answer(
        post_comment(),
        0,
        HttpAnswer::new(422, body.clone()),
    )]));
    let result = Terminal::<Comment>::default();
    let mut recorder = Recorder::new();
    let outcome = run(
        app::<_, CommentMessages>(comment(), &client, Rc::clone(&result), None)
            .build()
            .expect("valid wiring"),
        SimConfig::default(),
        &mut recorder,
    );
    assert_eq!(outcome.exit, SimExit::Exited(ExitReason::Clean));
    client.assert_complete(Login {
        repo: repo(),
        permissions: comment().permissions(),
    });
    assert!(matches!(
        result.take(),
        Some(Ok(WriteAnswer::NotDone(Failure::Refused {
            status: 422,
            ..
        })))
    ));
    let (response, raw) = recorder
        .delivered()
        .find_map(|delivery| {
            let CommentMessages::HttpResponse(response) = &delivery.msg else {
                return None;
            };
            let ganzir_http_client::Answer::Answered {
                status: 422, body, ..
            } = response.answer()
            else {
                return None;
            };
            Some((response, body))
        })
        .expect("the HTTP refusal is delivered with original bytes");
    assert_eq!(serde_json::from_slice::<Value>(raw).unwrap(), body);
    let metadata = serde_json::to_value(response).unwrap();
    assert_eq!(metadata["status"], 422);
    assert_eq!(metadata["body_bytes"], raw.len());
    assert_messages_keep_token_private(&recorder);
}

#[test]
fn multiple_identical_new_comments_are_ambiguous() {
    let client = SimGithub::scripted(before_comment().into_iter().chain([
        Exchange::lost(post_comment(), 0, Some(0)),
        Exchange::answer(
            list_comments(),
            0,
            ok(json!([comment_at(1), comment_at(2), comment_at(3)])),
        ),
    ]));
    assert_eq!(
        execute::<_, CommentMessages>(comment(), &client, 0, None, None).0,
        Ok(WriteAnswer::Unknown)
    );
}

#[test]
fn cancel_and_stop_before_dispatch_during_read_and_during_write() {
    for seed in 0..16 {
        for (cancel_at, stop_at) in [(Some(1), None), (None, Some(1))] {
            let client = SimGithub::default().with_token_delay(20);
            assert_eq!(
                execute::<_, ReadMessages>(read(), &client, seed, cancel_at, stop_at).0,
                Err(Canceled::Stopped)
            );
            assert!(client.sent().is_empty());

            let client = SimGithub::scripted([Exchange::answer(pull_path(), 20, ok(readable()))]);
            assert_eq!(
                execute::<_, ReadMessages>(read(), &client, seed, cancel_at, stop_at).0,
                Err(Canceled::Stopped)
            );
            assert_eq!(client.sent().len(), 1);

            let client = SimGithub::scripted(before_comment()).with_token_delay(10);
            let cancel_at = cancel_at.map(|_| 15);
            let stop_at = stop_at.map(|_| 15);
            assert_eq!(
                execute::<_, CommentMessages>(comment(), &client, seed, cancel_at, stop_at).0,
                Err(Canceled::Stopped)
            );
            assert_eq!(client.sent().len(), 1);
            assert!(client.mutations().next().is_none());

            let client = SimGithub::scripted(before_comment().into_iter().chain([
                Exchange::lost(post_comment(), 30, Some(1)),
                Exchange::when_landed(
                    list_comments(),
                    0,
                    post_comment(),
                    ok(json!([])),
                    ok(json!([comment_at(2)])),
                ),
            ]));
            let (answer, ended_at) =
                execute::<_, CommentMessages>(comment(), &client, seed, cancel_at, stop_at);
            assert!(matches!(answer, Ok(WriteAnswer::Done(output)) if output.id == 2));
            assert_eq!(ended_at, 30);
            assert_eq!(client.mutations().count(), 1);
        }
    }
}

#[test]
fn stopping_releases_the_write_at_the_request_deadline() {
    let client = SimGithub::scripted(before_comment().into_iter().chain([Exchange::lost(
        post_comment(),
        100,
        Some(40),
    )]))
    .with_timing(Timing {
        request_ms: 30,
        call_ms: 100,
        probes_ms: vec![0],
    });
    assert_eq!(
        execute::<_, CommentMessages>(comment(), &client, 1, None, Some(1)),
        (Ok(WriteAnswer::Unknown), 30)
    );
    assert_eq!(client.landings().first().copied(), Some(40));
}

#[test]
fn files_check_both_pages_and_the_final_pin() {
    let files = ListFiles {
        repo: repo(),
        number: 3,
        head_sha: "aaa".into(),
    };
    for moved in [false, true] {
        let mut first = ok(json!([{"filename":"one", "status":"added"}]));
        first.next_page = true;
        let mut after = readable();
        if moved {
            after["head"]["sha"] = json!("new");
        }
        let client = SimGithub::scripted([
            Exchange::answer(pull_path(), 0, ok(readable())),
            Exchange::answer(
                HttpCall::get("/repos/octo/widgets/pulls/3/files?per_page=100&page=1"),
                0,
                first,
            ),
            Exchange::answer(
                HttpCall::get("/repos/octo/widgets/pulls/3/files?per_page=100&page=2"),
                0,
                ok(json!([{"filename":"two", "status":"renamed", "previous_filename":"old"}])),
            ),
            Exchange::answer(pull_path(), 0, ok(after)),
        ]);
        let (answer, _) = execute::<_, ListMessages>(files.clone(), &client, 0, None, None);
        if moved {
            assert_eq!(
                answer,
                Ok(Err(Failure::Operation(ListFilesRefusal::HeadMoved)))
            );
        } else {
            let files = answer.unwrap().unwrap();
            assert_eq!(files.len(), 2);
            assert_eq!(
                files.last().and_then(|file| file.previous_path.as_deref()),
                Some("old")
            );
        }
    }
    let mut too_many = readable();
    too_many["changed_files"] = json!(3001);
    let client = SimGithub::scripted([Exchange::answer(pull_path(), 0, ok(too_many))]);
    assert_eq!(
        execute::<_, ListMessages>(files, &client, 0, None, None).0,
        Ok(Err(Failure::Operation(ListFilesRefusal::Incomplete)))
    );
}

#[test]
fn open_reads_back_after_both_reported_and_lost_success() {
    for (lost, stop) in [(false, None), (true, None), (false, Some(5))] {
        let open = OpenPullRequest {
            repo: repo(),
            head: "change".into(),
            base: "main".into(),
            title: "Example".into(),
            body: "description".into(),
            draft: true,
        };
        let list = HttpCall::get(
            "/repos/octo/widgets/pulls?state=all&head=octo%3Achange&base=main&per_page=100&page=1",
        );
        let write = HttpCall::post(
            "/repos/octo/widgets/pulls",
            json!({
                "head":"change","base":"main","title":"Example","body":"description","draft":true
            }),
        );
        let mut script = vec![Exchange::answer(open_baseline(), 0, ok(json!([])))];
        if lost {
            script.push(Exchange::lost(write, 1, Some(0)));
            script.push(Exchange::answer(list, 0, ok(json!([readable()]))));
        } else {
            script.push(
                Exchange::answer(write, 0, HttpAnswer::new(201, json!({"number":3})))
                    .landing_after(0),
            );
        }
        if stop.is_some() {
            script.push(Exchange::answer(pull_path(), 50, ok(readable())));
        }
        script.push(Exchange::answer(pull_path(), 0, ok(readable())));
        let client = if lost {
            SimGithub::scripted(script)
        } else {
            SimGithub::scripted(script).with_timing(Timing {
                probes_ms: Vec::new(),
                ..Timing::default()
            })
        };
        assert!(
            matches!(execute::<_, OpenMessages>(open, &client, 1, None, stop).0, Ok(WriteAnswer::Done(pull)) if pull.number == 3)
        );
        assert_eq!(client.mutations().count(), 1);
        assert_eq!(client.landings().len(), 1);
    }
}

#[test]
fn graphql_errors_with_http_success_are_not_a_successful_mutation() {
    let ready = MarkReady {
        repo: repo(),
        number: 3,
    };
    let (mut state, _) = ready.start();
    let Step::Write(mutation) = ready.advance(&mut state, &ok(readable())) else {
        panic!("expected mutation")
    };
    let client = SimGithub::scripted([
        Exchange::answer(pull_path(), 0, ok(readable())),
        Exchange::answer(
            mutation,
            0,
            ok(json!({
                "data": {"markPullRequestReadyForReview": null},
                "errors": [{"type":"FORBIDDEN","message":"denied"}],
            })),
        ),
    ]);
    assert_eq!(
        execute::<_, ReadyMessages>(ready, &client, 1, None, None).0,
        Ok(WriteAnswer::NotDone(Failure::AccessDenied))
    );
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Clash(Repository);
impl Operation for Clash {
    const REQUEST_NAME: &'static str = Comment::REQUEST_NAME;
    const RESPONSE_NAME: &'static str = Comment::RESPONSE_NAME;
    const PERMISSION_SETS: &'static [ganzir_github::Permissions] =
        &[ganzir_github::Permissions::METADATA];
    type Mode = ganzir_github::Read;
    type Output = ();
    type Refusal = Infallible;
    type State = ();
    fn repository(&self) -> &Repository {
        &self.0
    }

    fn permissions(&self) -> ganzir_github::Permissions {
        ganzir_github::Permissions::METADATA
    }
    fn start(&self) -> ((), Step<Self>) {
        ((), Step::Complete(()))
    }
    fn advance(&self, _: &mut (), _: &HttpAnswer) -> Step<Self> {
        Step::Complete(())
    }
}

#[test]
fn access_checks_types_names_and_repository_intersections() -> Result<(), AccessError> {
    fn plain_data<T: Clone + std::fmt::Debug + Send + Sync>(_: &T) {}
    let root = Access::full();
    plain_data(&root);
    assert!(root.request(Clash(repo())).is_ok());
    let allowed = root
        .limited(Repositories::Only(vec![repo()]))
        .allow::<Comment>()?
        .build();
    assert!(
        matches!(allowed.request(read()), Err(AccessError::NotAllowed(name)) if name == ReadPullRequest::REQUEST_NAME)
    );
    assert!(
        matches!(allowed.request(Clash(repo())), Err(AccessError::NotAllowed(name)) if name == Comment::REQUEST_NAME)
    );
    let elsewhere = Repository {
        owner: "other".into(),
        name: "widgets".into(),
    };
    assert_eq!(
        allowed.request(Comment {
            repo: elsewhere.clone(),
            ..comment()
        }),
        Err(AccessError::Repository(elsewhere.clone()))
    );
    assert!(
        matches!(allowed.limited(Repositories::Except(vec![])).allow::<ReadPullRequest>(),
        Err(AccessError::NotAllowed(name)) if name == ReadPullRequest::REQUEST_NAME)
    );
    let wider = allowed
        .limited(Repositories::Only(vec![repo(), elsewhere.clone()]))
        .allow::<Comment>()?
        .build();
    assert!(wider.request(comment()).is_ok());
    assert_eq!(
        wider.request(Comment {
            repo: elsewhere.clone(),
            ..comment()
        }),
        Err(AccessError::Repository(elsewhere))
    );
    let excluded = wider
        .limited(Repositories::Except(vec![Repository {
            owner: "OCTO".into(),
            name: "Widgets".into(),
        }]))
        .allow::<Comment>()?
        .build();
    assert_eq!(
        excluded.request(comment()),
        Err(AccessError::Repository(repo()))
    );
    Ok(())
}

#[test]
fn ambiguous_server_failure_reads_back_but_an_inaccessible_check_stays_unknown() {
    let client = SimGithub::scripted(before_comment().into_iter().chain([
        Exchange::answer(post_comment(), 0, HttpAnswer::new(503, Value::Null)).landing_after(0),
        Exchange::answer(list_comments(), 0, HttpAnswer::new(404, Value::Null)),
    ]));
    assert_eq!(
        execute::<_, CommentMessages>(comment(), &client, 0, None, None).0,
        Ok(WriteAnswer::Unknown)
    );
    assert_eq!(client.landings().len(), 1);
    assert_eq!(client.mutations().count(), 1);
}

#[test]
fn a_concurrent_identical_comment_can_look_like_the_lost_mutation() {
    let client = SimGithub::scripted(before_comment().into_iter().chain([
        Exchange::lost(post_comment(), 1, None),
        Exchange::answer(
            list_comments(),
            0,
            ok(json!([comment_at(1), comment_at(2)])),
        ),
    ]));
    let (answer, _) = execute::<_, CommentMessages>(comment(), &client, 0, None, None);
    assert!(matches!(answer, Ok(WriteAnswer::Done(comment)) if comment.id == 2));
    assert!(
        client.landings().is_empty(),
        "the new identical comment was external"
    );
}

fn open_baseline() -> HttpCall {
    HttpCall::get("/repos/octo/widgets/pulls?state=all&head=octo%3Achange&per_page=100&page=1")
}

#[test]
fn retargeting_a_prior_pull_request_does_not_confirm_a_lost_open() {
    let operation = OpenPullRequest {
        repo: repo(),
        head: "change".into(),
        base: "main".into(),
        title: "Example".into(),
        body: "description".into(),
        draft: true,
    };
    let mut original = readable();
    original["base"]["ref"] = json!("maintenance");
    let list = HttpCall::get(
        "/repos/octo/widgets/pulls?state=all&head=octo%3Achange&base=main&per_page=100&page=1",
    );
    let write = HttpCall::post(
        "/repos/octo/widgets/pulls",
        json!({
            "head":"change","base":"main","title":"Example","body":"description","draft":true
        }),
    );
    let client = SimGithub::scripted(
        [
            Exchange::answer(open_baseline(), 0, ok(json!([original]))),
            Exchange::lost(write, 1, None),
        ]
        .into_iter()
        .chain((0..4).map(|_| Exchange::answer(list.clone(), 0, ok(json!([readable()]))))),
    );
    assert_eq!(
        execute::<_, OpenMessages>(operation, &client, 0, None, None).0,
        Ok(WriteAnswer::Unknown)
    );
    assert!(client.landings().is_empty());
}

#[test]
fn comment_recovery_counts_the_same_second_and_requires_one_recent_match() {
    for (second, next_page, found) in [
        ("09", false, false),
        ("10", false, true),
        ("11", false, true),
        ("11", true, false),
    ] {
        let mut candidate = comment_at(2);
        candidate["created_at"] = json!(format!("2026-12-11T00:00:{second}Z"));
        let mut answer = ok(json!([comment_at(1), candidate]));
        answer.next_page = next_page;
        let client = SimGithub::scripted(before_comment().into_iter().chain([
            Exchange::lost(post_comment(), 1, Some(0)),
            Exchange::answer(list_comments(), 0, answer),
        ]))
        .with_timing(Timing {
            probes_ms: vec![0],
            ..Timing::default()
        });
        let (answer, _) = execute::<_, CommentMessages>(comment(), &client, 0, None, None);
        if found {
            assert!(matches!(answer, Ok(WriteAnswer::Done(comment)) if comment.id == 2));
        } else {
            assert_eq!(answer, Ok(WriteAnswer::Unknown));
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct CreateTag(Repository);

struct CreatingTag {
    dispatched: bool,
    observing: bool,
}
impl Operation for CreateTag {
    const REQUEST_NAME: &'static str = "create-tag";
    const RESPONSE_NAME: &'static str = "tag-created";
    const PERMISSION_SETS: &'static [ganzir_github::Permissions] =
        &[ganzir_github::permissions![(
            ganzir_github::Permission::CONTENTS,
            ganzir_github::Level::Write
        )]];
    type Mode = ganzir_github::Write;
    type Output = ();
    type Refusal = ganzir_github::NoRefusal;
    type State = CreatingTag;
    fn repository(&self) -> &Repository {
        &self.0
    }

    fn permissions(&self) -> ganzir_github::Permissions {
        ganzir_github::permissions![(
            ganzir_github::Permission::CONTENTS,
            ganzir_github::Level::Write
        )]
    }
    fn start(&self) -> (CreatingTag, Step<Self>) {
        (
            CreatingTag {
                dispatched: false,
                observing: false,
            },
            Step::Read(tag_read()),
        )
    }
    fn advance(&self, state: &mut CreatingTag, answer: &HttpAnswer) -> Step<Self> {
        if state.dispatched
            && answer.body.get("ref").and_then(Value::as_str) == Some("refs/tags/v1")
        {
            Step::Complete(())
        } else {
            Step::Fail(Failure::InvalidAnswer)
        }
    }
    fn on_read_refusal(&self, state: &mut CreatingTag, answer: &HttpAnswer) -> Option<Step<Self>> {
        if answer.status != 404 {
            return None;
        }
        if state.observing {
            Some(Step::Absent)
        } else {
            state.dispatched = true;
            Some(Step::Write(tag_create()))
        }
    }
    fn observe(&self, state: &mut CreatingTag) -> Step<Self> {
        state.observing = true;
        Step::Read(tag_read())
    }
}

application_messages!(TagMessages, CreateTag);

fn tag_read() -> HttpCall {
    HttpCall::get("/repos/octo/widgets/git/ref/tags/v1")
}
fn tag_create() -> HttpCall {
    HttpCall::post(
        "/repos/octo/widgets/git/refs",
        json!({"ref":"refs/tags/v1", "sha":"abc"}),
    )
}

#[test]
fn a_custom_operation_can_use_a_404_before_and_after_dispatch() {
    let missing = HttpAnswer::new(404, Value::Null);
    let client = SimGithub::scripted([
        Exchange::answer(tag_read(), 0, missing.clone()),
        Exchange::lost(tag_create(), 1, Some(500)),
        Exchange::when_landed(
            tag_read(),
            0,
            tag_create(),
            missing.clone(),
            ok(json!({"ref":"refs/tags/v1"})),
        ),
        Exchange::when_landed(
            tag_read(),
            0,
            tag_create(),
            missing,
            ok(json!({"ref":"refs/tags/v1"})),
        ),
    ]);
    let (answer, ended_at) = execute::<_, TagMessages>(CreateTag(repo()), &client, 1, None, None);
    assert_eq!(answer, Ok(WriteAnswer::Done(())));
    assert_eq!(ended_at, 1_001);
    assert_eq!(client.landings().len(), 1);
}

#[test]
fn acknowledged_creation_survives_follow_up_errors_and_deadlines() {
    let operation = OpenPullRequest {
        repo: repo(),
        head: "change".into(),
        base: "main".into(),
        title: "Example".into(),
        body: "description".into(),
        draft: true,
    };
    let write = HttpCall::post(
        "/repos/octo/widgets/pulls",
        json!({
            "head":"change","base":"main","title":"Example","body":"description","draft":true
        }),
    );
    let verification = [
        Exchange::answer(pull_path(), 0, HttpAnswer::new(404, Value::Null)),
        Exchange::answer(pull_path(), 0, HttpAnswer::new(502, Value::Null)),
        Exchange::answer(pull_path(), 0, HttpAnswer::new(429, Value::Null)),
        Exchange::lost(pull_path(), 1, None),
        Exchange::lost(pull_path(), 150, None),
        Exchange::answer(pull_path(), 0, ok(Value::Null)),
    ];

    for readback in verification {
        let client = SimGithub::scripted([
            Exchange::answer(open_baseline(), 0, ok(json!([]))),
            Exchange::answer(write.clone(), 0, HttpAnswer::new(201, readable())).landing_after(0),
            readback,
        ])
        .with_timing(Timing {
            request_ms: 100,
            call_ms: 100,
            probes_ms: Vec::new(),
        });
        let (answer, _) = execute::<_, OpenMessages>(operation.clone(), &client, 0, None, None);
        assert!(matches!(answer, Ok(WriteAnswer::Done(pull)) if pull.number == 3));
        assert_eq!(client.landings().len(), 1);
        assert_eq!(client.mutations().count(), 1);
    }
}

#[test]
fn a_graphql_request_refused_for_throttling_retains_the_retry_time() {
    let ready = MarkReady {
        repo: repo(),
        number: 3,
    };
    let (mut state, _) = ready.start();
    let Step::Write(mutation) = ready.advance(&mut state, &ok(readable())) else {
        panic!("expected mutation");
    };
    let mut throttle = ok(
        json!({"errors":[{"type":"RATE_LIMITED","message":format!("API rate limit exceeded for {TOKEN}")}]}),
    );
    throttle.retry_at = Some(42);
    let client = SimGithub::scripted([
        Exchange::answer(pull_path(), 0, ok(readable())),
        Exchange::answer(mutation, 0, throttle),
    ]);
    assert_eq!(
        execute::<_, ReadyMessages>(ready, &client, 0, None, None).0,
        Ok(WriteAnswer::NotDone(Failure::RateLimited {
            retry_at: Some(42)
        }))
    );
}
