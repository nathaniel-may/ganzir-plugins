//! Writes that set a state refuse what GitHub won't do and read the state back.

use ganzir_github_pull_requests::{
    AddAssignees, AddAssigneesRefusal, AddLabels, AddLabelsRefusal, ChangeBase, ChangeBaseRefusal,
    ClosePullRequest, CloseRefusal, ConvertToDraft, ConvertToDraftRefusal, EditPullRequest,
    EditRefusal, MarkReadyRefusal, RemoveAssignees, RemoveAssigneesRefusal, RemoveLabel,
    RemoveLabelRefusal, RemoveReviewerRequests, RemoveReviewersRefusal, ReopenPullRequest,
    ReopenRefusal, RequestReviewers, RequestReviewersRefusal,
};

use super::support::*;
use super::*;

tested! {
    EditMessages: EditPullRequest,
    BaseMessages: ChangeBase,
    CloseMessages: ClosePullRequest,
    ReopenMessages: ReopenPullRequest,
    DraftMessages: ConvertToDraft,
    MarkReadyMessages: MarkReady,
    RequestReviewersMessages: RequestReviewers,
    RemoveReviewersMessages: RemoveReviewerRequests,
    AddLabelsMessages: AddLabels,
    RemoveLabelMessages: RemoveLabel,
    AddAssigneesMessages: AddAssignees,
    RemoveAssigneesMessages: RemoveAssignees,
}

fn refused<T, F>(refusal: F) -> WriteAnswer<T, F> {
    WriteAnswer::NotDone(Failure::Operation(refusal))
}

fn patch(body: Value) -> HttpCall {
    call(Method::Patch, PULL, body)
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|&name| name.into()).collect()
}

#[test]
fn an_edit_changes_only_the_fields_it_names() {
    let edit = |title: Option<&str>, body: Option<&str>| EditPullRequest {
        repo: repo(),
        number: 3,
        title: title.map(Into::into),
        body: body.map(Into::into),
    };
    for (operation, fields) in [
        (edit(Some("New"), None), json!({"title":"New"})),
        (edit(None, Some("")), json!({"body":""})),
        (
            edit(Some("New"), Some("Text")),
            json!({"title":"New", "body":"Text"}),
        ),
    ] {
        let after = pull_with(fields.clone());
        let script = vec![says(patch(fields.clone()), 200, after.clone()).landing_after(0)];
        let WriteAnswer::Done(pull) = answer(operation.clone(), script) else {
            panic!("edited");
        };
        let found = lost_replies(
            &operation,
            Vec::new,
            &patch(fields),
            &pull_path(),
            &pull_with(json!({})),
            &after,
        );
        assert_eq!(found, pull);
    }
    for (after, title, body) in [
        (json!({}), true, true),
        (json!({"title":" New "}), false, true),
        (json!({"body":"Text"}), true, false),
    ] {
        let write = patch(json!({"title":"New", "body":"Text"}));
        let script = vec![says(write, 200, pull_with(after))];
        assert_eq!(
            answer(edit(Some("New"), Some("Text")), script),
            refused(EditRefusal::NotApplied { title, body })
        );
    }
    // GitHub may tidy line endings and the end of a description, and nothing else.
    for (sent, stored, done) in [
        ("a\n\nb", "a\r\n\r\nb", true),
        ("a\r\nb\rc", "a\nb\nc", true),
        ("a \n \n\n", "a", true),
        ("a", "a\r\n", true),
        (" \n", "", true),
        ("a  \nb", "a\nb", false),
        ("a\n\nb", "a\nb", false),
        (" a", "a", false),
        ("a\n-", "a", false),
    ] {
        let after = pull_with(json!({"body":stored}));
        let script = vec![says(patch(json!({"body":sent})), 200, after.clone())];
        let direct = answer(edit(None, Some(sent)), script);
        let lost = vec![
            Exchange::lost(patch(json!({"body":sent})), 1, Some(0)),
            reads_pull(json!({"body":stored})),
        ];
        if done {
            assert!(matches!(direct, WriteAnswer::Done(_)), "{sent:?}");
            let found = answer(edit(None, Some(sent)), lost);
            assert!(matches!(found, WriteAnswer::Done(_)), "{sent:?}");
        } else {
            let title = false;
            let refusal = refused(EditRefusal::NotApplied { title, body: true });
            assert_eq!(direct, refusal, "{sent:?}");
        }
    }
    // GitHub reports a cleared description as null.
    let cleared = vec![
        Exchange::lost(patch(json!({"body":""})), 1, Some(0)),
        reads_pull(json!({"body":null})),
    ];
    assert!(matches!(
        answer(edit(None, Some("")), cleared),
        WriteAnswer::Done(_)
    ));
    assert_eq!(
        answer(edit(None, None), vec![]),
        refused(EditRefusal::NothingToChange)
    );
}

#[test]
fn a_base_changes_only_while_the_pull_request_is_open() {
    let operation = ChangeBase {
        repo: repo(),
        number: 3,
        base: "next".into(),
    };
    let write = patch(json!({"base":"next"}));
    let after = pull_with(json!({"base":{"ref":"next", "sha":"ccc"}}));
    let script = vec![
        reads_pull(json!({})),
        says(write.clone(), 200, after.clone()),
    ];
    assert!(
        matches!(answer(operation.clone(), script), WriteAnswer::Done(pull) if pull.base.name == "next")
    );
    lost_replies(
        &operation,
        || vec![reads_pull(json!({}))],
        &write,
        &pull_path(),
        &pull_with(json!({})),
        &after,
    );
    let closed = vec![reads_pull(json!({"state":"closed"}))];
    assert_eq!(
        answer(operation.clone(), closed),
        refused(ChangeBaseRefusal::NotOpen)
    );

    let errors = json!({"message":"Validation Failed",
        "errors":[{"field":"base", "code":"invalid", "message":"no such branch"}, "other",
            {"field":"base", "code":"invalid"}]});
    let missing = vec![reads_pull(json!({})), says(write, 422, errors)];
    assert_eq!(
        answer(operation, missing),
        WriteAnswer::NotDone(Failure::Refused {
            status: 422,
            message: "Validation Failed: no such branch; other; base is invalid".into()
        })
    );
}

#[test]
fn closing_refuses_a_merged_pull_request_before_or_during_the_write() {
    let operation = ClosePullRequest {
        repo: repo(),
        number: 3,
    };
    let write = patch(json!({"state":"closed"}));
    let open = || vec![reads_pull(json!({}))];
    let closed = pull_with(json!({"state":"closed"}));
    let merged = || json!({"state":"closed", "merged":true});

    let script = vec![
        reads_pull(json!({})),
        says(write.clone(), 200, closed.clone()),
    ];
    assert!(
        matches!(answer(operation.clone(), script), WriteAnswer::Done(pull) if pull.state == "closed")
    );
    lost_replies(
        &operation,
        open,
        &write,
        &pull_path(),
        &pull_with(json!({})),
        &closed,
    );
    for script in [
        vec![reads_pull(merged())],
        vec![
            reads_pull(json!({})),
            says(write.clone(), 200, pull_with(merged())),
        ],
        vec![
            reads_pull(json!({})),
            Exchange::lost(write, 1, None),
            reads_pull(merged()),
        ],
    ] {
        assert_eq!(
            answer(operation.clone(), script),
            refused(CloseRefusal::Merged)
        );
    }
}

#[test]
fn reopening_names_why_github_wont() {
    let operation = ReopenPullRequest {
        repo: repo(),
        number: 3,
    };
    let write = patch(json!({"state":"open"}));
    let closed = || vec![reads_pull(json!({"state":"closed"}))];
    let open = pull_with(json!({}));

    let mut script = closed();
    script.push(says(write.clone(), 200, open.clone()));
    assert!(
        matches!(answer(operation.clone(), script), WriteAnswer::Done(pull) if pull.state == "open")
    );
    lost_replies(
        &operation,
        closed,
        &write,
        &pull_path(),
        &pull_with(json!({"state":"closed"})),
        &open,
    );
    let merged = vec![reads_pull(json!({"state":"closed", "merged":true}))];
    assert_eq!(
        answer(operation.clone(), merged),
        refused(ReopenRefusal::Merged)
    );

    let mut script = closed();
    let gone = json!({"message":"Validation Failed", "errors":[{"message":"the branch is gone"}]});
    script.push(says(write.clone(), 422, gone));
    assert_eq!(
        answer(operation.clone(), script),
        refused(ReopenRefusal::NotReopenable {
            reason: "Validation Failed: the branch is gone".into()
        })
    );
    // Other refusals keep their shared meaning.
    let mut script = closed();
    script.push(says(write, 404, Value::Null));
    assert_eq!(
        answer(operation, script),
        WriteAnswer::NotDone(Failure::NotFound)
    );
}

fn set_draft(mutation: &str) -> HttpCall {
    HttpCall::post(
        "/graphql",
        json!({
            "query": format!("mutation($id: ID!) {{ {mutation}(input: {{ pullRequestId: $id }}) {{ pullRequest {{ id isDraft }} }} }}"),
            "variables": {"id":"PR_3"}
        }),
    )
}

#[test]
fn a_pull_request_moves_in_and_out_of_draft() {
    let convert = ConvertToDraft {
        repo: repo(),
        number: 3,
    };
    let mutation = "convertPullRequestToDraft";
    let write = set_draft(mutation);
    let ready = || vec![reads_pull(json!({"draft":false}))];
    let payload = json!({"data":{mutation:{"pullRequest":{"id":"PR_3", "isDraft":true}}}});

    let mut script = ready();
    script.push(says(write.clone(), 200, payload));
    assert_eq!(answer(convert.clone(), script), WriteAnswer::Done(()));
    lost_replies(
        &convert,
        ready,
        &write,
        &pull_path(),
        &pull_with(json!({"draft":false})),
        &pull_with(json!({"draft":true})),
    );
    let draft = vec![reads_pull(json!({"draft":true}))];
    assert_eq!(
        answer(convert.clone(), draft),
        refused(ConvertToDraftRefusal::AlreadyDraft)
    );

    for data in [json!({mutation:null}), Value::Null] {
        let mut script = ready();
        let errors = json!([{"type":"UNPROCESSABLE", "message":"drafts are not supported"}]);
        script.push(says(
            write.clone(),
            200,
            json!({"data":data, "errors":errors}),
        ));
        let WriteAnswer::NotDone(Failure::Refused { message, .. }) =
            answer(convert.clone(), script)
        else {
            panic!("refused");
        };
        assert_eq!(message, "drafts are not supported");
    }

    let mark = MarkReady {
        repo: repo(),
        number: 3,
    };
    lost_replies(
        &mark,
        || vec![reads_pull(json!({"draft":true}))],
        &set_draft("markPullRequestReadyForReview"),
        &pull_path(),
        &pull_with(json!({"draft":true})),
        &pull_with(json!({"draft":false})),
    );
    assert_eq!(
        answer(mark, ready()),
        refused(MarkReadyRefusal::AlreadyReady)
    );
}

fn reviewers(users: &[&str], teams: &[&str]) -> Value {
    let users: Vec<_> = users.iter().map(|login| json!({"login":login})).collect();
    let teams: Vec<_> = teams.iter().map(|slug| json!({"slug":slug})).collect();
    pull_with(json!({"requested_reviewers":users, "requested_teams":teams}))
}

#[test]
fn review_requests_name_the_reviewers_github_ignored() {
    let request = RequestReviewers {
        repo: repo(),
        number: 3,
        users: names(&["Mona", "hubot"]),
        teams: names(&["core"]),
    };
    let write = call(
        Method::Post,
        &format!("{PULL}/requested_reviewers"),
        json!({"reviewers":["Mona", "hubot"], "team_reviewers":["core"]}),
    );
    let all = reviewers(&["mona", "hubot", "other"], &["core"]);
    let run = |body| answer(request.clone(), vec![says(write.clone(), 201, body)]);
    assert_eq!(run(all.clone()), WriteAnswer::Done(()));
    assert_eq!(
        run(reviewers(&["mona"], &[])),
        refused(RequestReviewersRefusal::NotRequested {
            users: names(&["hubot"]),
            teams: names(&["core"]),
        })
    );
    lost_replies(
        &request,
        Vec::new,
        &write,
        &pull_path(),
        &reviewers(&["mona"], &[]),
        &all,
    );
    let nobody = RequestReviewers {
        users: vec![],
        teams: vec![],
        ..request
    };
    assert_eq!(
        answer(nobody, vec![]),
        refused(RequestReviewersRefusal::NobodyNamed)
    );
}

#[test]
fn withdrawn_review_requests_name_the_reviewers_who_stayed() {
    let remove = RemoveReviewerRequests {
        repo: repo(),
        number: 3,
        users: names(&["Mona", "hubot"]),
        teams: names(&["core"]),
    };
    let write = call(
        Method::Delete,
        &format!("{PULL}/requested_reviewers"),
        json!({"reviewers":["Mona", "hubot"], "team_reviewers":["core"]}),
    );
    let run = |body| answer(remove.clone(), vec![says(write.clone(), 200, body)]);
    assert_eq!(run(reviewers(&["other"], &[])), WriteAnswer::Done(()));
    assert_eq!(
        run(reviewers(&["mona"], &["core"])),
        refused(RemoveReviewersRefusal::StillRequested {
            users: names(&["Mona"]),
            teams: names(&["core"]),
        })
    );
    lost_replies(
        &remove,
        Vec::new,
        &write,
        &pull_path(),
        &reviewers(&["mona"], &["core"]),
        &reviewers(&[], &[]),
    );
    let nobody = RemoveReviewerRequests {
        users: vec![],
        teams: vec![],
        ..remove
    };
    assert_eq!(
        answer(nobody, vec![]),
        refused(RemoveReviewersRefusal::NobodyNamed)
    );
}

fn assigned(logins: &[&str]) -> Value {
    let users: Vec<_> = logins.iter().map(|login| json!({"login":login})).collect();
    json!({"number":3, "assignees":users})
}

#[test]
fn assignments_name_the_users_github_ignored() {
    let add = AddAssignees {
        repo: repo(),
        number: 3,
        users: names(&["Mona", "stranger"]),
    };
    let path = format!("{ISSUE}/assignees");
    let write = call(
        Method::Post,
        &path,
        json!({"assignees":["Mona", "stranger"]}),
    );
    let before = || vec![reads_pull(json!({}))];
    let run = |body| {
        let mut script = before();
        script.push(says(write.clone(), 201, body));
        answer(add.clone(), script)
    };
    assert_eq!(run(assigned(&["mona", "stranger"])), WriteAnswer::Done(()));
    assert_eq!(
        run(assigned(&["mona"])),
        refused(AddAssigneesRefusal::NotAssigned {
            users: names(&["stranger"])
        })
    );
    lost_replies(
        &add,
        before,
        &write,
        &pull_path(),
        &assigned(&["mona"]),
        &assigned(&["mona", "stranger"]),
    );
    let nobody = AddAssignees {
        users: vec![],
        ..add
    };
    assert_eq!(
        answer(nobody, vec![]),
        refused(AddAssigneesRefusal::NobodyNamed)
    );
}

#[test]
fn unassignments_name_the_users_who_stayed() {
    let remove = RemoveAssignees {
        repo: repo(),
        number: 3,
        users: names(&["Mona", "hubot"]),
    };
    let path = format!("{ISSUE}/assignees");
    let write = call(
        Method::Delete,
        &path,
        json!({"assignees":["Mona", "hubot"]}),
    );
    let before = || vec![reads_pull(json!({}))];
    let run = |body| {
        let mut script = before();
        script.push(says(write.clone(), 200, body));
        answer(remove.clone(), script)
    };
    assert_eq!(run(assigned(&["other"])), WriteAnswer::Done(()));
    assert_eq!(
        run(assigned(&["mona"])),
        refused(RemoveAssigneesRefusal::StillAssigned {
            users: names(&["Mona"])
        })
    );
    lost_replies(
        &remove,
        before,
        &write,
        &pull_path(),
        &assigned(&["mona"]),
        &assigned(&[]),
    );
    let nobody = RemoveAssignees {
        users: vec![],
        ..remove
    };
    assert_eq!(
        answer(nobody, vec![]),
        refused(RemoveAssigneesRefusal::NobodyNamed)
    );
}

fn labels(labels: &[&str]) -> Value {
    labels.iter().map(|name| json!({"name":name})).collect()
}

fn label_lookup(name: &str, status: u16) -> Exchange {
    let path = format!("/repos/octo/widgets/labels/{name}");
    says(HttpCall::get(path), status, json!({"name":"needs review"}))
}

#[test]
fn labels_are_looked_up_before_any_is_added() {
    let add = AddLabels {
        repo: repo(),
        number: 3,
        labels: names(&["Bug", "Needs Review"]),
    };
    let write = call(
        Method::Post,
        &format!("{ISSUE}/labels"),
        json!({"labels":["Bug", "Needs Review"]}),
    );
    // The pull request already has one label, so only the other needs a lookup.
    let before = || {
        vec![
            reads_pull(json!({"labels":labels(&["bug"])})),
            label_lookup("Needs%20Review", 200),
        ]
    };
    let run = |body| {
        let mut script = before();
        script.push(says(write.clone(), 200, body));
        answer(add.clone(), script)
    };
    assert_eq!(run(labels(&["bug", "needs review"])), WriteAnswer::Done(()));
    assert_eq!(
        run(labels(&["bug"])),
        refused(AddLabelsRefusal::NotAdded {
            labels: names(&["Needs Review"])
        })
    );
    lost_replies(
        &add,
        before,
        &write,
        &pull_path(),
        &pull_with(json!({"labels":labels(&["bug"])})),
        &pull_with(json!({"labels":labels(&["bug", "needs review"])})),
    );

    let unknown = AddLabels {
        labels: names(&["a", "Needs Review", "b"]),
        ..add.clone()
    };
    let script = vec![
        reads_pull(json!({"labels":[]})),
        label_lookup("b", 404),
        label_lookup("Needs%20Review", 200),
        label_lookup("a", 404),
    ];
    assert_eq!(
        answer(unknown, script),
        refused(AddLabelsRefusal::NoSuchLabels {
            labels: names(&["a", "b"])
        })
    );
    // A missing pull request isn't a missing label.
    let script = vec![says(pull_path(), 404, Value::Null)];
    assert_eq!(
        answer(add.clone(), script),
        WriteAnswer::NotDone(Failure::NotFound)
    );
    let nothing = AddLabels {
        labels: vec![],
        ..add
    };
    assert_eq!(
        answer(nothing, vec![]),
        refused(AddLabelsRefusal::NothingNamed)
    );
}

#[test]
fn removing_a_label_says_when_there_was_none() {
    let remove = RemoveLabel {
        repo: repo(),
        number: 3,
        label: "Needs Review".into(),
    };
    let write = HttpCall {
        method: Method::Delete,
        path: format!("{ISSUE}/labels/Needs%20Review"),
        body: None,
    };
    let before = || {
        vec![reads_pull(
            json!({"labels":labels(&["needs review", "bug"])}),
        )]
    };
    let run = |status, body| {
        let mut script = before();
        script.push(says(write.clone(), status, body));
        answer(remove.clone(), script)
    };
    assert_eq!(run(200, labels(&["bug"])), WriteAnswer::Done(()));
    assert_eq!(
        run(200, labels(&["needs review"])),
        refused(RemoveLabelRefusal::StillPresent)
    );
    assert_eq!(
        run(404, Value::Null),
        refused(RemoveLabelRefusal::NotPresent)
    );
    lost_replies(
        &remove,
        before,
        &write,
        &pull_path(),
        &pull_with(json!({"labels":labels(&["needs review"])})),
        &pull_with(json!({"labels":[]})),
    );
    let absent = vec![reads_pull(json!({"labels":[]}))];
    assert_eq!(
        answer(remove, absent),
        refused(RemoveLabelRefusal::NotPresent)
    );
}

#[test]
fn a_label_that_would_address_something_else_is_never_sent() {
    for label in ["", ".", ".."] {
        let remove = RemoveLabel {
            repo: repo(),
            number: 3,
            label: label.into(),
        };
        assert_eq!(
            answer(remove, vec![]),
            WriteAnswer::NotDone(Failure::InvalidStep)
        );
        let add = AddLabels {
            repo: repo(),
            number: 3,
            labels: names(&[label]),
        };
        assert_eq!(
            answer(add, vec![]),
            WriteAnswer::NotDone(Failure::InvalidStep)
        );
    }
}
