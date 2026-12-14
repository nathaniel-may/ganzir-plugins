//! A git server whose branches change as virtual time passes.

use alloc::{
    collections::{BTreeMap, VecDeque},
    rc::Rc,
    string::String,
    vec::Vec,
};
use core::cell::RefCell;

use ganzir_ecosystem_sim::VirtualTime;
use ganzir_github::{Permissions, Repository};
use ganzir_github_push::{BundleRef, Found, NoLogin, Remote, Unpacked, WorkflowFile};

/// A bundle in the simulation, described by what git would find in it.
#[derive(Debug, Clone)]
pub struct Bundle {
    pub(crate) refs: Vec<BundleRef>,
    history: Vec<String>,
    missing: Vec<String>,
    pub(crate) workflow_files: Vec<WorkflowFile>,
    pub(crate) bytes: u64,
    pub(crate) check_ms: u64,
}

impl Bundle {
    /// Holds one branch at a commit, with its whole history.
    pub fn new(branch: &str, commit: impl Into<String>) -> Self {
        Self {
            refs: Vec::new(),
            history: Vec::new(),
            missing: Vec::new(),
            workflow_files: Vec::new(),
            bytes: 1,
            check_ms: 0,
        }
        .with_ref(alloc::format!("refs/heads/{branch}"), commit)
    }

    /// Adds another ref, under its full name.
    #[must_use]
    pub fn with_ref(mut self, name: impl Into<String>, commit: impl Into<String>) -> Self {
        self.refs.push(BundleRef {
            name: name.into(),
            commit: commit.into(),
        });
        self
    }

    /// Adds a commit that the branch builds on.
    #[must_use]
    pub fn builds_on(mut self, commit: impl Into<String>) -> Self {
        self.history.push(commit.into());
        self
    }

    /// Leaves out a commit that the bundle needs.
    #[must_use]
    pub fn lacks(mut self, commit: impl Into<String>) -> Self {
        self.missing.push(commit.into());
        self
    }

    /// Changes a workflow file, compared with every commit that the branch builds on.
    #[must_use]
    pub fn changes_workflow(mut self, file: WorkflowFile) -> Self {
        self.workflow_files.push(file);
        self
    }

    /// Sets the bundle's size.
    #[must_use]
    pub fn with_bytes(mut self, bytes: u64) -> Self {
        self.bytes = bytes;
        self
    }

    /// Sets how long git takes to list the bundle, and again to unpack it.
    #[must_use]
    pub fn checked_in_ms(mut self, milliseconds: u64) -> Self {
        self.check_ms = milliseconds;
        self
    }

    /// Returns the commits that the branch builds on.
    pub(crate) fn history(&self) -> &[String] {
        &self.history
    }

    pub(crate) fn unpack(&self, base: Option<&str>, list_workflows: bool) -> Unpacked {
        if !self.missing.is_empty() {
            let mut errors = String::from("error: Repository lacks these prerequisite commits:\n");
            for commit in &self.missing {
                errors.push_str(&alloc::format!("error: {commit} \n"));
            }
            return Unpacked::NotFetched { errors };
        }
        let holds = |base: &str| {
            let mut commits = self.refs.iter().map(|held| &held.commit);
            commits.any(|commit| commit == base) || self.history.iter().any(|held| held == base)
        };
        Unpacked::Whole {
            on_base: base.is_none_or(holds),
            workflow_files: if list_workflows {
                self.workflow_files.clone()
            } else {
                Vec::new()
            },
        }
    }
}

/// How a push fares, and how long each part of it takes.
///
/// The default answers truthfully, with no delay.
#[derive(Debug, Clone)]
pub struct Plan {
    /// Time to get a token. Git starts after it.
    pub login_ms: u64,
    /// Time from git's start until it has read the branch and sends the push.
    pub connect_ms: u64,
    /// Time from sending until the server moves the branch.
    pub land_ms: u64,
    /// Time from then until the reply arrives, or its loss is noticed.
    pub reply_ms: u64,
    /// How it ends.
    pub fate: Fate,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            login_ms: 0,
            connect_ms: 0,
            land_ms: 0,
            reply_ms: 0,
            fate: Fate::Answers,
        }
    }
}

/// How a push ends.
#[derive(Debug, Clone)]
pub enum Fate {
    /// The server moves the branch if it is still where it should be, and says so.
    Answers,
    /// The server does the same, and the reply is lost.
    LosesReply,
    /// The server acts, silently closes, and curl sends the same push again.
    ///
    /// The second copy arrives when git notices the first answer is missing,
    /// using the same expected branch position as the first copy.
    Resent,
    /// The connection is lost before the push arrives, which git can't tell apart.
    NeverArrives,
    /// The server refuses the push.
    Refuses {
        /// The reason in git's line about the branch.
        reason: String,
        /// Lines that the server writes besides, each after `remote: `.
        remote: String,
    },
    /// Git can't read the branch, so it sends nothing.
    FailsToConnect {
        /// What git writes, such as `fatal: unable to access …`.
        error: String,
    },
    /// No token can be had.
    NoLogin(NoLogin),
}

/// A push that was sent, as the server sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimPush {
    /// When git sent it.
    pub sent_at: VirtualTime,
    /// The repository.
    pub repo: Repository,
    /// What the token allows.
    pub permissions: Permissions,
    /// The full name of the branch's ref.
    pub name: String,
    /// The commit to put there.
    pub commit: String,
    /// Where the branch had to be.
    pub expected: Found,
    /// When the server tries to move the branch, if the push arrives and isn't refused.
    pub lands_at: Option<VirtualTime>,
    /// Whether the token's permissions suffice for the files it changes.
    pub permitted: bool,
}

type Place = (String, String);

struct Change {
    at: u64,
    place: Place,
    to: Found,
}

struct State {
    git: Option<String>,
    bundles: BTreeMap<String, Rc<Bundle>>,
    changes: Vec<Change>,
    plans: VecDeque<Plan>,
    reads: VecDeque<(u64, bool)>,
    history_reads: VecDeque<(u64, bool)>,
    parents: BTreeMap<String, Vec<String>>,
    pushes: Vec<SimPush>,
}

/// A simulated git server, with the bundles and the git program of one machine.
///
/// Clones share their state, so a test can keep one and give one to the plugin.
#[derive(Clone)]
pub struct Server(Rc<RefCell<State>>);

impl Default for Server {
    fn default() -> Self {
        Self(Rc::new(RefCell::new(State {
            git: Some("git version 2.53.0".into()),
            bundles: BTreeMap::new(),
            changes: Vec::new(),
            plans: VecDeque::new(),
            reads: VecDeque::new(),
            history_reads: VecDeque::new(),
            parents: BTreeMap::new(),
            pushes: Vec::new(),
        })))
    }
}

impl Server {
    /// Puts a bundle at a path.
    pub fn store(&self, path: impl Into<String>, bundle: Bundle) {
        let mut state = self.0.borrow_mut();
        state.bundles.insert(path.into(), Rc::new(bundle));
    }

    /// Sets what `git version` prints, or None if git isn't there.
    pub fn set_git(&self, version: Option<&str>) {
        self.0.borrow_mut().git = version.map(Into::into);
    }

    /// Moves, creates or deletes a branch from outside at a time.
    ///
    /// A push that lands in the same millisecond lands after it.
    pub fn change(&self, at: VirtualTime, repo: &Repository, branch: &str, to: Found) {
        self.0.borrow_mut().changes.push(Change {
            at: at.0,
            place: place(repo, &alloc::format!("refs/heads/{branch}")),
            to,
        });
    }

    /// Says how the next push without a plan fares.
    pub fn plan(&self, plan: Plan) {
        self.0.borrow_mut().plans.push_back(plan);
    }

    /// Says how long the next read of a branch takes, and whether it succeeds.
    ///
    /// Reads without such a plan succeed at once.
    pub fn plan_read(&self, takes_ms: u64, succeeds: bool) {
        self.0.borrow_mut().reads.push_back((takes_ms, succeeds));
    }

    /// Says how long the next read of a branch's history takes, and whether it succeeds.
    ///
    /// Reads without such a plan succeed at once.
    pub fn plan_history_read(&self, takes_ms: u64, succeeds: bool) {
        self.0
            .borrow_mut()
            .history_reads
            .push_back((takes_ms, succeeds));
    }

    /// Records that a commit builds on another, as a commit that someone else makes on a branch.
    ///
    /// A branch's history is its commit and every commit that this records it
    /// builds on, directly or through others.
    pub fn builds_on(&self, commit: impl Into<String>, parent: impl Into<String>) {
        let mut state = self.0.borrow_mut();
        let parents = state.parents.entry(commit.into()).or_default();
        parents.push(parent.into());
    }

    /// Reports whether a branch's history holds a commit at a time.
    #[must_use]
    pub fn holds(&self, at: VirtualTime, repo: &Repository, branch: &str, commit: &str) -> bool {
        match self.branch(at, repo, branch) {
            Found::At(tip) => self.descends(&tip, commit),
            Found::Absent => false,
        }
    }

    /// Reports whether `commit` is `ancestor` or builds on it.
    pub(crate) fn descends(&self, commit: &str, ancestor: &str) -> bool {
        let state = self.0.borrow();
        let mut seen = alloc::collections::BTreeSet::new();
        let mut next = alloc::vec![commit];
        while let Some(current) = next.pop() {
            if current == ancestor {
                return true;
            }
            if seen.insert(current) {
                let parents = state.parents.get(current).into_iter().flatten();
                next.extend(parents.map(String::as_str));
            }
        }
        false
    }

    /// Returns where a branch is at a time.
    #[must_use]
    pub fn branch(&self, at: VirtualTime, repo: &Repository, branch: &str) -> Found {
        let name = alloc::format!("refs/heads/{branch}");
        self.replay(&place(repo, &name), at.0).0
    }

    /// Returns every push that was sent.
    #[must_use]
    pub fn pushes(&self) -> Vec<SimPush> {
        self.0.borrow().pushes.clone()
    }

    /// Reports whether the push at this index of [pushes](Self::pushes) had moved its branch.
    #[must_use]
    pub fn has_landed(&self, push: usize, at: VirtualTime) -> bool {
        self.landed(push, at.0)
    }

    pub(crate) fn git(&self) -> Option<String> {
        self.0.borrow().git.clone()
    }

    pub(crate) fn bundle(&self, path: &str) -> Option<Rc<Bundle>> {
        self.0.borrow().bundles.get(path).cloned()
    }

    pub(crate) fn next_plan(&self) -> Plan {
        self.0.borrow_mut().plans.pop_front().unwrap_or_default()
    }

    pub(crate) fn next_read(&self) -> (u64, bool) {
        self.0.borrow_mut().reads.pop_front().unwrap_or((0, true))
    }

    pub(crate) fn next_history_read(&self) -> (u64, bool) {
        let mut state = self.0.borrow_mut();
        state.history_reads.pop_front().unwrap_or((0, true))
    }

    pub(crate) fn find(&self, remote: &Remote, at: u64) -> Found {
        self.replay(&place(&remote.login.repo, &remote.name), at).0
    }

    pub(crate) fn receive(&self, push: SimPush) -> usize {
        let mut state = self.0.borrow_mut();
        state.pushes.push(push);
        state.pushes.len().saturating_sub(1)
    }

    pub(crate) fn permitted(&self, push: usize) -> bool {
        let state = self.0.borrow();
        state.pushes.get(push).is_some_and(|push| push.permitted)
    }

    pub(crate) fn landed(&self, push: usize, at: u64) -> bool {
        let place = self
            .0
            .borrow()
            .pushes
            .get(push)
            .map(|push| place(&push.repo, &push.name));
        place.is_some_and(|place| self.replay(&place, at).1.contains(&push))
    }

    /// Applies what happened to a branch until a time, and lists the pushes that landed.
    fn replay(&self, place_of: &Place, until: u64) -> (Found, Vec<usize>) {
        enum What<'a> {
            Set(&'a Found),
            Push(usize, &'a SimPush),
        }
        let state = self.0.borrow();
        let set = state
            .changes
            .iter()
            .filter(|change| change.place == *place_of)
            .map(|change| (change.at, What::Set(&change.to)));
        let sent = state
            .pushes
            .iter()
            .enumerate()
            .filter(|(_, push)| place(&push.repo, &push.name) == *place_of && push.permitted)
            .filter_map(|(index, push)| Some((push.lands_at?.0, What::Push(index, push))));
        let mut events: Vec<_> = set.chain(sent).filter(|(at, _)| *at <= until).collect();
        events.sort_by_key(|(at, _)| *at);
        let mut found = Found::Absent;
        let mut landed = Vec::new();
        for (_, what) in events {
            match what {
                What::Set(to) => found = to.clone(),
                What::Push(index, push) if found == push.expected => {
                    found = Found::At(push.commit.clone());
                    landed.push(index);
                }
                What::Push(..) => {}
            }
        }
        (found, landed)
    }
}

fn place(repo: &Repository, name: &str) -> Place {
    (alloc::format!("{repo}").to_ascii_lowercase(), name.into())
}
