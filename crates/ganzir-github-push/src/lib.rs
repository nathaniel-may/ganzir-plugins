//! Push one branch from a git bundle to GitHub, as a Ganzir Request.
//!
//! Commits can be made where there is no access to GitHub: in a sandbox, on
//! another machine, or by a person who sends a file. Git's format for handing
//! them over is the [bundle](https://git-scm.com/docs/git-bundle). An
//! application that receives one can check it and put its branch on a
//! repository with a [PushBundle] Request.
//!
//! This crate holds the Request, its answers and every decision. An adapter
//! does the work: `ganzir-github-push-tokio` runs `git`, and `ganzir-github-push-sim`
//! simulates it and the server. Their documentation has a complete
//! application each. Besides the adapter's plugin, an application needs
//! nothing else for pushing. List these Messages:
//! [Request](ganzir_github::Request)\<[PushBundle]\>,
//! [Response](ganzir_github::Response)\<[PushBundle]\> and [Progress].
//!
//! # Preparing a bundle
//!
//! Use `git bundle create fix.bundle fix` to include the branch's complete
//! history. Give [`PushBundle`] an absolute path and full commit IDs. Use
//! [`Expected::At`] with the remote commit to fast-forward, or
//! [`Expected::Absent`] with a starting commit you trust and know is already
//! present on the remote when creating a branch.
//!
//! After an uncertain write, read back the branch before deciding whether
//! to repeat the Request with the same expectation. A restored old ref or
//! a deleted branch can let a repeated push land again. A changed
//! expectation is a new decision about the branch to update.
//!
//! # What is checked before anything is sent
//!
//! The bundle is copied, and the copy is unpacked in an empty repository of
//! its own. The push goes ahead if the bundle
//!
//! - holds exactly the branch and the commit that the Request names,
//! - holds the branch's whole history,
//! - builds on the commit that the Request [expects](Expected) the branch to
//!   be at, or the starting commit for a new branch when supplied, and
//! - with [WorkflowChanges::Refuse](ganzir_github::WorkflowChanges::Refuse), changes
//!   no file under `.github/workflows`. The token is a second safeguard: it
//!   only carries GitHub's permission for that with
//!   [Allow](ganzir_github::WorkflowChanges::Allow).
//!
//! # How the plugin answers a push
//!
//! Each Request starts at most one git push. Its branch update lands only if
//! the branch is where the Request said. The server compares and moves the
//! branch in the same operation. After a lost answer or at the time limit, the
//! plugin reads where the branch is, and when it is at another commit, whether
//! its history holds the commit. [PushAnswer] says what Done means.
//!
//! # Cancelling and stopping
//!
//! Until git starts to push, a Cancel or Stopping ends the Request as
//! [Stopped](ganzir::Canceled::Stopped), and nothing was sent. After that, the
//! push and the reads after a lost reply finish within their
//! [Limits], under a Hold while the application is stopping, and the Request
//! is answered.
//!
//! # Examples
//!
//! Decide what to do about an answer:
//!
//! ```
//! use ganzir_github::{Failure, WriteAnswer};
//! use ganzir_github_push::{PushAnswer, PushRefusal};
//!
//! fn describe(answer: &PushAnswer) -> String {
//!     match answer {
//!         WriteAnswer::Done(()) => "pushed".into(),
//!         WriteAnswer::NotDone(Failure::Operation(PushRefusal::ChangesWorkflows { files })) => {
//!             format!("needs a person's approval: {} workflow files change", files.len())
//!         }
//!         WriteAnswer::NotDone(Failure::Operation(PushRefusal::BranchMoved { now: None })) => {
//!             "no push was sent and the branch could not be read".into()
//!         }
//!         WriteAnswer::NotDone(Failure::Operation(
//!             PushRefusal::BranchMoved { now: Some(_) } | PushRefusal::Rejected { .. },
//!         ))
//!         | WriteAnswer::Unknown => "check the remote ref and history before sending again".into(),
//!         WriteAnswer::NotDone(failure) => format!("not pushed: {failure:?}"),
//!     }
//! }
//! assert_eq!(describe(&WriteAnswer::Done(())), "pushed");
//! let unsent = WriteAnswer::NotDone(Failure::Operation(PushRefusal::BranchMoved { now: None }));
//! assert_eq!(describe(&unsent), "no push was sent and the branch could not be read");
//! assert_eq!(describe(&WriteAnswer::Unknown), "check the remote ref and history before sending again");
//! ```
#![no_std]
#![forbid(unsafe_code)]
#![deny(missing_docs, rustdoc::broken_intra_doc_links)]

extern crate alloc;

mod plugin;
mod report;
mod request;
mod settings;

#[doc(inline)]
pub use plugin::{
    Command, End, Event, Fault, GitPush, Guard, History, Located, NoLogin, Opened, Progress,
    PushBundles, Pushed, Remote, Unpacked,
};
#[doc(inline)]
pub use report::{OLDEST_GIT, token_was_refused, workflow_files};
#[doc(inline)]
pub use request::{
    BundleRef, Expected, Found, FoundSecret, GitVersion, InvalidPart, PushAnswer, PushBundle,
    PushRefusal, SecretLocation, WorkflowChange, WorkflowFile,
};
#[doc(inline)]
pub use settings::{InvalidServer, Limits, Settings};
