//! List a pull request's reviews, conversation and comments on lines of code.

use alloc::{format, string::String};
use serde::Deserialize;

use crate::{
    issue_path,
    list::{Entry, list_on_pull, pull_list},
};

/// A GitHub user, bot or organization account.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Account {
    /// The account name.
    pub login: String,
    /// The numeric account ID, which survives a rename.
    pub id: u64,
}

/// A review and its verdict.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Review {
    /// The review ID.
    pub id: u64,
    /// The browser URL linking to the review.
    #[serde(rename = "html_url")]
    pub url: String,
    /// The reviewer, or None for a deleted account.
    #[serde(rename = "user")]
    pub author: Option<Account>,
    /// GitHub's verdict, such as `APPROVED`, `CHANGES_REQUESTED`, `COMMENTED` or `DISMISSED`.
    pub state: String,
    /// The text of the review as GitHub Markdown.
    pub body: Option<String>,
    /// The commit the review is about, if it still exists.
    pub commit_id: Option<String>,
    /// When the review was submitted, in ISO 8601 format.
    pub submitted_at: Option<String>,
}

/// A comment on a pull request's conversation.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ConversationComment {
    /// The comment ID.
    pub id: u64,
    /// The browser URL linking to the comment.
    #[serde(rename = "html_url")]
    pub url: String,
    /// The commenter, or None for a deleted account.
    #[serde(rename = "user")]
    pub author: Option<Account>,
    /// The comment as GitHub Markdown.
    pub body: Option<String>,
    /// When the comment was posted, in ISO 8601 format.
    pub created_at: String,
    /// When the comment last changed, in ISO 8601 format.
    pub updated_at: String,
}

/// A comment on a line, a range of lines or a file.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReviewComment {
    /// The comment ID.
    pub id: u64,
    /// The browser URL linking to the comment.
    #[serde(rename = "html_url")]
    pub url: String,
    /// The review the comment belongs to.
    #[serde(rename = "pull_request_review_id")]
    pub review_id: Option<u64>,
    /// The comment this one replies to.
    #[serde(rename = "in_reply_to_id")]
    pub in_reply_to: Option<u64>,
    /// The commenter, or None for a deleted account.
    #[serde(rename = "user")]
    pub author: Option<Account>,
    /// The comment as GitHub Markdown.
    pub body: String,
    /// The path of the file.
    pub path: String,
    /// The commit the comment now applies to.
    pub commit_id: String,
    /// The last line, or None for a whole file or an outdated comment.
    pub line: Option<u64>,
    /// The side of the diff the last line is on, `LEFT` or `RIGHT`.
    pub side: Option<String>,
    /// The first line of a range.
    pub start_line: Option<u64>,
    /// The side of the diff the first line is on.
    pub start_side: Option<String>,
    /// When the comment was posted, in ISO 8601 format.
    pub created_at: String,
    /// When the comment last changed, in ISO 8601 format.
    pub updated_at: String,
}

macro_rules! entry_by_id {
    ($($item:ty),*) => {$(
        impl Entry for $item {
            type Id = u64;
            fn id(&self) -> u64 {
                self.id
            }
        }
    )*};
}
entry_by_id!(Review, ConversationComment, ReviewComment);

list_on_pull! {
    /// Lists a pull request's reviews, oldest first.
    ///
    /// Above 100 items the read takes several pages. It then reads the earlier
    /// pages a second time and answers [ListRefusal::Shifted](crate::ListRefusal::Shifted)
    /// if they changed.
    ListReviews -> Review,
    [
        "github-list-pull-request-reviews",
        "github-pull-request-reviews-listed"
    ],
    |repo, number| pull_list(repo, number, "reviews")
}

list_on_pull! {
    /// Lists the comments on a pull request's conversation, oldest first.
    ///
    /// Comments on lines of code are separate. Read them with [ListReviewComments].
    ///
    /// Above 100 items the read takes several pages. It then reads the earlier
    /// pages a second time and answers [ListRefusal::Shifted](crate::ListRefusal::Shifted)
    /// if a comment was deleted meanwhile.
    ListComments -> ConversationComment,
    [
        "github-list-pull-request-comments",
        "github-pull-request-comments-listed"
    ],
    |repo, number| format!("{}/comments", issue_path(repo, number))
}

list_on_pull! {
    /// Lists the comments on a pull request's lines of code, oldest first.
    ///
    /// Above 100 items the read takes several pages. It then reads the earlier
    /// pages a second time and answers [ListRefusal::Shifted](crate::ListRefusal::Shifted)
    /// if a comment was deleted meanwhile.
    ListReviewComments -> ReviewComment,
    [
        "github-list-pull-request-review-comments",
        "github-pull-request-review-comments-listed"
    ],
    |repo, number| pull_list(repo, number, "comments")
}
