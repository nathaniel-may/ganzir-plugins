//! Lists say when there is more and refuse pages that shifted.

use ganzir_github_pull_requests::{
    ListComments, ListCommits, ListPullRequests, ListRefusal, ListReviewComments, ListReviews,
    Listed, StateFilter,
};

use super::support::*;
use super::*;

tested! {
    PullsMessages: ListPullRequests,
    CommitsMessages: ListCommits,
    ReviewsMessages: ListReviews,
    CommentsMessages: ListComments,
    LineCommentsMessages: ListReviewComments,
}

type Items = std::ops::Range<u64>;

fn page(path: &str, number: usize, items: Value, next_page: bool) -> Exchange {
    let delimiter = if path.contains('?') { '&' } else { '?' };
    let call = HttpCall::get(format!("{path}{delimiter}per_page=100&page={number}"));
    let mut answer = ok(items);
    answer.next_page = next_page;
    Exchange::answer(call, 0, answer)
}

fn shifted<T>(answer: &Result<Listed<T>, Failure<ListRefusal>>) -> bool {
    matches!(answer, Err(Failure::Operation(ListRefusal::Shifted)))
}

/// Checks the rules every list shares, for a list whose items have numeric IDs.
fn check<O, T>(
    path: &str,
    list: impl Fn(usize) -> O,
    item: impl Fn(u64) -> Value,
    id: impl Fn(&T) -> u64,
) where
    O: Tested<Mode = ganzir_github::Read, Output = Listed<T>, Refusal = ListRefusal>,
    T: std::fmt::Debug + Clone + Eq + 'static,
{
    let items = |ids: Items| Value::Array(ids.map(&item).collect());
    let run = |limit, script: Vec<Exchange>| answer(list(limit), script);
    let read = |limit, script| {
        let listed = run(limit, script).expect("a list");
        let ids: Vec<_> = listed.items.iter().map(&id).collect();
        (ids, listed.more)
    };
    let ids = |range: Items| range.collect::<Vec<_>>();

    assert_eq!(
        read(5, vec![page(path, 1, json!([]), false)]),
        (vec![], false)
    );
    // Exactly the limit, with and without a page after it.
    assert_eq!(
        read(3, vec![page(path, 1, items(0..3), false)]),
        (ids(0..3), false)
    );
    assert_eq!(
        read(100, vec![page(path, 1, items(0..100), true)]),
        (ids(0..100), true)
    );
    assert_eq!(
        read(2, vec![page(path, 1, items(0..3), false)]),
        (ids(0..2), true)
    );
    assert_eq!(
        read(0, vec![page(path, 1, items(0..1), false)]),
        (vec![], true)
    );

    let pages = |first_again: Items, second_again: Items| {
        vec![
            page(path, 1, items(0..100), true),
            page(path, 2, items(100..200), true),
            page(path, 3, items(200..230), false),
            page(path, 1, items(first_again), true),
            page(path, 2, items(second_again), true),
        ]
    };
    assert_eq!(read(500, pages(0..100, 100..200)), (ids(0..230), false));
    assert_eq!(read(220, pages(0..100, 100..200)), (ids(0..220), true));

    // An item left page 2 after it was read, so page 3 started one item late.
    assert!(shifted(&run(500, pages(0..100, 101..201))));
    let mut first = pages(1..101, 0..0);
    first.pop();
    assert!(shifted(&run(500, first)));
    // An item joined page 1, so page 2 repeats its last item.
    let repeated = vec![
        page(path, 1, items(0..100), true),
        page(path, 2, items(99..199), false),
    ];
    assert!(shifted(&run(500, repeated)));

    let endless = vec![page(path, 1, json!([]), true)];
    assert!(matches!(run(5, endless), Err(Failure::InvalidAnswer)));
    let unreadable = vec![page(path, 1, json!([{"id": "x"}]), false)];
    assert!(matches!(run(5, unreadable), Err(Failure::InvalidAnswer)));
}

fn pulls(limit: usize) -> ListPullRequests {
    ListPullRequests {
        repo: repo(),
        state: StateFilter::All,
        head: None,
        base: None,
        limit,
    }
}

fn pull_item(number: u64) -> Value {
    let mut pull = readable();
    pull["number"] = json!(number);
    // Only a detailed response counts the files.
    pull.as_object_mut().unwrap().remove("changed_files");
    pull
}

#[test]
fn pull_requests_are_listed_whole_or_marked_as_continuing() {
    let path = "/repos/octo/widgets/pulls?state=all";
    check(path, pulls, pull_item, |pull| pull.number);
}

#[test]
fn pull_requests_are_filtered_by_state_head_and_base() {
    for (state, name) in [
        (StateFilter::Open, "open"),
        (StateFilter::Closed, "closed"),
        (StateFilter::All, "all"),
    ] {
        for (head, filter) in [("a/b", "octo%3Aa%2Fb"), ("fork:a/b", "fork%3Aa%2Fb")] {
            let list = ListPullRequests {
                state,
                head: Some(head.into()),
                base: Some("main&x".into()),
                ..pulls(1)
            };
            let path =
                format!("/repos/octo/widgets/pulls?state={name}&head={filter}&base=main%26x");
            let listed = answer(list, vec![page(&path, 1, json!([pull_item(1)]), false)]);
            assert_eq!(listed.expect("a list").items.len(), 1);
        }
    }
    // GitHub would ignore these filters and list everything.
    for (head, base) in [(Some(""), None), (Some("fork:"), None), (None, Some(""))] {
        let list = ListPullRequests {
            head: head.map(Into::into),
            base: base.map(Into::into),
            ..pulls(1)
        };
        assert_eq!(answer(list, vec![]), Err(Failure::InvalidStep));
    }
}

#[test]
fn a_listed_pull_request_says_whether_it_merged() {
    let mut merged = pull_item(1);
    merged["merged_at"] = json!("2026-12-11T00:00:00Z");
    let mut closed = pull_item(2);
    closed["merged_at"] = Value::Null;
    let items = json!([merged, closed, pull_item(3)]);
    let script = vec![page("/repos/octo/widgets/pulls?state=all", 1, items, false)];
    let listed = answer(pulls(5), script).expect("a list");
    let merged: Vec<_> = listed.items.iter().map(|pull| pull.merged).collect();
    assert_eq!(merged, [Some(true), Some(false), None]);
}

#[test]
fn reviews_are_listed_whole_or_marked_as_continuing() {
    let list = |limit| ListReviews {
        repo: repo(),
        number: 3,
        limit,
    };
    let item = |id| {
        json!({"id":id, "html_url":"https://example.com/r", "user":null, "state":"APPROVED",
            "body":"", "commit_id":null})
    };
    check(&format!("{PULL}/reviews"), list, item, |review| review.id);
}

#[test]
fn conversation_comments_are_listed_whole_or_marked_as_continuing() {
    let list = |limit| ListComments {
        repo: repo(),
        number: 3,
        limit,
    };
    check(&format!("{ISSUE}/comments"), list, comment_at, |comment| {
        comment.id
    });
}

#[test]
fn review_comments_are_listed_whole_or_marked_as_continuing() {
    let list = |limit| ListReviewComments {
        repo: repo(),
        number: 3,
        limit,
    };
    let item = |id| {
        json!({"id":id, "html_url":"https://example.com/l", "pull_request_review_id":8,
            "user":{"login":"mona","id":1}, "body":"why?", "path":"src/lib.rs", "commit_id":"aaa",
            "line":null, "side":"RIGHT", "start_line":null, "start_side":null,
            "created_at":"2026-12-11T00:00:01Z", "updated_at":"2026-12-11T00:00:01Z"})
    };
    check(&format!("{PULL}/comments"), list, item, |comment| {
        comment.id
    });
}

fn commits(limit: usize) -> ListCommits {
    ListCommits {
        repo: repo(),
        number: 3,
        limit,
    }
}

fn commit_page(number: usize, shas: Items, next_page: bool) -> Exchange {
    let items = shas
        .map(|sha| {
            json!({"sha":format!("{sha}"), "html_url":"https://example.com/k",
                "commit":{"message":"Change"}, "author":if sha == 0 { json!({}) } else { Value::Null }})
        })
        .collect();
    page(
        &format!("{PULL}/commits"),
        number,
        Value::Array(items),
        next_page,
    )
}

#[test]
fn commits_are_counted_against_the_pull_request() {
    let counted = |count: u64| reads_pull(json!({ "commits": count }));
    for (limit, count, returned, more) in [
        (5, 0, 0, false),
        (3, 3, 3, false),
        (2, 3, 2, true),
        (0, 1, 0, true),
    ] {
        let script = vec![
            counted(count),
            commit_page(1, 0..count, false),
            counted(count),
        ];
        let listed = answer(commits(limit), script).expect("a list");
        assert_eq!((listed.items.len(), listed.more), (returned, more));
    }

    // GitHub stops at 250 commits and says nothing about the rest.
    for (count, more) in [(250, false), (400, true)] {
        let script = vec![
            counted(count),
            commit_page(1, 0..100, true),
            commit_page(2, 100..200, true),
            commit_page(3, 200..250, false),
            counted(count),
        ];
        let listed = answer(commits(1_000), script).expect("a list");
        assert_eq!((listed.items.len(), listed.more), (250, more));
    }
}

#[test]
fn commits_that_changed_during_the_read_are_refused() {
    let before = || reads_pull(json!({"commits":1}));
    let other = json!({"ref":"change", "sha":"new"});
    for after in [
        json!({"commits":2}),
        json!({"commits":1, "head":other}),
        json!({"commits":1, "base":other}),
    ] {
        let script = vec![before(), commit_page(1, 0..1, false), reads_pull(after)];
        assert!(shifted(&answer(commits(5), script)));
    }
    let repeated = vec![
        reads_pull(json!({"commits":150})),
        commit_page(1, 0..100, true),
        commit_page(2, 99..150, false),
    ];
    assert!(shifted(&answer(commits(500), repeated)));
}
