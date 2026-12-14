---
kind: product
parents: [ganzir-suspend/decide-what-suspending-means, my-application-can-look-after-itself]
related: [ganzir-suspend/suspend-waits-for-participants, ganzir-suspend/status-reports-what-it-waits-for]
evidence:
  - claim: participants-settle
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::confirmation_follows_both_holds_before_the_timer_requested_resume
    asserts: "An idle handler opens no hold, and two instances of one logic type hold independently in either plugin order."
  - claim: autonomous-work-needs-a-decision
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::preflight_requires_a_decision_for_autonomous_logic_and_names_the_edit
    asserts: "Preflight names the self-starting plugin and the missing decision."
  - claim: stale-decisions-fail
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::preflight_rejects_absent_or_incompatible_decisions
    asserts: "Preflight names an absent logic type and rejects an incompatible decision for a participant."
---

# Preflight checks each plugin’s suspend decision

## Scope

How Preflight checks whether a plugin can keep running through a suspend.

## Decision

Preflight reads the whole roster. A plugin with a `Suspended` handler takes part automatically. A plugin whose work starts with a Request needs no decision. Responses and Outcomes can follow that work and a Stopping handler can drain it. Any other plugin needs an explicit decision. Preflight names each unclassified plugin and how to declare its decision.

The application passes `Decisions` to the constructor. `keeps_running::<L>()` permits self-starting logic to keep working. Preflight rejects a decision for an absent logic type or for a plugin that handles `Suspended`. The roster is used for validation. The confirmation and open sessions determine settlement.

## Not promised

- Detecting a handler that opens no hold for work it still needs to settle.
- Distinguishing a Request provider's follow-up Outcome from a continuing subscription. An application whose Adapter keeps reporting after the original work ends must declare its suspend behavior explicitly.

## Stability

Registration order leaves Preflight decisions unchanged. Every handler participates in delivery confirmation, and different instances of one logic type can hold independently.

## Rejected

- **Check at startup.** Composition errors would let the application begin running before reporting the missing decision.
- **A typed list of participants.** It still lets an application forget one and silently settle early.
- **Add suspend last.** The kernel already builds a complete roster. Registration order would become a new requirement.
- **A separate builder.** Exceptions are ordinary constructor data. A builder would duplicate the kernel's composition work.
- **One line per operation.** An on-demand provider's handlers already express when it can start work. Repeating that information for every operation obscures the exceptions.

## Test

Add a previously unknown participant or a self-starting plugin. Does it either take part automatically or get named in a Preflight finding with the decision it needs?

## Cases

- Pass — A cache handles `Suspended`, opens a hold for its outstanding writes and releases it when they finish.
- Fail — A new periodic task can miss the suspend because the application never listed it.

## Evidence

- The simulations cover both plugin orders, on-demand work, explicit exceptions, and invalid decisions. [Source](../../../../ganzir-suspend-sim/tests/sim.rs)
