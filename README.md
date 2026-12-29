# ![Azure DevOps CLI and MCP server for Services and Server](docs/assets/azure-devops.svg)

<p align="center">
  <a href="https://github.com/like-a-freedom/rusty_azure_devops/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/like-a-freedom/rusty_azure_devops?label=release&amp;logo=github&amp;color=2563eb"></a>
  <a href="https://github.com/like-a-freedom/rusty_azure_devops/actions/workflows/ci.yml"><img alt="Build and release" src="https://github.com/like-a-freedom/rusty_azure_devops/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://codecov.io/gh/like-a-freedom/rusty_azure_devops"><img alt="Codecov coverage on main" src="https://codecov.io/gh/like-a-freedom/rusty_azure_devops/branch/main/graph/badge.svg"></a>
  <a href="Cargo.toml"><img alt="Rust 1.100 or newer" src="https://img.shields.io/badge/Rust-1.100%2B-b45309?logo=rust"></a>
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-0f766e"></a>
</p>

<p align="center">
  <a href="#quickstart">Quickstart</a> ·
  <a href="#mcp">MCP setup</a> ·
  <a href="#examples">Examples</a> ·
  <a href="#tools">51 tools</a> ·
  <a href="#configuration">Configuration</a> ·
  <a href="#development">Development</a>
</p>

Find WorkItems, review pull requests and update dashboards in Azure DevOps Services or Server.
Run `ado-cli` in your terminal or connect your AI assistant to `ado-mcp` over stdio.
Both use the same operations.

## Quickstart

[Download the latest release](https://github.com/like-a-freedom/rusty_azure_devops/releases) for your platform.
Verify the matching `.sha256` files. Rename the binaries to `ado-cli` and `ado-mcp`,
keep `.exe` on Windows, and put them on your PATH.

```sh
ado-cli login
ado-cli status --include-projects
```

Enter your organization or collection URL and a personal access token (PAT).
Login hides the token as you type.

<details>
<summary>Build both binaries from source</summary>

From the repository root, use Rust 1.100 or later.

```sh
cargo build --locked --release -p rusty_azure_devops
```

The binaries are in `target/release/`.

</details>

## MCP

Set your host's stdio command to `ado-mcp`. Run it under the account you used
for `ado-cli login`, or pass credentials through the host environment.
The server sends logs to stderr.

<details>
<summary>VS Code configuration</summary>

Add this server to `.vscode/mcp.json` after login.

```json
{
  "servers": {
    "ado-mcp": {
      "type": "stdio",
      "command": "ado-mcp"
    }
  }
}
```

For environment-based login, use the [VS Code example](.vscode/mcp.json.example).

</details>

<details>
<summary>Docker and Compose</summary>

Export `ADO_TOKEN` and `ADO_BASE_URL` in the launching environment.
The image includes only `ado-mcp`. Choose one command per session.

```sh
docker run --rm -i -e ADO_TOKEN -e ADO_BASE_URL ghcr.io/like-a-freedom/rusty-azure-devops:latest
docker compose run --rm -T ado-mcp
```

Keep the terminal disabled so Docker preserves stdout and stderr separately.
For a private CA, mount the certificate read-only and set `ADO_CA_CERT`
to its path inside the container.

</details>

<details>
<summary>Load a guide in your MCP host or terminal</summary>

Call `skills/list` to get the manifest. Use `resources/read` to open
`skill://azure-devops/SKILL.md`, then read the reference for your task.
If the host lacks the Skills extension, find the guide through `resources/list`.

Use `tools/list` to inspect argument schemas and effect annotations.
The [stdio audit](docs/mcp-conformance.md) lists the protocol versions tested.

The CLI embeds separate guides that work offline without Azure credentials.

```sh
ado-cli skills list
ado-cli skills get core
ado-cli skills get core --ref references/commands.md
ado-cli skills get on-prem --ref references/limitations.md
ado-cli skills path
```

</details>

## Examples

Replace `123` with a WorkItem ID you can read. Add `--json` for scripts.

```sh
ado-cli list-projects --limit 10
ado-cli get-work-item 123 --comments --description --json
```

<details>
<summary>Run WIQL or open a saved query</summary>

The project is optional for `search`. Supply it before `--wiql`.
Use `get-query-results` for a saved query.

```sh
ado-cli search Demo --wiql "SELECT [System.Id] FROM WorkItems WHERE [System.State] = 'Active'" --details
ado-cli get-query-results --url 'https://dev.azure.com/yourorg/Demo/_queries/query/00000000-0000-0000-0000-000000000001'
```

</details>

<details>
<summary>Find dashboards, branches and pull requests</summary>

Use a short branch prefix such as `release/`. Read a dashboard before editing its widgets.

```sh
ado-cli list-dashboards --project Demo --name-contains release --json
ado-cli list-branches --project Demo --repository "Web App" --prefix release/ --json
ado-cli get-pull-request --project Demo --repository "Web App" --pull-request-id 42 --json
```

</details>

<details>
<summary>Create a WorkItem, post a comment or change a link</summary>

These commands change data. Read the target first. Verify its project and revision.
Replace each ID with the intended target.

```sh
ado-cli create-work-item --project Demo --type Task --title "Fix CI"
ado-cli add-comment 123 'Build passed'
ado-cli manage-link add 100 101 --link-type System.LinkTypes.Related
ado-cli manage-link remove 100 101 --link-type System.LinkTypes.Related
```

For `Hyperlink`, supply the full URL. An ambiguous target stops removal.

If a comment fails after creation, keep the returned WorkItem ID. Check the
discussion and, on Server, `System.History` before posting any missing comment.
If a write has an unknown outcome, read the target or search before retrying.

</details>

<details>
<summary>Update tags and custom fields</summary>

Separate tags in `System.Tags` with a semicolon.

```json
{"op":"add","path":"/fields/System.Tags","value":"urgent;ops"}
```

Use each custom field's reference name.

```json
{"op":"add","path":"/fields/Custom.EstimationExpectedDate","value":"2026-03-01"}
```

To append a tag without overwriting, read `System.Tags` with `get_work_item`,
then send the combined value in `update_work_item`.

</details>

## Tools

Each of the 51 MCP tools has a matching CLI command. Login, logout and the local
skill catalog are CLI-only. See the [JSON schemas](docs/schemas/) for exact payloads.

<details>
<summary><strong>WorkItems, projects, queries and comments</strong> · 10</summary>

| MCP tool | CLI command | Purpose |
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

</details>

<details>
<summary><strong>Teams, dashboards and widgets</strong> · 11</summary>

| MCP tool | CLI command | Purpose |
|---|---|---|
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

</details>

<details>
<summary><strong>Repositories, branches and pull request lifecycle</strong> · 8</summary>

| MCP tool | CLI command | Purpose |
|---|---|---|
| `list_repositories` | `ado-cli list-repositories` | List Git repositories in a project, with scoped opaque cursors |
| `list_branches` | `ado-cli list-branches` | List branches under `refs/heads/` in one repository, filtered by prefix |
| `list_pull_requests` | `ado-cli list-pull-requests` | Search pull requests (active by default) by repository, status, creator, reviewer, source and target |
| `get_pull_request` | `ado-cli get-pull-request` | Read one pull request with full description, commits, merge status and reviewers |
| `create_pull_request` | `ado-cli create-pull-request` | Create a pull request between two existing branches, once, with a reported write outcome |
| `update_pull_request` | `ado-cli update-pull-request` | Edit the title, description or target of an active pull request, sending only supplied fields |
| `abandon_pull_request` | `ado-cli abandon-pull-request` | Abandon an active pull request (kept, not deleted); requires confirmation |
| `reactivate_pull_request` | `ado-cli reactivate-pull-request` | Return an abandoned pull request to active with the same ID |

</details>

<details>
<summary><strong>Review threads, comments, commits and diffs</strong> · 11</summary>

| MCP tool | CLI command | Purpose |
|---|---|---|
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

</details>

<details>
<summary><strong>Reviewers, votes and WorkItem links</strong> · 7</summary>

| MCP tool | CLI command | Purpose |
|---|---|---|
| `list_pull_request_reviewers` | `ado-cli list-pull-request-reviewers` | List assigned reviewers, required flags, votes and group attribution |
| `add_pull_request_reviewer` | `ado-cli add-pull-request-reviewer` | Assign an optional or required reviewer GUID without overwriting existing votes |
| `remove_pull_request_reviewer` | `ado-cli remove-pull-request-reviewer` | Remove an optional reviewer assignment after confirmation |
| `vote_pull_request` | `ado-cli vote-pull-request` | Cast or reset the authenticated caller's reviewer vote after head verification |
| `list_pull_request_work_items` | `ado-cli list-pull-request-work-items` | List WorkItems associated with a pull request |
| `link_pull_request_work_item` | `ado-cli link-pull-request-work-item` | Link a same-project WorkItem to a pull request with `/rev` protection |
| `unlink_pull_request_work_item` | `ado-cli unlink-pull-request-work-item` | Remove an explicit pull request artifact link from a WorkItem after confirmation |

</details>

<details>
<summary><strong>Checks, drafts, auto-complete and merge</strong> · 4</summary>

| MCP tool | CLI command | Purpose |
|---|---|---|
| `get_pull_request_checks` | `ado-cli get-pull-request-checks` | Evaluate merge readiness, policies, statuses and live head stability |
| `set_pull_request_draft` | `ado-cli set-pull-request-draft` | Publish a draft pull request or convert an active pull request back to draft |
| `set_pull_request_auto_complete` | `ado-cli set-pull-request-auto-complete` | Enable or disable auto-complete for the authenticated user and verify on readback |
| `complete_pull_request` | `ado-cli complete-pull-request` | Complete a verified published active pull request without polling or branch deletion |

</details>

<details>
<summary>Read results and recover from errors</summary>

WorkItem, project, query and comment tools return their result object directly.
Dashboard and pull request tools return `ok` and `data` on success.
MCP execution errors set `isError`. Read `reason`, `detail` and `hint` in
`structuredContent`. The text contains the same JSON. A failed follow-up
comment includes `work_item_id`. Check `write_outcome` when supplied.

Check the CLI exit code before reading stdout. Usage errors exit 2.
Confirmation requests can exit 3. Other failures exit 1. Login, skill,
dashboard and pull request commands support structured errors on stderr.
WorkItem failures can print plain text even with `--json`.

If a pull request creation loses its response, check the active source and
target branch pair before retrying.

</details>

## Configuration

Use `https://dev.azure.com/yourorg` for Services. For Server, include the collection,
as in `https://tfs.example.com/tfs/DefaultCollection`. Grant only the PAT scopes and
project permissions you need. See the [security policy](SECURITY.md).

<details>
<summary>Credentials, configuration files and unattended login</summary>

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

Use `ado-cli logout` to remove the user configuration. Revoke the PAT in
Azure DevOps if you no longer need it.

</details>

<details>
<summary>Environment variables, URLs and private certificates</summary>

| Variable | Required | Purpose |
|---|---|---|
| `ADO_TOKEN` | yes | Azure DevOps Personal Access Token |
| `ADO_BASE_URL` | yes | Base URL (see examples below) |
| `ADO_ORGANIZATION` | no | Organization name (cloud only, ignored for on-prem) |
| `ADO_API_VERSION` | no | REST API version override |
| `ADO_DEFAULT_PROJECT` | no | Default project when not specified in calls |
| `ADO_CA_CERT` | no | Path to custom CA certificate (PEM or DER) for on-prem / self-signed servers |
| `ADO_CLI_SKILLS_DIR` | no | Replaces the bundled agent skills with a directory of your own |

Example values for `ADO_BASE_URL`

| Environment | URL |
|---|---|
| Azure DevOps Services (cloud) | `https://dev.azure.com/yourorg` |
| Azure DevOps Services (legacy URL) | `https://yourorg.visualstudio.com` |
| On-prem TFS / Azure DevOps Server | `https://tfs.example.com/tfs/DefaultCollection` |

Use HTTPS for remote endpoints. A Services URL can contain the organization
or use `https://dev.azure.com` with `ADO_ORGANIZATION`. A matching organization
in the URL takes precedence. Include the collection path for Server.
A custom CA applies to the clients in this process only.

</details>

<details>
<summary>Dashboard and Git permissions, API versions and limits</summary>

[Dashboards](docs/dashboard-crud-design.md) need Team Dashboard read
(`vso.dashboards`) or manage (`vso.dashboards_manage`) access. On one Server
2020 deployment, a missing scope returned an empty 401 even when WorkItem reads succeeded.

[Pull requests](docs/pull-requests-design.md) use one project and repository.
Discovery requires Code read access. Writes require the corresponding repository permissions.
Reuse a cursor only with the same operation, profile, scope and filter.

Dashboard and Git profiles default to `7.1` on Services and `6.0` on Server.
Both also support `7.0`. Check compatibility on your deployment.

Git limits each request to 10 seconds within a 30-second budget.
The decoded response limit is 8 MiB. A read may retry once. The client sends each write once.

</details>

## Development

[Contributing](CONTRIBUTING.md) · [Glossary](CONTEXT.md) · [Specification](docs/SPEC.md) · [Architecture decisions](docs/adr/README.md)

<details>
<summary>Run the tests and measure line coverage</summary>

The workspace tests use local fixtures. They need no Azure credentials.

```sh
cargo test --workspace --locked
cargo llvm-cov --workspace --all-features --locked --summary-only
```

The [CI workflow](https://github.com/like-a-freedom/rusty_azure_devops/actions) uploads Linux coverage to
[Codecov](https://codecov.io/gh/like-a-freedom/rusty_azure_devops). Platform and toolchain differences can affect the result.

</details>

[Release guide](docs/RELEASE.md) · [Changelog](CHANGELOG.md) · [MIT license](LICENSE)

This project is not affiliated with Microsoft or Azure DevOps.
