# ganzir-github-pull-requests

Supplies typed pull request operations and the check-wait plugin. Part of the [`ganzir-github`](../ganzir-github/README.md) family.

`MergePullRequest` uses Contents write, Pull requests read, and Metadata read
for either workflow choice. The plugin checks for workflow changes before
sending a merge under `WorkflowChanges::Refuse`. GitHub can merge workflow
changes with the same permission set under `WorkflowChanges::Allow`.
