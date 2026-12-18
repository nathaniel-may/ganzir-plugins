//! Own the disposable GitHub resources and assemble single-branch git bundles.

use std::{
    io::Write as _,
    path::Path,
    process::{Command, Output, Stdio},
    sync::Arc,
};

use ganzir_github::{
    Failure, Level, Permission, Permissions, Read, Repository, Response, WorkflowChanges, Write,
    WriteAnswer, permissions,
};
use ganzir_github_app::GithubApp;
use ganzir_github_pull_requests::{
    ClosePullRequest, ListPullRequests, OpenPullRequest, PullRequest, ReadPullRequest, StateFilter,
};
use ganzir_github_push::{Expected, PushAnswer, PushBundle, PushRefusal};
use reqwest::Method;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{
    Report, Result, Verdict,
    adapter::{Adapters, LiveOperation},
};

pub(crate) const CONTENTS_READ: Permissions = permissions![(Permission::CONTENTS, Level::Read)];
pub(crate) const CONTENTS_WRITE: Permissions = permissions![(Permission::CONTENTS, Level::Write)];
pub(crate) const ISSUES_WRITE: Permissions = permissions![(Permission::ISSUES, Level::Write)];

/// The environment variable holding a token that may post commit statuses.
pub(crate) const STATUS_TOKEN_VAR: &str = "LIVE_CHECK_STATUS_TOKEN";

pub(crate) struct Remote {
    pub(crate) repo: Repository,
    pub(crate) api: String,
    pub(crate) rt: tokio::runtime::Runtime,
    pub(crate) rest: reqwest::Client,
    pub(crate) tokens: Arc<GithubApp>,
    /// A token that may post commit statuses, from [`STATUS_TOKEN_VAR`].
    /// The App needs no Statuses write: only the status fixture posts them.
    pub(crate) status_token: Option<String>,
}

impl Remote {
    pub(crate) fn path(&self, suffix: &str) -> String {
        format!("/repos/{}{suffix}", self.repo)
    }

    pub(crate) fn call(
        &self,
        method: Method,
        path: &str,
        permissions: Permissions,
        body: Option<Value>,
    ) -> Result<(u16, Value)> {
        let (status, body, _) = self.call_with_rate_limit(method, path, permissions, body)?;
        Ok((status, body))
    }

    /// Reports GitHub's rate limit separately from the endpoint's refusal.
    pub(crate) fn call_with_rate_limit(
        &self,
        method: Method,
        path: &str,
        permissions: Permissions,
        body: Option<Value>,
    ) -> Result<(u16, Value, bool)> {
        let token = self
            .rt
            .block_on(self.tokens.token(&self.repo, permissions))
            .map_err(|e| e.to_string())?;
        self.send(method, path, token.expose(), body)
    }

    /// Posts a commit status with the token from [`STATUS_TOKEN_VAR`].
    pub(crate) fn post_status(&self, sha: &str, body: Value) -> Result<(u16, Value)> {
        let token = self
            .status_token
            .as_deref()
            .ok_or_else(|| format!("{STATUS_TOKEN_VAR} is unset"))?;
        let (status, body, _) = self.send(
            Method::POST,
            &self.path(&format!("/statuses/{sha}")),
            token,
            Some(body),
        )?;
        Ok((status, body))
    }

    fn send(
        &self,
        method: Method,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> Result<(u16, Value, bool)> {
        self.rt.block_on(async {
            let mut request = self
                .rest
                .request(method, format!("{}{path}", self.api))
                .header("Accept", "application/vnd.github+json")
                .bearer_auth(token);
            if let Some(body) = body {
                request = request.json(&body);
            }
            let response = request
                .send()
                .await
                .map_err(|_| "GitHub HTTP request failed")?;
            let status = response.status().as_u16();
            let rate_limit_headers = status == 403
                && (response
                    .headers()
                    .contains_key(reqwest::header::RETRY_AFTER)
                    || response
                        .headers()
                        .get("x-ratelimit-remaining")
                        .is_some_and(|value| value == "0"));
            let body = if status == 204 {
                Value::Null
            } else {
                match response.bytes().await.as_deref().map(ganzir_json::decode) {
                    Ok(Ok(body)) => body,
                    Ok(Err(ganzir_json::DecodeError::RepeatedKey)) => {
                        return Err("GitHub's answer contains a repeated JSON object key".into());
                    }
                    _ => Value::Null,
                }
            };
            let secondary_rate_limit = status == 403
                && body["message"].as_str().is_some_and(|message| {
                    message
                        .to_ascii_lowercase()
                        .contains("secondary rate limit")
                });
            let rate_limited = status == 429 || rate_limit_headers || secondary_rate_limit;
            Ok((status, body, rate_limited))
        })
    }

    pub(crate) fn metadata(&self) -> Result<Value> {
        let (status, body) = self.call(Method::GET, &self.path(""), Permissions::METADATA, None)?;
        if status != 200 {
            return Err(format!(
                "could not read the scratch repository (HTTP {status})"
            ));
        }
        if body["private"].as_bool() != Some(true)
            || !body["full_name"]
                .as_str()
                .is_some_and(|name| name.eq_ignore_ascii_case(&self.repo.to_string()))
        {
            return Err(
                "GitHub must identify the explicit destination as a private scratch repository"
                    .into(),
            );
        }
        Ok(body)
    }

    pub(crate) fn bot_id(&self, slug: &str) -> Result<u64> {
        if slug.is_empty() || !slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err("GitHub returned an invalid App slug".into());
        }
        let (status, body) = self.call(
            Method::GET,
            &format!("/users/{slug}%5Bbot%5D"),
            Permissions::METADATA,
            None,
        )?;
        match (status, body["id"].as_u64()) {
            (200, Some(id)) => Ok(id),
            _ => Err(format!("could not identify the App bot (HTTP {status})")),
        }
    }
}

struct OwnedBranch {
    name: String,
    intended_sha: String,
    confirmed: bool,
}

pub(crate) struct Fixture<'a> {
    pub(crate) remote: &'a Remote,
    pub(crate) adapters: &'a Adapters,
    pub(crate) report: &'a mut Report,
    pub(crate) metadata: &'a Value,
    pub(crate) id: String,
    pub(crate) start: String,
    directory: TempDir,
    branches: Vec<OwnedBranch>,
    opened: Vec<u64>,
    uncertain_pulls: Vec<(String, String)>,
    label_attempted: bool,
}

impl<'a> Fixture<'a> {
    pub(crate) fn new(
        remote: &'a Remote,
        adapters: &'a Adapters,
        metadata: &'a Value,
        report: &'a mut Report,
    ) -> Result<Self> {
        let default = metadata["default_branch"]
            .as_str()
            .ok_or("GitHub returned no default branch")?;
        let directory =
            tempfile::tempdir().map_err(|_| "could not create the local git fixture")?;
        let id = format!("gh-live-check-{}", uuid::Uuid::new_v4().simple());
        let mut fixture = Self {
            remote,
            adapters,
            report,
            metadata,
            id,
            start: String::new(),
            directory,
            branches: Vec::new(),
            opened: Vec::new(),
            uncertain_pulls: Vec::new(),
            label_attempted: false,
        };
        let token = remote
            .rt
            .block_on(remote.tokens.token(&remote.repo, CONTENTS_READ))
            .map_err(|e| e.to_string())?;
        fixture.git(
            &[
                "init",
                "--bare",
                "--quiet",
                "--object-format=sha1",
                "--template=",
            ],
            None,
        )?;
        let url = fixture.git_url();
        let from = format!("refs/heads/{default}:refs/heads/start");
        let output = fixture.git_authenticated(
            &[
                "fetch",
                "--quiet",
                "--no-tags",
                "--no-recurse-submodules",
                "--",
                &url,
                &from,
            ],
            token.expose(),
        )?;
        if !output.status.success() {
            return Err("git could not fetch the scratch repository default branch".into());
        }
        fixture.start = fixture.git(&["rev-parse", "refs/heads/start"], None)?;
        Ok(fixture)
    }

    pub(crate) fn repo(&self) -> Repository {
        self.remote.repo.clone()
    }

    fn git_url(&self) -> String {
        format!("https://github.com/{}.git", self.remote.repo)
    }

    fn command(&self) -> Command {
        let mut command = Command::new("git");
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_ALLOW_PROTOCOL", "https")
            .env("LC_ALL", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_AUTHOR_NAME", "GitHub plugin live check")
            .env(
                "GIT_AUTHOR_EMAIL",
                "plugins-live-check@users.noreply.github.com",
            )
            .env("GIT_COMMITTER_NAME", "GitHub plugin live check")
            .env(
                "GIT_COMMITTER_EMAIL",
                "plugins-live-check@users.noreply.github.com",
            )
            .current_dir(self.directory.path())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn git(&self, args: &[&str], input: Option<&str>) -> Result<String> {
        let subcommand = args.first().copied().unwrap_or("unknown");
        let fail = || format!("local git {subcommand} failed while preparing the fixture");
        let mut child = self
            .command()
            .args(args)
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .spawn()
            .map_err(|_| fail())?;
        let input_result = match (child.stdin.take(), input) {
            (Some(mut stdin), Some(input)) => stdin.write_all(input.as_bytes()),
            _ => Ok(()),
        };
        let output = child.wait_with_output().map_err(|_| fail())?;
        if output.status.success() && input_result.is_ok() {
            Ok(String::from_utf8_lossy(&output.stdout).trim().into())
        } else {
            Err(fail())
        }
    }

    fn git_authenticated(&self, args: &[&str], token: &str) -> Result<Output> {
        // Keep authentication out of git's arguments, URL, configuration files and diagnostic output.
        use base64::{Engine, engine::general_purpose::STANDARD};
        let encoded = STANDARD.encode(format!("x-access-token:{token}"));
        self.command()
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "http.https://github.com/.extraHeader")
            .env(
                "GIT_CONFIG_VALUE_0",
                format!("Authorization: Basic {encoded}"),
            )
            .args(["-c", "http.followRedirects=false"])
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|_| "could not run git against the scratch repository".into())
    }

    pub(crate) fn branch(&self, suffix: &str) -> String {
        format!("{}-{suffix}", self.id)
    }

    pub(crate) fn commit(&self, parent: &str, path: &str, contents: &str) -> Result<String> {
        self.git(&["read-tree", parent], None)?;
        let blob = self.git(&["hash-object", "-w", "--stdin"], Some(contents))?;
        self.git(
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{blob},{path}"),
            ],
            None,
        )?;
        let tree = self.git(&["write-tree"], None)?;
        self.git(
            &[
                "commit-tree",
                &tree,
                "-p",
                parent,
                "-m",
                &format!("Live check for {path}"),
            ],
            None,
        )
    }

    fn bundle(&self, directory: &Path, branch: &str, commit: &str) -> Result<String> {
        let branch = format!("refs/heads/{branch}");
        self.git(&["update-ref", &branch, commit], None)?;
        let path = directory.join("fixture.bundle");
        let path = path.to_str().ok_or("temporary bundle path is not UTF-8")?;
        self.git(&["bundle", "create", path, &branch], None)?;
        Ok(path.into())
    }

    pub(crate) fn push(
        &mut self,
        branch: &str,
        commit: &str,
        changes: WorkflowChanges,
    ) -> Result<PushAnswer> {
        let directory = tempfile::tempdir_in(self.directory.path())
            .map_err(|_| "could not create a local bundle directory")?;
        let bundle = self.bundle(directory.path(), branch, commit)?;
        self.expect_absent_branch(branch, commit)?;
        let answer = self
            .adapters_call(PushBundle {
                repo: self.repo(),
                bundle,
                branch: branch.into(),
                commit: commit.into(),
                expected: Expected::Absent {
                    starts_from: Some(self.start.clone()),
                },
                workflow_changes: changes,
            })
            .map(|response| response.0);
        match &answer {
            Ok(WriteAnswer::Done(())) => self.confirm_branch(branch),
            Ok(WriteAnswer::NotDone(Failure::Operation(
                PushRefusal::ChangesWorkflows { .. } | PushRefusal::BranchMoved { .. },
            ))) => self
                .branches
                .retain(|entry| entry.name != branch || entry.confirmed),
            _ => {}
        }
        answer
    }

    fn ref_info(&self, branch: &str) -> Result<(u16, Value)> {
        self.remote.call(
            Method::GET,
            &self.remote.path(&format!("/git/ref/heads/{branch}")),
            CONTENTS_WRITE,
            None,
        )
    }

    fn expect_absent_branch(&mut self, name: &str, sha: &str) -> Result<()> {
        let (status, _) = self.ref_info(name)?;
        if status != 404 {
            return Err(format!(
                "could not establish that {name} was absent (HTTP {status})"
            ));
        }
        if !self.branches.iter().any(|branch| branch.name == name) {
            self.branches.push(OwnedBranch {
                name: name.into(),
                intended_sha: sha.into(),
                confirmed: false,
            });
        }
        Ok(())
    }

    fn confirm_branch(&mut self, name: &str) {
        if let Some(branch) = self.branches.iter_mut().find(|branch| branch.name == name) {
            branch.confirmed = true;
        }
    }

    pub(crate) fn push_without_workflows(&mut self, branch: &str, commit: &str) -> Result<Verdict> {
        self.expect_absent_branch(branch, commit)?;
        let token = self
            .remote
            .rt
            .block_on(self.remote.tokens.token(&self.remote.repo, CONTENTS_WRITE))
            .map_err(|e| e.to_string())?;
        let output = self.git_authenticated(
            &[
                "push",
                "--porcelain",
                &format!("--force-with-lease=refs/heads/{branch}:"),
                "--",
                &self.git_url(),
                &format!("{commit}:refs/heads/{branch}"),
            ],
            token.expose(),
        )?;
        if output.status.success() {
            self.confirm_branch(branch);
            return Ok(Verdict::Fail(
                "done: GitHub accepted a workflow change without Workflows write".into(),
            ));
        }
        let stderr = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
        let stdout = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
        if [stderr, stdout].iter().any(|text| {
            text.contains("workflow") && (text.contains("permission") || text.contains("scope"))
        }) {
            Ok(Verdict::Pass(
                "not done: GitHub required Workflows write".into(),
            ))
        } else {
            Ok(Verdict::Fail(
                "git exited unsuccessfully without a recognizable Workflows permission refusal"
                    .into(),
            ))
        }
    }

    pub(crate) fn adapters_call<O: LiveOperation>(&self, operation: O) -> Result<Response<O>> {
        operation.run(self.adapters)
    }

    pub(crate) fn open(&mut self, name: &str, head: &str, base: &str) -> Result<PullRequest> {
        let answer = self
            .adapters_call(OpenPullRequest {
                repo: self.repo(),
                head: head.into(),
                base: base.into(),
                title: self.id.clone(),
                body: "Disposable GitHub plugin live check.".into(),
                draft: false,
            })
            .map(|response| response.0);
        match &answer {
            Ok(WriteAnswer::Done(pull)) => self.opened.push(pull.number),
            Ok(WriteAnswer::Unknown) | Err(_) => {
                self.uncertain_pulls.push((head.into(), base.into()))
            }
            Ok(WriteAnswer::NotDone(_)) => {}
        }
        self.write_answer(name, answer)
            .ok_or_else(|| "could not open the fixture pull request".into())
    }

    pub(crate) fn read<O: LiveOperation<Mode = Read>>(
        &mut self,
        name: &str,
        operation: O,
        detail: impl FnOnce(&O::Output) -> Result<String>,
    ) -> Option<O::Output> {
        match self.adapters_call(operation) {
            Ok(Response(Ok(output))) => match detail(&output) {
                Ok(detail) => {
                    self.report.line(name, Verdict::Pass(detail));
                    Some(output)
                }
                Err(detail) => {
                    self.report.line(name, Verdict::Fail(detail));
                    None
                }
            },
            Ok(Response(Err(error))) => {
                self.failure(name, "read failed", &error);
                None
            }
            Err(error) => {
                self.report.line(name, Verdict::Fail(error));
                None
            }
        }
    }

    pub(crate) fn failure<F: std::fmt::Debug>(
        &mut self,
        name: &str,
        context: &str,
        error: &Failure<F>,
    ) {
        self.report.line(
            name,
            Verdict::Fail(self.adapters.tokens.hide(&format!("{context}: {error:?}"))),
        );
    }

    pub(crate) fn write<O: LiveOperation<Mode = Write>>(
        &mut self,
        name: &str,
        operation: O,
    ) -> Option<O::Output> {
        let answer = self.adapters_call(operation).map(|response| response.0);
        self.write_answer(name, answer)
    }

    pub(crate) fn write_answer<T, F: std::fmt::Debug>(
        &mut self,
        name: &str,
        answer: Result<WriteAnswer<T, F>>,
    ) -> Option<T> {
        match answer {
            Ok(WriteAnswer::Done(output)) => {
                self.report.line(name, Verdict::Pass("done".into()));
                Some(output)
            }
            Ok(WriteAnswer::NotDone(error)) => {
                self.failure(name, "not done", &error);
                None
            }
            Ok(WriteAnswer::Unknown) => {
                self.report.line(name, Verdict::Fail("unknown".into()));
                None
            }
            Err(error) => {
                self.report.line(name, Verdict::Fail(error));
                None
            }
        }
    }

    pub(crate) fn label(&mut self) -> Result<String> {
        let label = self.id.clone();
        let response = self.remote.call(
            Method::POST,
            &self.remote.path("/labels"),
            ISSUES_WRITE,
            Some(json!({"name": label, "color": "eeeeee", "description": self.id})),
        );
        self.label_attempted = matches!(response, Ok((201 | 500..=599, _)) | Err(_));
        match response {
            Ok((201, _)) => Ok(label),
            Ok((status, _)) => Err(format!("could not create fixture label (HTTP {status})")),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn cleanup(&mut self) {
        for number in std::mem::take(&mut self.opened) {
            match self.adapters_call(ReadPullRequest {
                repo: self.repo(),
                number,
            }) {
                Ok(Response(Ok(pull))) if pull.state == "open" => self.close(number),
                Ok(Response(Ok(_))) => {}
                _ => self.report.line(
                    "cleanup-pull",
                    Verdict::Fail(format!(
                        "could not read pull request #{number} before cleanup"
                    )),
                ),
            }
        }
        for (head, base) in std::mem::take(&mut self.uncertain_pulls) {
            let operation = ListPullRequests {
                repo: self.repo(),
                state: StateFilter::Open,
                head: Some(format!("{}:{head}", self.remote.repo.owner)),
                base: Some(base.clone()),
                limit: 20,
            };
            if let Ok(Response(Ok(pulls))) = self.adapters_call(operation) {
                let title = self.id.clone();
                for pull in pulls.items.into_iter().filter(|pull| {
                    pull.head.name == head && pull.base.name == base && pull.title == title
                }) {
                    self.close(pull.number);
                }
            }
            self.report.line("cleanup-pull", Verdict::Fail(format!("open had no definitive answer; verify no later pull request from {head} into {base}")));
        }
        if self.label_attempted {
            let label = self.id.clone();
            let suffix = format!("/labels/{label}");
            let response =
                self.remote
                    .call(Method::GET, &self.remote.path(&suffix), ISSUES_WRITE, None);
            match response {
                Ok((200, body)) if body["description"].as_str() == Some(&label) => {
                    self.delete("cleanup-label", &label, &suffix, ISSUES_WRITE)
                }
                Ok((404, _)) => {}
                _ => self.report.line(
                    "cleanup-label",
                    Verdict::Fail(format!("could not verify ownership of {label}")),
                ),
            }
        }
        for branch in std::mem::take(&mut self.branches) {
            let name = branch.name;
            match self.ref_info(&name) {
                Ok((200, body))
                    if branch.confirmed
                        || body["object"]["sha"].as_str() == Some(&branch.intended_sha) =>
                {
                    self.delete(
                        "cleanup-branch",
                        &name,
                        &format!("/git/refs/heads/{name}"),
                        CONTENTS_WRITE,
                    )
                }
                Ok((404, _)) => self.report.line(
                    "cleanup-branch",
                    Verdict::Pass(format!("already absent: {name}")),
                ),
                Ok((status, _)) => self.report.line(
                    "cleanup-branch",
                    Verdict::Fail(format!(
                        "could not verify ownership of {name} (HTTP {status})"
                    )),
                ),
                Err(error) => self.report.line(
                    "cleanup-branch",
                    Verdict::Fail(format!("could not locate {name} for deletion: {error}")),
                ),
            }
        }
    }

    fn close(&mut self, number: u64) {
        self.write(
            &format!("cleanup-close-{number}"),
            ClosePullRequest {
                repo: self.repo(),
                number,
            },
        );
    }

    fn delete(&mut self, name: &str, item: &str, suffix: &str, permissions: Permissions) {
        let result = self
            .remote
            .call(Method::DELETE, &self.remote.path(suffix), permissions, None);
        let verdict = match result {
            Ok((204, _)) => Verdict::Pass(format!("done: removed {item}")),
            Ok((404, _)) => Verdict::Pass(format!("already absent: {item}")),
            Ok((status, _)) => Verdict::Fail(format!("could not remove {item} (HTTP {status})")),
            Err(error) => Verdict::Fail(format!("could not remove {item}: {error}")),
        };
        self.report.line(name, verdict);
    }
}
