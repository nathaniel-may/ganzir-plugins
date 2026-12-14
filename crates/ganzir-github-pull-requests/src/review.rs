//! Submit reviews of a pinned commit and attribute them using GitHub's response date.

use alloc::{format, string::String, vec::Vec};
use ganzir_github::{Failure, HttpAnswer, HttpCall, Operation, Repository, Step, Write};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    PAGE_SIZE, Review, attribution::Attribution, get_pull, page_path, pull_path, read_json,
    setting::is_pull, start_at,
};

/// The stable identity and URL of a submitted review.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostedReview {
    /// The review ID.
    pub id: u64,
    /// The browser URL linking to the review.
    pub url: String,
}

/// A reason a review was not submitted.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewRefusal {
    /// The pull request's head is no longer the commit the review is about.
    HeadMoved {
        /// The full commit ID of the current head.
        head: String,
    },
    /// The App opened the pull request, so it can't approve it or request changes.
    OwnPullRequest,
    /// The review needs text. Only an approval can go without.
    EmptyBody,
}

/// A side of the diff.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The old side, for deleted lines.
    Left,
    /// The new side, for added and unchanged lines.
    Right,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Self::Left => "LEFT",
            Self::Right => "RIGHT",
        }
    }
}

/// A comment that a review carries on a line or a range of lines.
///
/// GitHub refuses a review whose comments lie outside the diff as
/// [Failure::Refused](ganzir_github::Failure::Refused).
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftComment {
    /// The path of the file.
    pub path: String,
    /// The comment written as GitHub Markdown.
    pub body: String,
    /// The line of the file, or the last line of a range.
    pub line: u64,
    /// The side of the diff that the line is on.
    pub side: Side,
    /// The first line of a range and its side, or None for a single line.
    pub start: Option<(u64, Side)>,
}

impl DraftComment {
    fn payload(&self) -> Value {
        let mut value = json!({
            "path": self.path, "body": self.body, "line": self.line, "side": self.side.name(),
        });
        if let (Some(fields), Some((line, side))) = (value.as_object_mut(), self.start) {
            fields.insert("start_line".into(), line.into());
            fields.insert("start_side".into(), side.name().into());
        }
        value
    }
}

enum Phase {
    Check,
    Mutation,
    Find(usize),
}

/// Working data for review attribution.
pub struct Reviewing {
    phase: Phase,
    date: Option<u64>,
    attribution: Option<Attribution>,
}

#[derive(Deserialize)]
struct Checked {
    head: Sha,
    user: Option<Author>,
}

#[derive(Deserialize)]
struct Sha {
    sha: String,
}

#[derive(Deserialize)]
struct Author {
    id: u64,
}

/// The parts of a review that don't depend on its verdict.
struct Content<'a> {
    number: u64,
    head_sha: &'a str,
    body: &'a str,
    comments: &'a [DraftComment],
    bot_id: u64,
}

/// A review with a fixed verdict.
trait Verdict:
    Operation<State = Reviewing, Output = PostedReview, Refusal = ReviewRefusal, Mode = Write>
{
    /// The verdict to submit.
    const EVENT: &'static str;
    /// The state GitHub reports for a review with this verdict.
    const STATE: &'static str;

    fn content(&self) -> Content<'_>;

    fn begin(&self) -> (Reviewing, Step<Self>) {
        let content = self.content();
        let step = if content.body.trim().is_empty() && Self::EVENT != "APPROVE" {
            Step::Fail(Failure::Operation(ReviewRefusal::EmptyBody))
        } else {
            let repo = self.repository();
            start_at(repo, get_pull(repo, content.number))
        };
        (
            Reviewing {
                phase: Phase::Check,
                date: None,
                attribution: None,
            },
            step,
        )
    }

    fn review(&self, state: &mut Reviewing, answer: &HttpAnswer) -> Step<Self> {
        match state.phase {
            Phase::Check => self.check(state, answer),
            Phase::Mutation => match read_json::<Review>(answer) {
                Some(review) if self.same_verdict(&review) => Step::Complete(PostedReview {
                    id: review.id,
                    url: review.url,
                }),
                _ => Step::Observe,
            },
            Phase::Find(page) => self.find(state, page, answer),
        }
    }

    fn check(&self, state: &mut Reviewing, answer: &HttpAnswer) -> Step<Self> {
        let content = self.content();
        let Some(pull) =
            read_json::<Checked>(answer).filter(|_| is_pull(&answer.body, content.number))
        else {
            return Step::Fail(Failure::InvalidAnswer);
        };
        if pull.head.sha != content.head_sha {
            return Step::Fail(Failure::Operation(ReviewRefusal::HeadMoved {
                head: pull.head.sha,
            }));
        }
        if Self::EVENT != "COMMENT" && pull.user.is_some_and(|user| user.id == content.bot_id) {
            return Step::Fail(Failure::Operation(ReviewRefusal::OwnPullRequest));
        }
        state.date = answer.date;
        state.phase = Phase::Mutation;
        let comments: Vec<_> = content.comments.iter().map(DraftComment::payload).collect();
        Step::Write(HttpCall::post(
            self.path(),
            json!({
                "commit_id": content.head_sha,
                "event": Self::EVENT,
                "body": content.body,
                "comments": comments,
            }),
        ))
    }

    fn path(&self) -> String {
        format!(
            "{}/reviews",
            pull_path(self.repository(), self.content().number)
        )
    }

    /// Whether a review names this verdict and commit.
    fn same_verdict(&self, review: &Review) -> bool {
        review.state == Self::STATE && review.commit_id.as_deref() == Some(self.content().head_sha)
    }

    /// Restarts the search. Reviews have no time filter, so it reads them all.
    fn look(&self, state: &mut Reviewing) -> Step<Self> {
        let Some(since) = state.date else {
            return Step::Indeterminate;
        };
        state.attribution = Some(Attribution::new(self.content().bot_id, since));
        state.phase = Phase::Find(1);
        Step::Read(HttpCall::get(page_path(&self.path(), '?', 1)))
    }

    fn find(&self, state: &mut Reviewing, page: usize, answer: &HttpAnswer) -> Step<Self> {
        let Some(reviews) = read_json::<Vec<Review>>(answer) else {
            return Step::Indeterminate;
        };
        let Some(mut attribution) = state.attribution.take() else {
            return Step::Indeterminate;
        };
        if reviews.len() > PAGE_SIZE || (reviews.is_empty() && answer.next_page) {
            return Step::Indeterminate;
        }
        for review in reviews {
            let text = review.body.as_deref().unwrap_or_default();
            if !self.same_verdict(&review) || text != self.content().body {
                continue;
            }
            let author = review.author.map(|author| author.id);
            if attribution
                .consider(
                    review.id,
                    review.url,
                    author,
                    review.submitted_at.as_deref(),
                )
                .is_err()
            {
                return Step::Indeterminate;
            }
        }
        if answer.next_page {
            let next = page.saturating_add(1);
            state.attribution = Some(attribution);
            state.phase = Phase::Find(next);
            return Step::Read(HttpCall::get(page_path(&self.path(), '?', next)));
        }
        attribution.found().map_or(Step::Absent, |(id, url)| {
            Step::Complete(PostedReview { id, url })
        })
    }
}

macro_rules! review {
    (
        $(#[$doc:meta])*
        $operation:ident, $event:literal, $state:literal,
        [$request:literal, $response:literal],
        $(#[$body_doc:meta])*
        body
    ) => {
        $(#[$doc])*
        ///
        /// The review is about one commit. The operation reads the pull request
        /// first and refuses with [ReviewRefusal::HeadMoved] if that isn't the head. If
        /// the head moves after that read, the review still names the commit asked for.
        ///
        /// After a lost reply, searches the pull request's reviews for one by the App bot with
        /// the same verdict, commit and text, submitted in or after the second of
        /// the read before the write. Exactly one counts as landed. Several matches or a
        /// missing Date leave the result unknown.
        ///
        /// Coordinate identical reviews from the same App. The search doesn't compare
        /// the comments on lines, so two reviews that differ only in those look identical.
        /// The time comparison assumes that GitHub's Date and submission times use the
        /// same clock. Sending the same review again after Unknown can submit it twice.
        #[cfg_attr(feature = "serde", derive(serde::Serialize))]
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct $operation {
            /// The base repository.
            pub repo: Repository,
            /// The pull request number.
            pub number: u64,
            /// The full commit ID the review is about.
            pub head_sha: String,
            $(#[$body_doc])*
            pub body: String,
            /// The comments on lines of code.
            pub comments: Vec<DraftComment>,
            /// The numeric GitHub account ID of the installation's App bot.
            pub bot_id: u64,
        }

        impl Operation for $operation {
            const REQUEST_NAME: &'static str = $request;
            const RESPONSE_NAME: &'static str = $response;
            const PERMISSION_SETS: &'static [ganzir_github::Permissions] = &[crate::WRITE_PULLS];
            type Mode = Write;
            type Output = PostedReview;
            type Refusal = ReviewRefusal;
            type State = Reviewing;

            fn repository(&self) -> &Repository {
                &self.repo
            }

            fn permissions(&self) -> ganzir_github::Permissions {
                crate::WRITE_PULLS
            }

            fn start(&self) -> (Reviewing, Step<Self>) {
                self.begin()
            }

            fn advance(&self, state: &mut Reviewing, answer: &HttpAnswer) -> Step<Self> {
                self.review(state, answer)
            }

            fn observe(&self, state: &mut Reviewing) -> Step<Self> {
                self.look(state)
            }
        }

        impl Verdict for $operation {
            const EVENT: &'static str = $event;
            const STATE: &'static str = $state;

            fn content(&self) -> Content<'_> {
                Content {
                    number: self.number,
                    head_sha: &self.head_sha,
                    body: &self.body,
                    comments: &self.comments,
                    bot_id: self.bot_id,
                }
            }
        }
    };
}

review! {
    /// Submits a review that approves a pull request.
    ApprovePullRequest, "APPROVE", "APPROVED",
    [
        "github-approve-pull-request",
        "github-pull-request-approved"
    ],
    /// The text of the review as GitHub Markdown, which may be empty.
    body
}

review! {
    /// Submits a review that requests changes to a pull request.
    RequestChanges, "REQUEST_CHANGES", "CHANGES_REQUESTED",
    [
        "github-request-pull-request-changes",
        "github-pull-request-changes-requested"
    ],
    /// The text of the review as GitHub Markdown.
    body
}

review! {
    /// Submits a review that comments without approving or requesting changes.
    SubmitCommentReview, "COMMENT", "COMMENTED",
    [
        "github-submit-comment-review",
        "github-comment-review-submitted"
    ],
    /// The text of the review as GitHub Markdown.
    body
}
