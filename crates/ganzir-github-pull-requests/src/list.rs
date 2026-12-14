//! Read a limited list in pages and refuse one whose pages shifted meanwhile.

use alloc::{collections::BTreeSet, format, string::String, vec::Vec};
use ganzir_github::{Failure, HttpAnswer, HttpCall, Operation, Step};
use serde::Deserialize;

use crate::{PAGE_SIZE, page_path, read_json};

/// The items read up to a limit, and whether GitHub holds more.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed<T> {
    /// The items in GitHub's order, at most as many as the limit.
    pub items: Vec<T>,
    /// Whether the list continues past these items.
    pub more: bool,
}

/// Explains why a list could not be read as one consistent whole.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListRefusal {
    /// Items moved between pages during the read, so one could be missing.
    ///
    /// Sending the Request again reads the list afresh.
    Shifted,
}

/// An item whose identity reveals whether its page shifted.
pub trait Entry: Sized + for<'de> Deserialize<'de> {
    /// GitHub's identity for the item.
    type Id: Ord + Clone;
    /// Returns the identity that distinguishes the item within its list.
    fn id(&self) -> Self::Id;
    /// Reads one page of items.
    fn page(answer: &HttpAnswer) -> Option<Vec<Self>> {
        read_json(answer)
    }
}

enum Turn {
    Collect,
    Recheck(usize),
}

/// Working data for a paged read.
pub struct Pages<T: Entry> {
    path: String,
    limit: usize,
    turn: Turn,
    items: Vec<T>,
    ids: Vec<Vec<T::Id>>,
    seen: BTreeSet<T::Id>,
    more: bool,
}

/// What a page of the list leads to.
pub(crate) enum Paged<T> {
    Next(HttpCall),
    Done(Listed<T>),
    Shifted,
    Invalid,
}

impl<T: Entry> Pages<T> {
    /// Prepares to read an encoded path, which may carry query parameters.
    pub(crate) fn new(path: String, limit: usize) -> Self {
        Self {
            path,
            limit,
            turn: Turn::Collect,
            items: Vec::new(),
            ids: Vec::new(),
            seen: BTreeSet::new(),
            more: false,
        }
    }

    pub(crate) fn first(&self) -> HttpCall {
        self.page(0)
    }

    fn page(&self, index: usize) -> HttpCall {
        let delimiter = if self.path.contains('?') { '&' } else { '?' };
        HttpCall::get(page_path(&self.path, delimiter, index.saturating_add(1)))
    }

    /// Takes in the next page without checking earlier ones for a shift.
    pub(crate) fn collect(&mut self, answer: &HttpAnswer) -> Paged<T> {
        let Some(entries) = T::page(answer) else {
            return Paged::Invalid;
        };
        // An empty page that claims a successor would otherwise page forever.
        if entries.len() > PAGE_SIZE || (entries.is_empty() && answer.next_page) {
            return Paged::Invalid;
        }
        let ids: Vec<_> = entries.iter().map(Entry::id).collect();
        if ids.iter().any(|id| !self.seen.insert(id.clone())) {
            return Paged::Shifted;
        }
        self.ids.push(ids);
        self.items.extend(entries);
        if answer.next_page && self.items.len() < self.limit {
            return Paged::Next(self.page(self.ids.len()));
        }
        self.more = answer.next_page || self.items.len() > self.limit;
        self.items.truncate(self.limit);
        self.done()
    }

    fn done(&mut self) -> Paged<T> {
        Paged::Done(Listed {
            items: core::mem::take(&mut self.items),
            more: self.more,
        })
    }

    /// Takes in the next page, then reads the earlier ones again to find a shift.
    ///
    /// An item removed from an earlier page moves one past the next page's
    /// start, where no read sees it. Only the earlier page then shows the change.
    pub(crate) fn advance<O>(&mut self, answer: &HttpAnswer) -> Step<O>
    where
        O: Operation<Output = Listed<T>, Refusal = ListRefusal>,
    {
        match self.collect_checked(answer) {
            Paged::Next(call) => Step::Read(call),
            Paged::Done(listed) => Step::Complete(listed),
            Paged::Shifted => Step::Fail(Failure::Operation(ListRefusal::Shifted)),
            Paged::Invalid => Step::Fail(Failure::InvalidAnswer),
        }
    }

    pub(crate) fn collect_checked(&mut self, answer: &HttpAnswer) -> Paged<T> {
        match self.turn {
            Turn::Collect => match self.collect(answer) {
                Paged::Done(listed) if self.ids.len() > 1 => {
                    self.items = listed.items;
                    self.turn = Turn::Recheck(0);
                    Paged::Next(self.page(0))
                }
                paged => paged,
            },
            Turn::Recheck(index) => self.recheck(index, answer),
        }
    }

    fn recheck(&mut self, index: usize, answer: &HttpAnswer) -> Paged<T> {
        let Some(entries) = T::page(answer) else {
            return Paged::Invalid;
        };
        let ids: Vec<_> = entries.iter().map(Entry::id).collect();
        if self.ids.get(index) != Some(&ids) {
            return Paged::Shifted;
        }
        let next = index.saturating_add(1);
        if next.saturating_add(1) < self.ids.len() {
            self.turn = Turn::Recheck(next);
            Paged::Next(self.page(next))
        } else {
            self.done()
        }
    }
}

macro_rules! list_on_pull {
    (
        $(#[$doc:meta])*
        $operation:ident -> $item:ty,
        [$request:literal, $response:literal],
        $path:expr
    ) => {
        $(#[$doc])*
        #[cfg_attr(feature = "serde", derive(serde::Serialize))]
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct $operation {
            /// The base repository.
            pub repo: ganzir_github::Repository,
            /// The pull request number.
            pub number: u64,
            /// The most items to return.
            pub limit: usize,
        }

        impl ganzir_github::Operation for $operation {
            const REQUEST_NAME: &'static str = $request;
            const RESPONSE_NAME: &'static str = $response;
            const PERMISSION_SETS: &'static [ganzir_github::Permissions] = &[$crate::READ_PULLS];
            type Mode = ganzir_github::Read;
            type Output = $crate::Listed<$item>;
            type Refusal = $crate::ListRefusal;
            type State = $crate::list::Pages<$item>;

            fn repository(&self) -> &ganzir_github::Repository {
                &self.repo
            }

            fn permissions(&self) -> ganzir_github::Permissions {
                $crate::READ_PULLS
            }

            fn start(&self) -> (Self::State, ganzir_github::Step<Self>) {
                let path: fn(&ganzir_github::Repository, u64) -> alloc::string::String = $path;
                let pages = $crate::list::Pages::new(path(&self.repo, self.number), self.limit);
                let step = $crate::start_at(&self.repo, pages.first());
                (pages, step)
            }

            fn advance(
                &self,
                state: &mut Self::State,
                answer: &ganzir_github::HttpAnswer,
            ) -> ganzir_github::Step<Self> {
                state.advance(answer)
            }
        }
    };
}
pub(crate) use list_on_pull;

pub(crate) fn pull_list(repo: &ganzir_github::Repository, number: u64, list: &str) -> String {
    format!("{}/{list}", crate::pull_path(repo, number))
}
