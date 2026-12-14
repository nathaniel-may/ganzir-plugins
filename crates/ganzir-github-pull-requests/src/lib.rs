//! Typed GitHub pull request operations for the generic GitHub plugin.
//!
//! Install the operations your application sends, and allow their types on
//! its access handles. Each Request asks for its own exact token permissions,
//! and [PERMISSION_SETS](ganzir_github::Operation::PERMISSION_SETS) lists every set an
//! operation can ask for.
//!
//! # Operations
//!
//! Every token also carries Metadata read.
//!
//! | Operation | What it does | Permissions | Mode |
//! | --- | --- | --- | --- |
//! | [ReadPullRequest] | Reads one pull request | Pull requests: read | Read |
//! | [ListPullRequests] | Lists pull requests by state, head and base | Pull requests: read | Read |
//! | [ListCommits] | Lists a pull request's commits | Pull requests: read | Read |
//! | [ListFiles] | Lists the files changed at a given head | Pull requests: read | Read |
//! | [ListReviews] | Lists submitted reviews | Pull requests: read | Read |
//! | [ListComments] | Lists conversation comments | Pull requests: read | Read |
//! | [ReadChecks] | Reads checks on the head | Actions, Checks, Commit statuses, Contents and Pull requests: read | Read |
//! | [ListReviewComments] | Lists comments on lines of code | Pull requests: read | Read |
//! | [OpenPullRequest] | Opens a pull request | Pull requests: write, Contents: read | Write |
//! | [EditPullRequest] | Changes the title, the description or both | Pull requests: write | Write |
//! | [ChangeBase] | Changes the branch it would merge into | Pull requests: write | Write |
//! | [ClosePullRequest] | Closes without merging | Pull requests: write | Write |
//! | [ReopenPullRequest] | Reopens a closed pull request | Pull requests: write | Write |
//! | [MarkReady] | Marks a draft ready for review | Pull requests: write, Contents: write | Write |
//! | [ConvertToDraft] | Turns it back into a draft | Pull requests: write, Contents: write | Write |
//! | [Comment] | Comments on the conversation | Pull requests: write | Write |
//! | [ApprovePullRequest] | Submits an approving review | Pull requests: write | Write |
//! | [RequestChanges] | Submits a review that requests changes | Pull requests: write | Write |
//! | [SubmitCommentReview] | Submits a review that only comments | Pull requests: write | Write |
//! | [RequestReviewers] | Asks users and teams to review | Pull requests: write | Write |
//! | [RemoveReviewerRequests] | Withdraws those requests | Pull requests: write | Write |
//! | [AddLabels] | Adds existing labels | Pull requests: write | Write |
//! | [RemoveLabel] | Takes off one label | Pull requests: write | Write |
//! | [AddAssignees] | Assigns users | Pull requests: write | Write |
//! | [RemoveAssignees] | Unassigns users | Pull requests: write | Write |
//! | [UpdateBranch] | Merges the base into its branch | Pull requests: write, Contents: write | Write |
//! | [MergePullRequest] | Merges it at a given head | Contents: write, Pull requests: read | Write |
//! | [EnableAutoMerge] | Has GitHub merge it once the rules allow | Pull requests: write, Contents: write, and Workflows: write if allowed | Write |
//! | [DisableAutoMerge] | Calls that off | Pull requests: write, Contents: write | Write |
//!
//! GitHub [documents](https://docs.github.com/en/rest/authentication/permissions-required-for-github-apps)
//! these permissions for its REST endpoints. It documents none for the GraphQL
//! mutations behind [MarkReady], [ConvertToDraft], [EnableAutoMerge] and
//! [DisableAutoMerge].
//!
//! # Merging
//!
//! A merge can't be taken back, so [MergePullRequest] is pinned to a head
//! commit and makes the application choose about workflow files with
//! [WorkflowChanges]. Both choices use the same permission set. The plugin
//! enforces [WorkflowChanges::Refuse] during merge preparation.
//!
//! # Write outcomes
//!
//! Each Request dispatches at most one mutation. After a lost answer, the
//! operation can read GitHub to learn whether it landed. It answers
//! [Unknown](ganzir_github::WriteAnswer::Unknown) if that can't be told. Each write's
//! documentation says how it decides, what it assumes, and whether
//! an application can safely send the same write again after Unknown.
//!
//! # Checks
//!
//! [ReadChecks] reads bounded lists of workflow runs, check runs and commit
//! statuses on a pull request's head. [Checks::incomplete] identifies capped
//! lists and concealed runs. A contradictory read can fail with
//! [ReadChecksRefusal::Shifted]. The application chooses a [Rule] to judge
//! the checks:
//! [AllChecksPass] with its defaults or other values, a rule that wraps it, or
//! one of its own.
//!
//! [WaitForChecks] is a plugin that reads and judges until the rule settles on
//! one commit. An application that installs it lists these Messages besides
//! those of [ReadChecks] and the [time plugin](ganzir_time): [ChecksAwaited],
//! [ChecksConcluded], [CheckReadsFailing] and [CheckReadsRecovered].
//!
//! To require a named check run from a particular GitHub App, configure the
//! check rule with that App's numeric ID.
//!
//! ```rust
//! use ganzir_github_pull_requests::{AllChecksPass, CheckPoster, RequiredCheck};
//!
//! let rule = AllChecksPass {
//!     required: vec![RequiredCheck {
//!         name: "company/ci".into(),
//!         poster: Some(CheckPoster::App(12345)),
//!     }],
//!     ..AllChecksPass::default()
//! };
//! ```
//!
//! Look up the ID under [Get an app](https://docs.github.com/en/rest/apps/apps#get-an-app).
//! For a commit status, use `CheckPoster::StatusAccount` and the `creator.id`
//! from [List commit statuses](https://docs.github.com/en/rest/commits/statuses#list-commit-statuses-for-a-reference).
//! If a bot posts the status, this is the bot account ID. For `ReadChecks` on
//! its own, check [`Checks::incomplete`] before using the result as approval.
//! A wait that reports a moved head needs a new read and a new wait if your
//! application still intends to merge.
//!
//! # Examples
//!
//! ~~~
//! use ganzir_github::{Access, Repositories, Repository};
//! use ganzir_github_pull_requests::ReadPullRequest;
//!
//! let repo = Repository { owner: "octo".into(), name: "widgets".into() };
//! let access = Access::full()
//!     .limited(Repositories::Only(vec![repo.clone()]))
//!     .allow::<ReadPullRequest>()?
//!     .build();
//! let request = access.request(ReadPullRequest { repo, number: 42 })?;
//! # let _ = request;
//! # Ok::<(), ganzir_github::AccessError>(())
//! ~~~
//!
//! A handle can allow reading and commenting and nothing that leads to a merge:
//!
//! ~~~
//! use ganzir_github::{Access, AccessError, Operation, Repositories, Repository};
//! use ganzir_github_pull_requests::{
//!     Comment, DisableAutoMerge, EnableAutoMerge, MergeMethod, MergePullRequest,
//!     ReadPullRequest, UpdateBranch, WorkflowChanges,
//! };
//!
//! let repo = Repository { owner: "octo".into(), name: "widgets".into() };
//! let reviewer = Access::full()
//!     .limited(Repositories::Only(vec![repo.clone()]))
//!     .allow::<ReadPullRequest>()?
//!     .allow::<Comment>()?
//!     .build();
//!
//! assert!(reviewer.request(ReadPullRequest { repo: repo.clone(), number: 42 }).is_ok());
//! let merge = MergePullRequest {
//!     repo: repo.clone(),
//!     number: 42,
//!     head_sha: "6dcb09b5b57875f334f61aebed695e2e4193db5e".into(),
//!     methods: vec![MergeMethod::Merge],
//!     commit_title: None,
//!     commit_message: None,
//!     workflow_changes: WorkflowChanges::Refuse,
//! };
//! let refused = AccessError::NotAllowed(MergePullRequest::REQUEST_NAME);
//! assert_eq!(reviewer.request(merge), Err(refused));
//!
//! // The handle can't be widened to them either.
//! let wider = || reviewer.limited(Repositories::Only(vec![repo.clone()]));
//! assert!(wider().allow::<UpdateBranch>().is_err());
//! assert!(wider().allow::<EnableAutoMerge>().is_err());
//! assert!(wider().allow::<DisableAutoMerge>().is_err());
//! # Ok::<(), AccessError>(())
//! ~~~
#![no_std]
#![forbid(unsafe_code)]
#![deny(missing_docs, rustdoc::broken_intra_doc_links)]

extern crate alloc;

use alloc::{format, string::String};
use core::fmt::Display;
use ganzir_github::{
    Failure, HttpAnswer, HttpCall, Level, Method, Operation, Permission, Permissions, Repository,
    Step, permissions,
};
use serde::Deserialize;
use serde_json::Value;

mod assignees;
mod attribution;
mod auto_merge;
mod base;
mod check_state;
mod checks;
mod comment;
mod commits;
mod discussion;
mod draft;
mod edit;
mod files;
mod graphql;
mod labels;
mod list;
mod members;
mod merge;
mod methods;
mod open;
mod open_state;
mod preparation;
mod pulls;
mod read;
mod review;
mod reviewers;
mod rollup;
mod rule;
mod setting;
mod supersede;
mod update_branch;
mod wait;
mod workflows;

#[doc(inline)]
pub use assignees::{AddAssignees, AddAssigneesRefusal, RemoveAssignees, RemoveAssigneesRefusal};
#[doc(inline)]
pub use auto_merge::{
    DisableAutoMerge, DisableAutoMergeRefusal, EnableAutoMerge, EnableAutoMergeRefusal,
};
#[doc(inline)]
pub use base::{ChangeBase, ChangeBaseRefusal};
#[doc(inline)]
pub use check_state::{CheckResult, CheckState, PendingState, StateCount};
#[doc(inline)]
pub use checks::{
    CheckedPull, Checks, CommitStatus, Incomplete, PullState, ReadChecks, ReadChecksRefusal,
    StatusCreator, WorkflowRun,
};
#[doc(inline)]
pub use comment::{Comment, PostedComment};
#[doc(inline)]
pub use commits::{ListCommits, PullRequestCommit};
#[doc(inline)]
pub use discussion::{
    Account, ConversationComment, ListComments, ListReviewComments, ListReviews, Review,
    ReviewComment,
};
#[doc(inline)]
pub use draft::{ConvertToDraft, ConvertToDraftRefusal, MarkReady, MarkReadyRefusal};
#[doc(inline)]
pub use edit::{EditPullRequest, EditRefusal};
#[doc(inline)]
pub use files::{ChangedFile, ListFiles, ListFilesRefusal};
#[doc(inline)]
pub use ganzir_github::WorkflowChanges;
#[doc(inline)]
pub use labels::{AddLabels, AddLabelsRefusal, RemoveLabel, RemoveLabelRefusal};
#[doc(inline)]
pub use list::{ListRefusal, Listed};
#[doc(inline)]
pub use merge::{MergePullRequest, MergeRefusal, MergedPullRequest};
#[doc(inline)]
pub use methods::MergeMethod;
#[doc(inline)]
pub use open::{OpenPullRequest, OpenRefusal};
#[doc(inline)]
pub use open_state::{ClosePullRequest, CloseRefusal, ReopenPullRequest, ReopenRefusal};
#[doc(inline)]
pub use pulls::{ListPullRequests, StateFilter};
#[doc(inline)]
pub use read::{Branch, PullRequest, ReadPullRequest};
#[doc(inline)]
pub use review::{
    ApprovePullRequest, DraftComment, PostedReview, RequestChanges, ReviewRefusal, Side,
    SubmitCommentReview,
};
#[doc(inline)]
pub use reviewers::{
    RemoveReviewerRequests, RemoveReviewersRefusal, RequestReviewers, RequestReviewersRefusal,
};
#[doc(inline)]
pub use rollup::{ActionsSuite, CheckApp, CheckRun, Rollup};
#[doc(inline)]
pub use rule::{
    AllChecksPass, CheckPoster, DidNotPass, JudgedCheck, NoSuccess, NotPassedYet, RequiredCheck,
    Rule, Tally, Verdict,
};
#[doc(inline)]
pub use update_branch::{UpdateBranch, UpdateBranchRefusal, UpdatedBranch};
#[doc(inline)]
pub use wait::{
    CheckReadsFailing, CheckReadsRecovered, ChecksAwaited, ChecksConcluded, Conclusion, LastLook,
    WaitForChecks,
};

const READ_PULLS: Permissions = permissions![(Permission::PULL_REQUESTS, Level::Read)];
const WRITE_PULLS: Permissions = permissions![(Permission::PULL_REQUESTS, Level::Write)];
// GitHub reads both branches to open a pull request, which needs Contents.
const OPEN_PULLS: Permissions = permissions![
    (Permission::PULL_REQUESTS, Level::Write),
    (Permission::CONTENTS, Level::Read),
];
const WRITE_PULLS_AND_CONTENTS: Permissions = permissions![
    (Permission::PULL_REQUESTS, Level::Write),
    (Permission::CONTENTS, Level::Write),
];
// Match the REST API page size and stop at its pull request files endpoint cap.
const PAGE_SIZE: usize = 100;
const MAX_PAGES: u32 = 30;

fn repo_path(repo: &Repository) -> String {
    format!("/repos/{}/{}", encode(&repo.owner), encode(&repo.name))
}

fn valid_repo(repo: &Repository) -> bool {
    !repo.owner.is_empty()
        && repo
            .owner
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        && !matches!(repo.name.as_str(), "" | "." | "..")
        && repo
            .name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

/// Starts with a read, or fails when the repository can't form a safe path.
fn start_at<O: Operation>(repo: &Repository, read: HttpCall) -> Step<O> {
    if valid_repo(repo) {
        Step::Read(read)
    } else {
        Step::Fail(Failure::InvalidStep)
    }
}

fn pull_path(repo: &Repository, number: u64) -> String {
    format!("{}/pulls/{number}", repo_path(repo))
}

/// The issue endpoints serve a pull request's conversation, labels and assignees.
fn issue_path(repo: &Repository, number: u64) -> String {
    format!("{}/issues/{number}", repo_path(repo))
}

fn send(method: Method, path: String, body: Value) -> HttpCall {
    HttpCall {
        method,
        path,
        body: Some(body),
    }
}

fn get_pull(repo: &Repository, number: u64) -> HttpCall {
    HttpCall::get(pull_path(repo, number))
}

fn page_path(path: &str, delimiter: char, page: impl Display) -> String {
    format!("{path}{delimiter}per_page={PAGE_SIZE}&page={page}")
}

fn encode(value: &str) -> String {
    use core::fmt::Write;
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn read_json<T: for<'de> Deserialize<'de>>(answer: &HttpAnswer) -> Option<T> {
    T::deserialize(&answer.body).ok()
}
