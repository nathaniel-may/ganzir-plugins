//! Merges, branch updates and auto-merge against a GitHub that changes meanwhile.

use ganzir_github::{Level, Permission, Permissions, permissions};
use ganzir_github_pull_requests::{
    ChangedFile, DisableAutoMerge, DisableAutoMergeRefusal, EnableAutoMerge,
    EnableAutoMergeRefusal, MergeMethod, MergePullRequest, MergeRefusal, MergedPullRequest,
    UpdateBranch, UpdateBranchRefusal, UpdatedBranch, WorkflowChanges,
};

use super::hub::{HEAD, Hub, OURS, Pull, Reply, THEIRS, WORKFLOW_REFUSAL, file};
use super::*;

application_messages!(MergeMessages, MergePullRequest);
application_messages!(UpdateMessages, UpdateBranch);
application_messages!(EnableMessages, EnableAutoMerge);
application_messages!(DisableMessages, DisableAutoMerge);

/// Past every probe and every landing here.
const FOREVER: u64 = 1_000_000;
/// Past the last call that the plugin makes before its first probe's delay.
const ACTIVE: u64 = 80;
const REPLIES: [Reply; 6] = [
    Reply::Arrives,
    Reply::LostBefore,
    Reply::LostAfter(0),
    Reply::LostAfter(1_500),
    Reply::LostAfter(9_000),
    Reply::BadGateway,
];

fn merge(workflow_changes: WorkflowChanges) -> MergePullRequest {
    MergePullRequest {
        repo: repo(),
        number: 3,
        head_sha: HEAD.into(),
        methods: vec![MergeMethod::Squash, MergeMethod::Merge],
        commit_title: None,
        commit_message: None,
        workflow_changes,
    }
}

fn update() -> UpdateBranch {
    UpdateBranch {
        repo: repo(),
        number: 3,
        head_sha: HEAD.into(),
    }
}

fn enable(workflow_changes: WorkflowChanges) -> EnableAutoMerge {
    EnableAutoMerge {
        repo: repo(),
        number: 3,
        head_sha: HEAD.into(),
        methods: vec![MergeMethod::Squash, MergeMethod::Merge],
        commit_title: None,
        commit_message: None,
        workflow_changes,
    }
}

fn disable() -> DisableAutoMerge {
    DisableAutoMerge {
        repo: repo(),
        number: 3,
    }
}

/// A pull request that still waits for a review.
fn waiting() -> Hub {
    Hub::new().with(|pull| pull.mergeable_state = "blocked")
}

fn armed() -> Hub {
    waiting().with(|pull| pull.auto = Some("squash".into()))
}

/// An operation paired with what its tests run it in.
trait Modeled: Operation<Mode = ganzir_github::Write> {
    fn execute(
        self,
        client: &SimGithub,
        seed: u64,
        stop_at: Option<u64>,
    ) -> (Result<ResultOf<Self>, Canceled>, u64);
}

macro_rules! modeled {
    ($($messages:ident: $operation:ty),* $(,)?) => {$(
        impl Modeled for $operation {
            fn execute(
                self,
                client: &SimGithub,
                seed: u64,
                stop_at: Option<u64>,
            ) -> (Result<ResultOf<Self>, Canceled>, u64) {
                execute::<_, $messages>(self, client, seed, None, stop_at)
            }
        }
    )*};
}

modeled! {
    MergeMessages: MergePullRequest,
    UpdateMessages: UpdateBranch,
    EnableMessages: EnableAutoMerge,
    DisableMessages: DisableAutoMerge,
}

type Answered<O> = WriteAnswer<<O as Operation>::Output, <O as Operation>::Refusal>;

struct Ran<O: Operation> {
    /// None if the Request was stopped.
    answer: Option<Answered<O>>,
    writes: usize,
    /// The pull request when the answer arrived.
    then: Pull,
    /// Whether the write ever took effect.
    landed: bool,
}

/// Runs one operation and checks what holds whatever happens meanwhile.
fn run_on<O: Modeled>(operation: O, hub: &Hub, seed: u64, stop_at: Option<u64>) -> Ran<O> {
    let client = hub.serve(seed);
    let (answer, ended) = operation.execute(&client, seed, stop_at);
    let writes = client.mutations().count();
    assert!(writes <= 1, "a write is sent at most once");
    let answer = match answer {
        Ok(answer) => Some(answer),
        Err(how) => {
            assert_eq!(how, Canceled::Stopped);
            assert_eq!(writes, 0, "a sent write is always answered");
            None
        }
    };
    let (_, landed) = hub.at(FOREVER);
    match &answer {
        Some(WriteAnswer::NotDone(failure)) => {
            assert!(!landed, "{failure:?} for a write that took effect");
        }
        Some(WriteAnswer::Done(_)) => assert_eq!(writes, 1),
        Some(WriteAnswer::Unknown) => assert_eq!(writes, 1),
        None => assert!(!landed),
    }
    Ran {
        answer,
        writes,
        then: hub.at(ended).0,
        landed,
    }
}

fn answer_on<O: Modeled>(operation: O, hub: &Hub) -> Answered<O> {
    run_on(operation, hub, 0, None).answer.expect("a Response")
}

fn refused<T, F>(refusal: F) -> WriteAnswer<T, F> {
    WriteAnswer::NotDone(Failure::Operation(refusal))
}

/// Runs a fresh copy of each scene with several seeds and every fate of the reply.
fn sweep<O: Modeled>(
    operation: &O,
    scene: impl Fn(u64) -> Hub,
    stops: &[Option<u64>],
    check: impl Fn(Ran<O>, Reply),
) {
    for seed in 0..6 {
        for at in (0..ACTIVE).step_by(3) {
            for reply in REPLIES {
                for stop_at in stops {
                    let hub = scene(at).replying(reply);
                    check(run_on(operation.clone(), &hub, seed, *stop_at), reply);
                }
            }
        }
    }
}

#[test]
fn a_merge_is_never_resent_and_never_misreported() {
    let squashed = |commit: &str| {
        WriteAnswer::Done(MergedPullRequest {
            commit_sha: commit.into(),
            method: MergeMethod::Squash,
        })
    };
    let operation = merge(WorkflowChanges::Refuse);
    for (reply, expected) in REPLIES.into_iter().zip([
        squashed(OURS),
        WriteAnswer::Unknown,
        squashed(OURS),
        squashed(OURS),
        WriteAnswer::Unknown,
        squashed(OURS),
    ]) {
        for seed in 0..16 {
            let hub = Hub::new().replying(reply);
            let ran = run_on(operation.clone(), &hub, seed, None);
            assert_eq!(ran.answer, Some(expected.clone()), "{reply:?}");
            assert_eq!(ran.landed, reply != Reply::LostBefore);
        }
    }

    let moves = |at| Hub::new().then(at, |pull| pull.push("pushed"));
    let returns = |at| moves(at).then(at + 1_200, |pull| pull.push(HEAD));
    let theirs = |at| {
        Hub::new().then(at, |pull| {
            if pull.merged.is_none() {
                (pull.open, pull.merged) = (false, Some(THEIRS));
            }
        })
    };
    let pushed_and_merged = move |at| {
        moves(at).then(at + 5, |pull| {
            if pull.merged.is_none() {
                (pull.open, pull.merged) = (false, Some(THEIRS));
            }
        })
    };
    let scenes: [&dyn Fn(u64) -> Hub; 4] = [&moves, &returns, &theirs, &pushed_and_merged];
    for scene in scenes {
        sweep(&operation, scene, &[None], |ran, reply| {
            match ran.answer.expect("a Response") {
                WriteAnswer::Done(merged) => {
                    assert_eq!(ran.then.merged, Some(merged.commit_sha.as_str()));
                    assert_eq!(merged.method, MergeMethod::Squash);
                }
                WriteAnswer::NotDone(Failure::Operation(refusal)) => match refusal {
                    MergeRefusal::AlreadyMerged { commit_sha, .. } => {
                        assert_eq!(commit_sha.as_deref(), Some(THEIRS));
                    }
                    MergeRefusal::HeadMoved { head } => {
                        assert!(head.is_none_or(|head| head == "pushed"));
                    }
                    other => panic!("{other:?}"),
                },
                WriteAnswer::NotDone(other) => panic!("{other:?}"),
                WriteAnswer::Unknown => assert_ne!(reply, Reply::Arrives),
            }
        });
    }
}

#[test]
fn stopping_at_any_step_leaves_a_true_answer() {
    // A shutdown due at once can stop the application before it sends the Request.
    let stops: Vec<_> = (0..ACTIVE).step_by(2).map(|at| Some(at.max(1))).collect();
    let once = |scene: &dyn Fn() -> Hub| {
        let mut hubs = Vec::new();
        for reply in REPLIES {
            hubs.push(scene().replying(reply));
        }
        hubs
    };
    fn stopped<O: Modeled>(operation: &O, hub: &Hub, stops: &[Option<u64>]) {
        for seed in 0..6 {
            let (mut before, mut after) = (0, 0);
            for stop_at in stops {
                let ran = run_on(operation.clone(), hub, seed, *stop_at);
                match ran.answer {
                    None => before += 1,
                    Some(_) => after += 1,
                }
                // Each run records its own write.
                hub.forget();
            }
            assert!(before > 0 && after > 0, "the stops cover the write");
        }
    }
    for hub in once(&Hub::new) {
        stopped(&merge(WorkflowChanges::Refuse), &hub, &stops);
        stopped(&update(), &hub, &stops);
    }
    for hub in once(&waiting) {
        stopped(&enable(WorkflowChanges::Refuse), &hub, &stops);
    }
    for hub in once(&armed) {
        stopped(&disable(), &hub, &stops);
    }
}

#[test]
fn a_merge_refusal_names_its_reason_before_and_after_the_write() {
    type Scene = fn(&mut Pull);
    let head = |sha: &str| MergeRefusal::HeadMoved {
        head: Some(sha.into()),
    };
    let reasons: [(Scene, MergeRefusal); 6] = [
        (|pull| pull.push("pushed"), head("pushed")),
        (|pull| pull.draft = true, MergeRefusal::Draft),
        (|pull| pull.open = false, MergeRefusal::Closed),
        (|pull| pull.mergeable = Some(false), MergeRefusal::Conflicts),
        (
            |pull| (pull.open, pull.merged) = (false, Some(THEIRS)),
            MergeRefusal::AlreadyMerged {
                head_sha: HEAD.into(),
                commit_sha: Some(THEIRS.into()),
            },
        ),
        (
            |pull| pull.mergeable_state = "blocked",
            MergeRefusal::NotAllowedYet {
                reason: "At least 1 approving review is required".into(),
            },
        ),
    ];
    for (change, refusal) in reasons {
        let held = matches!(refusal, MergeRefusal::NotAllowedYet { .. });
        let ran = run_on(
            merge(WorkflowChanges::Refuse),
            &Hub::new().with(change),
            0,
            None,
        );
        assert_eq!(ran.answer, Some(refused(refusal.clone())));
        // Only GitHub can say whether the branch's rules hold the merge back.
        assert_eq!(ran.writes, usize::from(held));

        let mut after = 0;
        for seed in 0..8 {
            for at in 0..ACTIVE {
                let hub = Hub::new().then(at, change);
                let ran = run_on(merge(WorkflowChanges::Allow), &hub, seed, None);
                if ran.answer != Some(refused(refusal.clone())) {
                    assert!(matches!(ran.answer, Some(WriteAnswer::Done(_))));
                } else {
                    after += ran.writes;
                }
            }
        }
        assert!(after > 0, "{refusal:?} also follows a refused write");
    }
}

#[test]
fn a_merge_keeps_githubs_message_when_no_reason_is_known() {
    let refusing = |refusal| Hub {
        refusal: Some(refusal),
        ..Hub::new()
    };
    let cases = [
        (
            (405, "Changes must be made through a merge queue"),
            Failure::Operation(MergeRefusal::MergeQueueRequired),
        ),
        (
            (
                405,
                "Changes must be made through a merge queue for ghs_hidden_by_the_rule",
            ),
            Failure::Operation(MergeRefusal::MergeQueueRequired),
        ),
        (
            (
                405,
                "Base branch was modified. Review and try the merge again.",
            ),
            Failure::Operation(MergeRefusal::BaseChanged),
        ),
        (
            (405, "Repository rule violations found"),
            Failure::Operation(MergeRefusal::NotAllowedYet {
                reason: "Repository rule violations found".into(),
            }),
        ),
        (
            (403, WORKFLOW_REFUSAL),
            Failure::Operation(MergeRefusal::WorkflowsNotPermitted {
                reason: WORKFLOW_REFUSAL.into(),
            }),
        ),
        (
            (422, WORKFLOW_REFUSAL),
            Failure::Operation(MergeRefusal::WorkflowsNotPermitted {
                reason: WORKFLOW_REFUSAL.into(),
            }),
        ),
        (
            (403, "Resource not accessible by integration"),
            Failure::AccessDenied,
        ),
        (
            (405, "This branch can't be rebased"),
            Failure::Refused {
                status: 405,
                message: "This branch can't be rebased".into(),
            },
        ),
        // A read that shows the pinned head disproves that it moved.
        (
            (409, "Head branch was modified."),
            Failure::Refused {
                status: 409,
                message: "Head branch was modified.".into(),
            },
        ),
    ];
    for (refusal, expected) in cases {
        let answer = answer_on(merge(WorkflowChanges::Refuse), &refusing(refusal));
        assert_eq!(answer, WriteAnswer::NotDone(expected));
    }
}

#[test]
fn the_first_method_that_the_repository_and_every_rule_allow_is_used() {
    use MergeMethod::{Merge, Rebase, Squash};
    let all =
        json!({"allow_merge_commit":true, "allow_squash_merge":true, "allow_rebase_merge":true});
    let no_squash =
        json!({"allow_merge_commit":true, "allow_squash_merge":false, "allow_rebase_merge":true});
    let only = |methods: &[&str]| {
        json!({"type":"pull_request",
        "parameters":{"allowed_merge_methods":methods}})
    };
    let linear = json!({"type":"required_linear_history"});
    let unrelated = json!({"type":"deletion"});
    let open = json!({"type":"pull_request", "parameters":{}});
    let many = |last: Value| {
        let mut rules = vec![unrelated.clone(); 100];
        rules.push(last);
        rules
    };
    type Allowed = Result<MergeMethod, Vec<MergeMethod>>;
    let cases: [(&Value, Vec<Value>, &[MergeMethod], Allowed); 9] = [
        (&all, vec![], &[Squash, Merge], Ok(Squash)),
        (&all, vec![open], &[Rebase, Merge], Ok(Rebase)),
        (&no_squash, vec![], &[Squash, Rebase, Merge], Ok(Rebase)),
        // GitHub hides the settings from some tokens.
        (&json!({}), vec![], &[Merge], Ok(Merge)),
        (&all, vec![linear.clone()], &[Merge, Squash], Ok(Squash)),
        (&all, many(only(&["merge"])), &[Squash, Merge], Ok(Merge)),
        (
            &all,
            vec![only(&["squash", "merge"]), only(&["merge", "rebase"])],
            &[Squash, Rebase],
            Err(vec![Merge]),
        ),
        (
            &no_squash,
            vec![linear],
            &[Squash, Merge],
            Err(vec![Rebase]),
        ),
        (&all, vec![], &[], Err(vec![Merge, Squash, Rebase])),
    ];
    for (settings, rules, methods, expected) in cases {
        let hub = |base: Hub| Hub {
            settings: settings.clone(),
            rules: rules.clone(),
            ..base
        };
        let operation = MergePullRequest {
            methods: methods.to_vec(),
            ..merge(WorkflowChanges::Allow)
        };
        let automatic = EnableAutoMerge {
            methods: methods.to_vec(),
            ..enable(WorkflowChanges::Allow)
        };
        let merged = answer_on(operation, &hub(Hub::new()));
        let enabled = answer_on(automatic, &hub(waiting()));
        match expected {
            Ok(method) => {
                let commit_sha = OURS.into();
                let done = MergedPullRequest { commit_sha, method };
                assert_eq!(merged, WriteAnswer::Done(done));
                assert_eq!(enabled, WriteAnswer::Done(method));
            }
            Err(allowed) => {
                let refusal = MergeRefusal::NoMethodAllowed {
                    allowed: allowed.clone(),
                };
                assert_eq!(merged, refused(refusal));
                let refusal = EnableAutoMergeRefusal::NoMethodAllowed { allowed };
                assert_eq!(enabled, refused(refusal));
            }
        }
    }

    let queued = |base: Hub| Hub {
        rules: many(json!({"type":"merge_queue", "parameters":{}})),
        ..base
    };
    let ran = run_on(merge(WorkflowChanges::Allow), &queued(Hub::new()), 0, None);
    assert_eq!(ran.answer, Some(refused(MergeRefusal::MergeQueueRequired)));
    assert_eq!(ran.writes, 0);
    let ran = run_on(enable(WorkflowChanges::Allow), &queued(waiting()), 0, None);
    let refusal = EnableAutoMergeRefusal::MergeQueueRequired;
    assert_eq!(ran.answer, Some(refused(refusal)));
    assert_eq!(ran.writes, 0);
}

#[test]
fn a_commit_title_and_message_are_sent_only_when_given() {
    let titled = MergePullRequest {
        commit_title: Some("Title".into()),
        commit_message: Some(String::new()),
        ..merge(WorkflowChanges::Allow)
    };
    let automatic = EnableAutoMerge {
        commit_title: Some("Title".into()),
        commit_message: Some(String::new()),
        ..enable(WorkflowChanges::Allow)
    };
    let sent = |client: &SimGithub| -> Value {
        let write = client.mutations().next().expect("a write");
        serde_json::from_slice(write.wire.body()).expect("a JSON body")
    };
    for (operation, expected) in [
        (
            merge(WorkflowChanges::Allow),
            json!({"sha":HEAD, "merge_method":"squash"}),
        ),
        (
            titled,
            json!({"sha":HEAD, "merge_method":"squash", "commit_title":"Title", "commit_message":""}),
        ),
    ] {
        let client = Hub::new().serve(0);
        assert!(operation.execute(&client, 0, None).0.is_ok());
        assert_eq!(sent(&client), expected);
    }
    for (operation, expected) in [
        (
            enable(WorkflowChanges::Allow),
            json!({"pullRequestId":"PR_3", "expectedHeadOid":HEAD, "mergeMethod":"SQUASH"}),
        ),
        (
            automatic,
            json!({"pullRequestId":"PR_3", "expectedHeadOid":HEAD, "mergeMethod":"SQUASH",
                "commitHeadline":"Title", "commitBody":""}),
        ),
    ] {
        let client = waiting().serve(0);
        assert!(operation.execute(&client, 0, None).0.is_ok());
        assert_eq!(sent(&client)["variables"]["input"], expected);
    }
}

#[test]
fn a_workflow_change_is_refused_before_anything_is_sent() {
    const CI: &str = ".github/workflows/ci.yml";
    let changes = [
        file("added", CI, None),
        file("modified", CI, None),
        file("removed", CI, None),
        file("renamed", CI, Some("docs/ci.yml")),
        file("renamed", "docs/ci.yml", Some(CI)),
        // Replaces the whole directory with a link.
        file("added", ".github/workflows", None),
    ];
    for change in changes {
        // The change is on the second page.
        let scene = |base: Hub| {
            base.with(|pull| {
                pull.files = (0..120)
                    .map(|index| file("modified", &format!("src/{index}.rs"), None))
                    .collect();
                pull.files.push(change.clone());
            })
        };
        let files = vec![ChangedFile {
            path: change["filename"].as_str().unwrap().into(),
            previous_path: change["previous_filename"].as_str().map(Into::into),
            status: change["status"].as_str().unwrap().into(),
        }];
        for seed in 0..4 {
            let hub = scene(Hub::new());
            let ran = run_on(merge(WorkflowChanges::Refuse), &hub, seed, None);
            let refusal = MergeRefusal::ChangesWorkflows {
                files: files.clone(),
            };
            assert_eq!(ran.answer, Some(refused(refusal)));
            assert_eq!(ran.writes, 0, "no merge is sent");

            let hub = scene(waiting());
            let ran = run_on(enable(WorkflowChanges::Refuse), &hub, seed, None);
            let refusal = EnableAutoMergeRefusal::ChangesWorkflows {
                files: files.clone(),
            };
            assert_eq!(ran.answer, Some(refused(refusal)));
            assert_eq!(ran.writes, 0);

            let hub = scene(Hub::new());
            let ran = run_on(merge(WorkflowChanges::Allow), &hub, seed, None);
            assert!(matches!(ran.answer, Some(WriteAnswer::Done(_))));
            assert_eq!(ran.writes, 1, "the workflow change is sent once");
        }
    }
    let near = |pull: &mut Pull| {
        pull.files = vec![
            file("added", ".github/workflows-old/ci.yml", None),
            file("added", "docs/.github/workflows/ci.yml", None),
        ];
    };
    let answer = answer_on(merge(WorkflowChanges::Refuse), &Hub::new().with(near));
    assert!(matches!(answer, WriteAnswer::Done(_)));
}

#[test]
fn a_list_of_files_that_cannot_be_read_whole_is_refused() {
    let long = |count: usize, counted: usize| {
        move |pull: &mut Pull| {
            pull.files = (0..count)
                .map(|index| file("added", &format!("src/{index}.rs"), None))
                .collect();
            pull.counted = Some(counted);
        }
    };
    // Too long to ask for, longer than GitHub lists, and short of its own count.
    for (count, counted) in [(3000, 3001), (3001, 3000), (99, 100)] {
        let hub = Hub::new().with(long(count, counted));
        let ran = run_on(merge(WorkflowChanges::Refuse), &hub, 0, None);
        let refusal = MergeRefusal::WorkflowChangesUnknown;
        assert_eq!(ran.answer, Some(refused(refusal)));
        assert_eq!(ran.writes, 0);

        let hub = waiting().with(long(count, counted));
        let ran = run_on(enable(WorkflowChanges::Refuse), &hub, 0, None);
        let refusal = EnableAutoMergeRefusal::WorkflowChangesUnknown;
        assert_eq!(ran.answer, Some(refused(refusal)));
        assert_eq!(ran.writes, 0);

        let hub = Hub::new().with(long(count, counted));
        let answer = answer_on(merge(WorkflowChanges::Allow), &hub);
        assert!(matches!(answer, WriteAnswer::Done(_)));
    }
    let hub = Hub::new().with(long(3000, 3000));
    let answer = answer_on(merge(WorkflowChanges::Refuse), &hub);
    assert!(matches!(answer, WriteAnswer::Done(_)));
}

#[test]
fn a_base_that_changes_during_the_reads_stops_the_merge() {
    let retargeted = |pull: &mut Pull| pull.base = "next";
    let advanced = |pull: &mut Pull| pull.tip = 3;
    let mut stopped = (0, 0);
    for at in 0..ACTIVE {
        let hub = Hub::new().then(at, retargeted);
        // A base that is another one from the start has no rules in this model.
        if at > 8 {
            let ran = run_on(merge(WorkflowChanges::Allow), &hub, 0, None);
            stopped.0 += usize::from(ran.answer == Some(refused(MergeRefusal::BaseChanged)));
        }
        let hub = Hub::new().then(at, advanced);
        let ran = run_on(merge(WorkflowChanges::Refuse), &hub, 0, None);
        stopped.1 += usize::from(ran.answer == Some(refused(MergeRefusal::BaseChanged)));
    }
    assert!(stopped.0 > 0 && stopped.1 > 0);
}

#[test]
fn an_accepted_update_is_done_only_once_the_head_contains_the_base() {
    let done = WriteAnswer::Done(UpdatedBranch {
        head_sha: OURS.into(),
    });
    for seed in 0..16 {
        for (update_after, expected) in [
            (Some(0), done.clone()),
            (Some(2_500), done.clone()),
            (Some(9_000), WriteAnswer::Unknown),
            (None, WriteAnswer::Unknown),
        ] {
            let hub = Hub {
                update_after,
                ..Hub::new()
            };
            let ran = run_on(update(), &hub, seed, None);
            assert_eq!(ran.answer, Some(expected));
        }
    }

    // A push moves the head without the base, or a rebase moves it with the base.
    let pushed = |at| Hub::new().then(at, |pull| pull.push("pushed"));
    let rebased = |at| {
        Hub::new().then(at, |pull| {
            (pull.head, pull.contains) = ("rebased", pull.tip);
        })
    };
    let advanced = |at| Hub::new().then(at, |pull| pull.tip = 3);
    let closed = |at| Hub::new().then(at, |pull| pull.open = false);
    let merged = |at| {
        Hub::new().then(at, |pull| {
            (pull.open, pull.merged) = (false, Some(THEIRS));
        })
    };
    let scenes: [&dyn Fn(u64) -> Hub; 5] = [&pushed, &rebased, &advanced, &closed, &merged];
    for scene in scenes {
        sweep(&update(), scene, &[None], |ran, _| {
            match ran.answer.expect("a Response") {
                WriteAnswer::Done(updated) => {
                    // A push can follow the read that confirmed the update.
                    let ours = ran.landed && updated.head_sha == OURS;
                    assert!(ours || updated.head_sha == ran.then.head);
                    // The base can gain a commit after the write.
                    assert!(ran.then.contains >= 2);
                }
                WriteAnswer::NotDone(Failure::Operation(_)) | WriteAnswer::Unknown => {}
                WriteAnswer::NotDone(other) => panic!("{other:?}"),
            }
        });
    }
}

#[test]
fn an_update_refusal_names_its_reason() {
    type Scene = fn(&mut Pull);
    let reasons: [(Scene, UpdateBranchRefusal); 5] = [
        (
            |pull| pull.push("pushed"),
            UpdateBranchRefusal::HeadMoved {
                head: "pushed".into(),
            },
        ),
        (
            |pull| pull.contains = pull.tip,
            UpdateBranchRefusal::AlreadyUpToDate,
        ),
        (
            |pull| pull.mergeable = Some(false),
            UpdateBranchRefusal::Conflicts,
        ),
        (|pull| pull.open = false, UpdateBranchRefusal::Closed),
        (
            |pull| (pull.open, pull.merged) = (false, Some(THEIRS)),
            UpdateBranchRefusal::Merged,
        ),
    ];
    for (change, refusal) in reasons {
        let ran = run_on(update(), &Hub::new().with(change), 0, None);
        assert_eq!(ran.answer, Some(refused(refusal.clone())));
        assert_eq!(ran.writes, 0);

        let mut after = 0;
        for seed in 0..16 {
            for at in 0..40 {
                let ran = run_on(update(), &Hub::new().then(at, change), seed, None);
                if ran.answer == Some(refused(refusal.clone())) {
                    after += ran.writes;
                }
            }
        }
        assert!(after > 0, "{refusal:?} also follows a refused write");
    }
    for (refusal, expected) in [
        (
            (403, WORKFLOW_REFUSAL),
            Failure::Operation(UpdateBranchRefusal::WorkflowsNotPermitted {
                reason: WORKFLOW_REFUSAL.into(),
            }),
        ),
        ((403, "no"), Failure::AccessDenied),
        (
            (422, "odd"),
            Failure::Refused {
                status: 422,
                message: "odd".into(),
            },
        ),
    ] {
        let hub = Hub {
            refusal: Some(refusal),
            ..Hub::new()
        };
        assert_eq!(answer_on(update(), &hub), WriteAnswer::NotDone(expected));
    }
}

#[test]
fn auto_merge_is_never_misreported() {
    let moves = |base: fn() -> Hub| move |at| base().then(at, |pull| pull.push("pushed"));
    let merges = |base: fn() -> Hub| {
        move |at| {
            base().then(at, |pull| {
                (pull.open, pull.merged) = (false, Some(THEIRS));
            })
        }
    };
    let on = |at| {
        waiting().then(at, |pull| {
            pull.auto.get_or_insert("merge".into());
        })
    };
    let off = |at| armed().then(at, |pull| pull.auto = None);
    let untouched = |_| waiting();

    let operation = enable(WorkflowChanges::Refuse);
    let scenes: [&dyn Fn(u64) -> Hub; 4] = [&untouched, &moves(waiting), &merges(waiting), &on];
    for scene in scenes {
        sweep(&operation, scene, &[None], |ran, reply| {
            match ran.answer.expect("a Response") {
                WriteAnswer::Done(method) => {
                    assert_eq!(method, MergeMethod::Squash);
                    assert!(ran.landed);
                }
                WriteAnswer::NotDone(Failure::Operation(refusal)) => assert!(matches!(
                    refusal,
                    EnableAutoMergeRefusal::HeadMoved { .. }
                        | EnableAutoMergeRefusal::Merged
                        | EnableAutoMergeRefusal::AlreadyOn {
                            method: MergeMethod::Merge
                        }
                )),
                WriteAnswer::NotDone(other) => panic!("{other:?}"),
                WriteAnswer::Unknown => assert_ne!(reply, Reply::Arrives),
            }
        });
    }
    let untouched = |_| armed();
    let scenes: [&dyn Fn(u64) -> Hub; 4] = [&untouched, &moves(armed), &merges(armed), &off];
    for scene in scenes {
        sweep(&disable(), scene, &[None], |ran, reply| {
            match ran.answer.expect("a Response") {
                WriteAnswer::Done(()) => assert!(ran.then.auto.is_none()),
                WriteAnswer::NotDone(Failure::Operation(refusal)) => assert!(matches!(
                    refusal,
                    DisableAutoMergeRefusal::Merged | DisableAutoMergeRefusal::AlreadyOff
                )),
                WriteAnswer::NotDone(other) => panic!("{other:?}"),
                WriteAnswer::Unknown => assert_ne!(reply, Reply::Arrives),
            }
        });
    }
    for (reply, done) in REPLIES
        .into_iter()
        .zip([true, false, true, true, false, true])
    {
        let enabled = answer_on(operation.clone(), &waiting().replying(reply));
        let disabled = answer_on(disable(), &armed().replying(reply));
        if done {
            assert_eq!(enabled, WriteAnswer::Done(MergeMethod::Squash));
            assert_eq!(disabled, WriteAnswer::Done(()));
        } else {
            assert_eq!(enabled, WriteAnswer::Unknown);
            assert_eq!(disabled, WriteAnswer::Unknown);
        }
    }
}

#[test]
fn auto_merge_refusals_name_their_reason() {
    use EnableAutoMergeRefusal as Refusal;
    let enabling = |hub: &Hub| {
        let ran = run_on(enable(WorkflowChanges::Refuse), hub, 0, None);
        (ran.answer.expect("a Response"), ran.writes)
    };
    let closed = |pull: &mut Pull| pull.open = false;
    let off = Hub {
        settings: json!({"allow_auto_merge":false}),
        ..waiting()
    };
    for (hub, refusal) in [
        (
            armed(),
            Refusal::AlreadyOn {
                method: MergeMethod::Squash,
            },
        ),
        (off, Refusal::NotAllowedByRepository),
        (waiting().with(closed), Refusal::Closed),
    ] {
        assert_eq!(enabling(&hub), (refused(refusal), 0));
    }
    // GitHub hides the setting from some tokens, and only it knows what it waits for.
    for (message, refusal) in [
        (
            "Pull request Auto merge is not allowed for this repository",
            Refusal::NotAllowedByRepository,
        ),
        (
            "Pull request Pull request is in unstable status",
            Refusal::ReadyToMerge,
        ),
        (
            WORKFLOW_REFUSAL,
            Refusal::WorkflowsNotPermitted {
                reason: WORKFLOW_REFUSAL.into(),
            },
        ),
    ] {
        let hub = Hub {
            settings: json!({}),
            refusal: Some((200, message)),
            ..waiting()
        };
        assert_eq!(enabling(&hub), (refused(refusal), 1));
    }
    assert_eq!(enabling(&Hub::new()), (refused(Refusal::ReadyToMerge), 1));
    // The state tells when the words don't.
    let odd = |base: Hub| Hub {
        refusal: Some((200, "odd")),
        ..base
    };
    assert_eq!(
        enabling(&odd(Hub::new())),
        (refused(Refusal::ReadyToMerge), 1)
    );
    let message = Failure::Refused {
        status: 200,
        message: "odd".into(),
    };
    assert_eq!(
        enabling(&odd(waiting())),
        (WriteAnswer::NotDone(message), 1)
    );

    let disabling = |hub: &Hub| answer_on(disable(), hub);
    assert_eq!(
        disabling(&waiting()),
        refused(DisableAutoMergeRefusal::AlreadyOff)
    );
    assert_eq!(
        disabling(&armed().with(closed)),
        refused(DisableAutoMergeRefusal::Closed)
    );
    let message = Failure::Refused {
        status: 200,
        message: "odd".into(),
    };
    assert_eq!(disabling(&odd(armed())), WriteAnswer::NotDone(message));
}

#[test]
fn a_refusal_survives_a_failed_look_for_its_reason() {
    let settings = json!({"allow_squash_merge":true});
    let write = support::call(
        Method::Put,
        "/repos/octo/widgets/pulls/3/merge",
        json!({"sha":HEAD, "merge_method":"squash"}),
    );
    let pull = || {
        let merged = json!({"draft":false, "mergeable":true});
        support::reads_pull(merged)
    };
    let failed_reads = || {
        [
            Exchange::answer(pull_path(), 0, HttpAnswer::new(404, Value::Null)),
            Exchange::answer(pull_path(), 0, HttpAnswer::new(502, Value::Null)),
            Exchange::answer(pull_path(), 0, ok(Value::Null)),
            Exchange::lost(pull_path(), 1, None),
            Exchange::lost(pull_path(), 30_000, None),
        ]
    };
    let odd = Failure::Refused {
        status: 405,
        message: "odd".into(),
    };
    let moved = Failure::Operation(MergeRefusal::HeadMoved { head: None });
    for (status, expected) in [(405, odd), (409, moved)] {
        for after in failed_reads() {
            let script = [
                pull(),
                support::says(HttpCall::get("/repos/octo/widgets"), 200, settings.clone()),
                support::says(
                    HttpCall::get("/repos/octo/widgets/rules/branches/main?per_page=100&page=1"),
                    200,
                    json!([]),
                ),
                pull(),
                support::says(write.clone(), status, json!({"message":"odd"})),
                after,
            ];
            let client = SimGithub::scripted(script);
            let (answer, _) = merge(WorkflowChanges::Allow).execute(&client, 0, None);
            assert_eq!(answer, Ok(WriteAnswer::NotDone(expected.clone())));
        }
    }
}

#[test]
fn each_request_asks_for_its_own_permissions_and_startup_lists_them_all() {
    const MERGE: Permissions = permissions![
        (Permission::CONTENTS, Level::Write),
        (Permission::PULL_REQUESTS, Level::Read),
    ];
    const BOTH: Permissions = permissions![
        (Permission::CONTENTS, Level::Write),
        (Permission::PULL_REQUESTS, Level::Write),
    ];
    const BOTH_WORKFLOWS: Permissions = permissions![
        (Permission::CONTENTS, Level::Write),
        (Permission::PULL_REQUESTS, Level::Write),
        (Permission::WORKFLOWS, Level::Write),
    ];
    use WorkflowChanges::{Allow, Refuse};

    fn check<O: Operation>(requests: &[(O, Permissions)]) -> &'static [Permissions] {
        for (request, expected) in requests {
            assert_eq!(request.permissions(), *expected);
            assert!(O::PERMISSION_SETS.contains(expected));
        }
        let asked = |set| requests.iter().any(|(_, expected)| expected == set);
        assert!(O::PERMISSION_SETS.iter().all(asked), "nothing is extra");
        O::PERMISSION_SETS
    }
    let merge_sets = check(&[(merge(Refuse), MERGE), (merge(Allow), MERGE)]);
    assert_eq!(merge_sets, &[MERGE]);

    let listed = [
        merge_sets,
        check(&[(enable(Refuse), BOTH), (enable(Allow), BOTH_WORKFLOWS)]),
        check(&[(update(), BOTH)]),
        check(&[(disable(), BOTH)]),
        check(&[(
            comment(),
            permissions![(Permission::PULL_REQUESTS, Level::Write)],
        )]),
        check(&[(
            read(),
            permissions![(Permission::PULL_REQUESTS, Level::Read)],
        )]),
    ]
    .concat();
    let workflows = permissions![(Permission::WORKFLOWS, Level::Write)];
    let count = listed.iter().filter(|set| set.covers(workflows)).count();
    assert_eq!(count, 1, "only enabling auto-merge under Allow");
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct Understated(Repository);

impl Operation for Understated {
    const REQUEST_NAME: &'static str = "understated-read";
    const RESPONSE_NAME: &'static str = "understated-read-result";
    const PERMISSION_SETS: &'static [Permissions] = &[Permissions::METADATA];
    type Mode = ganzir_github::Read;
    type Output = ();
    type Refusal = ganzir_github::NoRefusal;
    type State = ();

    fn repository(&self) -> &Repository {
        &self.0
    }

    fn permissions(&self) -> Permissions {
        permissions![(Permission::CONTENTS, Level::Write)]
    }

    fn start(&self) -> ((), Step<Self>) {
        ((), Step::Read(pull_path()))
    }

    fn advance(&self, (): &mut (), _: &HttpAnswer) -> Step<Self> {
        Step::Complete(())
    }
}

application_messages!(UnderstatedMessages, Understated);

#[test]
fn a_request_for_unlisted_permissions_sends_nothing() {
    let client = SimGithub::scripted([]);
    let operation = Understated(repo());
    let (answer, _) = execute::<_, UnderstatedMessages>(operation, &client, 0, None, None);
    assert_eq!(answer, Ok(Err(Failure::InvalidStep)));
}

fn merge_app() -> AppBuilder<Sim, MergeMessages, impl Plugins<Sim, MergeMessages>> {
    let hub = Hub::new().replying(Reply::LostAfter(1_500));
    let client = hub.serve(0);
    app(
        merge(WorkflowChanges::Refuse),
        &client,
        Terminal::<MergePullRequest>::default(),
        None,
    )
}

#[test]
fn a_merge_passes_preflight() -> Result<(), ganzir::PreflightReport> {
    let _ = merge_app().build()?;
    Ok(())
}
ganzir_test::determinism_test!(a_merge_is_deterministic, merge_app(), SimConfig::default());
