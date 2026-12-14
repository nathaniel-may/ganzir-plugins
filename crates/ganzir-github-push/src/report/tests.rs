#![allow(clippy::panic, reason = "tests")]

use super::*;
use alloc::{format, string::String, vec};

fn push(guard: Guard, stdout: &str, stderr: &str) -> GitPush {
    GitPush {
        guard,
        end: End::Failed,
        stdout: stdout.into(),
        stderr: stderr.into(),
    }
}

/// Builds the line that git prints for a branch that the server refused.
fn refused(reason: &str) -> String {
    format!(
        "To https://github.com/o/r.git\n!\tabc:refs/heads/topic\t[remote rejected] ({reason})\nDone\n"
    )
}

fn refusal(reason: &str, stderr: &str) -> PushRefusal {
    match verdict(&push(Guard::Passed, &refused(reason), stderr), "topic") {
        Verdict::NotDone(Failure::Operation(refusal)) => refusal,
        other => panic!("{other:?}"),
    }
}

#[test]
fn githubs_refusals_are_told_apart() {
    for (reason, stderr) in [
        (
            "protected branch hook declined",
            "remote: error: GH006: Protected branch update failed for refs/heads/topic.\nremote: error: Changes have been requested.",
        ),
        (
            "push declined due to repository rule violations",
            "remote: error: GH013: Repository rule violations found for refs/heads/topic.",
        ),
    ] {
        let PushRefusal::RuleViolation { reason: shown } = refusal(reason, stderr) else {
            panic!("{reason}");
        };
        assert!(
            shown.starts_with("GH0") && shown.ends_with(reason),
            "{shown}"
        );
    }
    let workflow = "refusing to allow a GitHub App to create or update workflow `.github/workflows/ci.yml` without `workflows` permission";
    assert_eq!(
        refusal(workflow, ""),
        PushRefusal::WorkflowsNotPermitted {
            reason: workflow.into()
        }
    );
    assert_eq!(
        refusal(
            "pre-receive hook declined",
            "remote: No pushes on Fridays.\n"
        ),
        PushRefusal::Rejected {
            reason: "No pushes on Fridays.; pre-receive hook declined".into()
        }
    );
}

#[test]
fn a_secret_is_reported_with_where_github_says_it_is() {
    let stderr = "remote: error: GH013: Repository rule violations found for refs/heads/topic.\nremote:\nremote: - GITHUB PUSH PROTECTION\nremote:   —————————————————————————————————————————\nremote:     Resolve the following violations before pushing again\nremote:\nremote:   - Push cannot contain secrets\nremote:\nremote:   —— GitHub Personal Access Token ——————————————————————\nremote:    locations:\nremote:      - commit: 8728dbe67\nremote:        path: README.md:4\nremote:      - commit: 8728dbe68\nremote:        path: docs/a b.md:12\nremote:\nremote:   —— Slack API Token ——————————————————————\nremote:    locations:\nremote:      - commit: 8728dbe69\nremote:        path: x:1\n";
    let place = |commit: &str, path: &str| SecretLocation {
        commit: commit.into(),
        path: path.into(),
    };
    assert_eq!(
        refusal("push declined due to repository rule violations", stderr),
        PushRefusal::SecretsFound {
            secrets: vec![
                FoundSecret {
                    kind: "GitHub Personal Access Token".into(),
                    locations: vec![
                        place("8728dbe67", "README.md:4"),
                        place("8728dbe68", "docs/a b.md:12")
                    ],
                },
                FoundSecret {
                    kind: "Slack API Token".into(),
                    locations: vec![place("8728dbe69", "x:1")],
                },
            ],
        }
    );
    assert_eq!(
        refusal(
            "pre-receive hook declined",
            "remote: error: GH009: Secrets detected! This push failed."
        ),
        PushRefusal::SecretsFound { secrets: vec![] }
    );
}

#[test]
fn only_the_servers_report_counts_once_the_push_may_have_been_sent() {
    let uncertain = [
        ("", "fatal: the remote end hung up unexpectedly"),
        ("", "error: RPC failed; HTTP 503 curl 22"),
        // These can come from the reads that git makes between the check and the push.
        (
            "",
            "error: RPC failed; HTTP 403 curl 22\nfatal: the remote end hung up",
        ),
        (
            "",
            "fatal: unable to access 'x': The requested URL returned error: 403",
        ),
        (
            "",
            "fatal: could not read Username for 'https://github.com'",
        ),
        ("", "remote: - GITHUB PUSH PROTECTION"),
        ("Done\n", "Everything up-to-date"),
        (
            "!\tabc:refs/heads/topic\t[remote failure] (remote failed to report status)\n",
            "",
        ),
        (
            "!\tabc:refs/heads/topic\t[remote rejected] (Internal Server Error)\n",
            "",
        ),
        // Another branch's line says nothing about this one.
        ("=\tabc:refs/heads/other-topic\t[up to date]\n", ""),
        // A success that git itself didn't finish with isn't one.
        ("*\tabc:refs/heads/topic\t[new branch]\n", ""),
    ];
    for (stdout, stderr) in uncertain {
        let result = verdict(&push(Guard::Passed, stdout, stderr), "topic");
        assert_eq!(result, Verdict::Lost, "{stdout}{stderr}");
    }
}

#[test]
fn a_failure_before_anything_was_sent_names_its_reason() {
    let fatal = |status: u16| {
        format!(
            "fatal: unable to access 'https://github.com/o/r.git/': The requested URL returned error: {status}"
        )
    };
    let cases = [
        (fatal(301), Failure::RepositoryMoved),
        (fatal(401), Failure::AccessDenied),
        (fatal(403), Failure::AccessDenied),
        (fatal(429), Failure::RateLimited { retry_at: None }),
        (fatal(503), Failure::Unavailable),
        (
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled"
                .into(),
            Failure::AccessDenied,
        ),
        (
            "remote: Repository not found.\nfatal: repository 'https://github.com/o/r.git/' not found".into(),
            Failure::NotFound,
        ),
        (
            "fatal: unable to access 'https://github.com/o/r.git/': Could not resolve host: github.com"
                .into(),
            Failure::Unavailable,
        ),
    ];
    for (stderr, failure) in cases {
        let result = verdict(&push(Guard::NotReached, "", &stderr), "topic");
        assert_eq!(result, Verdict::NotDone(failure), "{stderr}");
    }
    let late = GitPush {
        end: End::TimedOut,
        ..push(Guard::NotReached, "", "")
    };
    assert_eq!(verdict(&late, "topic"), Verdict::NotDone(Failure::Deadline));
}

#[test]
fn a_branch_that_moved_is_recognized_before_and_after_sending() {
    let local = |why| format!("!\tabc:refs/heads/topic\t[rejected] ({why})\nDone\n");
    for found in [
        push(Guard::NotReached, &local("fetch first"), ""),
        push(Guard::NotReached, &local("non-fast-forward"), ""),
        push(Guard::Refused, "", "error: failed to push some refs"),
        push(Guard::Passed, &refused("incorrect old value provided"), ""),
        push(Guard::Passed, &refused("failed to update ref"), ""),
        push(
            Guard::Passed,
            &refused("cannot lock ref 'refs/heads/topic'"),
            "",
        ),
    ] {
        let result = verdict(&found, "topic");
        assert!(matches!(result, Verdict::Moved(_)), "{found:?}: {result:?}");
    }
}

#[test]
fn a_branch_name_cannot_pass_for_the_servers_words() {
    let branch = "GH006-fetch-first-non-fast-forward";
    let stdout = format!("!\tabc:refs/heads/{branch}\t[remote rejected] (odd)\n");
    let stderr = format!("remote: error: GH013x refs/heads/{branch}");
    assert!(matches!(
        verdict(&push(Guard::Passed, &stdout, &stderr), branch),
        Verdict::NotDone(Failure::Operation(PushRefusal::Rejected { .. }))
    ));
}

#[test]
fn text_from_the_server_is_bounded_and_holds_no_credential() {
    let stderr = format!(
        "remote: seen ghs_abc\nremote: {}\u{7}\n",
        "é".repeat(10_000)
    );
    let PushRefusal::Rejected { reason } = refusal("no", &stderr) else {
        panic!("another refusal");
    };
    assert!(reason.starts_with("<redacted>; é"));
    assert_eq!(reason.chars().count(), MAX_REASON_CHARS);
    assert!(!reason.contains('\u{7}'));
}

#[test]
fn a_bundle_that_git_refuses_is_incomplete_or_unreadable() {
    let id = "8002f17cd499322456670ac77f1b5603079303df";
    let commits = |commits| PushRefusal::MissingCommits { commits };
    assert_eq!(
        not_unpacked(&format!(
            "error: Repository lacks these prerequisite commits:\nerror: {id} the subject\nerror: {id} "
        )),
        commits(vec![id.into(), id.into()])
    );
    assert_eq!(
        not_unpacked("error: Could not read x\nerror: /tmp/b did not send all necessary objects\n"),
        commits(vec![])
    );
    assert_eq!(
        not_unpacked("fatal: early EOF\nerror: index-pack died"),
        PushRefusal::BundleUnreadable {
            reason: "early EOF".into()
        }
    );
}

#[test]
fn each_workflow_file_is_named_once_with_its_change() {
    let file = |path: &str, change| WorkflowFile {
        path: path.into(),
        change,
    };
    assert_eq!(
        workflow_files(
            b"A\0a.yml\0M\0m.yml\0D\0d.yml\0AA\0merged.yml\0AM\0am.yml\0D\0a.yml\0T\0\xff\0"
        ),
        [
            file("a.yml", WorkflowChange::Added),
            file("m.yml", WorkflowChange::Changed),
            file("d.yml", WorkflowChange::Removed),
            file("merged.yml", WorkflowChange::Added),
            file("am.yml", WorkflowChange::Changed),
            file("\u{fffd}", WorkflowChange::Changed),
        ]
    );
    assert_eq!(workflow_files(b""), []);
}

#[test]
fn versions_of_git_are_read_and_compared() {
    let read = |text| version(text).map(|v| (v.major, v.minor));
    assert_eq!(read("git version 2.53.0\n"), Some((2, 53)));
    assert_eq!(read("git version 2.39.5 (Apple Git-154)"), Some((2, 39)));
    assert_eq!(read("git version 2.50.windows.1"), Some((2, 50)));
    assert_eq!(read("hub version 2"), None);
    let older = GitVersion {
        major: 2,
        minor: 31,
    };
    assert!(older < OLDEST_GIT);
}
