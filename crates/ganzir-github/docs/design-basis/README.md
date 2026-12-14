# GitHub plugin design basis

Use the [shared map](../../../../docs/plugins/design-basis/README.md) for the
goals, principles, glossary and risk budget. This subtree covers the GitHub
operation, pull request and bundle push plugins and their adapters.
[GitHub App credentials](../../../ganzir-github-app/README.md) have their own
design basis. The [HTTP client rustdoc](../../../ganzir-http-client/src/lib.rs)
describes the shared HTTP exchange.

- [I can work with pull requests in my own way](stories/work-with-pull-requests-my-way.md)
- [Anything I can do to a pull request on GitHub, I can do here](stories/work-with-the-whole-pull-request.md)
- [My application can look after itself](../../../../docs/plugins/design-basis/stories/my-application-can-look-after-itself.md)
- [Decisions run in pure logic](architecture/decisions-run-in-logic.md)
- [What hasn't been shown](what-hasnt-been-shown.md)
