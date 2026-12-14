//! Each operation's requests, bodies and exact permissions on the wire.

use ganzir_github::{Level, Method, Permission, permissions};
use ganzir_github_pull_requests::{
    AddAssignees, AddLabels, AllChecksPass, ApprovePullRequest, ChangeBase, ClosePullRequest,
    ConvertToDraft, DraftComment, EditPullRequest, ListComments, ListCommits, ListPullRequests,
    ListReviewComments, ListReviews, MergeMethod, MergePullRequest, MergedPullRequest, ReadChecks,
    RemoveAssignees, RemoveLabel, RemoveReviewerRequests, ReopenPullRequest, RequestChanges,
    RequestReviewers, Rule, Side, StateFilter, SubmitCommentReview, Verdict, WorkflowChanges,
};

use super::*;

type Script = Vec<(HttpCall, Reply)>;

trait Tested: Operation {
    fn run(self, permissions: Permissions, script: Script) -> Output<Self>;
}

macro_rules! tested {
    ($($messages:ident: $operation:ty),* $(,)?) => {$(
        operation_messages!($messages: $operation);
        impl Tested for $operation {
            fn run(self, permissions: Permissions, script: Script) -> Output<Self> {
                execute::<_, $messages>(self, permissions, script, 400, "").0
            }
        }
    )*};
}

tested! {
    ChecksMessages: ReadChecks,
    PullsMessages: ListPullRequests,
    CommitsMessages: ListCommits,
    ReviewsMessages: ListReviews,
    CommentsMessages: ListComments,
    LineCommentsMessages: ListReviewComments,
    EditMessages: EditPullRequest,
    BaseMessages: ChangeBase,
    CloseMessages: ClosePullRequest,
    ReopenMessages: ReopenPullRequest,
    DraftMessages: ConvertToDraft,
    ApproveMessages: ApprovePullRequest,
    ChangesMessages: RequestChanges,
    CommentReviewMessages: SubmitCommentReview,
    RequestReviewersMessages: RequestReviewers,
    RemoveReviewersMessages: RemoveReviewerRequests,
    AddLabelsMessages: AddLabels,
    RemoveLabelMessages: RemoveLabel,
    AddAssigneesMessages: AddAssignees,
    RemoveAssigneesMessages: RemoveAssignees,
    MergeMessages: MergePullRequest,
}

fn pull_with(changes: Value) -> Value {
    let mut pull = pull();
    pull["merged"] = json!(false);
    for (name, value) in changes.as_object().unwrap() {
        pull[name] = value.clone();
    }
    pull
}

fn sends(method: Method, path: &str, body: Value, status: u16, reply: Value) -> (HttpCall, Reply) {
    let call = HttpCall {
        method,
        path: path.into(),
        body: (!body.is_null()).then_some(body),
    };
    (call, json_response(status, reply))
}

fn users(logins: &[&str]) -> Value {
    logins.iter().map(|login| json!({"login":login})).collect()
}

#[test]
fn lists_ask_only_to_read() {
    let list = ListPullRequests {
        repo: repo(),
        state: StateFilter::Open,
        head: Some("change".into()),
        base: Some("main".into()),
        limit: 5,
    };
    let path =
        "/repos/octo/widgets/pulls?state=open&head=octo%3Achange&base=main&per_page=100&page=1";
    let listed = list.run(READ, vec![get(path, json!([pull()]))]).unwrap();
    assert_eq!((listed.items.len(), listed.more), (1, false));

    let list = ListCommits {
        repo: repo(),
        number: 3,
        limit: 5,
    };
    let counted = || get(PULL, pull_with(json!({"commits":1})));
    let commit = json!({"sha":"head", "html_url":"https://example.com/k",
        "commit":{"message":"Change"}, "author":{"login":"mona", "id":1}});
    let path = format!("{PULL}/commits?per_page=100&page=1");
    let script = vec![counted(), get(&path, json!([commit])), counted()];
    let listed = list.run(READ, script).unwrap();
    assert_eq!((listed.items.len(), listed.more), (1, false));

    let list = ListReviews {
        repo: repo(),
        number: 3,
        limit: 5,
    };
    let path = format!("{PULL}/reviews?per_page=100&page=1");
    assert!(
        list.run(READ, vec![get(&path, json!([]))])
            .unwrap()
            .items
            .is_empty()
    );

    let list = ListReviewComments {
        repo: repo(),
        number: 3,
        limit: 5,
    };
    let path = format!("{PULL}/comments?per_page=100&page=1");
    assert!(
        list.run(READ, vec![get(&path, json!([]))])
            .unwrap()
            .items
            .is_empty()
    );
}

#[test]
fn a_list_follows_the_link_header_and_rechecks_its_first_page() {
    let comment = |id: usize| {
        json!({"id":id, "html_url":"https://example.com/c", "user":null, "body":"hello",
            "created_at":"2026-12-11T00:00:00Z", "updated_at":"2026-12-11T00:00:00Z"})
    };
    let first = || {
        let next = "<https://example.invalid/page2>; rel=\"next\"";
        (
            HttpCall::get(format!("{COMMENTS}?per_page=100&page=1")),
            Reply::Json(200, (0..100).map(comment).collect(), vec![("Link", next)]),
        )
    };
    let second = get(
        &format!("{COMMENTS}?per_page=100&page=2"),
        json!([comment(100)]),
    );
    let list = ListComments {
        repo: repo(),
        number: 3,
        limit: 200,
    };
    let listed = list.run(READ, vec![first(), second, first()]).unwrap();
    assert_eq!((listed.items.len(), listed.more), (101, false));
}

#[test]
fn checks_are_read_over_several_pages_of_each_kind() {
    const CHECKS: Permissions = permissions![
        (Permission::ACTIONS, Level::Read),
        (Permission::CHECKS, Level::Read),
        (Permission::CONTENTS, Level::Read),
        (Permission::PULL_REQUESTS, Level::Read),
        (Permission::STATUSES, Level::Read),
    ];
    let paged = |path: &str, page: usize, next: bool, body: Value| {
        let delimiter = if path.contains('?') { '&' } else { '?' };
        let call = HttpCall::get(format!("{path}{delimiter}per_page=100&page={page}"));
        let link = ("Link", "<https://example.invalid/next>; rel=\"next\"");
        let headers = if next { vec![link] } else { vec![] };
        (call, Reply::Json(200, body, headers))
    };
    let runs = |page, next, ids: std::ops::Range<u64>| {
        let runs: Vec<_> = ids
            .map(|id| {
                json!({"id":id, "workflow_id":1, "name":"CI", "event":"push", "run_number":id,
                    "run_attempt":1, "status":"completed", "conclusion":"success"})
            })
            .collect();
        let path = "/repos/octo/widgets/actions/runs?head_sha=head";
        paged(
            path,
            page,
            next,
            json!({"total_count":101, "workflow_runs":runs}),
        )
    };
    let statuses = |page, next, ids: std::ops::Range<u64>| {
        let statuses: Vec<_> = ids
            .map(|id| json!({"id":id, "context":id.to_string(), "state":"success", "creator":null}))
            .collect();
        let path = "/repos/octo/widgets/commits/head/statuses";
        paged(path, page, next, json!(statuses))
    };
    let check_runs = |after: Option<&str>, next: Option<&str>, ids: std::ops::Range<u64>| {
        let nodes: Vec<_> = ids
            .map(|id| {
                json!({"__typename":"CheckRun", "id":format!("CR_{id}"), "name":"test",
                    "status":"COMPLETED", "conclusion":"SUCCESS", "checkSuite":{
                        "status":"COMPLETED", "conclusion":"SUCCESS",
                        "workflowRun":{"databaseId":101}}})
            })
            .collect();
        let variables = json!({"owner":"octo", "name":"widgets", "sha":"head", "after":after});
        let reply = json!({"data":{"repository":{"object":{"statusCheckRollup":{
            "state":"SUCCESS", "contexts":{"checkRunCount":101,
                "checkRunCountsByState":[{"state":"SUCCESS", "count":101}],
                "pageInfo":{"hasNextPage":next.is_some(), "endCursor":next},
                "nodes":nodes}}}}}});
        let body = json!({"query":CHECK_RUNS, "variables":variables});
        sends(Method::Post, "/graphql", body, 200, reply)
    };
    let open = || get(PULL, pull_with(json!({"draft":false})));
    let read = ReadChecks {
        repo: repo(),
        number: 3,
    };
    let script = vec![
        open(),
        runs(1, true, 1..101),
        runs(2, false, 101..102),
        check_runs(None, Some("next"), 0..100),
        check_runs(Some("next"), None, 100..101),
        statuses(1, true, 0..100),
        statuses(2, false, 100..101),
        statuses(1, true, 0..100),
        open(),
    ];
    let checks = read.run(CHECKS, script).unwrap();
    assert_eq!(checks.workflow_runs.items.len(), 101);
    assert_eq!(checks.rollup.as_ref().unwrap().check_runs.items.len(), 101);
    assert_eq!(checks.statuses.items.len(), 101);
    assert_eq!(checks.incomplete(), None);
    let verdict = AllChecksPass::default().judge(&checks, 0);
    assert_eq!(verdict, Verdict::GoodEnough);
}

const CHECK_RUNS: &str = "query($owner: String!, $name: String!, $sha: GitObjectID!, $after: String) { \
repository(owner: $owner, name: $name) { object(oid: $sha) { ... on Commit { \
statusCheckRollup { state contexts(first: 100, after: $after) { \
checkRunCount checkRunCountsByState { state count } pageInfo { hasNextPage endCursor } \
nodes { __typename ... on CheckRun { id name status conclusion \
checkSuite { app { databaseId slug } status conclusion workflowRun { databaseId } } } } } } } } } }";

#[test]
fn changes_patch_only_what_they_name() {
    let edit = EditPullRequest {
        repo: repo(),
        number: 3,
        title: Some("New".into()),
        body: None,
    };
    let after = pull_with(json!({"title":"New"}));
    let write = sends(Method::Patch, PULL, json!({"title":"New"}), 200, after);
    assert!(matches!(edit.run(WRITE, vec![write]), WriteAnswer::Done(pull) if pull.title == "New"));

    let change = ChangeBase {
        repo: repo(),
        number: 3,
        base: "next".into(),
    };
    let after = pull_with(json!({"base":{"ref":"next", "sha":"b"}}));
    let write = sends(Method::Patch, PULL, json!({"base":"next"}), 200, after);
    let script = vec![get(PULL, pull_with(json!({}))), write];
    assert!(matches!(change.run(WRITE, script), WriteAnswer::Done(_)));

    let closed = || pull_with(json!({"state":"closed"}));
    let close = ClosePullRequest {
        repo: repo(),
        number: 3,
    };
    let write = sends(
        Method::Patch,
        PULL,
        json!({"state":"closed"}),
        200,
        closed(),
    );
    let script = vec![get(PULL, pull_with(json!({}))), write];
    assert!(matches!(close.run(WRITE, script), WriteAnswer::Done(_)));

    let reopen = ReopenPullRequest {
        repo: repo(),
        number: 3,
    };
    let write = sends(
        Method::Patch,
        PULL,
        json!({"state":"open"}),
        200,
        pull_with(json!({})),
    );
    let script = vec![get(PULL, closed()), write];
    assert!(matches!(reopen.run(WRITE, script), WriteAnswer::Done(_)));

    let convert = ConvertToDraft {
        repo: repo(),
        number: 3,
    };
    let query = "mutation($id: ID!) { convertPullRequestToDraft(input: { pullRequestId: $id }) { pullRequest { id isDraft } } }";
    let write = sends(
        Method::Post,
        "/graphql",
        json!({"query":query, "variables":{"id":"PR_3"}}),
        200,
        json!({"data":{"convertPullRequestToDraft":{"pullRequest":{"id":"PR_3", "isDraft":true}}}}),
    );
    let script = vec![get(PULL, pull_with(json!({"draft":false}))), write];
    assert_eq!(convert.run(READY, script), WriteAnswer::Done(()));
}

#[test]
fn a_refused_reopening_keeps_githubs_validation_message() {
    let reopen = ReopenPullRequest {
        repo: repo(),
        number: 3,
    };
    for (detail, expected) in [
        (
            "the branch is gone".to_owned(),
            "Validation Failed: the branch is gone",
        ),
        (format!("the branch is gone {TOKEN}"), "<redacted>"),
    ] {
        let reply = json!({"message":"Validation Failed", "errors":[{"resource":"PullRequest",
            "code":"custom", "field":"state", "message":detail}]});
        let script = vec![
            get(PULL, pull_with(json!({"state":"closed"}))),
            sends(Method::Patch, PULL, json!({"state":"open"}), 422, reply),
        ];
        assert_eq!(
            reopen.clone().run(WRITE, script),
            WriteAnswer::NotDone(Failure::Operation(
                ganzir_github_pull_requests::ReopenRefusal::NotReopenable {
                    reason: expected.into()
                }
            ))
        );
    }
}

#[test]
fn reviews_carry_their_verdict_commit_and_comments() {
    macro_rules! submits {
        ($operation:ident, $event:literal, $state:literal) => {{
            let comment = DraftComment {
                path: "a.rs".into(),
                body: "why?".into(),
                line: 9,
                side: Side::Right,
                start: Some((4, Side::Right)),
            };
            let review = $operation {
                repo: repo(),
                number: 3,
                head_sha: "head".into(),
                body: "text".into(),
                comments: vec![comment],
                bot_id: 7,
            };
            let write = sends(
                Method::Post,
                &format!("{PULL}/reviews"),
                json!({"commit_id":"head", "event":$event, "body":"text", "comments":[{
                    "path":"a.rs", "body":"why?", "line":9, "side":"RIGHT",
                    "start_line":4, "start_side":"RIGHT"}]}),
                200,
                json!({"id":2, "html_url":"https://example.com/r", "user":null, "state":$state,
                    "body":"text", "commit_id":"head"}),
            );
            let script = vec![get(PULL, pull()), write];
            assert!(matches!(review.run(WRITE, script), WriteAnswer::Done(review) if review.id == 2));
        }};
    }
    submits!(ApprovePullRequest, "APPROVE", "APPROVED");
    submits!(RequestChanges, "REQUEST_CHANGES", "CHANGES_REQUESTED");
    submits!(SubmitCommentReview, "COMMENT", "COMMENTED");
}

#[test]
fn reviewers_are_requested_and_removed_with_one_body_each() {
    let path = format!("{PULL}/requested_reviewers");
    let body = || json!({"reviewers":["mona"], "team_reviewers":["core"]});
    let requested =
        json!({"requested_reviewers":users(&["mona"]), "requested_teams":[{"slug":"core"}]});
    let request = RequestReviewers {
        repo: repo(),
        number: 3,
        users: vec!["mona".into()],
        teams: vec!["core".into()],
    };
    let write = sends(Method::Post, &path, body(), 201, pull_with(requested));
    assert_eq!(request.run(WRITE, vec![write]), WriteAnswer::Done(()));

    let remove = RemoveReviewerRequests {
        repo: repo(),
        number: 3,
        users: vec!["mona".into()],
        teams: vec!["core".into()],
    };
    let removed = pull_with(json!({"requested_reviewers":[], "requested_teams":[]}));
    let write = sends(Method::Delete, &path, body(), 200, removed);
    assert_eq!(remove.run(WRITE, vec![write]), WriteAnswer::Done(()));
}

#[test]
fn labels_and_assignees_use_the_issue_endpoints() {
    let issue = "/repos/octo/widgets/issues/3";
    let label = || json!([{"name":"needs review"}]);

    let add = AddLabels {
        repo: repo(),
        number: 3,
        labels: vec!["needs review".into()],
    };
    let script = vec![
        get(PULL, pull_with(json!({"labels":[]}))),
        get(
            "/repos/octo/widgets/labels/needs%20review",
            json!({"name":"needs review"}),
        ),
        sends(
            Method::Post,
            &format!("{issue}/labels"),
            json!({"labels":["needs review"]}),
            200,
            label(),
        ),
    ];
    assert_eq!(add.run(WRITE, script), WriteAnswer::Done(()));

    let remove = RemoveLabel {
        repo: repo(),
        number: 3,
        label: "needs review".into(),
    };
    let path = format!("{issue}/labels/needs%20review");
    let script = vec![
        get(PULL, pull_with(json!({"labels":label()}))),
        sends(Method::Delete, &path, Value::Null, 200, json!([])),
    ];
    assert_eq!(remove.run(WRITE, script), WriteAnswer::Done(()));

    let path = format!("{issue}/assignees");
    let body = || json!({"assignees":["mona"]});
    let assigned = |logins| json!({"number":3, "assignees":users(logins)});
    let add = AddAssignees {
        repo: repo(),
        number: 3,
        users: vec!["mona".into()],
    };
    let script = vec![
        get(PULL, pull()),
        sends(Method::Post, &path, body(), 201, assigned(&["mona"])),
    ];
    assert_eq!(add.run(WRITE, script), WriteAnswer::Done(()));

    let remove = RemoveAssignees {
        repo: repo(),
        number: 3,
        users: vec!["mona".into()],
    };
    let script = vec![
        get(PULL, pull()),
        sends(Method::Delete, &path, body(), 200, assigned(&[])),
    ];
    assert_eq!(remove.run(WRITE, script), WriteAnswer::Done(()));
}

#[test]
fn a_merge_reads_what_it_needs_then_sends_the_pinned_head() {
    const MERGE: Permissions = permissions![
        (Permission::CONTENTS, Level::Write),
        (Permission::PULL_REQUESTS, Level::Read),
    ];
    let merge = MergePullRequest {
        repo: repo(),
        number: 3,
        head_sha: "head".into(),
        methods: vec![MergeMethod::Merge, MergeMethod::Squash],
        commit_title: Some("Change".into()),
        commit_message: None,
        workflow_changes: WorkflowChanges::Refuse,
    };
    let read = || {
        let state = json!({"draft":false, "mergeable":true, "changed_files":1});
        get(PULL, pull_with(state))
    };
    let rules = json!([{"type":"required_linear_history"}]);
    let files = json!([{"filename":"src/lib.rs", "status":"modified"}]);
    let script = vec![
        read(),
        get("/repos/octo/widgets", json!({"allow_squash_merge":true})),
        get(
            "/repos/octo/widgets/rules/branches/main?per_page=100&page=1",
            rules,
        ),
        get(&format!("{PULL}/files?per_page=100&page=1"), files),
        read(),
        sends(
            Method::Put,
            &format!("{PULL}/merge"),
            json!({"sha":"head", "merge_method":"squash", "commit_title":"Change"}),
            200,
            json!({"sha":"merged", "merged":true, "message":"Pull Request successfully merged"}),
        ),
    ];
    assert_eq!(
        merge.run(MERGE, script),
        WriteAnswer::Done(MergedPullRequest {
            commit_sha: "merged".into(),
            method: MergeMethod::Squash,
        })
    );
}
