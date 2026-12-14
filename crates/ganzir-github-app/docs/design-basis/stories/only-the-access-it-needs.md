---
kind: story
parents: [mechanism-not-policy]
related: []
evidence: []
---

# I can give each action only the access it needs

Someone directs an agent that is building an application to look after their open source projects. One part has an AI agent read new issues and the code they mention, and suggest an answer. Strangers write those issues, and some will try to talk the AI into doing harm. Another part labels issues, and a third merges dependency updates. They want to be able to say, “I decide what each action may do, and where. The one that only reads gets read-only access, so nothing it does, or is tricked into doing, can change a repo.”

## Scope

Choosing what each action may do on GitHub and in which repositories, for actions inside the application and for agents or programs it starts.

## Unsupported shapes

- Splitting what GitHub grants as one. An action that may comment on a pull request may also close it, and one that may merge may also push.
- Taking access back from an agent or program that already has it. It runs out by itself.
- Restraining code that has been given wider access as well.
- Hiding public repositories. Every GitHub App can read them.
- Acting for several GitHub accounts through one provider. Each account needs its own.

## Product

- [Operations declare their access](../product/operations-declare-their-access.md)
- [Limits refuse first and only narrow](../product/limits-refuse-first-and-only-narrow.md)
- [Fresh tokens are checked](../product/fresh-tokens-are-checked.md)
- [Tokens are reused until they near expiry](../product/tokens-are-reused.md)
- [Startup checks report and the application decides](../product/startup-checks-report.md)
