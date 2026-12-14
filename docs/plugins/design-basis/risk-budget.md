# Risk budget

These tiers rank what can go wrong in a plugin, from what it tolerates least. A plugin that has to choose accepts work that stops or slows to avoid harm that can't be undone.

There is no tier for what an application has to do itself, such as settling its own work. That isn't a plugin's risk. It goes under Not promised on the decision it concerns.

## harm-that-cannot-be-undone

**Harm that can't be undone**

- parents — [real-work-done-right](goals.md#real-work-done-right), [trustworthy-for-people](goals.md#trustworthy-for-people)

A secret gets out, something gets more access than it was given, a change happens twice, or a plugin gives a false answer. A false answer belongs here because the application acts on it: told that something wasn't done when it was, it does the thing again.

**Scope** covers what a plugin does, says and hands over, on every path that its decisions describe. It relies on [trusted code](#code-in-the-process-is-trusted).

**Allows** nothing to be missing at a release. Each risk needs a safeguard, and a test shown to fail without that safeguard. A risk that depends on an outside service also needs a check against the real service before the first release, and again whenever that part changes.

**Test** — Could this change let one of these four happen on a path where no safeguard stops it and no test would fail? Yes fails.

**Cases**

- Pass — A plugin refuses a token whose reported grant is wider than the request. The work waits, and nobody holds access they weren't given.
- Fail — A suspend that takes too long is reported as settled, so the application lets the machine sleep in the middle of a write.

## work-that-stops-or-slows

**Work that stops or slows**

- parents — [real-work-done-right](goals.md#real-work-done-right), [mechanism-not-policy](goals.md#mechanism-not-policy)

A plugin refuses, waits, can't tell, or uses too much time or memory.

**Scope** covers a plugin that makes no progress, or too little, and does no other harm.

**Allows** a missing safeguard if the application can detect the trouble and act on it in code, and the limit is documented. A typed answer, a Message or a time limit counts. A log line or a message on a screen doesn't, because an application can't act on either.

**Test** — When this change makes the plugin refuse, wait or slow down, does the application learn of it in its own code? No fails.

**Cases**

- Pass — A suspend waits on a participant that never settles. The plugin names the participant in a Message, and the application chooses to stop itself.
- Fail — A plugin that lost its connection writes a warning to the log, and every later Request waits forever.

## Assumptions

### code-in-the-process-is-trusted

**Code in the same process is trusted**

A plugin runs with the authority of the application's process, and so does everything else the application links. Code in the process can read its memory, call any interface it can reach, and see every Message. The tiers cover what a plugin does to people and systems outside the process, and what it gives them. They don't cover one part of an application attacking another.

## Unsupported assumptions

A test against a stand-in for an outside service doesn't show what the real service does. A person who reads the log isn't a safeguard in either tier.
