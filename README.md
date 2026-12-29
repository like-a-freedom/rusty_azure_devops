# Azure DevOps MCP Server & CLI

[![CI](https://github.com/like-a-freedom/rusty_azure_devops/actions/workflows/ci.yml/badge.svg)](https://github.com/like-a-freedom/rusty_azure_devops/actions)
[![Release](https://img.shields.io/github/v/release/like-a-freedom/rusty_azure_devops?label=release)](https://github.com/like-a-freedom/rusty_azure_devops/releases)
![Rust](https://img.shields.io/badge/rust-stable-orange.svg)

Use `ado-cli` in a terminal or run `ado-mcp` as a stdio server. Both use the
same operations for Azure DevOps Services and Server. They cover WorkItems,
projects, queries, comments, dashboards, widgets and Azure Repos pull requests.

## Get started

Download the binaries and their SHA-256 files from
[Releases](https://github.com/like-a-freedom/rusty_azure_devops/releases).
Verify each checksum. Put the executables on your PATH. To build both from
a checkout with Rust 1.100 or later, run the following command.

```sh
cargo build --locked --release -p rusty_azure_devops
```

The local binaries are in `target/release/`. Sign in with an Azure DevOps
personal access token (PAT). Login hides the token as you type.

```sh
ado-cli login
ado-cli status --include-projects
ado-cli list-projects --limit 10
ado-cli get-work-item 123 --comments --description --json
```

Replace `123` with an ID you can read. Use `ado-cli logout` to remove the
user configuration. Revoke the PAT in Azure DevOps if you no longer need it.

## Connect an MCP host

Configure the host to launch `ado-mcp` with stdin and stdout connected.
The server writes logs to stderr. See the [VS Code example](.vscode/mcp.json.example).
Use the same account as the CLI or pass the configuration in the host environment.

For Docker, export `ADO_TOKEN` and `ADO_BASE_URL` in the launching environment.
The image includes only the MCP server. Run one of these commands per session.

```sh
docker run --rm -i -e ADO_TOKEN -e ADO_BASE_URL ghcr.io/like-a-freedom/rusty-azure-devops:latest
docker compose run --rm -T ado-mcp
```

Keep the terminal disabled so Docker preserves stdout and stderr separately.
For a private CA, mount the certificate read-only and set `ADO_CA_CERT`
to its path inside the container.

## Configuration

`ado-cli login` writes `~/.config/rusty_azure_devops/config.yaml`.
On Unix the file mode is `0600`. For unattended login use a secret on stdin.
Use `--force` only to replace an existing configuration intentionally.

```sh
printf '%s' "$ADO_TOKEN" | ado-cli login --base-url "$ADO_BASE_URL" --token-stdin --json
```

CLI flags take precedence over environment variables. The first available
[configuration file](config.example.yaml) supplies remaining values. Both
binaries check their executable directory before the user directory.
A file beside the executable can mask changes made by `login`. If a file
exists but cannot be read or parsed, fix it before retrying. The loader
stops there to avoid selecting another account.

| Variable | Required | Default | Description |
|---|---|---|---|
| `ADO_TOKEN` | **yes** | — | Azure DevOps Personal Access Token |
| `ADO_BASE_URL` | **yes** | — | Base URL (see examples below) |
| `ADO_ORGANIZATION` | no | — | Organization name (cloud only, ignored for on-prem) |
| `ADO_API_VERSION` | no | — | REST API version override |
| `ADO_DEFAULT_PROJECT` | no | — | Default project when not specified in calls |
| `ADO_CA_CERT` | no | — | Path to custom CA certificate (PEM or DER) for on-prem / self-signed servers |
| `ADO_CLI_SKILLS_DIR` | no | — | Replaces the bundled agent skills with a directory of your own |

### `ADO_BASE_URL` examples

| Environment | URL |
|---|---|
| Azure DevOps Services (cloud) | `https://dev.azure.com/yourorg` |
| Azure DevOps Services (legacy URL) | `https://yourorg.visualstudio.com` |
| On-prem TFS / Azure DevOps Server | `https://tfs.example.com/tfs/DefaultCollection` |

Use HTTPS for remote endpoints. A Services URL can contain the organization
or use `https://dev.azure.com` with `ADO_ORGANIZATION`. A matching organization
in the URL takes precedence. Include the collection path for Server.
A custom CA applies to the clients in this process only.

## Agent skills

For MCP, call `skills/list` to read the manifest. Use `resources/read` for
`skill://azure-devops/SKILL.md` and then the reference for the current task.
Hosts without the Skills extension can find the entry through `resources/list`.
Use `tools/list` to inspect live argument schemas and effect annotations.
See the [stdio audit](docs/mcp-conformance.md) for protocol coverage.

The CLI embeds separate guides. They work offline without Azure credentials.

```sh
ado-cli skills list
ado-cli skills get core
ado-cli skills get core --ref references/commands.md
ado-cli skills get on-prem --ref references/limitations.md
ado-cli skills path
```

## Use the CLI

Pass `--json` for machine-readable results. `search` takes an optional
positional project. Use `get-query-results` for a saved query.

```sh
ado-cli search Demo --wiql "SELECT [System.Id] FROM WorkItems WHERE [System.State] = 'Active'" --details
ado-cli get-query-results --url 'https://dev.azure.com/yourorg/Demo/_queries/query/00000000-0000-0000-0000-000000000001'
ado-cli list-dashboards --project Demo --name-contains release --json
ado-cli list-branches --project Demo --repository "Web App" --prefix release/ --json
ado-cli get-pull-request --project Demo --repository "Web App" --pull-request-id 42 --json
```

### Write safely

Read the target first. Check the project and revision. The following commands
change data. Replace the sample IDs with your own.

```sh
ado-cli create-work-item --project Demo --type Task --title "Fix CI"
ado-cli add-comment 123 'Build passed'
ado-cli manage-link add 100 101 --link-type System.LinkTypes.Related
ado-cli manage-link remove 100 101 --link-type System.LinkTypes.Related
```

For `Hyperlink` supply the full URL. An ambiguous target stops removal.
If a comment fails after creation, keep the returned WorkItem ID. Check the
discussion and, on Server, `System.History` before posting any missing comment.
If a write has an unknown outcome, read the target or search before retrying.

## Tags and custom fields

Tags are semicolon-separated strings in `System.Tags`:

```json
{"op":"add","path":"/fields/System.Tags","value":"urgent;ops"}
```

Custom fields use their reference name:

```json
{"op":"add","path":"/fields/Custom.EstimationExpectedDate","value":"2026-03-01"}
```

To append a tag without overwriting, read `System.Tags` with `get_work_item`,
then send the combined value in `update_work_item`.

## Permissions and limits

- Request only the PAT scopes and project permissions you need. See the
  [security policy](SECURITY.md).
- [Dashboards](docs/dashboard-crud-design.md) need Team Dashboard read
  (`vso.dashboards`) or manage (`vso.dashboards_manage`) access. A Server
  2020 deployment returned an empty 401 for a missing scope even when
  WorkItem reads succeeded. Read the dashboard before changing widgets.
- [Pull requests](docs/pull-requests-design.md) use one project and repository.
  Discovery requires Code read access. Writes require the corresponding
  repository permissions. Use a short branch prefix such as `release/`.
  If creation loses its response, check the active source and target pair.
  Cursors apply only to the same operation, profile, scope and filter.
- Dashboard and Git profiles default to `7.1` on Services and `6.0` on Server.
  Both also support `7.0`. For Git the request deadline is 10 seconds within
  a 30-second budget. The decoded response limit is 8 MiB. A read may retry
  once. A write is sent once. Check compatibility on your deployment.

## Results and errors

WorkItem, project, query and comment tools return their result object directly.
Dashboard and pull request tools return `ok` and `data` on success.
MCP execution errors set `isError`. Read `reason`, `detail` and `hint` in
`structuredContent`. The text contains the same JSON. A failed follow-up
comment includes `work_item_id`. Check `write_outcome` when supplied.

Check the CLI exit code before reading stdout. Usage errors exit 2.
Confirmation requests can exit 3. Other failures exit 1. Login, skill,
dashboard and pull request commands support structured errors on stderr.
WorkItem failures can print plain text even with `--json`.

## Tools

The server publishes 51 tools. Login, logout and the local skill catalog
are CLI-only commands. See the [schemas](docs/schemas/) for exact payloads.

| Tool | CLI command | Description |
|---|---|---|
| `get_status` | `ado-cli status` | Server health, config summary |
| `list_projects` | `ado-cli list-projects` | List projects with pagination |
| `create_work_item` | `ado-cli create-work-item` | Create work item with fields, relations, comments |
| `get_work_item` | `ado-cli get-work-item` | Retrieve by ID, select fields, include comments |
| `update_work_item` | `ado-cli update-work-item` | JSON Patch update, optimistic concurrency |
| `manage_work_item_link` | `ado-cli manage-link` | Add/remove relations between work items |
| `search_work_items` | `ado-cli search` | WIQL search, optional full records |
| `get_workitem_comments` | `ado-cli comments` | Fetch discussion thread |
| `get_query_results` | `ado-cli get-query-results` | Execute saved WIQL query, pagination |
| `add_comment` | `ado-cli add-comment` | Add a comment to a work item |
| `list_teams` | `ado-cli list-teams` | Teams of a project, for a team dashboard scope |
| `list_dashboards` | `ado-cli list-dashboards` | Find dashboards by project, scope or name |
| `get_dashboard` | `ado-cli get-dashboard` | Dashboard metadata, revisions and a page of the layout |
| `create_dashboard` | `ado-cli create-dashboard` | Create an empty project or team dashboard |
| `update_dashboard` | `ado-cli update-dashboard` | Change name, description or automatic refresh |
| `delete_dashboard` | `ado-cli delete-dashboard` | Delete a dashboard and its widgets |
| `list_dashboard_widget_types` | `ado-cli list-dashboard-widget-types` | Widget catalog: write key, sizes, configuration modes |
| `get_dashboard_widget` | `ado-cli get-dashboard-widget` | One widget, its revision and (on request) its settings |
| `add_dashboard_widget` | `ado-cli add-dashboard-widget` | Add one widget at fixed grid coordinates |
| `update_dashboard_widget` | `ado-cli update-dashboard-widget` | Rename, move, resize or reconfigure one widget |
| `delete_dashboard_widget` | `ado-cli delete-dashboard-widget` | Remove one widget, keep the dashboard |
| `list_repositories` | `ado-cli list-repositories` | List Git repositories in a project, with scoped opaque cursors |
| `list_branches` | `ado-cli list-branches` | List branches under `refs/heads/` in one repository, filtered by prefix |
| `list_pull_requests` | `ado-cli list-pull-requests` | Search pull requests (active by default) by repository, status, creator, reviewer, source and target |
| `get_pull_request` | `ado-cli get-pull-request` | Read one pull request with full description, commits, merge status and reviewers |
| `create_pull_request` | `ado-cli create-pull-request` | Create a pull request between two existing branches, once, with a reported write outcome |
| `update_pull_request` | `ado-cli update-pull-request` | Edit the title, description or target of an active pull request, sending only supplied fields |
| `abandon_pull_request` | `ado-cli abandon-pull-request` | Abandon an active pull request (kept, not deleted); requires confirmation |
| `reactivate_pull_request` | `ado-cli reactivate-pull-request` | Return an abandoned pull request to active with the same ID |
| `list_pull_request_threads` | `ado-cli list-pull-request-threads` | List review threads, hiding deleted content and filtering by status |
| `get_pull_request_thread` | `ado-cli get-pull-request-thread` | Read one thread with its comments, system events and code anchor |
| `create_pull_request_thread` | `ado-cli create-pull-request-thread` | Start a general or revision-anchored inline review thread on an active pull request |
| `reply_pull_request_comment` | `ado-cli reply-pull-request-comment` | Reply to a live text comment in a review thread |
| `update_pull_request_comment` | `ado-cli update-pull-request-comment` | Edit one of your live text review comments |
| `delete_pull_request_comment` | `ado-cli delete-pull-request-comment` | Delete one of your review comments after confirmation |
| `update_pull_request_thread` | `ado-cli update-pull-request-thread` | Resolve, reopen or retag a review thread with a status-only PATCH |
| `list_pull_request_commits` | `ado-cli list-pull-request-commits` | List commits with author, committer, message and subject |
| `list_pull_request_iterations` | `ado-cli list-pull-request-iterations` | List iterations with source, target and common commits |
| `list_pull_request_changes` | `ado-cli list-pull-request-changes` | List iteration changes with tracking IDs, paths and object IDs |
| `get_pull_request_diff` | `ado-cli get-pull-request-diff` | Render a bounded UTF-8 unified diff (or omission reason) for one tracked change |
| `list_pull_request_reviewers` | `ado-cli list-pull-request-reviewers` | List assigned reviewers, required flags, votes and group attribution |
| `add_pull_request_reviewer` | `ado-cli add-pull-request-reviewer` | Assign an optional or required reviewer GUID without overwriting existing votes |
| `remove_pull_request_reviewer` | `ado-cli remove-pull-request-reviewer` | Remove an optional reviewer assignment after confirmation |
| `vote_pull_request` | `ado-cli vote-pull-request` | Cast or reset the authenticated caller's reviewer vote after head verification |
| `list_pull_request_work_items` | `ado-cli list-pull-request-work-items` | List WorkItems associated with a pull request |
| `link_pull_request_work_item` | `ado-cli link-pull-request-work-item` | Link a same-project WorkItem to a pull request with `/rev` protection |
| `unlink_pull_request_work_item` | `ado-cli unlink-pull-request-work-item` | Remove an explicit pull request artifact link from a WorkItem after confirmation |
| `get_pull_request_checks` | `ado-cli get-pull-request-checks` | Evaluate merge readiness, policies, statuses and live head stability |
| `set_pull_request_draft` | `ado-cli set-pull-request-draft` | Publish a draft pull request or convert an active pull request back to draft |
| `set_pull_request_auto_complete` | `ado-cli set-pull-request-auto-complete` | Enable or disable auto-complete for the authenticated user and verify on readback |
| `complete_pull_request` | `ado-cli complete-pull-request` | Complete a verified published active pull request without polling or branch deletion |

## Development

Start with [Contributing](CONTRIBUTING.md), the [glossary](CONTEXT.md)
and the [specification](docs/SPEC.md). See the [architecture decisions](docs/adr/README.md),
[release guide](docs/RELEASE.md) and [changelog](CHANGELOG.md).

## License

Licensed under the [MIT License](LICENSE).

This project is not affiliated with Microsoft or Azure DevOps.
