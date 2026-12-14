//! Read all pages of files while checking the pull request's pinned head.

use alloc::{collections::BTreeSet, format, string::String, vec::Vec};
use ganzir_github::{
    Failure, HttpAnswer, HttpCall, Operation, Permissions, Read, Repository, Step,
};
use serde::Deserialize;

use crate::{
    MAX_PAGES, PAGE_SIZE, READ_PULLS, get_pull, page_path, pull_path, read_json, start_at,
};

/// A changed path and, for a rename, its previous path.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ChangedFile {
    /// The path GitHub lists for this change.
    #[serde(rename = "filename")]
    pub path: String,
    /// The path before a rename, when GitHub reports one.
    #[serde(rename = "previous_filename")]
    pub previous_path: Option<String>,
    /// GitHub's file status, such as added, removed or renamed.
    pub status: String,
}

/// Explains why GitHub could not supply a complete list at the requested head.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListFilesRefusal {
    /// The requested head or the base used for the comparison changed.
    HeadMoved,
    /// The API's file cap or an inconsistent page prevented a complete listing.
    Incomplete,
}

/// Lists changed files at a pinned pull request head.
///
/// The REST endpoint pages the current diff. This operation verifies the
/// head, base and total around the page reads and rejects an incomplete
/// result. GitHub supplies no per-page commit pin, so this cannot detect a
/// head or base that changed and returned to its original value between checks.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListFiles {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
    /// The full commit ID the caller reviewed.
    pub head_sha: String,
}

#[derive(Deserialize)]
struct Sha {
    sha: String,
}

/// What must stay the same for the pages to describe one diff.
#[derive(Deserialize)]
pub(crate) struct Pin {
    number: u64,
    head: Sha,
    base: Sha,
    changed_files: usize,
}

/// Why a list of files can't be taken for the whole diff at one head.
pub(crate) enum Shortfall {
    /// The head changed between the two reads of the pull request.
    HeadMoved,
    /// The base changed between the two reads of the pull request.
    BaseMoved,
    /// GitHub's cap or an inconsistent page left files out.
    Incomplete,
    /// GitHub's answer doesn't have the documented shape.
    Unreadable,
}

/// The pages of changed files read so far, between two reads of the pull request.
pub(crate) struct FilePages {
    path: String,
    pin: Pin,
    page: u32,
    files: Vec<ChangedFile>,
    seen: BTreeSet<String>,
}

impl FilePages {
    /// Starts from the pull request read before the pages, with the first page's call.
    pub(crate) fn start(repo: &Repository, pin: Pin) -> Result<(Self, HttpCall), Shortfall> {
        if pin.changed_files > PAGE_SIZE * MAX_PAGES as usize {
            return Err(Shortfall::Incomplete);
        }
        let pages = Self {
            path: format!("{}/files", pull_path(repo, pin.number)),
            pin,
            page: 1,
            files: Vec::new(),
            seen: BTreeSet::new(),
        };
        let call = pages.call();
        Ok((pages, call))
    }

    fn call(&self) -> HttpCall {
        HttpCall::get(page_path(&self.path, '?', self.page))
    }

    /// Takes one page and returns the next one's call, or None after the last.
    pub(crate) fn take(&mut self, answer: &HttpAnswer) -> Result<Option<HttpCall>, Shortfall> {
        let files = read_json::<Vec<ChangedFile>>(answer).ok_or(Shortfall::Unreadable)?;
        if files.len() > PAGE_SIZE
            || files
                .iter()
                .any(|file| !self.seen.insert(file.path.clone()))
        {
            return Err(Shortfall::Incomplete);
        }
        self.files.extend(files);
        if !answer.next_page {
            return Ok(None);
        }
        if self.page == MAX_PAGES || self.files.len() >= self.pin.changed_files {
            return Err(Shortfall::Incomplete);
        }
        self.page += 1;
        Ok(Some(self.call()))
    }

    /// Returns the files if the pull request read after the pages still matches them.
    pub(crate) fn finish(self, after: &Pin) -> Result<Vec<ChangedFile>, Shortfall> {
        if after.head.sha != self.pin.head.sha {
            Err(Shortfall::HeadMoved)
        } else if after.base.sha != self.pin.base.sha {
            Err(Shortfall::BaseMoved)
        } else if after.changed_files != self.pin.changed_files
            || after.changed_files != self.files.len()
        {
            Err(Shortfall::Incomplete)
        } else {
            Ok(self.files)
        }
    }
}

enum Phase {
    Pin,
    Files(FilePages),
    Verify(FilePages),
}

/// Working data for the bracketed file listing.
pub struct Listing(Phase);

impl Operation for ListFiles {
    const REQUEST_NAME: &'static str = "github-list-pull-request-files";
    const RESPONSE_NAME: &'static str = "github-pull-request-files-listed";
    const PERMISSION_SETS: &'static [Permissions] = &[READ_PULLS];
    type Mode = Read;
    type Output = Vec<ChangedFile>;
    type Refusal = ListFilesRefusal;
    type State = Listing;

    fn repository(&self) -> &Repository {
        &self.repo
    }

    fn permissions(&self) -> Permissions {
        READ_PULLS
    }

    fn start(&self) -> (Listing, Step<Self>) {
        let read = get_pull(&self.repo, self.number);
        (Listing(Phase::Pin), start_at(&self.repo, read))
    }

    fn advance(&self, state: &mut Listing, answer: &HttpAnswer) -> Step<Self> {
        self.next(state, answer).unwrap_or_else(|shortfall| {
            Step::Fail(match shortfall {
                Shortfall::HeadMoved | Shortfall::BaseMoved => {
                    Failure::Operation(ListFilesRefusal::HeadMoved)
                }
                Shortfall::Incomplete => Failure::Operation(ListFilesRefusal::Incomplete),
                Shortfall::Unreadable => Failure::InvalidAnswer,
            })
        })
    }
}

impl ListFiles {
    fn next(&self, state: &mut Listing, answer: &HttpAnswer) -> Result<Step<Self>, Shortfall> {
        match core::mem::replace(&mut state.0, Phase::Pin) {
            Phase::Pin => {
                let (pages, call) = FilePages::start(&self.repo, self.pin(answer)?)?;
                state.0 = Phase::Files(pages);
                Ok(Step::Read(call))
            }
            Phase::Files(mut pages) => {
                let next = pages.take(answer)?;
                state.0 = if next.is_some() {
                    Phase::Files(pages)
                } else {
                    Phase::Verify(pages)
                };
                let confirm = || get_pull(&self.repo, self.number);
                Ok(Step::Read(next.unwrap_or_else(confirm)))
            }
            Phase::Verify(pages) => Ok(Step::Complete(pages.finish(&self.pin(answer)?)?)),
        }
    }

    fn pin(&self, answer: &HttpAnswer) -> Result<Pin, Shortfall> {
        let pin = read_json::<Pin>(answer).ok_or(Shortfall::Unreadable)?;
        if pin.number != self.number {
            Err(Shortfall::Unreadable)
        } else if pin.head.sha != self.head_sha {
            Err(Shortfall::HeadMoved)
        } else {
            Ok(pin)
        }
    }
}
