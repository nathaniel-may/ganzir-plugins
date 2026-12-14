# Goals

These goals govern the plugins in this repository. Rank follows the order below.

## real-work-done-right

**Real work, done right**

Plugins do real work, and correctly implement hard problems and challenging designs.

**Scope** covers what each plugin does and promises, including its hard cases: races, crashes, clock jumps and partial failure.

**Test** — Does the plugin solve the whole problem it takes on, hard cases included, and keep its promises in each of them, shown in simulation and on the real runtime? Narrowing a promise to step around a hard case fails, and so does breaking a promise in one.

**Cases**

- Pass — A plugin that writes to another process handles a write whose response is lost: it reads back to learn whether the write landed, and retries only if it didn't.
- Fail — After a timeout, a plugin retries a write that isn't idempotent, and the write lands twice.

## trustworthy-for-people

**Trustworthy for the people running it**

People running an application built with these plugins can trust what it tells them and what it does across real-world interruptions.

**Scope** covers what the application shows the person and does for them across interruptions such as lost connections, crashes, restarts and sleep.

**Test** — For every configuration the application can choose, and every interruption the plugin handles, does the person running the application get what it told them to expect? A configuration or interruption that leaves the person with a false impression, or with work silently lost or repeated, fails.

**Cases**

- Pass — The connection drops while the person saves a change. The application stores the change durably and tells them it will be sent when the connection returns. The change lands exactly once, even if the machine crashes or loses power in between.
- Fail — After a crash and restart, a job the person was told had finished turns out to be half written, with nothing saying so.

## mechanism-not-policy

**Mechanism, not policy**

Plugins provide mechanism, not policy: applications make every choice that differs between them, and pay only for what they use.

**Scope** covers what a plugin decides itself, what it leaves to the application, and what it depends on.

**Test** — Can an application that disagrees with a choice the plugin makes, make its own without forking the plugin? And does using part of a plugin cost nothing for the rest? Either "no" fails.

**Cases**

- Pass — The application supplies the step the plugin runs to recover, rather than the plugin choosing one.
- Fail — A plugin hard-codes a retry schedule, or makes every user compile an HTTP client that only one of its features needs.

## useful-across-domains

**Useful across domains**

Each plugin is useful to a range of application domains.

**Scope** covers which plugins belong in this repository.

**Test** — Can you name at least two unrelated application domains that would use the plugin as it is? A plugin only one domain would use fails.

**Cases**

- Pass — A plugin that stops new work and lets in-flight work settle serves a batch job, a game server and a sync client alike.
- Fail — A plugin that parses one vendor's report format.

## reference-designs

**Reference designs**

Plugin authors can study these plugins to make good design decisions in their own.

**Scope** covers the plugins' code, docs and tests, as something other plugin authors copy.

**Test** — Would a plugin author who copies this plugin's shape be making a good decision? A shape this repository wouldn't recommend for a new plugin fails until it's fixed.

**Cases**

- Pass — Participants are named by exported constants, so a misspelled name is a compile error.
- Fail — Two plugins depend on each other's messages, so neither can be used, or copied, without the other.

## Non-goals

- A complete set. Applications still write plugins of their own; this repository holds only widely useful ones.
- Obscure runtimes. Each plugin supports the simulation runtime and Tokio; other runtimes are left to their authors.
- Optimal performance. The plugins aim to be fast, but don't promise the fastest possible implementation.
