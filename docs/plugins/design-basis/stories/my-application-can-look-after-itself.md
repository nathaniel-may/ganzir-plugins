---
kind: story
parents: [trustworthy-for-people]
related: []
evidence: []
---

# My application can look after itself

Someone directs an agent that is building an appliance for small shops. It runs in a back room, and the people who use it have never seen a terminal. Nobody who built it will be there when the internet goes down, when an account's access is withdrawn, or when something inside it gets stuck. They want to be able to say, “When something goes wrong, my application finds out in its own code and does something sensible: it waits, tries again, or tells the shop in plain words. It never depends on someone reading a log, or knowing what went wrong inside.”

## Scope

What an application can learn in its own code when something a plugin does fails, waits or can't be known, and what it can do about it. It also covers passing on what a plugin reports, to a screen or a support line, with nobody checking it for secrets first.

## Unsupported shapes

- Deciding what is sensible. A plugin says what happened, and the application chooses whether to wait, try again or tell someone.
- Finding out about a part of the application that is wrong about itself: one that says its work has settled when it hasn't, or keeps working through a suspend that nobody asked it to settle for.
- Telling a host sleep from a clock that was set forward. Both lead to a recovery, which does no harm when nothing was missed.
- Noticing that an action was given more access than it uses, or what someone does with access that was handed to them.
- Learning the underlying cause of a connection failure when the transport supplies only a broad reason or none, or learning that something on the way answered in the service's place.
- Passing on what a service said without a look at it first. A plugin can hand over the service's own words as they came, and they can repeat a login.
- Acting after the process itself has ended. Starting it again is the host's job.

## Product

- [Plugins expose a secret as little as they can](../product/plugins-hide-what-they-are-told.md)
- [Suspend settles after confirmation and holds](../../../../crates/ganzir-suspend/docs/design-basis/product/suspend-waits-for-participants.md)
- [Suspend by Request](../../../../crates/ganzir-suspend/docs/design-basis/product/suspend-by-request.md)
- [Preflight checks each plugin’s suspend decision](../../../../crates/ganzir-suspend/docs/design-basis/product/participants-from-the-roster.md)
- [Status reports what it waits for](../../../../crates/ganzir-suspend/docs/design-basis/product/status-reports-what-it-waits-for.md)
- [Resume recovers first](../../../../crates/ganzir-suspend/docs/design-basis/product/resume-recovers-first.md)
- [Recovery triggers and step](../../../../crates/ganzir-suspend/docs/design-basis/product/recovery-triggers-and-step.md)
- [Operations declare their access](../../../../crates/ganzir-github-app/docs/design-basis/product/operations-declare-their-access.md)
- [Fresh tokens are checked](../../../../crates/ganzir-github-app/docs/design-basis/product/fresh-tokens-are-checked.md)
- [Startup checks report and the application decides](../../../../crates/ganzir-github-app/docs/design-basis/product/startup-checks-report.md)
- [GitHub write outcomes](../../../../crates/ganzir-github/docs/design-basis/product/one-write-and-an-honest-answer.md)
- [GitHub access refusals](../../../../crates/ganzir-github/docs/design-basis/product/requests-use-narrowing-handles.md)
- [GitHub Request permissions](../../../../crates/ganzir-github/docs/design-basis/product/each-request-chooses-its-permissions.md)
- [GitHub workflow changes](../../../../crates/ganzir-github/docs/design-basis/product/workflow-changes-are-per-request.md)
- [GitHub checks and the Rule](../../../../crates/ganzir-github/docs/design-basis/product/complete-checks-use-the-applications-rule.md)
- [GitHub bundle verification](../../../../crates/ganzir-github/docs/design-basis/product/bundle-pushes-verify-before-sending.md)
- [The answer says what is known](../../../../crates/ganzir-http-client/docs/design-basis/product/the-answer-says-what-is-known.md)
- [One Request is one exchange](../../../../crates/ganzir-http-client/docs/design-basis/product/one-request-is-one-exchange.md)
- [A change that was sent is waited for](../../../../crates/ganzir-http-client/docs/design-basis/product/a-sent-change-is-waited-for.md)
- [Every Request has limits](../../../../crates/ganzir-http-client/docs/design-basis/product/every-request-has-limits.md)
