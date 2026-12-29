# rusty_azure_devops

MCP server and CLI for Azure DevOps Server and Services, proxying WorkItem, project, query, comment, dashboard, widget, and pull request operations through the Azure DevOps REST API.

## Language

### WorkItem

A tracked unit of work in an Azure DevOps project, identified by an integer id and carrying fields, relations, and comments.

### AzureError

The WorkItem client returns `Http(HttpError)`, `Config` or `NotImplemented`.
An HTTP error can indicate rejection, a conflict, or an unknown write outcome.
`CreateWorkItemError` distinguishes failure to create from a later comment
failure on a confirmed ID. Dashboard and Git operations use separate errors.

### DashboardError

The stable dashboard-operation error carrying a `DashboardReason`, safe detail and hint, and optional write outcome or retry delay. The CLI and MCP adapters publish the same error envelope; MCP marks it `isError:true` with structured content.

### Project

A team project in Azure DevOps that contains work items, repos, and pipelines.

### Dashboard

A project-scoped or team-scoped Azure DevOps page with metadata and an ordered grid of Widgets. Scope is explicit in dashboard operations and is verified against the object Azure DevOps returns.

### Widget

A dashboard contribution with a catalog contribution ID, grid position and size, and optional opaque settings. `WidgetType` describes a catalog entry; `Widget` describes an instance on a Dashboard.

### Dashboard Scope

The project or team area in which a Dashboard is addressed. A team scope carries both the project ID and team ID; it is not inferred from a caller-supplied dashboard ID.

### Tool

An MCP operation identified by the `Tool` enum. See the [command map](README.md#tools).
The CLI also supports local login, logout and skill discovery.

### Relation

A typed link between two Work Items (e.g., `System.LinkTypes.Related`, `System.LinkTypes.Hierarchy-Forward`).

### Comment

An entry in a Work Item's discussion thread, with author, text, and creation date.

### Patch Document

A JSON Patch array of `{op, path, value}` operations sent to Azure DevOps to create or modify a Work Item's fields and relations.

### Write Path

The op-naming contract for a Patch Document depends on the operation: `create` emits op `add` (target field/relation does not exist), `update` emits op `replace` (target field exists and is overwritten), and removing a Relation tests the revision that supplied the index before issuing `remove` at `/relations/<idx>`. The Patch Document is assembled in one place (`domain/conversions.rs`) shared by WorkItemOperations and the CLI; op is chosen per call site, not hard-coded in the builder. `System.Description` values written via the CLI (`--description` flag or `--field 'System.Description=...'`) are auto-converted from Markdown to HTML before patching, because Azure DevOps stores descriptions as HTML.

### Query

A saved/shared work item query in Azure DevOps, identified by a GUID (e.g., `1c3ed7b3-17bb-4fe9-9b64-256f118ebebf`) and reachable through a URL like `.../Project/_queries/query/GUID`. Executed via `get_query_results` to return matching work item IDs.

### Dashboard Delete Revision

An opaque operation token derived from the observed dashboard revision and the full widget revision snapshot. `delete_dashboard` requires it to detect changes before deletion; it is not an Azure DevOps ETag and cannot eliminate a race after the final read.

### PrReason

The stable failure token shared by the pull request CLI envelope and MCP result (`PrError.reason` / `PullRequestToolResult.reason`). It covers the shared input, configuration, authentication, scope, revision, transport and write-outcome tokens plus pull-request tokens such as `duplicate_pull_request`, `invalid_transition`, `stale_source`, `stale_anchor`, `identity_unavailable`, `ambiguous_relation`, `policy_blocked`, `checks_incomplete`, and `merge_conflict`. Both adapters publish the same token, safe detail, hint and optional write outcome or retry delay.

### Pull Request

A reviewable change between a source ref and a target ref within one repository, addressed by a pull request ID inside a project and repository. The pull request surface is bounded to one project and one repository per request; it never infers a repository from the local working tree.

### PullRequestClient

The narrow port for Azure Repos pull request REST operations (`PullRequestClient`) implemented by `AzurePullRequestClient`. It owns the pull request API profile (Services `7.1`, Server `6.0`, explicit `6.0`/`7.0`/`7.1`), per-endpoint `api-version`, bounded HTTP deadlines and response size, and single-dispatch writes. It is separate from `AzureDevOpsClient` and `DashboardClient`.

### PullRequestOperations

The shared use-case layer for all 30 pull request operations: discovery, search, inspection, creation, metadata edits, lifecycle, draft publishing, auto-complete, completion, review threads, comment moderation, thread resolution, revision history, bounded diffs, reviewer assignments, WorkItem artifact links, authenticated voting, and merge readiness checks. It validates selectors, prefixes, limits, titles, descriptions, SHAs, and opaque cursors, resolves project and repository names to canonical GUIDs before scoped requests, verifies heads and readiness before sensitive writes, and emits `PullRequestToolResult<T>`. The CLI and MCP adapters call the same methods.

### PullRequest Write

A confirmed pull request mutation (`Write<T>`): the stored `data` plus `write_outcome` (`not_applied` | `unknown` | `applied`). `not_applied` means the request was refused before or by the server, `unknown` means the response was lost after the request was sent, and `applied` means Azure DevOps acknowledged the change. An `unknown` outcome is reconciled by reading the target scope, never by repeating the write.

### Page

One bounded slice of a pull request list (`{items, next_cursor}`) with a versioned opaque cursor bound to the operation, API profile, normalized scope, filter and offset. `next_cursor` is explicitly `null` on the last page; a cursor presented under another scope is refused with `invalid_input` before any request is sent.

## Configuration

### Login

The CLI-only first-run authentication flow (`ado-cli login`): resolve credentials
(flags > stdin > env > TTY prompt) → validate via `list_projects` → save the user config.
No MCP tool (ADR-0016); failures are a `CommandError` with a stable `reason` token, a
copy-pasteable `hint`, and an exit code (3 = confirmation_required).

### UserConfig

The user-level `~/.config/rusty_azure_devops/config.yaml` written by `login` (mode 0600,
`logout` deletes it). A `config.yaml` next to the binary takes precedence on load and can
shadow it. Both commands report that via `shadow_warning`.

### Skill

A guide embedded at build time. CLI guides use commands. The MCP manifest
lists a separate guide with tool names and resource URIs. Load the entry
point first and follow the reference for the current task.

### Skill File

A supporting file inside a Skill, addressed by its exact path relative to the
skill root using `/` separators. `SKILL.md` is not a Skill File. The file set
is matched exactly, with no file-name or stem fallback, so a lookup is never
ambiguous.

### Skill Catalog

The set of Skills the CLI serves, assembled from one location and sorted by
name. The whole Catalog fails if any Skill is unusable: there is no
partially-served Catalog.

### Catalog Location

Where a Skill Catalog came from: `Embedded` (compiled into the binary) or
`Directory` (a path on disk). `ADO_CLI_SKILLS_DIR` selects the latter and
replaces the bundled Catalog entirely.

### Skills Error

The domain error raised by the skills module: `SkillNotFound`,
`ReferenceNotFound`, `Invalid`, `Io`. The CLI maps each variant onto a stable
`reason` token; the domain never names a reason token or an exit code.

## Test doubles

### InMemoryAzureClient

The test adapter for `AzureDevOpsClient` holds work items, projects, comments, and query results in plain collections. Implements the trait directly without depending on `RetryStrategy` or `OnPremFallback`. Updates check the expected revision and persist under the same lock. Optional error fields allow per-method error injection. Sensible defaults via `Default`.

## Operations

### Modules

`create_modules` in `bootstrap.rs` assembles the operation instances. WorkItem operations use a shared `Arc<dyn AzureDevOpsClient>` and `ServiceConfig`; dashboard operations use the separate `DashboardClient` port; pull request operations use the separate `PullRequestClient` and `PullRequestLinks` ports. Constructed once at startup; handlers and the CLI receive them as a group.

### QueryOperations

The module that runs saved/shared Azure DevOps queries by URL or (project, query_id) and returns work item IDs. Use `get_query` for saved queries. Use `WorkItemOperations` for WIQL.

### WorkItemOperations

Create, read, update and search WorkItems. Construct field patches,
normalize descriptions and format Relations. Preserve the WorkItem ID
after a failed follow-up comment.

### LinkOperations

Add or remove a typed Relation. Numeric targets refer to WorkItem REST
paths. A Hyperlink keeps its full URL. Removal requires one match and
the revision of the snapshot that supplied its index.

### CommentOperations

Read or append discussion entries. The client resolves the project and
follows page tokens. A failed completeness check must reach the caller.

### ProjectLookup

List visible projects and report connection status without exposing the PAT.

### DashboardOperations

The shared use-case layer for team discovery and dashboard/widget CRUD. It validates scope, pagination, revisions, confirmations, catalog capabilities and grid layout before writes; both CLI and MCP adapters call this layer.

### DashboardClient

The port for dashboard REST operations in `azure_devops_client::dashboard`; `AzureDashboardClient` implements it with endpoint-specific API versions, bounded reads, and single-dispatch writes. It is separate from `AzureDevOpsClient` so dashboard wire quirks do not change the existing WorkItem SDK path.

### ServiceConfig

Non-secret runtime configuration shared by WorkItemOperations, LinkOperations, and ProjectLookup: base_url, default_project, token_present. Cloned (not Arc-shared) into each module from a single source in bootstrap. CommentOperations does not hold ServiceConfig.

## Resilience

### RetryStrategy

How the client adapts to transient transport instability: retries SDK reads with exponential backoff and jitter. One-method interface (`retry_policy() -> &RetryPolicy`). Substituted independently of `OnPremFallback`; tests use the default-constructed `NoOpRetry`, production uses `ProductionRetry` (env-driven `RT_RETRY_MAX` / `RT_BASE_DELAY_MS`).

### OnPremFallback

How the client bypasses the Azure SDK for on-prem Azure DevOps Server: a direct HTTP request that iterates API versions × 2 auth-header variants (`:PAT` and `user:PAT` Basic). Three methods: `get(path)` walks the configured API versions, `get_with_api_version(path, version)` pins one, and `post_json(path, version, body)` writes when only a specific version works (the comments API accepts `6.0-preview` alone). A Comment POST may switch credentials after an explicit authorization refusal. Only 405 and 501 allow a History write. A lost write response yields `HttpError::WriteOutcomeUnknown` and requires reconciliation. Substituted independently of `RetryStrategy`; `Option<Arc<dyn OnPremFallback>>` on `AzureSdkClient` — `None` for cloud URLs (which never fall back), `Some(ProductionFallback)` for on-prem. Test adapter `NoOpFallback` returns `NotImplemented`.

### SDK Error Heuristic

A classification of Azure SDK read parse errors that indicate an on-prem quirk, triggering a compensating retry with an empty project parameter. Lives in the client, not in `RetryStrategy` or `OnPremFallback`.
