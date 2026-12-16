# ganzir-github

Read and change pull requests or push a branch from a git bundle. Your application decides who may request a change, which checks must pass, and whether a merge or push may touch workflow files.

`MergePullRequest` uses Contents write, Pull requests read, and Metadata read
for both workflow choices. The merge preparation check enforces the
application's choice to refuse workflow changes.

| Crate | What it holds | `no_std` |
| --- | --- | --- |
| `ganzir-github` | Typed operations, access handles, and the shared operation plugin. | Yes |
| [`ganzir-github-pull-requests`](../ganzir-github-pull-requests/README.md) | Pull request operations and the check-wait plugin. | Yes |
| [`ganzir-github-tokio`](../ganzir-github-tokio/README.md) | GitHub App logins for the Tokio HTTP adapter. | No |
| [`ganzir-github-sim`](../ganzir-github-sim/README.md) | Helpers for scripting GitHub HTTP responses. | No |
| [`ganzir-github-push`](../ganzir-github-push/README.md) | Bundle push Requests and logic. | Yes |
| [`ganzir-github-push-tokio`](../ganzir-github-push-tokio/README.md) | Bundle pushes using git and App credentials. | No |
| [`ganzir-github-push-sim`](../ganzir-github-push-sim/README.md) | Simulated git and remote branch state. | Yes |
| [`ganzir-github-app`](../ganzir-github-app/README.md) | Token minting and caching. See its family guide. | No |
| [`ganzir-github-permissions`](../ganzir-github-permissions/README.md) | Repository identities and permission sets. | Yes |

## Getting started

```toml
[dependencies]
ganzir-github = { git = "https://github.com/nathaniel-may/ganzir-plugins", tag = "v0.6.0" }
ganzir-github-pull-requests = { git = "https://github.com/nathaniel-may/ganzir-plugins", tag = "v0.6.0" }
```

Create a read Request from a handle restricted to one repository. Install the matching `Github<ReadPullRequest>` plugin alongside HTTP and time to run it.

```rust
use ganzir_github::{Access, Repositories, Repository};
use ganzir_github_pull_requests::ReadPullRequest;

fn main() -> Result<(), ganzir_github::AccessError> {
    let repo = Repository { owner: "octo".into(), name: "widgets".into() };
    let access = Access::full()
        .limited(Repositories::Only(vec![repo.clone()]))
        .allow::<ReadPullRequest>()?
        .build();
    let _request = access.request(ReadPullRequest { repo, number: 42 })?;
    Ok(())
}
```

## What you can rely on

- [Access handles](docs/design-basis/product/requests-use-narrowing-handles.md)
- [Permissions per Request](docs/design-basis/product/each-request-chooses-its-permissions.md)
- [Check completeness](docs/design-basis/product/complete-checks-use-the-applications-rule.md)
- [Write outcomes](docs/design-basis/product/one-write-and-an-honest-answer.md)
- [Bundle verification](docs/design-basis/product/bundle-pushes-verify-before-sending.md)

## Test without the real service

Keep your operation plugins and check rule. Use [`ganzir-github-sim`](../ganzir-github-sim/README.md) to script responses on the simulated HTTP network, or [`ganzir-github-push-sim`](../ganzir-github-push-sim/README.md) to script branch state and push outcomes.

## Further reading

- Rustdoc with `cargo doc --open -p ganzir-github`.
- [Design basis](docs/design-basis/README.md).
- [Complete read, wait, and merge application](https://github.com/nathaniel-may/ganzir-plugins/blob/v0.6.0/crates/ganzir-github-tokio/src/merge.md).
