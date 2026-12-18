# Live GitHub plugin checks

Run this command from the repository root on the maintainer's machine before
tagging the plugins and redeploying. Use the private `scratchpad` repository
with the GitHub App installed and an existing commit on its default branch.

```sh
cargo run -p plugins-live-check -- \
  --app-id 123456 \
  --private-key "$GITHUB_APP_PEM" \
  --repo nathaniel-may/scratchpad
```

Replace `123456` with the App ID and set `GITHUB_APP_PEM` to the path of the
App's PEM file. The program requires Git 2.34 or later on `PATH`. It checks the repository's
name and privacy on GitHub before writing. It prints the destination and App ID
before any write.

The App needs no Statuses write. To post the commit statuses that
`post-status-twice` and `wait-for-checks` need, set `LIVE_CHECK_STATUS_TOKEN`
to a token that may post statuses on the scratch repository, such as
`LIVE_CHECK_STATUS_TOKEN=$(gh auth token)`. The program never prints it.
Without it, those two checks are `SKIP`.

Run `cargo run -p plugins-live-check -- --list` for the exact check names and
token grants. Use repeatable `--only NAME` to select checks. For example, add
`--only read-checks --only checks-without-contents` to the command above. Each
selected scenario makes fresh fixtures, runs its required setup checks, and
cleans up at the end.

## What the checks cover

| Check names | Plugin operation or observation |
| --- | --- |
| `token-github-*` | Fresh installation token for each declared operation permission set. A workflow decision gets a separate line when it selects a distinct permission set. |
| `token-app-metadata` | Fresh repository-scoped Metadata grant, also used by the App plugin's installation probe. |
| `token-fixture-*` | Fresh grants for the setup commands that fetch git data and manage labels. |
| `push` | `PushBundle` on a complete local bundle rooted in the default branch's tip. |
| `open` | `OpenPullRequest` with Pull requests write and Contents read. |
| `read`, `list`, `list-files`, `list-commits` | `ReadPullRequest`, `ListPullRequests`, `ListFiles`, `ListCommits`. |
| `edit`, `change-base`, `draft`, `ready` | `EditPullRequest` with a title and body, `ChangeBase`, `ConvertToDraft`, `MarkReady`. |
| `comment`, `review-comment`, `approve`, `request-changes` | `Comment`, `SubmitCommentReview` with an inline comment, `ApprovePullRequest`, `RequestChanges`. Approve and request changes check the plugin's self-review refusal after reading the author from GitHub. |
| `list-comments`, `list-reviews`, `list-review-comments` | `ListComments`, `ListReviews`, `ListReviewComments` with the comments created above. |
| `request-reviewer`, `remove-reviewer`, `add-assignee`, `remove-assignee` | `RequestReviewers`, `RemoveReviewerRequests`, `AddAssignees`, `RemoveAssignees`, using the installation owner. GitHub may notify the owner. |
| `add-label`, `remove-label` | `AddLabels`, `RemoveLabel` using a label created for this run. |
| `update-branch` | `UpdateBranch` after switching to an advanced base. |
| `post-status-twice`, `read-checks`, `checks-without-contents`, `wait-for-checks` | Post the same status context twice with `LIVE_CHECK_STATUS_TOKEN` and count matches on the head. Run `ReadChecks` at its declared grant and compare it with the same HTTP steps without Contents. Run `WaitForChecks` on the pinned head. |
| `close`, `reopen`, `enable-auto-merge`, `disable-auto-merge`, `merge` | `ClosePullRequest`, `ReopenPullRequest`, `EnableAutoMerge`, `DisableAutoMerge`, `MergePullRequest`. Auto-merge uses its own pull request and can return `SKIP` if disabled or the head is immediately mergeable. |
| `push-workflow-refuse`, `push-workflow-no-permission`, `push-workflow-allow` | `PushBundle` must refuse a workflow change under `Refuse`. A direct Git push using Contents write probes GitHub's enforcement. `PushBundle` with `Allow` uses Workflows write. |
| `merge-workflow-refuse`, `merge-workflow-no-permission`, `merge-workflow-allow` | `MergePullRequest` must refuse a workflow change under `Refuse`. The direct REST merge without Workflows write reports `PASS` for a merge or a refusal and prints GitHub’s answer on refusal. `Allow` uses the same permission set as `Refuse`. |
| `update-branch-with-workflow` | `UpdateBranch` brings a workflow change from the base and reports whether GitHub accepts it without Workflows write. |

Every merge targets a disposable branch. Workflow files use only manual
dispatch. At the end the program closes open fixture pull requests and removes
run branches and labels. GitHub retains the pull request history and commit
statuses. If the program is interrupted, use the `gh-live-check-` names
and the printed cleanup details to find leftovers in the scratch repository.

Paste back the repository and App ID line, every `PASS`, `FAIL` and `SKIP`
line, and the `Summary` line. A failure yields a nonzero exit status. All token
checks must pass before redeployment.

The direct REST reads reject a response with a repeated JSON object key, including in nested fields.
