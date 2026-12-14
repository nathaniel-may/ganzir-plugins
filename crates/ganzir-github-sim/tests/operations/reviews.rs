//! Reviews pin a commit and are attributed after a lost reply.

use ganzir_github_pull_requests::{
    ApprovePullRequest, DraftComment, PostedReview, RequestChanges, ReviewRefusal, Side,
    SubmitCommentReview,
};

use super::support::*;
use super::*;

tested! {
    ApproveMessages: ApprovePullRequest,
    ChangesMessages: RequestChanges,
    CommentReviewMessages: SubmitCommentReview,
}

const REVIEWS: &str = "/repos/octo/widgets/pulls/3/reviews";
const SAME_SECOND: &str = "2026-12-11T00:00:10Z";

macro_rules! review {
    ($operation:ident) => {
        $operation {
            repo: repo(),
            number: 3,
            head_sha: "aaa".into(),
            body: "looks fine".into(),
            comments: comments(),
            bot_id: 7,
        }
    };
}

fn comments() -> Vec<DraftComment> {
    let line = DraftComment {
        path: "src/lib.rs".into(),
        body: "here".into(),
        line: 9,
        side: Side::Right,
        start: None,
    };
    let range = DraftComment {
        start: Some((4, Side::Left)),
        ..line.clone()
    };
    vec![line, range]
}

fn submit(event: &str) -> HttpCall {
    HttpCall::post(
        REVIEWS,
        json!({"commit_id":"aaa", "event":event, "body":"looks fine", "comments":[
            {"path":"src/lib.rs", "body":"here", "line":9, "side":"RIGHT"},
            {"path":"src/lib.rs", "body":"here", "line":9, "side":"RIGHT",
                "start_line":4, "start_side":"LEFT"},
        ]}),
    )
}

fn submitted(id: u64, state: &str, at: &str) -> Value {
    json!({"id":id, "html_url":format!("https://example.com/r{id}"), "user":{"login":"app[bot]", "id":7},
        "state":state, "body":"looks fine", "commit_id":"aaa", "submitted_at":at})
}

fn list(page: usize) -> HttpCall {
    HttpCall::get(format!("{REVIEWS}?per_page=100&page={page}"))
}

fn before() -> Vec<Exchange> {
    vec![reads_pull(json!({"user":{"id":1}}))]
}

fn posted(id: u64) -> PostedReview {
    PostedReview {
        id,
        url: format!("https://example.com/r{id}"),
    }
}

/// Checks what the three verdicts share.
fn check<O>(operation: O, moved: O, event: &str, state: &str)
where
    O: Tested<Mode = ganzir_github::Write, Output = PostedReview, Refusal = ReviewRefusal>,
{
    let write = submit(event);
    let review = submitted(2, state, SAME_SECOND);
    let mut script = before();
    script.push(says(write.clone(), 200, review.clone()));
    assert_eq!(
        answer(operation.clone(), script),
        WriteAnswer::Done(posted(2))
    );

    // Only the last differs from the write in nothing.
    let mut others = vec![submitted(1, state, "2026-12-11T00:00:09Z")];
    for (field, value) in [
        ("state", json!("DISMISSED")),
        ("body", json!("other")),
        ("commit_id", json!("bbb")),
        ("user", json!({"login":"mona", "id":1})),
    ] {
        let mut other = submitted(3, state, SAME_SECOND);
        other[field] = value;
        others.push(other);
    }
    let absent = json!(others);
    others.push(review.clone());
    let found = lost_replies(
        &operation,
        before,
        &write,
        &list(1),
        &absent,
        &json!(others),
    );
    assert_eq!(found, posted(2));

    let twice = json!([review.clone(), submitted(4, state, "2026-12-11T00:00:11Z")]);
    let mut script = before();
    script.extend([
        Exchange::lost(write.clone(), 1, Some(0)),
        says(list(1), 200, twice),
    ]);
    assert_eq!(answer(operation.clone(), script), WriteAnswer::Unknown);

    // Without a Date there is nothing to compare submission times with.
    let mut undated = ok(pull_with(json!({})));
    undated.date = None;
    let script = vec![
        Exchange::answer(pull_path(), 0, undated),
        Exchange::lost(write.clone(), 1, Some(0)),
    ];
    assert_eq!(answer(operation.clone(), script), WriteAnswer::Unknown);

    let mut first = ok(json!([submitted(1, state, "2026-12-10T00:00:00Z")]));
    first.next_page = true;
    let mut script = before();
    script.extend([
        Exchange::lost(write, 1, Some(0)),
        Exchange::answer(list(1), 0, first),
        says(list(2), 200, json!([review])),
    ]);
    assert_eq!(answer(operation, script), WriteAnswer::Done(posted(2)));

    assert_eq!(
        answer(moved, before()),
        WriteAnswer::NotDone(Failure::Operation(ReviewRefusal::HeadMoved {
            head: "aaa".into()
        }))
    );
}

#[test]
fn each_verdict_is_submitted_about_the_pinned_head() {
    let moved = ApprovePullRequest {
        head_sha: "old".into(),
        ..review!(ApprovePullRequest)
    };
    check(review!(ApprovePullRequest), moved, "APPROVE", "APPROVED");
    let moved = RequestChanges {
        head_sha: "old".into(),
        ..review!(RequestChanges)
    };
    check(
        review!(RequestChanges),
        moved,
        "REQUEST_CHANGES",
        "CHANGES_REQUESTED",
    );
    let moved = SubmitCommentReview {
        head_sha: "old".into(),
        ..review!(SubmitCommentReview)
    };
    check(review!(SubmitCommentReview), moved, "COMMENT", "COMMENTED");
}

#[test]
fn an_app_can_only_comment_on_its_own_pull_request() {
    let own = || vec![reads_pull(json!({"user":{"id":7}}))];
    let refused = WriteAnswer::NotDone(Failure::Operation(ReviewRefusal::OwnPullRequest));
    assert_eq!(answer(review!(ApprovePullRequest), own()), refused);
    assert_eq!(answer(review!(RequestChanges), own()), refused);
    let mut script = own();
    script.push(says(
        submit("COMMENT"),
        200,
        submitted(2, "COMMENTED", SAME_SECOND),
    ));
    assert_eq!(
        answer(review!(SubmitCommentReview), script),
        WriteAnswer::Done(posted(2))
    );
}

#[test]
fn only_an_approval_can_go_without_text() {
    let refused = WriteAnswer::NotDone(Failure::Operation(ReviewRefusal::EmptyBody));
    let changes = RequestChanges {
        body: " ".into(),
        ..review!(RequestChanges)
    };
    assert_eq!(answer(changes, vec![]), refused);
    let comment = SubmitCommentReview {
        body: String::new(),
        ..review!(SubmitCommentReview)
    };
    assert_eq!(answer(comment, vec![]), refused);

    let approve = ApprovePullRequest {
        body: String::new(),
        comments: vec![],
        ..review!(ApprovePullRequest)
    };
    let write = HttpCall::post(
        REVIEWS,
        json!({"commit_id":"aaa", "event":"APPROVE", "body":"", "comments":[]}),
    );
    let mut script = before();
    let mut review = submitted(2, "APPROVED", SAME_SECOND);
    review["body"] = Value::Null;
    script.extend([
        Exchange::lost(write, 1, Some(0)),
        says(list(1), 200, json!([review])),
    ]);
    assert_eq!(answer(approve, script), WriteAnswer::Done(posted(2)));
}

#[test]
fn a_handle_can_allow_comments_and_refuse_approval() -> Result<(), AccessError> {
    let access = Access::full()
        .limited(Repositories::Only(vec![repo()]))
        .allow::<SubmitCommentReview>()?
        .build();
    assert!(access.request(review!(SubmitCommentReview)).is_ok());
    assert_eq!(
        access.request(review!(ApprovePullRequest)),
        Err(AccessError::NotAllowed(ApprovePullRequest::REQUEST_NAME))
    );
    assert_eq!(
        access.request(review!(RequestChanges)),
        Err(AccessError::NotAllowed(RequestChanges::REQUEST_NAME))
    );
    Ok(())
}
