//! Exercise the pull request operations and compare workflow permission behavior.

use ganzir_github::{Failure, Operation, Response, WriteAnswer};
use ganzir_github_pull_requests::*;
use ganzir_github_push::PushRefusal;
use reqwest::Method;
use serde_json::json;

use crate::{Result, Verdict, adapter::ChecksWithoutContents, fixture::Fixture};

pub(crate) type Scenario =
    fn(&mut Fixture<'_>, &dyn Fn(&str) -> bool, &str, Option<&str>) -> Result<()>;

pub(crate) const BASIC: &[&str] = &[
    "push",
    "open",
    "read",
    "list",
    "list-files",
    "list-commits",
    "edit",
    "change-base",
    "draft",
    "ready",
    "comment",
    "review-comment",
    "approve",
    "request-changes",
    "list-comments",
    "list-reviews",
    "list-review-comments",
    "request-reviewer",
    "remove-reviewer",
    "add-label",
    "remove-label",
    "add-assignee",
    "remove-assignee",
    "update-branch",
    "post-status-twice",
    "read-checks",
    "checks-without-contents",
    "wait-for-checks",
    "close",
    "reopen",
    "enable-auto-merge",
    "disable-auto-merge",
    "merge",
];
pub(crate) const WORKFLOW: &[&str] = &[
    "push-workflow-refuse",
    "push-workflow-no-permission",
    "push-workflow-allow",
    "merge-workflow-refuse",
    "merge-workflow-no-permission",
    "merge-workflow-allow",
    "update-branch-with-workflow",
];

fn require(condition: bool, detail: &str) -> Result<String> {
    if condition {
        Ok(detail.into())
    } else {
        Err(format!("response did not confirm: {detail}"))
    }
}

fn push(
    f: &mut Fixture<'_>,
    name: &str,
    branch: &str,
    sha: &str,
    changes: WorkflowChanges,
) -> Result<()> {
    let answer = f.push(branch, sha, changes);
    f.write_answer(name, answer)
        .ok_or_else(|| format!("{name} did not establish the fixture branch"))
}

fn methods() -> Vec<MergeMethod> {
    vec![MergeMethod::Merge, MergeMethod::Squash, MergeMethod::Rebase]
}

fn merge(
    f: &Fixture<'_>,
    number: u64,
    head_sha: &str,
    workflow_changes: WorkflowChanges,
) -> MergePullRequest {
    MergePullRequest {
        repo: f.repo(),
        number,
        head_sha: head_sha.into(),
        methods: methods(),
        commit_title: None,
        commit_message: None,
        workflow_changes,
    }
}

pub(crate) fn basic(
    f: &mut Fixture<'_>,
    want: &dyn Fn(&str) -> bool,
    owner: &str,
    slug: Option<&str>,
) -> Result<()> {
    let start = f.start.clone();
    let content = format!("{}.txt", f.id);
    let mut sha = f.commit(&start, &content, "GitHub plugin live check\n")?;
    let initial_head = sha.clone();
    let head = f.branch("head");
    push(f, "push", &head, &sha, WorkflowChanges::Refuse)?;
    if !BASIC
        .iter()
        .copied()
        .any(|name| name != "push" && want(name))
    {
        return Ok(());
    }
    let base = f.branch("base");
    push(f, "setup-base", &base, &start, WorkflowChanges::Refuse)?;
    let pull = f.open("open", &head, &base)?;
    let number = pull.number;
    let repo = f.repo();

    if want("read") {
        f.read(
            "read",
            ReadPullRequest {
                repo: repo.clone(),
                number,
            },
            |read| {
                require(
                    read.number == number && read.head.sha == sha && read.base.name == base,
                    "the fixture pull request and both refs matched",
                )
            },
        );
    }
    if want("list") {
        f.read(
            "list",
            ListPullRequests {
                repo: repo.clone(),
                state: StateFilter::Open,
                head: Some(format!("{}:{head}", repo.owner)),
                base: Some(base),
                limit: 10,
            },
            |pulls| {
                require(
                    pulls.items.iter().any(|pull| pull.number == number),
                    "list contained the fixture pull request",
                )
            },
        );
    }
    if want("list-files") {
        f.read(
            "list-files",
            ListFiles {
                repo: repo.clone(),
                number,
                head_sha: sha.clone(),
            },
            |files| {
                require(
                    files.iter().any(|file| file.path == content),
                    "list contained the fixture file",
                )
            },
        );
    }
    if want("list-commits") {
        f.read(
            "list-commits",
            ListCommits {
                repo: repo.clone(),
                number,
                limit: 10,
            },
            |commits| {
                require(
                    commits.items.iter().any(|commit| commit.sha == sha),
                    "list contained the fixture commit",
                )
            },
        );
    }
    if want("edit") {
        f.write(
            "edit",
            EditPullRequest {
                repo: repo.clone(),
                number,
                title: Some(format!("{} edited", f.id)),
                body: Some("Updated plugin live check description.".into()),
            },
        );
    }
    let advance = want("update-branch");
    if advance || want("change-base") {
        let alternate = f.branch("alternate-base");
        let result = f
            .commit(
                &start,
                &format!("{}-base.txt", f.id),
                "Advance the fixture base\n",
            )
            .and_then(|commit| {
                push(
                    f,
                    "setup-alternate-base",
                    &alternate,
                    &commit,
                    WorkflowChanges::Refuse,
                )
            });
        if result.is_ok()
            && f.write(
                "change-base",
                ChangeBase {
                    repo: repo.clone(),
                    number,
                    base: alternate,
                },
            )
            .is_some()
            && advance
            && let Some(updated) = f.write(
                "update-branch",
                UpdateBranch {
                    repo: repo.clone(),
                    number,
                    head_sha: sha.clone(),
                },
            )
        {
            sha = updated.head_sha;
        }
    }
    if want("draft") || want("ready") {
        let draft = f
            .write(
                "draft",
                ConvertToDraft {
                    repo: repo.clone(),
                    number,
                },
            )
            .is_some();
        if draft
            && (want("ready")
                || want("request-reviewer")
                || want("remove-reviewer")
                || want("merge")
                || want("enable-auto-merge")
                || want("disable-auto-merge"))
        {
            f.write(
                "ready",
                MarkReady {
                    repo: repo.clone(),
                    number,
                },
            );
        }
    }

    discussion(f, want, slug, number, &sha, &content);
    participation(f, want, owner, number);

    let statuses = want("post-status-twice");
    let wait = want("wait-for-checks");
    let status_context = f.id.clone();
    let status_token = f.remote.status_token.is_some();
    if !status_token {
        let reason = format!("{} is unset", crate::fixture::STATUS_TOKEN_VAR);
        for name in ["post-status-twice", "wait-for-checks"] {
            if want(name) {
                f.report.line(name, Verdict::Skip(reason.clone()));
            }
        }
    }
    let posted = if status_token && (statuses || wait) {
        let mut posted = true;
        let attempts = if statuses { 2 } else { 1 };
        for attempt in 1..=attempts {
            let result = f.remote.post_status(
                &sha,
                json!({ "state": "success", "context": status_context, "description": "Plugin live check" }),
            );
            let name = format!("status-post-{attempt}");
            match result {
                Ok((201, _)) => f.report.line(&name, Verdict::Pass("done".into())),
                Ok((status, _)) => {
                    posted = false;
                    f.report
                        .line(&name, Verdict::Fail(format!("HTTP {status}")));
                }
                Err(error) => {
                    posted = false;
                    f.report.line(&name, Verdict::Fail(error));
                }
            }
        }
        posted
    } else {
        false
    };

    let read = ReadChecks {
        repo: repo.clone(),
        number,
    };
    let check_control = want("checks-without-contents");
    if want("read-checks") || statuses || check_control {
        let result = f.read("read-checks", read.clone(), |value| {
            if value.pull.head.sha != sha {
                return Err("checks reported a different head".into());
            }
            Ok(format!(
                "{} statuses returned, incomplete: {:?}",
                value.statuses.items.len(),
                value.incomplete()
            ))
        });
        if statuses
            && status_token
            && let Some(checks) = &result
        {
            let count = checks
                .statuses
                .items
                .iter()
                .filter(|status| status.context == status_context)
                .count();
            let detail = format!(
                "{count} matching statuses returned for one SHA and context, statuses capped: {}",
                checks.statuses.more
            );
            let verdict = if posted && !checks.statuses.more && count > 0 {
                Verdict::Pass(detail)
            } else {
                Verdict::Fail(detail)
            };
            f.report.line("post-status-twice", verdict);
        }
        if check_control {
            let verdict = match result {
                Some(baseline) if baseline.incomplete().is_none() => {
                    compare_contents_grants(f, read, &baseline)
                }
                _ => Verdict::Fail("could not establish a complete baseline with Contents".into()),
            };
            f.report.line("checks-without-contents", verdict);
        }
    }

    if wait && status_token && !posted {
        f.report.line(
            "wait-for-checks",
            Verdict::Fail("prerequisite: could not post the fixture status".into()),
        );
    }
    if wait && posted {
        let request = ChecksAwaited::new(repo.clone(), number, &sha).with_limit_ms(15_000);
        let verdict = match crate::adapter::wait(f.adapters, request) {
            Ok(ChecksConcluded(Conclusion::GoodEnough(_))) => {
                Verdict::Pass("the check rule accepted the pinned head".into())
            }
            Ok(ChecksConcluded(conclusion)) => {
                Verdict::Fail(f.adapters.tokens.hide(&format!("{conclusion:?}")))
            }
            Err(error) => Verdict::Fail(error),
        };
        f.report.line("wait-for-checks", verdict);
    }
    if want("close") || want("reopen") {
        let closed = f
            .write(
                "close",
                ClosePullRequest {
                    repo: repo.clone(),
                    number,
                },
            )
            .is_some();
        if closed && (want("reopen") || want("merge")) {
            f.write(
                "reopen",
                ReopenPullRequest {
                    repo: repo.clone(),
                    number,
                },
            );
        }
    }
    if want("enable-auto-merge") || want("disable-auto-merge") {
        // This pull request can merge automatically without consuming the manual merge fixture.
        let target = f.branch("auto-base");
        let auto_head = f.branch("auto-head");
        if push(
            f,
            "setup-auto-base",
            &target,
            &start,
            WorkflowChanges::Refuse,
        )
        .is_ok()
            && push(
                f,
                "setup-auto-head",
                &auto_head,
                &initial_head,
                WorkflowChanges::Refuse,
            )
            .is_ok()
            && let Ok(auto) = f.open("setup-auto-open", &auto_head, &target)
        {
            auto_merge(f, auto.number, &auto.head.sha);
        }
    }
    if want("merge") {
        f.write("merge", merge(f, number, &sha, WorkflowChanges::Refuse));
    }
    Ok(())
}

fn compare_contents_grants(f: &Fixture<'_>, request: ReadChecks, baseline: &Checks) -> Verdict {
    let narrow = ChecksWithoutContents(request);
    if let Err(error) = f
        .remote
        .rt
        .block_on(f.remote.tokens.token(&f.remote.repo, narrow.permissions()))
    {
        return Verdict::Fail(format!("could not verify the narrowed grant: {error}"));
    }
    match f.adapters_call(narrow) {
        Ok(Response(Ok(narrow))) if narrow.pull.head.sha == baseline.pull.head.sha => {
            let observe = |checks: &Checks| {
                format!(
                    "{} workflows, {} statuses, rollup present: {}, incomplete: {:?}",
                    checks.workflow_runs.items.len(),
                    checks.statuses.items.len(),
                    checks.rollup.is_some(),
                    checks.incomplete(),
                )
            };
            Verdict::Pass(format!(
                "with Contents: {}; without Contents: {}",
                observe(baseline),
                observe(&narrow)
            ))
        }
        Ok(Response(Ok(_))) => Verdict::Fail("the two grants returned different heads".into()),
        Ok(Response(Err(failure @ (Failure::AccessDenied | Failure::NotFound)))) => Verdict::Pass(
            format!("the declared grant read the pinned head; without Contents: {failure:?}"),
        ),
        Ok(Response(Err(error))) => Verdict::Fail(
            f.adapters
                .tokens
                .hide(&format!("could not compare grants: {error:?}")),
        ),
        Err(error) => Verdict::Fail(error),
    }
}

fn discussion(
    f: &mut Fixture<'_>,
    want: &dyn Fn(&str) -> bool,
    slug: Option<&str>,
    number: u64,
    sha: &str,
    content: &str,
) {
    let repo = f.repo();
    let bot = slug.and_then(|slug| match f.remote.bot_id(slug) {
        Ok(id) => Some(id),
        Err(error) => {
            f.report.line("setup-bot", Verdict::Fail(error));
            None
        }
    });
    if let Some(bot_id) = bot {
        if want("comment") || want("list-comments") {
            f.write(
                "comment",
                Comment {
                    repo: repo.clone(),
                    number,
                    body: "Live check conversation comment.".into(),
                    bot_id,
                },
            );
        }
        if want("review-comment") || want("list-reviews") || want("list-review-comments") {
            f.write(
                "review-comment",
                SubmitCommentReview {
                    repo: repo.clone(),
                    number,
                    head_sha: sha.into(),
                    body: "Live check review.".into(),
                    comments: vec![DraftComment {
                        path: content.into(),
                        body: "Live check line comment.".into(),
                        line: 1,
                        side: Side::Right,
                        start: None,
                    }],
                    bot_id,
                },
            );
        }
        if want("approve") {
            let answer = f.adapters_call(ApprovePullRequest {
                repo: repo.clone(),
                number,
                head_sha: sha.into(),
                body: String::new(),
                comments: vec![],
                bot_id,
            });
            report_self_review(f, "approve", answer);
        }
        if want("request-changes") {
            let answer = f.adapters_call(RequestChanges {
                repo: repo.clone(),
                number,
                head_sha: sha.into(),
                body: "Live check change request.".into(),
                comments: vec![],
                bot_id,
            });
            report_self_review(f, "request-changes", answer);
        }
    }
    if want("list-comments") {
        f.read(
            "list-comments",
            ListComments {
                repo: repo.clone(),
                number,
                limit: 20,
            },
            |listed| {
                require(
                    listed.items.iter().any(|item| {
                        item.body.as_deref() == Some("Live check conversation comment.")
                    }),
                    "list contained the fixture conversation comment",
                )
            },
        );
    }
    if want("list-reviews") {
        f.read(
            "list-reviews",
            ListReviews {
                repo: repo.clone(),
                number,
                limit: 20,
            },
            |listed| {
                require(
                    listed
                        .items
                        .iter()
                        .any(|item| item.body.as_deref() == Some("Live check review.")),
                    "list contained the fixture review",
                )
            },
        );
    }
    if want("list-review-comments") {
        f.read(
            "list-review-comments",
            ListReviewComments {
                repo,
                number,
                limit: 20,
            },
            |listed| {
                require(
                    listed
                        .items
                        .iter()
                        .any(|item| item.path == content && item.line == Some(1)),
                    "list contained the fixture line comment",
                )
            },
        );
    }
}

fn report_self_review<T>(f: &mut Fixture<'_>, name: &str, answer: Result<Response<T>>)
where
    T: ganzir_github::Allowable<
            Mode = ganzir_github::Write,
            Output = PostedReview,
            Refusal = ReviewRefusal,
        >,
{
    match answer.map(|response| response.0) {
        Ok(WriteAnswer::NotDone(Failure::Operation(ReviewRefusal::OwnPullRequest))) => {
            f.report.line(
                name,
                Verdict::Pass(
                    "not done: an author cannot submit this verdict on its own pull request".into(),
                ),
            );
        }
        Ok(WriteAnswer::Done(_)) => f.report.line(
            name,
            Verdict::Fail("done: the App submitted a verdict on its own pull request".into()),
        ),
        answer => {
            f.write_answer(name, answer);
        }
    }
}

fn participation(f: &mut Fixture<'_>, want: &dyn Fn(&str) -> bool, owner: &str, number: u64) {
    let repo = f.repo();
    if want("request-reviewer") || want("remove-reviewer") {
        let personal = f.metadata["owner"]["type"].as_str() == Some("User");
        let users = vec![owner.into()];
        let answer = personal.then(|| {
            f.adapters_call(RequestReviewers {
                repo: repo.clone(),
                number,
                users: users.clone(),
                teams: vec![],
            })
            .map(|response| response.0)
        });
        let unavailable = match &answer {
            None => Some("the installation owner is an organization"),
            Some(Ok(WriteAnswer::NotDone(Failure::Operation(
                RequestReviewersRefusal::NotRequested { .. },
            )))) => Some("GitHub did not add the installation owner"),
            Some(Ok(WriteAnswer::NotDone(Failure::Refused {
                status: 422,
                message,
            }))) if message.to_ascii_lowercase().contains("collaborator") => {
                Some("GitHub requires an eligible collaborator")
            }
            _ => None,
        };
        if let Some(reason) = unavailable {
            f.report.line(
                "request-reviewer",
                Verdict::Skip(format!("not done: {reason}")),
            );
            if want("remove-reviewer") {
                f.report
                    .line("remove-reviewer", Verdict::Skip(reason.into()));
            }
        } else if answer
            .and_then(|answer| f.write_answer("request-reviewer", answer))
            .is_some()
            && want("remove-reviewer")
        {
            f.write(
                "remove-reviewer",
                RemoveReviewerRequests {
                    repo: repo.clone(),
                    number,
                    users,
                    teams: vec![],
                },
            );
        }
    }
    if want("add-label") || want("remove-label") {
        match f.label() {
            Ok(label) => {
                if f.write(
                    "add-label",
                    AddLabels {
                        repo: repo.clone(),
                        number,
                        labels: vec![label.clone()],
                    },
                )
                .is_some()
                    && want("remove-label")
                {
                    f.write(
                        "remove-label",
                        RemoveLabel {
                            repo: repo.clone(),
                            number,
                            label,
                        },
                    );
                }
            }
            Err(error) => f.report.line("setup-label", Verdict::Fail(error)),
        }
    }
    if want("add-assignee") || want("remove-assignee") {
        if f.metadata["owner"]["type"].as_str() != Some("User") {
            f.report.line(
                "add-assignee",
                Verdict::Skip("the installation owner is an organization".into()),
            );
            if want("remove-assignee") {
                f.report.line(
                    "remove-assignee",
                    Verdict::Skip("no installation owner was assigned".into()),
                );
            }
        } else {
            let users = vec![owner.into()];
            if f.write(
                "add-assignee",
                AddAssignees {
                    repo: repo.clone(),
                    number,
                    users: users.clone(),
                },
            )
            .is_some()
                && want("remove-assignee")
            {
                f.write(
                    "remove-assignee",
                    RemoveAssignees {
                        repo,
                        number,
                        users,
                    },
                );
            }
        }
    }
}

fn auto_merge(f: &mut Fixture<'_>, number: u64, sha: &str) {
    let answer = f
        .adapters_call(EnableAutoMerge {
            repo: f.repo(),
            number,
            head_sha: sha.into(),
            methods: methods(),
            commit_title: None,
            commit_message: None,
            workflow_changes: WorkflowChanges::Refuse,
        })
        .map(|response| response.0);
    let skip = match &answer {
        Ok(WriteAnswer::NotDone(Failure::Operation(
            EnableAutoMergeRefusal::NotAllowedByRepository,
        ))) => Some("the repository disallows auto-merge"),
        Ok(WriteAnswer::NotDone(Failure::Operation(EnableAutoMergeRefusal::ReadyToMerge))) => {
            Some("GitHub reported nothing to wait for")
        }
        _ => None,
    };
    if let Some(reason) = skip {
        f.report.line(
            "enable-auto-merge",
            Verdict::Skip(format!("not done: {reason}")),
        );
        f.report.line(
            "disable-auto-merge",
            Verdict::Skip("auto-merge was never enabled".into()),
        );
    } else if f.write_answer("enable-auto-merge", answer).is_some() {
        f.write(
            "disable-auto-merge",
            DisableAutoMerge {
                repo: f.repo(),
                number,
            },
        );
    }
}

pub(crate) fn workflow(
    f: &mut Fixture<'_>,
    want: &dyn Fn(&str) -> bool,
    _: &str,
    _: Option<&str>,
) -> Result<()> {
    let start = f.start.clone();
    let workflow_path = format!(".github/workflows/{}.yml", f.id);
    let workflow = "name: GitHub plugin live check\non: workflow_dispatch\npermissions: {}\njobs:\n  sample:\n    runs-on: ubuntu-latest\n    steps:\n      - run: 'true'\n";
    let workflow_sha = f.commit(&start, &workflow_path, workflow)?;
    let head = f.branch("workflow-head");
    if want("push-workflow-refuse") {
        let answer = f.push(&head, &workflow_sha, WorkflowChanges::Refuse);
        match answer {
            Ok(WriteAnswer::NotDone(Failure::Operation(PushRefusal::ChangesWorkflows {
                files,
            }))) if files.iter().any(|file| file.path == workflow_path) => {
                f.report.line(
                    "push-workflow-refuse",
                    Verdict::Pass(format!("not done: ChangesWorkflows ({workflow_path})")),
                );
            }
            Ok(WriteAnswer::Done(())) => {
                f.report.line(
                    "push-workflow-refuse",
                    Verdict::Fail("done: Refuse unexpectedly wrote the workflow commit".into()),
                );
                return Err("Refuse consumed the workflow push fixture".into());
            }
            answer => {
                f.write_answer("push-workflow-refuse", answer);
            }
        }
    }
    if want("push-workflow-no-permission") {
        let control_branch = f.branch("push-control");
        let verdict = f.push_without_workflows(&control_branch, &workflow_sha)?;
        f.report.line("push-workflow-no-permission", verdict);
    }
    let needs_pr = [
        "merge-workflow-refuse",
        "merge-workflow-no-permission",
        "merge-workflow-allow",
        "update-branch-with-workflow",
    ]
    .into_iter()
    .any(want);
    if want("push-workflow-allow") || needs_pr {
        push(
            f,
            "push-workflow-allow",
            &head,
            &workflow_sha,
            WorkflowChanges::Allow,
        )?;
    }

    if want("update-branch-with-workflow") {
        let update_head = f.branch("workflow-update-head");
        let sha = f.commit(
            &start,
            &format!("{}.txt", f.id),
            "A branch behind the workflow commit\n",
        )?;
        push(
            f,
            "setup-workflow-update-head",
            &update_head,
            &sha,
            WorkflowChanges::Refuse,
        )?;
        let pull = f.open("setup-workflow-update-open", &update_head, &head)?;
        let answer = f
            .adapters_call(UpdateBranch {
                repo: f.repo(),
                number: pull.number,
                head_sha: sha,
            })
            .map(|response| response.0);
        match answer {
            Ok(WriteAnswer::Done(updated)) => f.report.line(
                "update-branch-with-workflow",
                Verdict::Pass(format!(
                    "done: GitHub updated the branch without Workflows write, head {}",
                    updated.head_sha
                )),
            ),
            Ok(WriteAnswer::NotDone(Failure::Operation(
                UpdateBranchRefusal::WorkflowsNotPermitted { .. },
            ))) => f.report.line(
                "update-branch-with-workflow",
                Verdict::Pass("not done: GitHub required Workflows write for the update".into()),
            ),
            answer => {
                f.write_answer("update-branch-with-workflow", answer);
            }
        }
    }
    if want("merge-workflow-no-permission") {
        let base = f.branch("merge-control-base");
        let control_head = f.branch("merge-control-head");
        push(
            f,
            "setup-merge-control-head",
            &control_head,
            &workflow_sha,
            WorkflowChanges::Allow,
        )?;
        push(
            f,
            "setup-merge-control-base",
            &base,
            &start,
            WorkflowChanges::Refuse,
        )?;
        let pull = f.open("setup-merge-control-open", &control_head, &base)?;
        let verdict =
            merge_without_workflows(f, pull.number, &workflow_sha).unwrap_or_else(Verdict::Fail);
        f.report.line("merge-workflow-no-permission", verdict);
    }
    if ["merge-workflow-refuse", "merge-workflow-allow"]
        .into_iter()
        .any(want)
    {
        let base = f.branch("workflow-base");
        push(
            f,
            "setup-workflow-base",
            &base,
            &start,
            WorkflowChanges::Refuse,
        )?;
        let pull = f.open("setup-workflow-open", &head, &base)?;
        if want("merge-workflow-refuse") {
            let answer = f
                .adapters_call(merge(
                    f,
                    pull.number,
                    &workflow_sha,
                    WorkflowChanges::Refuse,
                ))
                .map(|response| response.0);
            match answer {
                Ok(WriteAnswer::NotDone(Failure::Operation(MergeRefusal::ChangesWorkflows {
                    files,
                }))) if files.iter().any(|file| file.path == workflow_path) => {
                    f.report.line(
                        "merge-workflow-refuse",
                        Verdict::Pass(format!("not done: ChangesWorkflows ({workflow_path})")),
                    );
                }
                Ok(WriteAnswer::Done(_)) => {
                    f.report.line(
                        "merge-workflow-refuse",
                        Verdict::Fail(
                            "done: Refuse unexpectedly merged the workflow commit".into(),
                        ),
                    );
                    return Err("Refuse consumed the workflow merge fixture".into());
                }
                answer => {
                    f.write_answer("merge-workflow-refuse", answer);
                }
            }
        }
        if want("merge-workflow-allow") {
            f.write(
                "merge-workflow-allow",
                merge(f, pull.number, &workflow_sha, WorkflowChanges::Allow),
            );
        }
    }
    Ok(())
}

fn merge_without_workflows(f: &Fixture<'_>, number: u64, sha: &str) -> Result<Verdict> {
    let method = [
        ("allow_merge_commit", "merge"),
        ("allow_squash_merge", "squash"),
        ("allow_rebase_merge", "rebase"),
    ]
    .into_iter()
    .filter_map(|(key, method)| match f.metadata[key].as_bool() {
        Some(true) => Some((0, method)),
        None => Some((1, method)),
        Some(false) => None,
    })
    .min_by_key(|(rank, _)| *rank)
    .map(|(_, method)| method)
    .ok_or("scratch repository has no enabled merge method")?;
    let operation = merge(f, number, sha, WorkflowChanges::Refuse);
    let (status, body) = f.remote.call(
        Method::PUT,
        &f.remote.path(&format!("/pulls/{number}/merge")),
        operation.permissions(),
        Some(json!({"sha": sha, "merge_method": method})),
    )?;
    let message = body.to_string().to_ascii_lowercase();
    let merged = body["merged"].as_bool() == Some(true);
    let verdict = if merged {
        Verdict::Fail("done: GitHub merged a workflow change without Workflows write".into())
    } else if matches!(status, 403 | 405 | 422)
        && message.contains("workflow")
        && (message.contains("permission") || message.contains("scope"))
    {
        Verdict::Pass(format!(
            "not done: GitHub required Workflows write (HTTP {status})"
        ))
    } else {
        Verdict::Fail(format!(
            "GitHub did not report a Workflows permission refusal (HTTP {status})"
        ))
    };
    Ok(verdict)
}
