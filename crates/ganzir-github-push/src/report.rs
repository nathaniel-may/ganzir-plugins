//! Work out what a git command's output says happened.

use alloc::{
    collections::BTreeSet,
    format,
    string::{String, ToString},
    vec::Vec,
};
use ganzir_github::Failure;
use ganzir_github_permissions::redact_credentials;

use crate::{
    End, FoundSecret, GitPush, GitVersion, Guard, PushRefusal, SecretLocation, Unpacked,
    WorkflowChange, WorkflowFile,
};

/// The oldest git that has everything a push relies on.
///
/// Git 2.32 added the last of the settings, `GIT_CONFIG_GLOBAL` and
/// `push.negotiate`, but a push with the latter fails there. Git 2.34 is the
/// oldest version that is known to work.
pub const OLDEST_GIT: GitVersion = GitVersion {
    major: 2,
    minor: 34,
};

/// The most text from a server that a refusal repeats.
const MAX_REASON_CHARS: usize = 512;
/// The most secrets, and the most places for each, that a refusal lists.
const MAX_SECRETS: usize = 64;

/// Reads the output of `git version`.
pub(crate) fn version(text: &str) -> Option<GitVersion> {
    let mut numbers = text.trim().strip_prefix("git version ")?.split('.');
    Some(GitVersion {
        major: numbers.next()?.parse().ok()?,
        minor: numbers.next()?.parse().ok()?,
    })
}

/// Names the files in the output of a git diff with `--name-status -z`, each once.
///
/// It also reads the combined form that git gives for a merge commit, which
/// has one status letter for each parent.
#[must_use]
pub fn workflow_files(output: &[u8]) -> Vec<WorkflowFile> {
    let mut files = Vec::new();
    let mut seen = BTreeSet::new();
    let mut fields = output.split(|byte| *byte == 0);
    while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
        if !seen.insert(path) {
            continue;
        }
        let path = String::from_utf8_lossy(path).into_owned();
        let change = if status.contains(&b'D') {
            WorkflowChange::Removed
        } else if !status.is_empty() && status.iter().all(|letter| *letter == b'A') {
            WorkflowChange::Added
        } else {
            WorkflowChange::Changed
        };
        files.push(WorkflowFile { path, change });
    }
    files
}

/// Says why git couldn't take the branch out of the bundle.
pub(crate) fn not_unpacked(errors: &str) -> PushRefusal {
    let lacks = "error: Repository lacks these prerequisite commits:";
    let mut lines = errors.lines();
    if lines.any(|line| line == lacks) {
        let commits = lines
            .map_while(|line| line.strip_prefix("error: "))
            .filter_map(|line| line.get(..40))
            .filter(|id| id.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .map(Into::into)
            .collect();
        return PushRefusal::MissingCommits { commits };
    }
    // Git checks that everything reachable is there after it unpacked the rest.
    if errors.lines().any(|line| {
        line.starts_with("error: ") && line.ends_with(" did not send all necessary objects")
    }) {
        return PushRefusal::MissingCommits {
            commits: Vec::new(),
        };
    }
    // Such as `error in tree <id>: treeNotSorted: not properly sorted`, from `git fsck`.
    let flaw = errors
        .lines()
        .filter_map(|line| line.strip_prefix("error in "))
        .find_map(|line| line.split_once(": "));
    PushRefusal::BundleUnreadable {
        reason: match flaw {
            Some((_, flaw)) => shown(&["it holds a malformed object", flaw]),
            None => first_error(errors),
        },
    }
}

/// Judges an unpacked bundle, given whether a new branch was asked for.
pub(crate) fn unfit(unpacked: &Unpacked, new_branch: bool) -> Option<PushRefusal> {
    match unpacked {
        Unpacked::NotFetched { errors } => Some(not_unpacked(errors)),
        Unpacked::Whole { on_base: false, .. } if new_branch => Some(PushRefusal::NotFromStart),
        Unpacked::Whole { on_base: false, .. } => Some(PushRefusal::NotFastForward),
        Unpacked::Whole { workflow_files, .. } if !workflow_files.is_empty() => {
            Some(PushRefusal::ChangesWorkflows {
                files: workflow_files.clone(),
            })
        }
        Unpacked::Whole { .. } => None,
    }
}

/// What a finished `git push` establishes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// The branch is at the commit.
    Landed,
    /// Nothing changed, for this reason.
    NotDone(Failure<PushRefusal>),
    /// Git reports that the branch was elsewhere. A read can explain where it is.
    Moved(String),
    /// The server may have received the push.
    Lost,
}

/// Judges a push by the server's report, and by whether it can have been sent.
///
/// Text from before the push was sent, or from the server's side of a broken
/// connection, never counts as a refusal once it may have been sent.
pub(crate) fn verdict(push: &GitPush, branch: &str) -> Verdict {
    let refspec_end = format!(":refs/heads/{branch}");
    // A line of `git push --porcelain` is a flag, the refspec and a summary.
    let status = push.stdout.lines().find_map(|line| {
        let mut fields = line.split('\t');
        let (flag, refspec, summary) = (fields.next()?, fields.next()?, fields.next()?);
        refspec.ends_with(&refspec_end).then_some((flag, summary))
    });
    match (push.guard, status) {
        (_, Some(("=", _))) => Verdict::Landed,
        (_, Some((" " | "*", _))) if push.end == End::Succeeded => Verdict::Landed,
        (Guard::Refused, _) => {
            Verdict::Moved("the branch was elsewhere when the push began".into())
        }
        (Guard::Passed, Some(("!", summary))) => {
            match parenthesized(summary, "[remote rejected]") {
                Some(reason) => rejected(reason, &push.stderr),
                None => Verdict::Lost,
            }
        }
        (Guard::Passed, _) => Verdict::Lost,
        (Guard::NotReached, Some(("!", summary))) => Verdict::Moved(
            parenthesized(summary, "[rejected]")
                .unwrap_or(summary)
                .into(),
        ),
        (Guard::NotReached, _) if push.end == End::TimedOut => Verdict::NotDone(Failure::Deadline),
        (Guard::NotReached, _) => Verdict::NotDone(not_connected(&push.stderr)),
    }
}

impl GitPush {
    /// Reports whether the server refused the token itself.
    ///
    /// An adapter then has a token source forget the token.
    #[must_use]
    pub fn token_was_refused(&self) -> bool {
        token_was_refused(&self.stderr)
    }
}

/// Reports whether git's errors say that the server refused the token itself.
///
/// After an HTTP 401, git tries to ask for a user name and can't.
#[must_use]
pub fn token_was_refused(errors: &str) -> bool {
    errors.lines().any(|line| {
        line.starts_with("fatal: could not read Username for ")
            || line.starts_with("fatal: Authentication failed for ")
            || (line.starts_with("fatal: unable to access ")
                && line.ends_with(" returned error: 401"))
    })
}

fn parenthesized<'a>(summary: &'a str, kind: &str) -> Option<&'a str> {
    let reason = summary.strip_prefix(kind)?.trim();
    Some(
        reason
            .strip_prefix('(')
            .and_then(|reason| reason.strip_suffix(')'))
            .unwrap_or(reason),
    )
}

/// Says why git didn't get as far as sending anything.
fn not_connected(errors: &str) -> Failure<PushRefusal> {
    if token_was_refused(errors) {
        return Failure::AccessDenied;
    }
    for line in errors.lines() {
        if line.starts_with("fatal: repository '") && line.ends_with("' not found") {
            return Failure::NotFound;
        }
        let status = line
            .strip_prefix("fatal: unable to access '")
            .and_then(|rest| {
                rest.rsplit_once("' The requested URL returned error: ")
                    .or_else(|| rest.rsplit_once("': The requested URL returned error: "))
            })
            .map(|(_, status)| status);
        match status {
            Some("301" | "302" | "303" | "307" | "308") => return Failure::RepositoryMoved,
            Some("403") => return Failure::AccessDenied,
            Some("429") => return Failure::RateLimited { retry_at: None },
            _ => {}
        }
    }
    Failure::Unavailable
}

/// Reads the server's own report that it refused the branch.
fn rejected(reason: &str, errors: &str) -> Verdict {
    // Git marks every line that the server wrote.
    let remote: Vec<&str> = errors
        .lines()
        .filter_map(|line| line.strip_prefix("remote:"))
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let refuse = |refusal| Verdict::NotDone(Failure::Operation(refusal));
    if remote.iter().any(|line| {
        line.starts_with("error: GH009")
            || line.trim_start_matches("- ") == "GITHUB PUSH PROTECTION"
            || *line == "Push cannot contain secrets"
    }) {
        return refuse(PushRefusal::SecretsFound {
            secrets: secrets(&remote),
        });
    }
    let says = reason.to_ascii_lowercase();
    if says.starts_with("refusing to allow ") && says.contains("workflow") {
        return refuse(PushRefusal::WorkflowsNotPermitted {
            reason: shown(&[reason]),
        });
    }
    let moved = [
        "incorrect old value provided",
        "failed to update ref",
        "failed to lock",
        "cannot lock ref",
        "reference already exists",
        "remote ref updated since checkout",
        "fetch first",
        "stale info",
        "non-fast-forward",
    ];
    if moved.iter().any(|text| says.starts_with(text)) {
        return Verdict::Moved(explained(reason, &remote));
    }
    // The server's own trouble leaves open what it did before that.
    if says.contains("internal server error")
        || says.contains("timeout")
        || says.contains("timed out")
    {
        return Verdict::Lost;
    }
    let reason_text = explained(reason, &remote);
    let rule = says.contains("protected branch hook declined")
        || says.contains("rule violations")
        || remote
            .iter()
            .any(|line| line.starts_with("error: GH013:") || line.starts_with("error: GH006:"));
    refuse(if rule {
        PushRefusal::RuleViolation {
            reason: reason_text,
        }
    } else {
        PushRefusal::Rejected {
            reason: reason_text,
        }
    })
}

/// Lists the secrets in GitHub's explanation.
///
/// A heading between long dashes names the kind. Each place below it has a
/// line for the commit and one for the path.
fn secrets(remote: &[&str]) -> Vec<FoundSecret> {
    let mut found: Vec<FoundSecret> = Vec::new();
    let mut commit = None;
    for line in remote {
        let heading = line.trim_matches(|c: char| c == '—' || c == ' ');
        if line.starts_with("—— ") && line.ends_with("——") && !heading.is_empty() {
            if found.len() == MAX_SECRETS {
                break;
            }
            found.push(FoundSecret {
                kind: shown(&[heading]),
                locations: Vec::new(),
            });
            commit = None;
        } else if let Some(id) = line.strip_prefix("- commit: ") {
            commit = Some(id.chars().take(40).collect::<String>());
        } else if let Some(path) = line.strip_prefix("path: ")
            && let (Some(commit), Some(secret)) = (commit.take(), found.last_mut())
            && secret.locations.len() < MAX_SECRETS
        {
            secret.locations.push(SecretLocation {
                commit,
                path: shown(&[path]),
            });
        }
    }
    found
}

/// Joins git's reason with the errors the server sent besides it.
fn explained(reason: &str, remote: &[&str]) -> String {
    let mut lines: Vec<&str> = remote
        .iter()
        .map(|line| line.strip_prefix("error: ").unwrap_or(line))
        .collect();
    lines.push(reason);
    shown(&lines)
}

/// Returns the first error in git's output, without what git calls it.
pub(crate) fn first_error(errors: &str) -> String {
    let line = errors
        .lines()
        .find(|line| line.starts_with("fatal: ") || line.starts_with("error: "))
        .or_else(|| errors.lines().find(|line| !line.trim().is_empty()))
        .unwrap_or("git gave no reason");
    let line = line
        .strip_prefix("fatal: ")
        .or_else(|| line.strip_prefix("error: "))
        .unwrap_or(line);
    shown(&[line])
}

/// Joins lines into bounded text with no credential and no control character.
fn shown(lines: &[&str]) -> String {
    let mut text = String::new();
    for line in lines {
        if !text.is_empty() {
            text.push_str("; ");
        }
        text.push_str(&redact_credentials(line));
        if text.len() > MAX_REASON_CHARS * 4 {
            break;
        }
    }
    text.chars()
        .filter(|c| !c.is_control())
        .take(MAX_REASON_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests;
