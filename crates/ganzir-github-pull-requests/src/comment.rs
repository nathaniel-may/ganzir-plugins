//! Post a pull request comment and attribute it using GitHub's response date.

use alloc::{format, string::String, vec::Vec};
use ganzir_github::{
    Failure, HttpAnswer, HttpCall, NoRefusal, Operation, Permissions, Repository, Step, Write,
};
use serde::Deserialize;
use serde_json::json;
use time::OffsetDateTime;

use crate::{
    WRITE_PULLS, attribution::Attribution, encode, get_pull, issue_path, page_path, read_json,
    start_at,
};

/// The stable identity and URL of a posted comment.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PostedComment {
    /// The comment ID.
    pub id: u64,
    /// The browser URL linking to the comment.
    #[serde(rename = "html_url")]
    pub url: String,
}

/// Posts a comment on a pull request's conversation.
///
/// After an ambiguous write, read-back searches for comments since the Date
/// header of the pre-write pull request read. It attributes one exact match
/// by the App bot that was created in that second or later. Multiple matches,
/// a missing Date or more than one page of recent comments leaves the result
/// unknown. Updates to older comments do not count.
///
/// Coordinate identical comments from the same App. A single matching
/// comment created by a concurrent request, or just before this one in the same
/// second, can be indistinguishable from this one. The time comparison assumes
/// GitHub's Date and creation timestamps use the same clock.
///
/// Sending the same comment again after Unknown can post it twice.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
    /// The comment written as GitHub Markdown.
    pub body: String,
    /// The numeric GitHub account ID of the installation's App bot.
    pub bot_id: u64,
}

#[derive(Deserialize)]
struct Author {
    id: u64,
}

#[derive(Deserialize)]
struct Entry {
    #[serde(flatten)]
    posted: PostedComment,
    body: Option<String>,
    user: Option<Author>,
    created_at: Option<String>,
}

enum Phase {
    VerifyPull,
    Mutation,
    Find,
}

/// Working data for comment attribution.
pub struct Commenting {
    phase: Phase,
    date: Option<u64>,
}

impl Operation for Comment {
    const REQUEST_NAME: &'static str = "github-comment-on-pull-request";
    const RESPONSE_NAME: &'static str = "github-pull-request-commented";
    const PERMISSION_SETS: &'static [Permissions] = &[WRITE_PULLS];
    type Mode = Write;
    type Output = PostedComment;
    type Refusal = NoRefusal;
    type State = Commenting;

    fn repository(&self) -> &Repository {
        &self.repo
    }

    fn permissions(&self) -> Permissions {
        WRITE_PULLS
    }

    fn start(&self) -> (Commenting, Step<Self>) {
        let step = start_at(&self.repo, get_pull(&self.repo, self.number));
        (
            Commenting {
                phase: Phase::VerifyPull,
                date: None,
            },
            step,
        )
    }

    fn advance(&self, state: &mut Commenting, answer: &HttpAnswer) -> Step<Self> {
        match state.phase {
            Phase::VerifyPull => {
                if answer
                    .body
                    .get("number")
                    .and_then(serde_json::Value::as_u64)
                    != Some(self.number)
                {
                    return Step::Fail(Failure::InvalidAnswer);
                }
                state.date = answer.date;
                state.phase = Phase::Mutation;
                Step::Write(HttpCall::post(self.path(), json!({ "body": self.body })))
            }
            Phase::Mutation => match read_json::<PostedComment>(answer) {
                Some(posted) if answer.status == 201 => Step::Complete(posted),
                _ => Step::Observe,
            },
            Phase::Find => state
                .date
                .map_or(Step::Indeterminate, |date| self.find(date, answer)),
        }
    }

    fn observe(&self, state: &mut Commenting) -> Step<Self> {
        let Some(since) = state
            .date
            .and_then(|date| date.checked_sub(1))
            .and_then(utc_timestamp)
        else {
            return Step::Indeterminate;
        };
        state.phase = Phase::Find;
        let path = format!("{}?since={}", self.path(), encode(&since));
        Step::Read(HttpCall::get(page_path(&path, '&', 1)))
    }
}

impl Comment {
    fn path(&self) -> String {
        format!("{}/comments", issue_path(&self.repo, self.number))
    }

    fn find(&self, date: u64, answer: &HttpAnswer) -> Step<Self> {
        if answer.next_page {
            return Step::Indeterminate;
        }
        let Some(entries) = read_json::<Vec<Entry>>(answer) else {
            return Step::Indeterminate;
        };
        let mut attribution = Attribution::new(self.bot_id, date);
        for entry in entries {
            if entry.body.as_deref() != Some(self.body.as_str()) {
                continue;
            }
            let author = entry.user.map(|user| user.id);
            let PostedComment { id, url } = entry.posted;
            if attribution
                .consider(id, url, author, entry.created_at.as_deref())
                .is_err()
            {
                return Step::Indeterminate;
            }
        }
        attribution.found().map_or(Step::Absent, |(id, url)| {
            Step::Complete(PostedComment { id, url })
        })
    }
}

fn utc_timestamp(unix_seconds: u64) -> Option<String> {
    let date = OffsetDateTime::from_unix_timestamp(i64::try_from(unix_seconds).ok()?).ok()?;
    Some(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        date.year(),
        u8::from(date.month()),
        date.day(),
        date.hour(),
        date.minute(),
        date.second(),
    ))
}
