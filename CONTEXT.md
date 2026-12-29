# rusty_azure_devops

MCP server and CLI for Azure DevOps Server and Services, proxying WorkItem, project, query, comment, dashboard, widget, and pull request discovery operations through the Azure DevOps REST API.

## Language

**WorkItem**:
A tracked unit of work in an Azure DevOps project, identified by an integer id and carrying fields, relations, and comments.
_Avoid_: ticket, issue, task (task is a Work Item Type, not the concept)

**AzureError**:
The error returned by `AzureDevOpsClient` and the existing WorkItem, comment, project, and query operations. Variants: `Http(HttpError)` for transport/SDK failures, `Config(String)`, `NotImplemented`. Dashboard requests use the separate `DashboardClientError`, mapped by `DashboardOperations` to `DashboardError`; they do not pass through `AzureError`.
_Avoid_: error, exception, problem

**DashboardError**:
The stable dashboard-operation error carrying a `DashboardReason`, safe detail and hint, and optional write outcome or retry delay. The CLI and MCP adapters publish the same error envelope; MCP marks it `isError:true` with structured content.
_Avoid_: raw HTTP error, JSON-RPC error

**Project**:
A team project in Azure DevOps that contains work items, repos, and pipelines.
_Avoid_: collection, team

**Dashboard**:
A project-scoped or team-scoped Azure DevOps page with metadata and an ordered grid of Widgets. Scope is explicit in dashboard operations and is verified against the object Azure DevOps returns.
_Avoid_: board (which can mean a Kanban board), report

**Widget**:
A dashboard contribution with a catalog contribution ID, grid position and size, and optional opaque settings. `WidgetType` describes a catalog entry; `Widget` describes an instance on a Dashboard.
_Avoid_: tile (unless referring to Azure DevOps UI copy)

**Dashboard Scope**:
The project or team area in which a Dashboard is addressed. A team scope carries both the project ID and team ID; it is not inferred from a caller-supplied dashboard ID.
_Avoid_: owner (scope does not grant or transfer permissions)

**Tool**:
One of the 51 operations the MCP server exposes to AI agents: ten WorkItem/project/query/comment operations, eleven Dashboard/Widget operations, and thirty Pull Request operations (`list_repositories`, `list_branches`, `list_pull_requests`, `get_pull_request`, `create_pull_request`, `update_pull_request`, `abandon_pull_request`, `reactivate_pull_request`, `list_pull_request_threads`, `get_pull_request_thread`, `create_pull_request_thread`, `reply_pull_request_comment`, `update_pull_request_comment`, `delete_pull_request_comment`, `update_pull_request_thread`, `list_pull_request_commits`, `list_pull_request_iterations`, `list_pull_request_changes`, `get_pull_request_diff`, `list_pull_request_reviewers`, `add_pull_request_reviewer`, `remove_pull_request_reviewer`, `vote_pull_request`, `list_pull_request_work_items`, `link_pull_request_work_item`, `unlink_pull_request_work_item`, `get_pull_request_checks`, `set_pull_request_draft`, `set_pull_request_auto_complete`, `complete_pull_request`). The single source of truth is the `Tool` enum in `tools.rs`; schema and parity tests verify the MCP surface and the CLI mapping. The CLI does not have to mirror MCP params 1:1, and CLI-only commands are explicitly listed.
_Avoid_: command (the CLI name), tool name, handler method

**Relation**:
A typed link between two Work Items (e.g., `System.LinkTypes.Related`, `System.LinkTypes.Hierarchy-Forward`).
_Avoid_: link (use the verb "to link", but the noun is Relation)

**Comment**:
An entry in a Work Item's discussion thread, with author, text, and creation date.
_Avoid_: note, message

**Patch Document**:
A JSON Patch array of `{op, path, value}` operations sent to Azure DevOps to create or modify a Work Item's fields and relations.
_Avoid_: payload, body

**Write Path**:
The op-naming contract for a Patch Document depends on the operation: `create` emits op `add` (target field/relation does not exist), `update` emits op `replace` (target field exists and is overwritten), and removing a Relation tests the revision that supplied the index before issuing `remove` at `/relations/<idx>`. The Patch Document is assembled in one place (`domain/conversions.rs`) shared by WorkItemOperations and the CLI; op is chosen per call site, not hard-coded in the builder. `System.Description` values written via the CLI (`--description` flag or `--field 'System.Description=...'`) are auto-converted from Markdown to HTML before patching, because Azure DevOps stores descriptions as HTML.
_Avoid_: "add vs replace inconsistency", "patch operation" (use op)

**Query**:
A saved/shared work item query in Azure DevOps, identified by a GUID (e.g., `1c3ed7b3-17bb-4fe9-9b64-256f118ebebf`) and reachable through a URL like `.../Project/_queries/query/GUID`. Executed via `get_query_results` to return matching work item IDs.
_Avoid_: search, WIQL query (that's `search_work_items`)

**Dashboard Delete Revision**:
An opaque operation token derived from the observed dashboard revision and the full widget revision snapshot. `delete_dashboard` requires it to detect changes before deletion; it is not an Azure DevOps ETag and cannot eliminate a race after the final read.
_Avoid_: delete ETag, server revision

**PrReason**:
The stable failure token shared by the pull request CLI envelope and MCP result (`PrError.reason` / `PullRequestToolResult.reason`). It covers the shared input, configuration, authentication, scope, revision, transport and write-outcome tokens plus pull-request tokens such as `duplicate_pull_request`, `invalid_transition`, `stale_source`, `stale_anchor`, `identity_unavailable`, `ambiguous_relation`, `policy_blocked`, `checks_incomplete`, and `merge_conflict`. Both adapters publish the same token, safe detail, hint and optional write outcome or retry delay.
_Avoid_: dashboard error, HTTP error

**Pull Request**:
A reviewable change between a source ref and a target ref within one repository, addressed by a pull request ID inside a project and repository. The pull request surface is bounded to one project and one repository per request; it never infers a repository from the local working tree.
_Avoid_: PR request body, review task

**PullRequestClient**:
The narrow port for Azure Repos pull request REST operations (`PullRequestClient`) implemented by `AzurePullRequestClient`. It owns the pull request API profile (Services `7.1`, Server `6.0`, explicit `6.0`/`7.0`/`7.1`), per-endpoint `api-version`, bounded HTTP deadlines and response size, and single-dispatch writes. It is separate from `AzureDevOpsClient` and `DashboardClient`.
_Avoid_: pull request service, dashboard client

**PullRequestOperations**:
The shared use-case layer for all 30 pull request operations: discovery, search, inspection, creation, metadata edits, lifecycle, draft publishing, auto-complete, completion, review threads, comment moderation, thread resolution, revision history, bounded diffs, reviewer assignments, WorkItem artifact links, authenticated voting, and merge readiness checks. It validates selectors, prefixes, limits, titles, descriptions, SHAs, and opaque cursors, resolves project and repository names to canonical GUIDs before scoped requests, verifies heads and readiness before sensitive writes, and emits `PullRequestToolResult<T>`. The CLI and MCP adapters call the same methods.
_Avoid_: pull request handler, Git service

**PullRequest Write**:
A confirmed pull request mutation (`Write<T>`): the stored `data` plus `write_outcome` (`not_applied` | `unknown` | `applied`). `not_applied` means the request was refused before or by the server, `unknown` means the response was lost after the request was sent, and `applied` means Azure DevOps acknowledged the change. An `unknown` outcome is reconciled by reading the target scope, never by repeating the write.
_Avoid_: retry, patch result

**Page**:
One bounded slice of a pull request list (`{items, next_cursor}`) with a versioned opaque cursor bound to the operation, API profile, normalized scope, filter and offset. `next_cursor` is explicitly `null` on the last page; a cursor presented under another scope is refused with `invalid_input` before any request is sent.
_Avoid_: offset page, link

## Configuration

**Login**:
The CLI-only first-run authentication flow (`ado-cli login`): resolve credentials
(flags > stdin > env > TTY prompt) → validate via `list_projects` → save the user config.
No MCP tool (ADR-0016); failures are a `CommandError` with a stable `reason` token, a
copy-pasteable `hint`, and an exit code (3 = confirmation_required).
_Avoid_: auth command, setup wizard, signin

**UserConfig**:
The user-level `~/.config/rusty_azure_devops/config.yaml` written by `login` (mode 0600,
`logout` deletes it). A `config.yaml` next to the binary takes precedence on load and can
shadow it. Both commands report that via `shadow_warning`.
_Avoid_: global config, settings.json

**Skill**:
An agent-facing workflow served by `ado-cli skills` or MCP Skills: a `SKILL.md` with YAML
frontmatter (`name`, `description`) plus optional `references/` files, embedded in
the binary. The CLI uses the directory name as its key. MCP uses a server-scoped
URI and loads individual files via Resources. Both require the directory name
to match the frontmatter `name`.
_Avoid_: doc, guide, manual, playbook

**Skill File**:
A supporting file inside a Skill, addressed by its exact path relative to the
skill root using `/` separators. `SKILL.md` is not a Skill File. The file set
is matched exactly, with no file-name or stem fallback, so a lookup is never
ambiguous.
_Avoid_: reference file, attachment, asset

**Skill Catalog**:
The set of Skills the CLI serves, assembled from one location and sorted by
name. The whole Catalog fails if any Skill is unusable: there is no
partially-served Catalog.
_Avoid_: registry, index, manifest

**Catalog Location**:
Where a Skill Catalog came from: `Embedded` (compiled into the binary) or
`Directory` (a path on disk). `ADO_CLI_SKILLS_DIR` selects the latter and
replaces the bundled Catalog entirely.
_Avoid_: source, origin, provider

**Skills Error**:
The domain error raised by the skills module: `SkillNotFound`,
`ReferenceNotFound`, `Invalid`, `Io`. The CLI maps each variant onto a stable
`reason` token; the domain never names a reason token or an exit code.
_Avoid_: skill failure, skill error, catalog error

## Test doubles

**InMemoryAzureClient**:
The test adapter for `AzureDevOpsClient`: holds work items, projects, comments, and query results in plain collections. Implements the trait directly without depending on `RetryStrategy` or `OnPremFallback`. Updates check the expected revision and persist under the same lock. Optional error fields allow per-method error injection. Sensible defaults via `Default`.
_Avoid_: MockAzureClient, MockBuilder, mock client

## Operations

**Modules**:
The pre-built operation instances assembled by `create_modules` in `bootstrap.rs`: WorkItem operations use a shared `Arc<dyn AzureDevOpsClient>` and `ServiceConfig`; dashboard operations use the separate `DashboardClient` port; pull request operations use the separate `PullRequestClient` and `PullRequestLinks` ports. Constructed once at startup; handlers and the CLI receive them as a group.
_Avoid_: AppModules, app modules, service registry

**QueryOperations**:
The module that runs saved/shared Azure DevOps queries by URL or (project, query_id) and returns work item IDs. One-method interface (get_query), placed separately from WorkItemOperations to allow future query-related operations (list shared queries, get query by name).
_Avoid_: query service

**WorkItemOperations**:
The module that owns work item CRUD and search: create, update, get, and search. Absorbs Patch Document construction, HTML-to-Markdown conversion (on read via `normalize_description_fields`) and Markdown-to-HTML conversion (on write via `markdown_to_html`). Holds `ServiceConfig` (needs `default_project` for search fallback). Organised as `operations/work_item.rs`; shared micro-helpers (`normalize_description_fields`, `rewrite_missing_fields_error`) live in `operations/helpers.rs`.
_Avoid_: work item service, WI handler

**LinkOperations**:
The module that manages relations between work items: add and remove. Holds `ServiceConfig` (needs `base_url` to construct relation URLs from integer target IDs). Organised as `operations/link.rs`.
_Avoid_: link service, relation handler

**CommentOperations**:
The module that manages work item discussion comments: get and add. Takes only `Arc<dyn AzureDevOpsClient>`, with no config needed (comment operations don't require base_url or default_project). Organised as `operations/comment.rs`.
_Avoid_: comment service, discussion handler

**ProjectLookup**:
The module that owns project-level queries: list_projects and get_status. Two-method interface, thin by nature (few project-level operations exist).
_Avoid_: project service

**DashboardOperations**:
The shared use-case layer for team discovery and dashboard/widget CRUD. It validates scope, pagination, revisions, confirmations, catalog capabilities and grid layout before writes; both CLI and MCP adapters call this layer.
_Avoid_: dashboard handler, REST client

**DashboardClient**:
The port for dashboard REST operations in `azure_devops_client::dashboard`; `AzureDashboardClient` implements it with endpoint-specific API versions, bounded reads, and single-dispatch writes. It is separate from `AzureDevOpsClient` so dashboard wire quirks do not change the existing WorkItem SDK path.
_Avoid_: DashboardOperations, MCP tool

**ServiceConfig**:
Non-secret runtime configuration shared by WorkItemOperations, LinkOperations, and ProjectLookup: base_url, default_project, token_present. Cloned (not Arc-shared) into each module from a single source in bootstrap. CommentOperations does not hold ServiceConfig.
_Avoid_: service context, app config (use for general app-level configuration)

## Resilience

**RetryStrategy**:
How the client adapts to transient transport instability: retries SDK reads with exponential backoff and jitter. One-method interface (`retry_policy() -> &RetryPolicy`). Substituted independently of `OnPremFallback`; tests use the default-constructed `NoOpRetry`, production uses `ProductionRetry` (env-driven `RT_RETRY_MAX` / `RT_BASE_DELAY_MS`).
_Avoid_: retry logic, retry handler

**OnPremFallback**:
How the client bypasses the Azure SDK for on-prem Azure DevOps Server: a direct HTTP request that iterates API versions × 2 auth-header variants (`:PAT` and `user:PAT` Basic). Three methods: `get(path)` walks the configured API versions, `get_with_api_version(path, version)` pins one, and `post_json(path, version, body)` writes when only a specific version works (the comments API accepts `6.0-preview` alone). A Comment POST may switch credentials after an explicit authorization refusal. Only 405 and 501 allow a History write. A lost write response yields `HttpError::WriteOutcomeUnknown` and requires reconciliation. Substituted independently of `RetryStrategy`; `Option<Arc<dyn OnPremFallback>>` on `AzureSdkClient` — `None` for cloud URLs (which never fall back), `Some(ProductionFallback)` for on-prem. Test adapter `NoOpFallback` returns `NotImplemented`.
_Avoid_: fallback handler, on-prem GET, fallback_get (use the trait method name)

**SDK Error Heuristic**:
A classification of Azure SDK read parse errors that indicate an on-prem quirk, triggering a compensating retry with an empty project parameter. Lives in the client, not in `RetryStrategy` or `OnPremFallback`.
_Avoid_: error matcher, quirk detector
