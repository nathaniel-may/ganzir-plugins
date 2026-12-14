//! Reading the checks gives one account of one commit, or says why it can't.

use ganzir_github_pull_requests::{
    CheckResult, CheckState, Checks, Incomplete, PendingState, PullState, ReadChecks,
    ReadChecksRefusal, StateCount,
};

use super::support::*;
use super::*;

tested! { ChecksMessages: ReadChecks }

type Read = Result<Checks, Failure<ReadChecksRefusal>>;

const SHIFTED: Failure<ReadChecksRefusal> = Failure::Operation(ReadChecksRefusal::Shifted);

fn read(script: Vec<Exchange>) -> Read {
    let operation = ReadChecks {
        repo: repo(),
        number: 3,
    };
    answer(operation, script)
}

fn pull() -> Exchange {
    reads_pull(json!({"draft":false}))
}

fn page(path: &str, number: usize, next_page: bool, body: Value) -> Exchange {
    let delimiter = if path.contains('?') { '&' } else { '?' };
    let call = HttpCall::get(format!("{path}{delimiter}per_page=100&page={number}"));
    let mut answer = ok(body);
    answer.next_page = next_page;
    Exchange::answer(call, 0, answer)
}

fn runs(number: usize, next_page: bool, total: usize, ids: std::ops::Range<usize>) -> Exchange {
    let runs: Vec<_> = ids
        .map(|id| {
            json!({"id":id, "workflow_id":7, "name":"CI", "event":"push", "run_number":id,
                "run_attempt":2, "status":"completed", "conclusion":"success"})
        })
        .collect();
    let body = json!({"total_count":total, "workflow_runs":runs});
    let path = "/repos/octo/widgets/actions/runs?head_sha=aaa";
    page(path, number, next_page, body)
}

fn statuses(number: usize, next_page: bool, ids: std::ops::Range<usize>) -> Exchange {
    let statuses: Vec<_> = ids
        .map(|id| {
            json!({"id":id, "context":format!("status {id}"), "state":"pending",
            "creator":{"id":id, "login":"octocat", "type":"User"}})
        })
        .collect();
    page(
        "/repos/octo/widgets/commits/aaa/statuses",
        number,
        next_page,
        json!(statuses),
    )
}

fn job(id: usize) -> Value {
    json!({"__typename":"CheckRun", "id":format!("CR_{id}"), "name":"test",
        "status":"COMPLETED", "conclusion":"SUCCESS", "checkSuite":{
            "status":"IN_PROGRESS", "conclusion":null, "app":{"databaseId":15368,"slug":"github-actions"}, "workflowRun":{"databaseId":1}}})
}

fn rollup_body(state: &str, count: usize, nodes: &[Value], next: Option<&str>) -> Value {
    json!({"data":{"repository":{"object":{"statusCheckRollup":{"state":state, "contexts":{
        "checkRunCount":count,
        "checkRunCountsByState":[{"state":"SUCCESS", "count":count}, {"state":"FAILURE", "count":0}],
        "pageInfo":{"hasNextPage":next.is_some(), "endCursor":next},
        "nodes":nodes,
    }}}}}})
}

/// The one query the operation sends, for a commit and a cursor.
fn query(after: Option<&str>) -> HttpCall {
    HttpCall::post(
        "/graphql",
        json!({"query":QUERY, "variables":{"owner":"octo", "name":"widgets", "sha":"aaa", "after":after}}),
    )
}

const QUERY: &str = "query($owner: String!, $name: String!, $sha: GitObjectID!, $after: String) { \
repository(owner: $owner, name: $name) { object(oid: $sha) { ... on Commit { \
statusCheckRollup { state contexts(first: 100, after: $after) { \
checkRunCount checkRunCountsByState { state count } pageInfo { hasNextPage endCursor } \
nodes { __typename ... on CheckRun { id name status conclusion \
checkSuite { app { databaseId slug } status conclusion workflowRun { databaseId } } } } } } } } } }";

fn rollup(body: Value) -> Exchange {
    Exchange::answer(query(None), 0, ok(body))
}

fn one_job() -> Exchange {
    rollup(rollup_body("SUCCESS", 1, &[job(1)], None))
}

#[test]
fn every_kind_of_check_is_read_between_two_looks_at_the_pull_request() {
    let status = json!({"__typename":"StatusContext"});
    let checks = read(vec![
        reads_pull(json!({"draft":true})),
        runs(1, false, 1, 1..2),
        rollup(rollup_body("EXPECTED", 1, &[job(1), status], None)),
        statuses(1, false, 4..5),
        reads_pull(json!({"draft":false, "base":{"ref":"next", "sha":"ccc"}})),
    ])
    .expect("the checks");

    // The second look is the one that counts.
    assert_eq!(
        (checks.pull.state, checks.pull.draft),
        (PullState::Open, false)
    );
    assert_eq!(checks.pull.head.sha, "aaa");
    assert_eq!(checks.pull.base.name, "next");
    let success = CheckState::Finished(CheckResult::Success);
    let [run] = &checks.workflow_runs.items[..] else {
        panic!("{checks:?}");
    };
    assert_eq!(
        (run.workflow_id, run.run_number, run.run_attempt),
        (7, 1, 2)
    );
    assert_eq!(run.name.as_deref(), Some("CI"));
    assert_eq!(run.state, success);
    let rollup = checks.rollup.as_ref().expect("a rollup");
    assert_eq!(rollup.state, CheckState::Pending(PendingState::Expected));
    let counted = StateCount {
        state: success.clone(),
        count: 1,
    };
    assert_eq!(rollup.counts, [counted]);
    let [job] = &rollup.check_runs.items[..] else {
        panic!("{rollup:?}");
    };
    assert_eq!((job.name.as_str(), &job.state), ("test", &success));
    let app = job.app.as_ref().expect("an App");
    assert_eq!((app.id, app.slug.as_str()), (Some(15368), "github-actions"));
    let suite = job.suite.as_ref().expect("a suite");
    assert_eq!(suite.workflow_run, 1);
    assert_eq!(suite.state, CheckState::Pending(PendingState::InProgress));
    let [status] = &checks.statuses.items[..] else {
        panic!("{checks:?}");
    };
    assert_eq!(status.context, "status 4");
    let creator = status.creator.as_ref().expect("a creator");
    assert_eq!(
        (creator.account.id, creator.account.login.as_str()),
        (4, "octocat")
    );
    assert_eq!(creator.account_type.as_deref(), Some("User"));
    assert_eq!(status.state, CheckState::Pending(PendingState::Pending));
    assert_eq!(checks.incomplete(), None);
}

#[test]
fn long_lists_are_read_page_by_page() {
    let first: Vec<_> = (0..100).map(job).collect();
    let second: Vec<_> = (100..130).map(job).collect();
    let checks = read(vec![
        pull(),
        runs(1, true, 101, 0..100),
        runs(2, false, 101, 100..101),
        rollup(rollup_body("PENDING", 130, &first, Some("next"))),
        Exchange::answer(
            query(Some("next")),
            0,
            ok(rollup_body("PENDING", 130, &second, None)),
        ),
        statuses(1, true, 0..100),
        statuses(2, false, 100..102),
        statuses(1, true, 0..100),
        pull(),
    ])
    .expect("the checks");
    assert_eq!(checks.workflow_runs.items.len(), 101);
    assert_eq!(checks.rollup.as_ref().unwrap().check_runs.items.len(), 130);
    assert_eq!(checks.statuses.items.len(), 102);
    assert_eq!(checks.incomplete(), None);
}

#[test]
fn a_head_that_moves_during_the_read_is_its_own_answer() {
    let moved = json!({"draft":false, "head":{"ref":"change", "sha":"ddd"}, "state":"closed"});
    let refusal = read(vec![
        pull(),
        runs(1, false, 0, 0..0),
        one_job(),
        statuses(1, false, 0..0),
        reads_pull(moved),
    ]);
    let Err(Failure::Operation(ReadChecksRefusal::HeadMoved { from, pull })) = refusal else {
        panic!("{refusal:?}");
    };
    assert_eq!((from.as_str(), pull.head.sha.as_str()), ("aaa", "ddd"));
    assert_eq!(pull.state, PullState::Closed);
}

#[test]
fn a_list_that_changes_between_its_pages_is_not_trusted() {
    let first: Vec<_> = (0..100).map(job).collect();
    let rest: Vec<_> = (100..130).map(job).collect();
    let second = |body| Exchange::answer(query(Some("next")), 0, ok(body));
    let before_rollup = || vec![pull(), runs(1, false, 0, 0..0)];
    let first_page = || rollup(rollup_body("PENDING", 130, &first, Some("next")));
    let before_statuses = || [before_rollup(), vec![one_job()]].concat_scripts();

    for script in [
        // Another run appeared, so the last of the first page is repeated.
        vec![
            pull(),
            runs(1, true, 101, 0..100),
            runs(2, false, 102, 99..101),
        ],
        vec![
            pull(),
            runs(1, true, 102, 0..100),
            runs(2, false, 102, 99..101),
        ],
        // The count promises more than the pages held.
        vec![pull(), runs(1, false, 2, 0..1)],
        [
            before_rollup(),
            vec![
                first_page(),
                second(rollup_body("SUCCESS", 130, &rest, None)),
            ],
        ]
        .concat_scripts(),
        [
            before_rollup(),
            vec![
                first_page(),
                second(rollup_body("PENDING", 131, &rest, None)),
            ],
        ]
        .concat_scripts(),
        [
            before_rollup(),
            vec![
                first_page(),
                second(json!({"data":{"repository":{"object":{"statusCheckRollup":null}}}})),
            ],
        ]
        .concat_scripts(),
        [
            before_rollup(),
            vec![rollup(rollup_body("SUCCESS", 2, &[job(1)], None))],
        ]
        .concat_scripts(),
        [
            before_statuses(),
            vec![
                statuses(1, true, 0..100),
                statuses(2, false, 100..101),
                statuses(1, true, 1..101),
            ],
        ]
        .concat_scripts(),
    ] {
        assert_eq!(read(script), Err(SHIFTED));
    }
}

/// Joins scripts whose exchanges can't be cloned.
trait Scripts {
    fn concat_scripts(self) -> Vec<Exchange>;
}

impl<const N: usize> Scripts for [Vec<Exchange>; N] {
    fn concat_scripts(self) -> Vec<Exchange> {
        self.into_iter().flatten().collect()
    }
}

#[test]
fn lists_past_the_cap_are_marked_incomplete() {
    let none = Incomplete {
        workflow_runs: false,
        check_runs: false,
        statuses: false,
    };
    let pages = |page: fn(usize, bool, usize, std::ops::Range<usize>) -> Exchange, next: bool| {
        (0..10).map(move |index| {
            let more = index < 9 || next;
            page(index + 1, more, 1_001, index * 100..(index + 1) * 100)
        })
    };
    // GitHub stops at 1,000 runs, whether or not it links to another page.
    for next in [false, true] {
        let mut script = vec![pull()];
        script.extend(pages(runs, next));
        script.extend([one_job(), statuses(1, false, 0..0), pull()]);
        let checks = read(script).expect("the checks");
        assert_eq!(checks.workflow_runs.items.len(), 1_000);
        let workflow_runs = true;
        assert_eq!(
            checks.incomplete(),
            Some(Incomplete {
                workflow_runs,
                ..none
            })
        );
    }

    let mut script = vec![pull(), runs(1, false, 0, 0..0)];
    for index in 0..10 {
        let nodes: Vec<_> = (index * 100..(index + 1) * 100).map(job).collect();
        let cursor = (index > 0).then(|| index.to_string());
        let next = (index + 1).to_string();
        let body = rollup_body("SUCCESS", 1_001, &nodes, Some(&next));
        script.push(Exchange::answer(query(cursor.as_deref()), 0, ok(body)));
    }
    script.extend((0..10).map(|index| statuses(index + 1, true, index * 100..(index + 1) * 100)));
    script.extend((0..9).map(|index| statuses(index + 1, true, index * 100..(index + 1) * 100)));
    script.push(pull());
    let checks = read(script).expect("the checks");
    let incomplete = Incomplete {
        check_runs: true,
        statuses: true,
        ..none
    };
    assert_eq!(checks.incomplete(), Some(incomplete));
}

#[test]
fn a_concealed_check_run_makes_the_list_incomplete() {
    let mut body = rollup_body("SUCCESS", 2, &[job(1), Value::Null], None);
    body["errors"] = json!([{"type":"FORBIDDEN", "message":"Resource not accessible",
        "path":["repository", "object", "statusCheckRollup", "contexts", "nodes", 1]}]);
    let checks = read(vec![
        pull(),
        runs(1, false, 0, 0..0),
        rollup(body),
        statuses(1, false, 0..0),
        pull(),
    ])
    .expect("the checks");
    assert!(
        checks
            .incomplete()
            .is_some_and(|missing| missing.check_runs)
    );
}

#[test]
fn a_commit_without_a_rollup_has_none() {
    let checks = read(vec![
        pull(),
        runs(1, false, 0, 0..0),
        rollup(json!({"data":{"repository":{"object":{"statusCheckRollup":null}}}})),
        statuses(1, false, 0..0),
        pull(),
    ])
    .expect("the checks");
    assert_eq!((checks.rollup.as_ref(), checks.incomplete()), (None, None));
}

#[test]
fn graphql_errors_and_unreadable_bodies_are_typed() {
    let error = |kind: &str| json!({"data":null, "errors":[{"type":kind, "path":["repository"]}]});
    let before = || vec![pull(), runs(1, false, 0, 0..0)];
    for (body, failure) in [
        (error("FORBIDDEN"), Failure::AccessDenied),
        (error("NOT_FOUND"), Failure::NotFound),
        (
            error("RATE_LIMITED"),
            Failure::RateLimited { retry_at: None },
        ),
        (error("SOMETHING_WENT_WRONG"), Failure::Unavailable),
        (json!({"data":{"repository":null}}), Failure::InvalidAnswer),
        (json!({"data":{}, "errors":"?"}), Failure::InvalidAnswer),
    ] {
        let script = [before(), vec![rollup(body)]].concat_scripts();
        assert_eq!(read(script), Err(failure));
    }
    let unlisted = page(
        "/repos/octo/widgets/actions/runs?head_sha=aaa",
        1,
        false,
        json!({"workflow_runs":[]}),
    );
    assert_eq!(read(vec![pull(), unlisted]), Err(Failure::InvalidAnswer));
    let another = reads_pull(json!({"number":4}));
    assert_eq!(read(vec![another]), Err(Failure::InvalidAnswer));
}

#[test]
fn a_pull_request_is_open_closed_or_merged() {
    for (changes, state) in [
        (json!({}), PullState::Open),
        (json!({"state":"closed"}), PullState::Closed),
        (json!({"state":"closed", "merged":true}), PullState::Merged),
    ] {
        let checks = read(vec![
            pull(),
            runs(1, false, 0, 0..0),
            one_job(),
            statuses(1, false, 0..0),
            reads_pull(changes),
        ]);
        assert_eq!(checks.expect("the checks").pull.state, state);
    }
}
