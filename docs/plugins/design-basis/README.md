# Plugin design basis

The [ranked goals](goals.md) guide decisions across the plugins. No task
settles everything. Some edge cases are left open, and others turn up while
the code is written. Whoever is building has to decide. Use all three kinds
of guidance together for those choices.

- **What to build** comes from stories and product decisions. They describe
  what someone needs and what the plugin promises.
- **How to build it** comes from [principles](principles.md) and architecture
  decisions. They guide the choice of design and record how it applies to a
  particular plugin.
- **How far to go** comes from the [risk budget](risk-budget.md) and its
  mitigations. They mark the acceptable scope, so the work neither stops
  short nor disappears down a rabbit hole.

See the [glossary](glossary.md) for shared terms and the
[exceptions ledger](exceptions.md) for departures.

## Principle or product decision

Is the sentence advice to someone building it, or a promise to someone using
it? “Keep decisions where simulation can reach them” is advice, so it's a
principle. [“Never guess”](product/plugins-hide-what-they-are-told.md) sounds
like one, but it promises how a plugin behaves, so it's a product decision.

## Nodes

Keep goals, principles, risk tiers and mitigations in this shared tree. It
also holds the stories and product decisions that serve every plugin, in its
own `stories/` and `product/` directories. Check each new plugin against the
shared story [my application can look after itself](stories/my-application-can-look-after-itself.md):
for everything the plugin doesn't promise and every way it can fail, ask
whether the application can find out in its own code.

Give each plugin family flat `stories/`, `product/` and `architecture/`
directories as needed. Give each node frontmatter with `kind`, `parents`, `related` and
`evidence`. A story, shared or a crate's, takes a shared goal or principle as
its parent. A product or architecture leaf takes a relevant story from its own or a
declared family subtree, or a shared story, product or principle. A risk
tier names its parent goals under its heading. A mitigation takes a shared
risk tier as its parent.

Use stable kebab-case slugs. Shared nodes use bare slugs, and crate nodes
use `<crate>/<slug>` in `parents` and `related`. Each `related` link has a
matching reverse link where the two nodes share a concrete behavior.
Code cites a leaf with a plain `// design-basis:<crate>/<slug>` comment, or
`// design-basis:<slug>` for a shared one.

## Sections

| Kind | Required sections |
| --- | --- |
| Goal or principle | Scope, Test, Cases |
| Story | Scope, Unsupported shapes, Product |
| Product | Scope, Decision, Not promised, Stability, Cost when applicable, Rejected, Test, Cases, Evidence |
| Architecture | Scope, Decision, Rejected, Test, Cases, Evidence |
| Risk tier | Scope, Allows, Test, Cases |
| Mitigation | Scope, Risk, Coverage, Test, Cases, Evidence |

Introduce each goal, principle and risk tier with a slug heading, a bold
name and a statement. Each principle names its parent goals. A risk tier's
Allows section says whether a safeguard may be missing. Write one mitigation
for each risk in the first tier, and one for a risk in a later tier only
where a reader needs it. A mitigation's Coverage is present, partial or
missing.

Write a story around a person, their situation and what they need. List the
decisions that serve it under Product, with a parent back to the story in
each decision's frontmatter. Each Test asks a question about a proposed
change and has a passing and failing case.

Give each evidence record a kebab-case `claim`, a `tier`, and a quoted
`asserts` statement. Cite the evidence as `at: path::item` using a
repository-relative path and a named test or source item. A gap uses
`tier: none` and explains what is missing in `asserts`. Link to the source
file in the Evidence section.

Review a proposed change against its parents up to the goals and against
its related nodes. Higher-ranked goals take precedence when they conflict.
A maintainer decides changes to shared principles and approves departures.
Record a trade or scoped inversion on the affected node. Record a temporary
exception in the ledger with its scope, authorizing maintainer and exit issue.
