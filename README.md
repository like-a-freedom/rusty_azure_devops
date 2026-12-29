# Azure DevOps MCP Server & CLI

[![CI](https://github.com/like-a-freedom/rusty_azure_devops/actions/workflows/ci.yml/badge.svg)](https://github.com/like-a-freedom/rusty_azure_devops/actions)
[![Release](https://img.shields.io/github/v/release/like-a-freedom/rusty_azure_devops?label=release)](https://github.com/like-a-freedom/rusty_azure_devops/releases)
![Rust](https://img.shields.io/badge/rust-stable-orange.svg)

Rust-based Azure DevOps client that runs as an **MCP server** (for VS Code
Copilot, Claude, and other MCP clients) or as a **standalone CLI**. Both
interfaces call the same operations, so the behaviour they expose cannot
diverge.

---

## What's inside

| Crate | Purpose |
|---|---|
| `azure_devops_client` | Work Item SDK client, resilient fallback, dashboard REST adapter, test doubles |
| `rusty_azure_devops` | MCP server, CLI binary, tool definitions, shared service layer |

Two binaries ship from `rusty_azure_devops`:

| Binary | Role | Transport |
|---|---|---|
| `ado-mcp` | MCP server for AI clients | stdio (RMCP protocol) |
| `ado-cli` | Command-line tool for humans and agents | terminal |

---

## Tools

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

The dashboard tools share one result envelope: `{"ok":true,"data":…}` on
success and `{"ok":false,"reason","detail","hint","write_outcome"?,
"retry_after_seconds"?}` on refusal. In MCP a refusal is a tool result with
`isError:true`; in the CLI it is the stderr payload of the same shape.

Dashboard endpoints need a PAT with **Dashboard (read)** and **Dashboard
(manage)** — `vso.dashboards` and `vso.dashboards_manage`. On the tested
Server 2020 profile, missing dashboard permissions returned `401` with an empty
body while Work Item reads still succeeded; other server profiles may report
authorization failures differently.

Pull request discovery, inspection, creation, editing, lifecycle and discussion tools share the same result envelope as the
dashboard tools. Creation checks both branches and the active branch pair before one
POST; a lost response is reported as `write_outcome: unknown`, so search by branch
pair instead of repeating the create. They are scoped to one project and repository, resolve names
to canonical GUIDs before scoped requests, return full branch refs and 40-char
object IDs, and bind each paging cursor to the operation, API profile, scope
and filter. `list-branches --prefix release/` selects branch names by prefix;
`refs/heads/...` is not accepted as a prefix. Use Code (Read) for these reads.

The pull request client defaults to Services API `7.1` and Server `6.0`, accepts
`ADO_API_VERSION` values `6.0`, `7.0` or `7.1`, and uses 10-second request
deadlines inside a 30-second operation budget with an 8 MiB decoded response
limit. A read may be replayed once; writes are dispatched once. These routes are
covered by loopback HTTP fixtures; live-server acceptance across releases is not
yet claimed. See [docs/pull-requests-design.md](docs/pull-requests-design.md),
[ADR-0019](docs/adr/0019-pull-request-boundary.md), and
`ado-cli skills get core --ref references/pull-requests.md`.

---

## Agent skills

For MCP hosts, `skills/list` returns a manifest with no file bodies. Read
`skill://azure-devops/SKILL.md` via `resources/read`, then read only the
linked reference for the current task. Hosts without the Skills extension
can discover the same entry point through `resources/list`. The MCP guide
uses tool names and is independent of the CLI catalog.

The CLI ships usage guides for AI agents, embedded in the binary so they
always match the installed version:

```sh
ado-cli skills list            # available skills
ado-cli skills get core        # print a skill
ado-cli skills get core --ref references/commands.md # load one reference
ado-cli skills path            # where the catalog came from
```

No token, no network, no install step. The `core` skill covers the workflow
and the command surface; the `on-prem` skill covers Azure DevOps Server (TFS)
quirks. Run `ado-cli skills --help` for the full surface.

---

## Configuration

### First run

```sh
ado-cli login
# prompts for base URL + PAT (hidden input), validates, saves to
# ~/.config/rusty_azure_devops/config.yaml (mode 0600).
ado-cli status --include-projects
```

### For AI agents (non-interactive)

```sh
echo "$ADO_TOKEN" | ado-cli login --base-url URL --token-stdin --force --json
```

Prefer `ADO_TOKEN` or `--token-stdin` over `--token`: an argument is visible
in `ps` and in shell history.

Exit codes are `0` for success, `2` for a usage error, `3` when `--force` is
needed, and `1` for everything else. Runtime errors print JSON on stderr as
`{"ok":false,"reason","detail","hint"}` with a stable `reason`
(`missing_value`, `confirmation_required`, `validation_failed`,
`not_logged_in`, `io_error`, `skill_not_found`, `reference_not_found`) and a
copy-pasteable `hint`. Stdout stays empty on failure.

### Priority chain

Settings resolve in this order, highest wins:

1. **CLI flags** (`--token`, `--base-url`)
2. **Environment variables**
3. **`config.yaml`** (written by `ado-cli login`; next to the binary, or `~/.config/rusty_azure_devops/config.yaml`)
4. **Defaults** — none for required fields, the server exits with an error instead

### Config reference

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

For cloud, the organization may be present in `ADO_BASE_URL` and repeated in
`ADO_ORGANIZATION`; the dashboard client recognizes the matching path segment
and does not append it twice. A legacy `https://yourorg.visualstudio.com` URL
already identifies the organization in its host. The client also supports a
root `https://dev.azure.com` URL with `ADO_ORGANIZATION` set.

On-prem, include the collection path. Set `ADO_DEFAULT_PROJECT` so a project
segment is never empty, which causes a 404 or 401.

### Custom CA certificates

On-prem servers with self-signed or corporate CA certificates need
`ADO_CA_CERT` pointing at the certificate file (PEM or DER):

```sh
export ADO_CA_CERT="/path/to/corporate-root-ca.cer"
```

Or add it to `config.yaml`:

```yaml
ado_ca_cert: "/path/to/corporate-root-ca.cer"
```

The certificate is loaded into the Azure SDK and the on-prem fallback HTTP
clients for this process. The process-wide `SSL_CERT_FILE` environment
variable is left alone.

### YAML config file

The binary looks for `config.yaml` in two locations, first found wins:

1. **Next to the binary**, in the same directory as `ado-mcp` / `ado-cli`
2. **`~/.config/rusty_azure_devops/config.yaml`**, written by `ado-cli login`. Do not hand-edit secrets here.

**Cloud (Azure DevOps Services):**

```yaml
ado_token: "your_pat"
ado_base_url: "https://dev.azure.com/yourorg"
ado_organization: "yourorg"          # optional; matching URL segment is not duplicated
ado_default_project: "Demo"
```

**On-prem (TFS / Azure DevOps Server):**

```yaml
ado_token: "your_pat"
ado_base_url: "https://tfs.example.com/tfs/DefaultCollection"
ado_default_project: "MyProject"
# ado_organization is not needed — the collection path is already in ado_base_url
```

A ready-to-copy example: [`config.example.yaml`](config.example.yaml).

---

## Quickstart

### Prerequisites

- Rust (stable) and Cargo
- Optionally, Docker

### Install from source

```sh
git clone https://github.com/like-a-freedom/rusty_azure_devops.git
cd rusty_azure_devops
cargo install --path crates/rusty_azure_devops
```

This builds `ado-mcp` and `ado-cli` into `~/.cargo/bin/`. Verify:

```sh
ado-mcp --help
ado-cli status --include-projects
```

### Run with Cargo (development)

```sh
export ADO_TOKEN="your_pat"
export ADO_BASE_URL="https://dev.azure.com/yourorg"

# MCP server (for AI clients)
cargo run --bin ado-mcp

# CLI
cargo run --bin ado-cli -- status --include-projects
```

### Run with Docker

```sh
docker build -t ghcr.io/<org>/rusty-azure-devops:local .

docker run -i --rm \
  -e ADO_TOKEN="$ADO_TOKEN" \
  -e ADO_BASE_URL="$ADO_BASE_URL" \
  ghcr.io/<org>/rusty-azure-devops:local
```

The image ships `ado-mcp` only.

---

## CLI usage

### Global flags

```
--token <PAT>        Override ADO_TOKEN
--base-url <URL>     Override ADO_BASE_URL
--json               Output JSON instead of formatted text
```

### Commands

```sh
# Status
ado-cli status --show-secrets --include-projects

# List projects
ado-cli list-projects --limit 10

# Get work item (human-readable)
ado-cli get-work-item 123 --comments --description

# Get work item (JSON)
ado-cli get-work-item 123 --json

# Create work item
ado-cli create-work-item --project Demo --type Task --title "Fix CI"

# Update with JSON Patch
ado-cli update-work-item 123 --patch '[{"op":"add","path":"/fields/System.Tags","value":"urgent"}]'

# Manage links
ado-cli manage-link add 100 101 --link-type System.LinkTypes.Related
ado-cli manage-link remove 100 101

# Search (the project is the first positional argument)
ado-cli search Demo --wiql "SELECT [System.Id] FROM WorkItems WHERE [System.State] = 'Active'" --details

# Comments
ado-cli comments 123

# Get query results
ado-cli get-query-results --url 'https://dev.azure.com/yourorg/MyProject/_queries/query/GUID'

# Add comment
ado-cli add-comment 123 'Build passed'

# Dashboards: find, read, create, edit, delete
ado-cli list-teams --project Demo --json
ado-cli list-dashboards --project Demo --name-contains release --json
ado-cli get-dashboard <DASHBOARD_ID> --project-id <PROJECT_UUID> --scope project --json
ado-cli create-dashboard --project-id <PROJECT_UUID> --scope project --name "Release sync" --json
ado-cli list-dashboard-widget-types --project-id <PROJECT_UUID> --search "Query Tile" --json
ado-cli add-dashboard-widget <DASHBOARD_ID> --project-id <PROJECT_UUID> --scope project \
  --contribution-id <CONTRIBUTION_ID> --name "Key requirements" \
  --row 0 --column 0 --rows 1 --columns 1 --json
ado-cli update-dashboard <DASHBOARD_ID> --project-id <PROJECT_UUID> --scope project \
  --if-revision 7 --description "Key requirements for the release sync" --json
ado-cli delete-dashboard <DASHBOARD_ID> --project-id <PROJECT_UUID> --scope project \
  --if-delete-revision <TOKEN> --confirm-name "Release sync" --json

# Pull request discovery
ado-cli list-repositories --project Demo --limit 50 --json
ado-cli list-branches --project Demo --repository "Web App" --prefix release/ --json
ado-cli list-pull-requests --project Demo --repository "Web App" --status all --json
ado-cli get-pull-request --project Demo --repository "Web App" --pull-request-id 42 --json

# Agent skills
ado-cli skills list
ado-cli skills get core
ado-cli skills get core --ref references/dashboards.md
ado-cli skills get core --ref references/pull-requests.md
```

---

## MCP server configuration

Add the following entry to your MCP client's config file.

**Cloud:**

```json
{
  "mcpServers": {
    "ado-mcp": {
      "command": "ado-mcp",
      "env": {
        "ADO_TOKEN": "your_pat",
        "ADO_BASE_URL": "https://dev.azure.com/yourorg",
        "ADO_ORGANIZATION": "yourorg",
        "ADO_DEFAULT_PROJECT": "Demo"
      }
    }
  }
}
```

**On-prem:**

```json
{
  "mcpServers": {
    "ado-mcp": {
      "command": "ado-mcp",
      "env": {
        "ADO_TOKEN": "your_pat",
        "ADO_BASE_URL": "https://tfs.example.com/tfs/DefaultCollection",
        "ADO_DEFAULT_PROJECT": "MyProject"
      }
    }
  }
}
```

Without an `env` section, place a [`config.yaml`](#yaml-config-file) next to the
`ado-mcp` binary instead. It accepts the same settings, and the binary looks
for it in its own directory at startup.

### Client config locations

| Client | Config file |
|---|---|
| VS Code | `~/.vscode/mcp-servers.json` |
| Claude Desktop (macOS) | `~/Library/Application Support/Claude/claude_desktop_config.json` |
| Claude Desktop (Windows) | `%APPDATA%\Claude\claude_desktop_config.json` |
| Cursor / Windsurf | Check the client docs, usually `~/.cursor/mcp.json` or a project-level `.cursor/mcp.json` |

Restart the client, then try:

- `@ado-mcp list projects`
- `@ado-mcp create_work_item project=Demo type=Task fields.{System.Title}="Test"`

---

## Prompt examples

Use natural language with Copilot or Claude; the server maps prompts to tool
calls:

- "Find all open bugs in Demo and summarize the last comments."
- "Create a Task in Demo titled 'Investigate build failure' with comment 'CI failed on Linux'."
- "Show work item 123 with comments and related items."

---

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

---

## Architecture

```
 ado-cli (clap) ──┐
                   ├──▶ shared operations ──▶ AzureDevOpsClient ──▶ AzureSdkClient (SDK)
 ado-mcp (rmcp) ──┘    Work Items, links,       │                  InMemoryAzureClient (tests)
                        comments, projects,     │
                        queries                 │
                       DashboardOperations ──▶ DashboardClient ──▶ AzureDashboardClient (reqwest)
                       PullRequestOperations ──▶ PullRequestClient ──▶ AzurePullRequestClient (reqwest)
                   domain/ (DTOs, params, validation, results)
                   config.rs  (CLI + YAML + env)
                   skills/    (embedded agent guides)
```

- **`WorkItemOperations`** — work item CRUD and search, plus relations and comments. Owns Patch Document construction and the HTML/Markdown conversion.
- **`LinkOperations`** — adds and removes relations between work items.
- **`CommentOperations`** — reads and appends discussion comments.
- **`ProjectLookup`** — project enumeration and server status.
- **`QueryOperations`** — runs a saved query and returns matching IDs.
- **`DashboardOperations`** — validates dashboard/widget scope, revisions, layout and configuration before using the dashboard REST client.
- **`PullRequestOperations`** — validates pull request selectors, prefixes, limits and opaque cursors, resolves names to GUIDs, and calls the pull request REST client.
- **`AdoMcpHandler`** — maps `Parameters<T>` into shared operations. Existing tools return `Json<T>`; dashboard and pull request tools return structured MCP content with `isError:true` for domain refusals.
- **`skills/`** — the agent usage guides embedded in the binary, served by `ado-cli skills`.
- **`Config`** — resolves credentials and endpoint settings from CLI overrides, environment variables, and protected YAML config files.
- **`RetryStrategy`** and **`OnPremFallback`** — two seams for resilience: exponential backoff with jitter, and the direct HTTP GET that bypasses the SDK for on-prem quirks.

[`CONTEXT.md`](CONTEXT.md) holds the domain glossary,
[`docs/adr/`](docs/adr/) the architectural decision records, and
[`docs/SPEC.md`](docs/SPEC.md) the full specification.

---

## Development

```sh
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
```

Test suites:

| Command | What it covers |
|---|---|
| `cargo test -p azure_devops_client` | Work Item client, dashboard REST adapter, retries, fallbacks and test doubles |
| `cargo test -p rusty_azure_devops --lib` | Operations, domain, skills module |
| `cargo test -p rusty_azure_devops --test dashboard_cli` | Dashboard CLI flows against loopback HTTP fixtures |
| `cargo test -p rusty_azure_devops --test pull_request` | Pull request discovery against loopback REST fixtures and transport boundaries |
| `cargo test -p rusty_azure_devops --test pull_request_cli` | Pull request CLI flows and envelopes against loopback HTTP fixtures |
| `cargo test -p rusty_azure_devops --test mcp_stdio` | MCP stdio protocol and tool calls in a real subprocess |
| `cargo test -p rusty_azure_devops --test schema_validation` | MCP tool schemas, the CLI-to-tool parity check, the skill command-map guard |
| `cargo test -p rusty_azure_devops --test skills_cli` | The `ado-cli skills` command surface |
| `cargo test -p rusty_azure_devops --test skill_content` | The skills' factual claims against the implementation |

---

## Troubleshooting

| Problem | Fix |
|---|---|
| `missing ADO_TOKEN` / `missing ADO_BASE_URL` | Run `ado-cli login`, set the environment variables, add them to `config.yaml`, or pass `--token` and `--base-url` |
| `cargo check` fails on `RoleClient` | Enable the `client` feature in `Cargo.toml`. It is on by default |
| A skill mentions a flag the CLI no longer has | Run `ado-cli skills get core` to read the version that shipped with your binary |

---

## License

Licensed under the [MIT License](LICENSE).

This project is not affiliated with Microsoft or Azure DevOps.
