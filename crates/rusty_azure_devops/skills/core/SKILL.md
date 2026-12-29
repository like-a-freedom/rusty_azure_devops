---
name: core
description: "Use ado-cli to work with Azure DevOps work items, saved queries, dashboards, widgets, and Git repositories, branches, pull request search, inspection and creation."
---

# Azure DevOps CLI

1. Run `ado-cli status --json` if you need to check the connection or find the default project.
2. Run `ado-cli <command> --help` for flags. Add `--json` when parsing results.
3. Before an authorized write, read the target and use its current revision where supported. Read it again afterward to verify the change. If a write has an unknown outcome, check what persisted before retrying. For a create, search for the new WorkItem first.

| Need | Start here |
|---|---|
| Find work items | `ado-cli search --help` |
| Read or update a work item | `ado-cli get-work-item <ID> --json` |
| Run a saved query | `ado-cli get-query-results --help` |
| Find dashboards | `ado-cli list-dashboards --project <PROJECT> --json` |
| Find Git repositories or branches | `ado-cli list-repositories --project <PROJECT> --json` |
| Create a pull request | `ado-cli create-pull-request --project <PROJECT> --repository <REPOSITORY> --source <BRANCH> --target <BRANCH> --title <TITLE>` |
| Edit a pull request | `ado-cli update-pull-request --project <PROJECT> --repository <REPOSITORY> --pull-request-id <ID> --title <TITLE>` |
| Abandon or reactivate a pull request | `ado-cli abandon-pull-request --project <PROJECT> --repository <REPOSITORY> --pull-request-id <ID> --confirm` |
| Read or start review threads | `ado-cli list-pull-request-threads --project <PROJECT> --repository <REPOSITORY> --pull-request-id <ID> --json` |
| Reply to or moderate review comments | `ado-cli reply-pull-request-comment --project <PROJECT> --repository <REPOSITORY> --pull-request-id <ID> --thread-id <THREAD> --parent-comment-id <COMMENT> --content <TEXT>` |
| Resolve or reopen a thread | `ado-cli update-pull-request-thread --project <PROJECT> --repository <REPOSITORY> --pull-request-id <ID> --thread-id <THREAD> --status fixed` |
| Inspect pull request revisions | `ado-cli list-pull-request-iterations --project <PROJECT> --repository <REPOSITORY> --pull-request-id <ID> --json` |
| Manage reviewers, vote, or link WorkItems | `ado-cli list-pull-request-reviewers --project <PROJECT> --repository <REPOSITORY> --pull-request-id <ID> --json` |
| Check readiness, publish draft, or complete a PR | `ado-cli get-pull-request-checks --project <PROJECT> --repository <REPOSITORY> --pull-request-id <ID> --json` |

Load only the reference you need with `ado-cli skills get core --ref references/<file>.md`.

| Reference | When to load it |
|---|---|
| `commands.md` | Command map, JSON results, exit codes, or authentication |
| `dashboards.md` | Dashboard scope, widget settings, writes, or recovery |
| `pull-requests.md` | Pull request discovery, authoring, threads, diffs, reviewers, voting, WorkItem links, readiness checks, drafts, auto-complete, completion, write recovery, and paging |
| `fields.md` | Field names or description round-trips |
| `wiql.md` | WIQL syntax and examples |

For Azure DevOps Server or TFS, run `ado-cli skills get on-prem`.
