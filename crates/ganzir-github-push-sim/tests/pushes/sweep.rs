//! Random delays, losses and changes from outside, none of which may falsify an answer.

use super::*;

const SEEDS: u64 = 4_000;

/// A small generator, so that each seed names one scene.
struct Random(u64);

impl Random {
    fn below(&mut self, end: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (mixed ^ (mixed >> 31)) % end
    }

    /// Returns a delay below 20, or now and then below `longest`.
    fn mostly_short(&mut self, longest: u64) -> u64 {
        let end = if self.one_in(3) { longest } else { 20 };
        self.below(end)
    }

    fn one_in(&mut self, count: u64) -> bool {
        self.below(count) == 0
    }
}

/// Returns a scene, whether curl resends its push, and whether git hears the server's answer.
fn scene(seed: u64) -> (Scene, bool, bool) {
    let mut random = Random(seed);
    let bundle = Bundle::new("topic", new()).checked_in_ms(random.below(8));
    let mut scene = Scene::update(bundle);
    scene.seed = seed;
    let fate = match random.below(9) {
        0 | 1 => Fate::Answers,
        2..=4 => Fate::LosesReply,
        5 => Fate::NeverArrives,
        6 => Fate::Refuses {
            reason: "pre-receive hook declined".into(),
            remote: String::new(),
        },
        7 => Fate::Resent,
        _ => Fate::FailsToConnect {
            error: "fatal: the remote end hung up unexpectedly".into(),
        },
    };
    let resent = matches!(fate, Fate::Resent);
    let answers = matches!(fate, Fate::Answers);
    let plan = Plan {
        login_ms: random.below(20),
        connect_ms: random.below(20),
        // Some land after the time limit, and some after the last read.
        land_ms: random.mostly_short(250),
        reply_ms: random.mostly_short(100),
        fate,
    };
    // Git reports how the push ended only if the answer comes within its time limit.
    let taken = [plan.login_ms, plan.connect_ms, plan.land_ms, plan.reply_ms];
    let reported = answers && taken.iter().sum::<u64>() < scene.limits.push_ms;
    scene.server.plan(plan);
    if resent {
        for _ in 0..=scene.limits.reads_after_ms.len() {
            scene.server.plan_read(random.below(15), false);
        }
    }
    for _ in 0..random.below(4) {
        scene.server.plan_read(random.below(15), !random.one_in(3));
    }
    for _ in 0..random.below(2) {
        scene
            .server
            .plan_history_read(random.below(15), !random.one_in(3));
    }
    // Someone else's commits: one that builds on the pushed commit, one that doesn't.
    scene.server.builds_on(commit("d"), new());
    scene.server.builds_on(commit("c"), old());
    // The history of a resent push can be ambiguous once someone moves the
    // branch on. Keep these cases focused on the failed read after the resend.
    let outside_changes = if resent { 0 } else { random.below(3) };
    for _ in 0..outside_changes {
        let to = match random.below(5) {
            0 => Found::Absent,
            1 => Found::At(new()),
            2 => Found::At(old()),
            3 => Found::At(commit("d")),
            _ => Found::At(commit("c")),
        };
        let at = random.below(120);
        scene.server.change(VirtualTime(at), &repo(), "topic", to);
    }
    if random.one_in(3) {
        scene.cancel_at = Some(random.below(60));
    }
    if random.one_in(3) {
        scene.stop_at = Some(random.below(60));
    }
    (scene, resent, reported)
}

#[test]
fn no_answer_is_false_even_if_curl_resends_the_push() {
    let (mut done, mut not_done, mut unknown, mut stopped) = (0, 0, 0, 0);
    let (mut resent_unknown, mut built_on) = (0, 0);
    for seed in 0..SEEDS {
        let (scene, resent, reported) = scene(seed);
        let (answer, now) = scene.run();
        let sent = scene.sent();
        assert!(sent <= 1 + usize::from(resent), "seed {seed} sent {sent}");
        let lands = |by| (0..sent).any(|index| scene.server.has_landed(index, by));
        // Done means that the branch's history held the commit when it was read,
        // which is when the answer comes. Only git's own report that the push
        // landed can come before a later move.
        let held = scene.server.holds(now, &repo(), "topic", &new()) || (reported && lands(now));
        match answer {
            Ok(WriteAnswer::Done(())) => {
                done += 1;
                assert!(held, "seed {seed}: falsely done");
                let tip = scene.server.branch(now, &repo(), "topic");
                if tip == Found::At(commit("d")) {
                    built_on += 1;
                }
            }
            Ok(WriteAnswer::NotDone(failure)) => {
                not_done += 1;
                let ever = VirtualTime(u64::MAX);
                assert!(!lands(ever), "seed {seed}: falsely {failure:?}");
            }
            Ok(WriteAnswer::Unknown) => {
                unknown += 1;
                assert!(sent > 0, "seed {seed}: nothing was sent");
                if sent == 2 {
                    resent_unknown += 1;
                    assert!(scene.server.has_landed(0, now), "seed {seed}");
                    assert!(!scene.server.has_landed(1, now), "seed {seed}");
                }
            }
            Err(reason) => {
                stopped += 1;
                assert_eq!(reason, Canceled::Stopped);
                assert_eq!(sent, 0, "seed {seed}: stopped after it was sent");
            }
        }
        // Two checks, the push, four reads and a read of the history, with the delays before them.
        assert!(now.0 <= 100 * 3 + 10 * 5 + 30, "seed {seed} took {now:?}");
    }
    assert!(
        resent_unknown > 100,
        "only {resent_unknown} unknown after a resend"
    );
    assert!(
        built_on > 50,
        "only {built_on} done with the branch on a commit built on the push"
    );
    for (kind, count) in [
        ("done", done),
        ("not done", not_done),
        ("unknown", unknown),
        ("stopped", stopped),
    ] {
        assert!(count > 100, "only {count} {kind}");
    }
}
