# Principles

These principles guide choices left open when building or changing a plugin.
They form one unranked group. The first six guide how we design and the last
three guide how we work.

**How we design**

## where-the-answer-is-known

**Put it where the answer is already known**

Ask what question the code has to answer, who can already see everything
needed to answer it, and when. Put the decision there. Ask people only for
what the code can't know on its own.

- parents — [real-work-done-right](goals.md#real-work-done-right), [mechanism-not-policy](goals.md#mechanism-not-policy), [reference-designs](goals.md#reference-designs)

**Scope** covers what the code can derive from a declaration, from the
assembled application, or while it runs.

**Test** — Does anyone have to list, order, wrap or remember something the code could already know? Yes fails.

**Cases**

- Pass — Each operation declares its permissions where it defines what it
  does. The plugin uses that declaration to ask for a token. The
  application has no second permission list to keep in step for that Request.
  [Operations declare their access](../../../crates/ganzir-github-app/docs/design-basis/product/operations-declare-their-access.md)
- Fail — A plugin needs to see all registered handlers. Its README tells
  builders to add it last, though the application can give it the complete
  set after registration.
- Fail — Two plugins need to observe the application starting and stopping.
  Each requires being the outermost wrapper, so they cannot be used together.
  Both could observe the same start and stop signals.

## application-choices

**How an application's choices come in**

Start at the top of the table, and stop at the first shape that works.

- parents — [mechanism-not-policy](goals.md#mechanism-not-policy), [useful-across-domains](goals.md#useful-across-domains), [reference-designs](goals.md#reference-designs)

| Shape | What it carries | Where it enters | Example |
| --- | --- | --- | --- |
| Setting | Data chosen once for a plugin | When the plugin is created | A time limit or a suspend key |
| Argument | Data chosen for one use | On the Request | Whether this merge may change workflow files |
| Reference | Data naming something that stays where it was supplied | In a Message | A login name or a participant name |
| Rule | A choice that gives the same answer for the same input, with no effects | When the plugin is created, or on a type | What to hide when printing |
| Kind | A type the application defines | At compile time | An operation or the application's set of login names |
| Capability | Something that acts on the outside world | From `main` into the adapter | An HTTP client or a lookup that retrieves logins from a store |

A Message is data so it can be copied, compared and logged. Keep a capability
at the adapter that receives it and send a Reference if a Message needs to
select it. More generally, adding power makes choices harder to inspect,
replay and check. A Kind gives the application room to add types without
editing the plugin's list of supported types.
[Defunctionalization](https://en.wikipedia.org/wiki/Defunctionalization) ·
[The expression problem](https://homepages.inf.ed.ac.uk/wadler/papers/expression/expression.txt) ·
[Rule of least power](https://www.w3.org/2001/tag/doc/leastPower.html)

A Rule can be a list or a function. **Write down what was chosen, and compute what follows.** A list is wrong if any of these is true:

- **It hides the reason.** A wrong row looks just like a right one.
- **No row can change alone.** They all follow from the same fact.
- **It can't answer a question nobody listed.**

A Rule can use both forms. List which check results count as passing and
compute whether at least one succeeded.

**Scope** covers where application choices and resources enter a plugin.

**Test** — Would an earlier shape serve the same need? Does a Rule write
down what should be computed, or encode independently chosen entries as
branches in a function? Yes to any fails.

**Cases**

- Pass — The `ganzir-github` access handle stores repository filters and allowed
  operation types as data. A child can only narrow those choices, and the
  handle can be printed for debugging. The handle checks each Request against
  those choices. [Access](../../../crates/ganzir-github/src/access.rs)
- Pass — Replace a forty-branch function that gives forty independently chosen
  country tax rates with a list of those rates.
- Fail — A table of square roots hides the reason, has no row that can
  change alone, and can't answer a question nobody listed.

## types-and-values

**A type for what must stay distinct, a value for what varies**

Give each case its own name when the code takes a different path for it.
Use values of the same type when the code handles them the same way.
[Scrap your type classes](https://haskellforall.com/2012/05/scrap-your-type-classes)

- parents — [real-work-done-right](goals.md#real-work-done-right), [mechanism-not-policy](goals.md#mechanism-not-policy)

**Scope** covers inputs and outcomes that select a path in the plugin or its caller.

**Test** — Does code do something different for one particular value? Then that value is a case, and needs its own name. One without a name fails.

**Cases**

- Pass — `ganzir-http-client` distinguishes “never sent” from “may have been
  received” with separate variants. A caller can check remote state after
  the latter, where repeating a change could apply it twice.
  [HTTP answers](../../../crates/ganzir-http-client/src/messages.rs)
- Pass — Ten seconds and thirty seconds use the same duration type. The
  timer starts and expires the same way for both.
- Fail — A duration of `0` means “never expire”, or an empty name means
  “missing”. The caller has to know which ordinary-looking value changes
  the behavior.
- Fail — A caller passes `true` to choose replacement over append. Naming
  the two cases would make the choice visible where the caller makes it.

## mistakes-surface-early

**Mistakes surface early**

Make a mistake surface at the highest available place on this list and
point to the choice that can fix it. Clarity beats timing. A clear
composition error is better than an opaque compile error. Adapted from
[Ganzir's actionable failures](https://github.com/nathaniel-may/ganzir/blob/v0.3.0/docs/design-basis/goals.md#actionable-failures).

- parents — [real-work-done-right](goals.md#real-work-done-right), [trustworthy-for-people](goals.md#trustworthy-for-people), [reference-designs](goals.md#reference-designs)

1. A clear compile error, including a `compile_fail` doctest.
2. A clear Preflight error at composition, before the first delivery.
3. A clear failure in a standard first test (a test that builds the application, `determinism_test!`).
4. An opaque compile error.
5. A failure in simulation under some seeds only, reproducible from the seed.
6. A `Miswired` exit at runtime.
7. A hang or wrong behavior against a documented convention.
8. A hang or silent wrong behavior against an undocumented convention.

**Scope** covers plugin contracts and the information available when checking
them. For example, the compiler can check a declaration, and Preflight can
check the assembled wiring.

**Test** — Where does a violation first surface? The change fails if a
higher place was available. Nothing at the bottom may ship.

**Cases**

- Pass — A permission declaration that lists one permission twice fails at
  compile time. A `compile_fail` doctest guards the rejection.
  [Permission declarations](../../../crates/ganzir-github-permissions/src/lib.rs)
- Fail — A plugin accepts an empty list of output formats when it is
  created. Every Request then fails for lack of a format. A type that
  requires at least one format could have caught the mistake at composition.

## decisions-in-logic

**Decisions stay out of adapters**

Put decisions about what to send next and what to tell the application in
logic that simulation can reach. An adapter carries out the work it is
told to do and reports what happened.

- parents — [real-work-done-right](goals.md#real-work-done-right), [mechanism-not-policy](goals.md#mechanism-not-policy)

**Scope** covers branches in an adapter that can change the next action or
what the application learns.

**Test** — List the adapter's branches. Does any of them change what is sent next, or what the application is told, in a way simulation can't reach? Yes fails.

**Cases**

- Pass — `ganzir-http-client` logic decides what the Request that follows a redirect
  may carry. The runtime client performs one exchange and passes its response
  to the logic. A simulation can exercise the same decision with a scripted
  redirect. [Redirect logic](../../../crates/ganzir-http-client/src/redirect.rs) ·
  [Runtime adapter](../../../crates/ganzir-http-client-tokio/src/lib.rs)
- Fail — A client retries a timed-out send before reporting it. A lost
  response can cause a second write in the real runtime while simulation
  sees only the original send.

## choices-live-with-their-authors

**Whoever changes it decides where it lives**

Put choices developers change in code, where the compiler checks them.
Keep choices users need to change while the application runs in data.
Configuration that grows conditions and loops becomes a programming
language with poor tools.
[Configuration complexity clock](https://mikehadlow.blogspot.com/2012/05/configuration-complexity-clock.html)

- parents — [mechanism-not-policy](goals.md#mechanism-not-policy), [trustworthy-for-people](goals.md#trustworthy-for-people)

**Scope** covers who changes a choice, when they need to change it, and
where they make the change.

**Test** — Name who will change this, and when. Does a user have to wait for a release, or a developer edit something the compiler can't check? Yes fails.

**Cases**

- Pass — A developer changes an operation's permissions beside its code.
  A misspelled permission constant fails at compile time.
  [Operations declare their access](../../../crates/ganzir-github-app/docs/design-basis/product/operations-declare-their-access.md)
- Fail — A user needs a longer time limit for a slow connection and has to
  wait for a release.
- Fail — A developer adds an operation's permission by typing its name into
  a config file. A typo first surfaces when a Request is refused.

**How we work**

## borrow-before-inventing

**Borrow before inventing**

Look up what a design you want to borrow has had to change. Use a fix,
deprecation or new version others can check, and show whether the same
problem would occur here. If you find no relevant change, say where you
looked. A complaint alone gives you a case to check.

- parents — [useful-across-domains](goals.md#useful-across-domains), [reference-designs](goals.md#reference-designs)

**Scope** covers designs others build on, such as a plugin interface or a
way to compose plugins.

**Test** — What has the design you're borrowing had to change since, and would we hit the same thing? Not having looked fails.

**Cases**

- Pass — A Bevy issue reports that resource extraction ran before the
  renderer was available and that late logging hid the error. The report
  suggests moving extraction to `Plugin::finish`. In Bevy 0.17.2, that
  hook runs once all registered plugins are ready. Use that phase for
  work that needs another plugin's completed setup.
  [Bevy issue 13409](https://github.com/bevyengine/bevy/issues/13409) ·
  [`Plugin::finish`](https://docs.rs/bevy_app/0.17.2/bevy_app/trait.Plugin.html#method.finish)
- Fail — Represent an absent value with a null because many languages do.
  The design gives no account of why languages with explicit optional values
  make callers say that a value can be absent.

## experiment-over-reasoning

**Experiment over reasoning**

Try each alternative in the smallest program that can settle it. Record
what ran or the compiler error that ruled it out. For each limit you list,
try building a version that removes it. A limit in your own list is often
the next design's starting point. Keep throwaway experiments out of the
merged code.

- parents — [real-work-done-right](goals.md#real-work-done-right), [reference-designs](goals.md#reference-designs)

**Scope** covers designs others build on, including their alternatives and
the limits they pass on to callers.

**Test** — Was every alternative settled by code that ran, or a compiler error you can quote? And for each limit you listed, did you try to build the design that removes it? Either no fails.

**Cases**

- Pass — Run a plugin that snapshots registrations both during its own
  setup and after all setup is complete. Add a contributor after it in
  both versions. The first misses the contributor. The version that
  waits includes it without requiring an order.
- Fail — A design ships with “it has to be added last” and “only one
  plugin can do this” in its notes. Nobody tries a step after registration
  or runs two participants against a shared interface.

## behavior-in-tests

**Tests pin the behavior**

Test the behavior callers rely on, including a lost Response, a crash or
a clock jump when the promise covers it. Prove that the test detects a
break and use the promise to judge whether a rewrite should pass.

- parents — [real-work-done-right](goals.md#real-work-done-right), [trustworthy-for-people](goals.md#trustworthy-for-people), [reference-designs](goals.md#reference-designs)

**Scope** covers observable promises and the assertions that protect them.

**Test** — Break the promised behavior on purpose: does a test fail? When a correct rewrite fails a test, did it change something we promised? Either no fails.

**Cases**

- Pass — A suspend promises to wait for two participants. Answer after the
  first settles and the simulation fails. Change how the plugin keeps its
  waiting list and the test still passes when both participants settle
  before it answers.
  [Suspend simulation](../../../crates/ganzir-suspend-sim/tests/sim.rs)
- Fail — A test expects a particular private function call. Inlining that
  function breaks the test even though the caller sees the same behavior.
