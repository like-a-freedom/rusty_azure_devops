# SRS — rusty_azure_devops

**Updated:** 2026-12-29

## 1. Project overview

**Name:** rusty_azure_devops

**Purpose:** A Rust MCP server and CLI for Azure DevOps Server and Azure DevOps Services. The tools expose Work Item, project, query, comment, dashboard, widget, and pull request discovery operations through the Azure DevOps REST APIs. The MCP server uses stdio through `rmcp`; the CLI and MCP adapters share application operations.

**Constraints:**
- Authentication is required. Credentials and endpoint configuration can come from CLI overrides, environment variables, or a protected `config.yaml` (section 3.1).
- Work Item attachments are not supported.
- The application does not persist dashboard state, pull request state, or cache Azure DevOps data.
- Operations are limited by the authenticated user's Azure DevOps permissions.

## 2. Goals and scope

Pull request extension — [Azure Repos pull requests](pull-requests-design.md) and [ADR-0019](adr/0019-pull-request-boundary.md). It is being delivered in increments; the published inventory contains only implemented operations (currently two discovery tools, two search/inspection tools, one create tool, one update tool, two lifecycle tools, four thread tools, three comment-moderation tools and three revision tools, FR-12 through FR-20). Later increments add revision diffs, review, reviewers, Work Item links, and completion.

- Provide a convenient MCP interface and CLI for Azure DevOps Work Item, dashboard, and pull request operations.
- Support external automations and agents through MCP stdio, and direct human/agent workflows through `ado-cli`.
- Keep CLI and MCP behavior aligned through shared operations, with explicit concurrency checks, safe write outcomes, and actionable errors.

## 3. Terminology and definitions

- WI — a Work Item in Azure DevOps (Bug, Task, User Story, Custom, etc.).
- MCP — Model Context Protocol (rmcp implementation).
- rmcp — the Rust crate for implementing MCP (supports stdio transport, tools, schema validation, etc.).
- azure_devops_client — the library crate holding the `AzureDevOpsClient` and `DashboardClient` ports, their adapters, and the existing resilience seams.
- Skill — a version-matched workflow exposed by the CLI or MCP Skills extension (FR-10).

## 3.1 Configuration

`ADO_TOKEN` and `ADO_BASE_URL` are required after configuration resolution. Values are resolved independently in this order: explicit CLI overrides (where the command supports them), environment variables, the first usable YAML file next to the executable or at `~/.config/rusty_azure_devops/config.yaml`. `ado-cli login` writes the user-level file; the file next to the executable takes precedence when configuration files are loaded. The MCP server reads the same configuration sources at startup.

- `ADO_TOKEN` — Azure DevOps Personal Access Token.
- `ADO_BASE_URL` — Azure DevOps Server collection or Services organization URL. Remote endpoints require HTTPS; HTTP is allowed only for loopback.
- `ADO_ORGANIZATION` — optional organization value for Services.
- `ADO_API_VERSION` — optional REST API profile override. Dashboard endpoints accept `6.0`, `7.0`, or `7.1` (including a preview suffix); family-specific preview suffixes are selected by the dashboard client. Pull request endpoints accept `6.0`, `7.0`, or `7.1` and select each endpoint family's version themselves. Without an override, Services uses `7.1` and Server uses `6.0`.
- `ADO_DEFAULT_PROJECT` — optional default project for operations that permit it.
- `ADO_CA_CERT` — optional PEM/DER custom CA certificate.
- `ADO_CLI_SKILLS_DIR` — optional directory replacing the bundled CLI skills; an empty value uses the embedded catalog and a missing directory is an error.
- `RUST_LOG` — tracing filter, such as `info`, `warn`, `debug`, or `trace`.

The CLI also supports `ado-cli login` and `ado-cli logout`. Login resolves interactive or non-interactive credentials, optionally verifies access with `list_projects`, and writes the PAT with restrictive file permissions. `ado-cli skills` works without credentials or network access.

## 4. Functional requirements (FR)

Each requirement includes a short description and acceptance criteria.

FR-1: Create Work Item
- Description: the `create_work_item` tool takes `project`, `type` (any WI type), required fields (at least `System.Title`), and optional fields/relations/comments.
- Implementation: an `application/json-patch+json` document is built and sent to POST `/workitems/{type}?api-version=<version>`.
- Acceptance: returns an object with the new `id`, `url`, and the field set confirmed by the Azure server.

FR-2: Get Work Item
- `get_work_item` reads one WorkItem by `id`. Use `include_comments` or `get_workitem_comments` for discussion on Server.
- GET `/workitems/{id}` uses either `fields` or `$expand`. SDK reads with Relations or All select fields locally, including on an empty-project retry. On-prem expansion takes precedence over field selection. Expanded reads return an empty array when there are no Relations. Reject a response for a different WorkItem ID. Treat nonpositive revisions as unavailable.
- Acceptance: requested fields and supported expansions are returned; unsupported on-prem comments expansion has an actionable alternative.

FR-3: Update Work Item
- Description: `update_work_item` takes a JSON Patch (add/replace/remove/test operations, etc.) and an optional `expected_rev` parameter (a number). When `expected_rev` is set, the SDK adapter includes a `test` op on `/rev` in the JSON Patch for optimistic concurrency; a mismatch returns a `Conflict` error (409 or 412). When `expected_rev` is omitted, the PATCH runs without a preceding test, like a plain PATCH; passing `expected_rev` is recommended to avoid lost updates.
- Implementation: PATCH `/workitems/{id}?api-version=...` with Content-Type `application/json-patch+json` and, when `expected_rev` is present, `test { "op":"test","path":"/rev","value":<expected_rev> }` as the first operation.
- Acceptance: on success, the updated WI with an incremented revision is returned; on a rev mismatch, a `Conflict` requiring a fresh read.

FR-4: Search Work Items
- `search_work_items` accepts WIQL. Unsupported inputs such as `filters` produce an MCP tool error before any HTTP request. Omitting WIQL returns no matches for compatibility.
- POST `/wit/wiql` combines flat hits with tree and one-hop source and target IDs using the saved Query rules. Preserve first occurrence and apply `limit` (default 100) after deduplication. There is no search cursor.
- With `details=true`, POST `/wit/workitemsbatch` expands Relations, then selects the requested fields locally. `relations_format` selects WorkItem IDs or full URLs. The CLI displays Relations in human-readable and JSON output. JSON and MCP must agree.

FR-5: Manage Work Item Links
- Description: `manage_work_item_link` adds and removes links between work items (link types: `System.LinkTypes.Related`, `System.LinkTypes.Hierarchy-Forward`/`Hierarchy-Reverse`, `System.LinkTypes.Dependency-Forward`, etc.). It supports `add` and `remove`.
- Inputs include `action` ("add" | "remove"), `source_id` (the id of the work item being changed), `target` (a positive WorkItem ID or full URL), `link_type` (optional, defaults to `System.LinkTypes.Related`), `attributes` (optional).
- Preserve full Hyperlink URLs. Convert only WorkItem REST paths ending in `/_apis/wit/workItems/{id}` to IDs. Refuse ambiguous removal.
- Add appends to `/relations/-`. Removal finds the matching Relation and requires the revision from that same read. The PATCH tests `/rev` before removing `/relations/{index}`. A missing or invalid revision stops the write.
- If the write response omits Relations, read them back. A failed readback or a snapshot older than the confirmed revision returns `success: true` with a warning and no Relation list. The human CLI displays the applied-write warning too.
- Acceptance:
  - A successful `add` returns the updated list of relations in the result.
  - A successful `remove` deletes the relation and returns the updated list of relations.
  - Negative case: removing a nonexistent relation returns a clear `relation not found` error.
  - Input and output schemas live in `docs/schemas/manage_work_item_link.schema.json` and `manage_work_item_link_result.schema.json`.

FR-6: Status and project discovery
- `get_status` reports the resolved endpoint and configuration summary without secrets, plus connection status.
- `list_projects` returns projects visible to the configured credentials.
- Operations use an explicit project when their input requires one. For operations with a default, the configured `ADO_DEFAULT_PROJECT` is used; otherwise the operation reports when an explicit project is required.
- Authentication setup is CLI-only through `ado-cli login` / `logout`; there is no MCP tool for changing credentials.

FR-7: StdIO / rmcp contract
- Description: every MCP tool is registered with explicit JSON input and output schemas (schemars). CLI-only commands such as login/logout and skills remain outside the MCP tool surface.
- Both legacy initialization and modern discovery identify `ado-mcp` at the package version. Every tool publishes read-only, destructive, idempotent and open-world hints. A tool that can replace or remove state advertises destructive potential. Hints never authorize a write or an automatic retry.
- All tool arguments reject unknown top-level keys, including misspelled concurrency guards. WorkItem fields remain extensible. The schemas require an ID for reads, `System.Title` for creation, patch or tags for updates, and URL or project plus query ID for saved queries. The link comment shorthand remains supported.
- Acceptance: schemas validate against runtime DTOs, and subprocess contract tests pin the stdio behavior for supported protocol revisions.

FR-8: Errors and retry
- The configured SDK retry strategy applies to reads. WorkItem and Comment writes never replay after ambiguous transport failures, server errors or unreadable replies. Reconcile unknown outcomes by reading the target or searching for the created WorkItem.
- Dashboard reads may be replayed once if `Retry-After` fits the remaining operation budget. Dashboard writes are sent once; ambiguous outcomes require a read to reconcile rather than an automatic retry.
- Errors preserve stable classifications and actionable details without exposing credentials or upstream response bodies.

FR-9: Primary authorization (login)
- Description: the `ado-cli login` CLI command saves the PAT and the server URL to the user config `~/.config/rusty_azure_devops/config.yaml` with 0600 permissions. Values come from flags (`--base-url`, `--token`, `--token-stdin`), then environment (`ADO_BASE_URL`, `ADO_TOKEN`), then interactive prompts (TTY only, PAT input hidden). Before saving, a verification through `list_projects` runs (disabled with `--no-verify`). URL scheme validation always applies: remote HTTP URLs are not saved even with `--no-verify`.
- Implementation: `ado-cli login [--base-url --token|--token-stdin --organization --project --api-version --ca-cert --force --no-verify --json]`, `ado-cli logout [--json]`.
- Acceptance: without a TTY and without flags or env values, the command exits quickly with `missing_value` (exit code 1) instead of blocking on input; overwriting an existing config requires `--force` (otherwise `confirmation_required`, exit code 3); with `--json`, errors go to stderr as `{"ok":false,"reason","detail","hint"}` and stdout stays empty; the token is never printed in any mode.

FR-10: Built-in agent skills
- MCP uses the optional [Skills extension](https://modelcontextprotocol.io/extensions/skills/overview) with Resources. `skills/list` and direct `skills/get` publish metadata for `skill://azure-devops/SKILL.md`, including every file URI, SHA-256 digest and byte size. `resources/list` lists the entry point, including for legacy clients. `resources/read` returns one exact Markdown file. Unknown resources yield -32002 on legacy sessions and -32602 on 2026-07-28. Directory reads are not advertised.
- The MCP tree in `crates/rusty_azure_devops/mcp-skills/` is compiled into the binary. Reads do not access the filesystem, CLI overrides or Azure DevOps. Server instructions point to the skill. Both CLI and MCP entry points route to individual references. Full CLI export requires explicit `--full`.
- Description: `ado-cli skills` serves agent-facing usage guides embedded in the binary, so they always match the installed CLI version. Subcommands: `list`, `get <name> [--full] [--ref <path>]`, `path`. CLI-only, with no MCP tool (ADR-0017), like `login`/`logout`.
- Implementation: skill files live in `crates/rusty_azure_devops/skills/<name>/SKILL.md` with optional `references/`, embedded at compile time via `include_dir!`. `ADO_CLI_SKILLS_DIR` replaces the bundled catalog for local iteration; an empty value is treated as unset, and a missing directory is an error rather than a silent fallback. The command is dispatched before credential loading.
- Acceptance: `ado-cli skills get core` prints the skill markdown byte-exactly and works with no `ADO_TOKEN`, no config file, and no network; `ado-cli skills list --json` returns `{"ok":true,"skills":[…]}`; runtime errors go to stderr as `{"ok":false,"reason","detail","hint"}` with stable reasons `skill_not_found`, `reference_not_found`, `validation_failed`, `io_error` and exit code 1, stdout empty on failure; clap usage errors remain plain text with exit code 2 even under `--json`; a test guards that the skill documents every CLI command and no other.

FR-11: Dashboards and widgets (CRUD)
- The dashboard surface supports team discovery, listing and reading dashboards, creating/updating/deleting dashboards, catalog discovery, and reading/adding/updating/deleting widgets.
- The MCP server exposes eleven dashboard tools; `ado-cli` exposes the same operation set as kebab-case commands. Both adapters call the shared `DashboardOperations` service.
- Scope is explicit (`project` or `team` with a project ID and, for team scope, a team ID). Mutations require the revision observed by the caller; deletion also requires the exact target name. Dashboard deletion uses a snapshot token that covers its widgets.
- Dashboard writes are sent once. A stale revision is not retried. Uncertain write outcomes tell the caller to read the current state before taking another action.
- Widget settings remain opaque. The API does not claim that a settings payload renders correctly in the portal. The typed Query Tile workflow is outside this contract until portal rendering is verified.
- The complete parameter/result contract is in `docs/dashboard-crud-design.md`; generated input and output schemas are in `docs/schemas/`. Agent-facing workflow documentation ships with `ado-cli skills get core --ref references/dashboards.md`.

FR-12: Pull request discovery
- Increment 1 of the pull request extension: the MCP server exposes `list_repositories` and `list_branches`, and `ado-cli` exposes `list-repositories` and `list-branches`. Both call `PullRequestOperations` over the separate `PullRequestClient` port.
- Scope is one project and (for branches) one repository. Names resolve to canonical GUIDs; a repository is resolved inside the verified project; project GUIDs are verified against returned identity. Inputs are closed to unknown fields, optional fields are omittable but explicitly `null` is refused.
- `list_repositories` returns minimal repository records (GUID, name, optional default branch and web URL). `list_branches` lists only refs under `refs/heads/`, accepts a branch-name prefix (not a ref), returns full `refs/heads/...` names and 40-character SHA-1 object IDs, and refuses malformed upstream values rather than repairing them.
- Lists return `Page<T>` (`items`, `next_cursor`) with `limit` 1..100 (default 50). Upstream pages are read exhaustively within bounds and sliced locally. `next_cursor` is versioned and opaque, bound to operation, API profile, normalized scope/filter and offset; a cursor presented under another scope is refused with `invalid_input` before reading that scope. The last page carries `next_cursor: null`.
- Success and refusal use the shared envelope (`{"ok":true,"data":...}` / `{"ok":false,"reason","detail","hint","write_outcome"?,"retry_after_seconds"?}`); MCP refusals set `isError:true`, CLI failures exit 1 with empty stdout, usage errors exit 2.
- Acceptance: automated loopback fixtures cover scope binding, prefix filtering, limits, API versions, bounded reads, oversized responses, redirects, custom CA, auth/throttling classification and no secret leakage. Live-server acceptance across Server releases is not yet claimed. The complete 30-operation contract lives in `docs/pull-requests-design.md`; agent guidance ships as `ado-cli skills get core --ref references/pull-requests.md`.

FR-13: Pull request search and inspection
- Increment 2 of the pull request extension (plan task T02): `list_pull_requests` / `ado-cli list-pull-requests` and `get_pull_request` / `ado-cli get-pull-request`.
- `list_pull_requests` takes a project, optional repository, `status` (`active` default, `abandoned`, `completed`, `all`), `creator_id`, `reviewer_id` (identity GUIDs), `source` and `target` (short or full `refs/heads/...` names; foreign namespaces and invalid ref names are refused locally), `limit` and `cursor`. It reads one `$skip`/`$top` window per page, requesting one extra item to detect a next page. The cursor is bound to the scope and every filter.
- Summaries carry the pull request ID, repository GUID and name, title, status, draft flag, creator, creation time, refs, a description preview of at most 400 characters with `description_truncated`, and a web URL derived from the repository URL when reported.
- `get_pull_request` returns the full description, full SHA-1 source and target commits (when reported), merge status, reviewers with vote and required flag, closing metadata, auto-complete identity, completion options and fork source repository. Absent upstream values are omitted, never defaulted. A pull request reported for another repository or project than the addressed one is refused with `scope_unverified`.
- Acceptance: loopback fixtures cover the default status, filter normalization and request parameters, paging and cursor scoping, preview and full description, wrong repository, missing versus forbidden, sparse and fork records and refusal of invalid input without a request.

FR-14: Pull request creation
- Increment 3 of the pull request extension (plan task T03): `create_pull_request` / `ado-cli create-pull-request`. It calls `PullRequestOperations` over the `PullRequestClient` port and returns `Write<PullRequest>` (`data`, `write_outcome`).
- Input: project, repository, source and target branch (short or full `refs/heads/...`, normalized; equal refs are refused), title (1..400 characters, single line, no control characters), optional literal Markdown description (at most 4000 characters), and optional `draft` (default `false`). Source and target must differ, both branches must exist in the verified repository, and no active pull request may already connect the exact pair; both checks run before the write.
- The create is one POST and is never retried. An active pull request found for the pair, or an upstream conflict, is refused with `duplicate_pull_request` and `write_outcome: not_applied`. A 5xx, timeout or lost response is `write_outcome_unknown` with `write_outcome: unknown` and a hint to search by branch pair instead of repeating the create. A 2xx response whose body cannot be read is `write_result_unavailable` with `write_outcome: applied`; search by branch pair to confirm the stored pull request.
- Acceptance: loopback fixtures cover the request body, duplicate-pair search before the POST, equal refs, blank or oversized title and description, missing branches, conflict mapping, lost response and accepted-without-body, with a single POST in every write case.

FR-15: Pull request metadata edit
- Increment 4 of the pull request extension (plan task T04): `update_pull_request` / `ado-cli update-pull-request`, returning `Write<PullRequest>`.
- Input: project, repository, pull request ID, and any of `title` (1..400 characters), `description` (literal Markdown, at most 4000 characters, empty clears), `target` (short or full `refs/heads/...`, verified to exist and to differ from the source; a target equal to the current branch is omitted when other fields change and refused when it is the only change). At least one field is required. The source branch is immutable.
- The command reads the pull request first and refuses to edit anything that is not `active` (`invalid_transition`). A PATCH body contains only the supplied fields and never `status`; after the write the status must remain `active`. Conflicts map to `revision_conflict` and a lost response to `write_outcome_unknown`; the write is dispatched once.
- Acceptance: loopback fixtures cover a sparse description-clearing patch, a title-only patch, retarget verification (current target, source and missing branch), a non-active pull request, a lost response and invalid text, with no PATCH reaching the backend on a refused request.

FR-16: Pull request lifecycle
- Increment 5 of the pull request extension (plan task T05): `abandon_pull_request` / `ado-cli abandon-pull-request` and `reactivate_pull_request` / `ado-cli reactivate-pull-request`, each returning `Write<PullRequest>`.
- Both move a pull request between `active` and `abandoned` with one status PATCH (`{"status":"abandoned"}` or `{"status":"active"}`). The pull request is never deleted; its ID, title, refs and history are preserved. A completed pull request is terminal: it can be neither abandoned nor reactivated.
- Abandon requires explicit `confirm=true` (CLI `--confirm`). Without it the call is refused with `confirmation_required`, `write_outcome: not_applied`, and exits 3 in the CLI; nothing is read or written.
- A transition from the wrong state is refused with `invalid_transition` before the PATCH. A lost response is `write_outcome_unknown`; the write is dispatched once.
- Acceptance: loopback fixtures cover the unconfirmed refusal, ID preservation, the status-only PATCH body, completed-terminal refusal, repeated-transition refusal, no DELETE request and a lost response dispatched once.

FR-17: Pull request review threads
- Increment 6 of the pull request extension (plan task T06): `list_pull_request_threads` / `ado-cli list-pull-request-threads`, `get_pull_request_thread` / `ado-cli get-pull-request-thread` and `create_pull_request_thread` / `ado-cli create-pull-request-thread`; the list returns `Page<Thread>`, the other two return `Thread` and `Write<Thread>`.
- Threads carry their ID, upstream status, comments, code anchor, published and updated dates and deletion flag. A comment carries its ID, parent comment ID, author, literal content, comment type, dates and deletion flags. Unknown upstream statuses are preserved; system comments are returned read-only.
- Deleted comment content is never returned. The tombstone and its parent link stay so replies remain connected. Fully deleted threads are omitted unless `include_deleted` is true. Status filtering and paging happen locally; the cursor is bound to the pull request, status and include-deleted choice, and a foreign cursor is refused before the thread list is read.
- `create_pull_request_thread` starts a general thread with one text root comment (`parentCommentId: 0`, no `threadContext`), 1..10000 literal Markdown characters. Discussion writes are allowed only on an active pull request. The POST is dispatched once; a lost response is `write_outcome_unknown`, and an accepted response without a body is `write_result_unavailable` with `write_outcome: applied`.
- Acceptance: loopback fixtures cover the exact thread POST body, status and deletion filtering, hidden deleted content with tombstones, local paging and cursor scoping, unknown status and system-event preservation, active-only writes, a lost response and invalid input without a request.

FR-18: Review comment moderation
- Increment 7 of the pull request extension (plan task T07): `reply_pull_request_comment` / `ado-cli reply-pull-request-comment`, `update_pull_request_comment` / `ado-cli update-pull-request-comment` and `delete_pull_request_comment` / `ado-cli delete-pull-request-comment`. Reply and update return `Write<ReviewComment>`; delete returns `Write<CommentAck>`.
- A reply targets a live text comment that belongs to the addressed thread. A missing parent is `not_found`; a deleted parent or a system event is `invalid_transition`. The reply body carries the actual `parentCommentId`, the content and `commentType: text`.
- Edits and deletes are limited to the authenticated author's live text comments. The authenticated identity comes from `connectionData`; a missing identity is `identity_unavailable` before any write, another author is `access_denied`, and deleted or system comments are `invalid_transition`. Writes require an active pull request.
- An edit sends only `content`. A delete requires `confirm=true` (CLI `--confirm`, exit 3 without it) and re-reads the thread: the acknowledgement reports whether the comment or thread remained as a tombstone, or was removed entirely when the last visible comment disappeared. Every write is dispatched once; lost responses are `write_outcome_unknown`.
- Acceptance: loopback fixtures cover the reply body and single dispatch, parent membership, deleted/system parents, content-only PATCH, ownership and missing identity before a write, confirmed DELETE 204 with tombstone and missing-thread readback, a lost delete, and invalid input without a request.

FR-19: Thread resolution and reopening
- Increment 8 of the pull request extension (plan task T08): `update_pull_request_thread` / `ado-cli update-pull-request-thread`, returning `Write<Thread>`.
- The input status is one of `active` (reopen), `fixed` (resolve), `wontFix`, `closed`, `byDesign` or `pending`; an unknown value is a usage or decode error, never a write. The PATCH body carries only `status`.
- The write requires an active pull request and a non-deleted thread; otherwise it is refused with `invalid_transition` before the PATCH. The returned thread must keep its ID and report the requested status. Lost responses are `write_outcome_unknown`. A reply never changes the thread status.
- Acceptance: loopback fixtures cover resolve and reopen bodies, a round-trip of all six statuses, a status-only PATCH, deleted-thread and inactive-pull-request refusals without a PATCH, unknown CLI status exiting 2, and a lost response.

FR-20: Pull request revision history
- Increment 9 of the pull request extension (plan task T09): `list_pull_request_commits` / `ado-cli list-pull-request-commits`, `list_pull_request_iterations` / `ado-cli list-pull-request-iterations` and `list_pull_request_changes` / `ado-cli list-pull-request-changes`, each returning `Page<T>`.
- Commits carry the full SHA-1, author, committer, message and subject. Iterations carry the source, target and common commits. Changes carry a tracking ID, type, old and new paths, object IDs and folder flag. Malformed commit or object IDs are refused with `upstream_rejected`.
- The changes endpoint is followed through `nextSkip`/`nextTop` until exhaustion; a non-advancing cursor is refused. `iteration` is positive and `compare_to` is an earlier iteration or 0 for the common base. Lists page locally with a cursor bound to the pull request and, for changes, to the iteration comparison.
- `PullRequestOperations::find_change` resolves one change by tracking ID within a resolved `PrScope`, following the change pages and returning `not_found` when the ID is absent. This backs anchored review in the next increment.
- Acceptance: loopback fixtures cover commit and iteration mapping, upstream change paging with a last-page tracking-ID match, non-advancing cursor refusal, an invalid comparison, local paging with a bound cursor, malformed IDs and `find_change` hit/miss.

FR-21: Revision-anchored inline review threads
- Increment 10 of the pull request extension (plan task T10): `create_pull_request_thread` / `ado-cli create-pull-request-thread` accepts an optional 9-field `anchor` (`iteration`, `compare_to`, `change_tracking_id`, `path`, `side`, `start_line`, `start_offset`, `end_line`, `end_offset`; flattened as `--anchor-*` flags in CLI, requiring all or none).
- Anchors require one-based ordered positions (`end_line > start_line` or same line with `end_offset >= start_offset`), an active pull request with iteration support (`supportsIterations != false`), matching latest iteration (`stale_anchor` otherwise), and matching change tracking ID, side availability (`left` unavailable on add, `right` unavailable on delete), and file path (`old_path` on `left`, `new_path` on `right`). Stale or invalid anchors never fall back to a general thread and never send a POST.
- Wire context maps positions to `threadContext.filePath` and `leftFileStart`/`leftFileEnd` or `rightFileStart`/`rightFileEnd`, tracking ID to `pullRequestThreadContext.changeTrackingId`, and comparison to `iterationContext.firstComparingIteration`/`secondComparingIteration` (`iteration`/`iteration` when `compare_to == 0`). Thread reads preserve `thread_context` and `pull_request_thread_context` across moved pushes.
- Acceptance: loopback fixtures cover left/right renamed-file anchors, common-base and explicit-comparison `iterationContext`, stale latest iteration refusal (`stale_anchor`, 0 POSTs), missing/zero offsets, add/delete unavailable sides, path mismatches, moved thread readback, unsupported iteration profiles, CLI all-or-none `--anchor-*` flags, and closed input schema enforcement.

FR-22: Bounded unified diffs for pull request changes
- Increment 11 of the pull request extension (plan task T11): `get_pull_request_diff` / `ado-cli get-pull-request-diff` returns `FileDiff` for one tracked change in an iteration comparison.
- The operation resolves the old and new commit IDs from the iteration records (`commonRefCommit` or `targetRefCommit` when `compare_to == 0`, otherwise `compare_to`'s `sourceRefCommit`), finds `change_tracking_id` across change pages, and fetches Git Items at those exact commits with an empty side for add/delete.
- Unified diffs are rendered locally in a bounded blocking worker with three context lines, deterministic line LCS after stripping common prefix and suffix (capped at 2,000,000 cells), `\ No newline at end of file` markers, 512 KiB per-side limit, and 1 MiB output limit. Binary, non-UTF-8, LFS pointer, submodule (`gitObjectType: commit`), size-limit, and work-limit changes return metadata with `omission_reason` (`binary`, `non_utf8`, `lfs`, `submodule`, `size_limit`, `work_limit`) and `unified_diff: None`, never a truncated patch or unchanged report. Folders are refused with `invalid_input`; `supportsIterations: false` is refused with `unsupported_operation`.
- Acceptance: unit and loopback REST tests cover exact three-line context hunks, `\ No newline at end of file`, add/delete, rename-only, `compare_to > 0`, binary, non-UTF-8, LFS, submodule (0 item fetches), 512 KiB per-side cap, 1 MiB output cap, 2,000,000-cell work cap, folder/invalid input rejections, `supportsIterations: false`, and CLI/MCP parity.

FR-23: Pull request reviewer assignments
- Before assignment, removal, voting or discussion writes, verify an active pull request in the resolved project and repository. A different scope stops the operation before mutation.
- Increment 12 of the pull request extension (plan task T12): `list_pull_request_reviewers` / `ado-cli list-pull-request-reviewers`, `add_pull_request_reviewer` / `ado-cli add-pull-request-reviewer`, and `remove_pull_request_reviewer` / `ado-cli remove-pull-request-reviewer`.
- `list_pull_request_reviewers` reads reviewers with identity, required flag, vote, container flag, and group attribution (`voted_for`), paging locally with scoped cursors.
- `add_pull_request_reviewer` requires an active pull request and explicit reviewer GUID, defaults to optional (`required: false`) with vote `0`, preserves existing compatible assignments without issuing a PUT (never overwriting an existing vote), and refuses incompatible assignments or unavailable `is_required` metadata before any write.
- `remove_pull_request_reviewer` requires an active pull request, `confirm: true` (exit 3 in CLI otherwise), and refuses missing reviewers (`not_found`), policy-required reviewers (`policy_blocked`), and unavailable `is_required` metadata (`upstream_rejected`) before issuing a DELETE.
- Acceptance: loopback fixtures cover vote preservation with 0 repeat PUTs, policy-required removal refusal with 0 DELETEs, group attribution (`votedFor`, `isContainer`), incompatible assignment refusal, unavailable `isRequired` refusals, confirmation gate, inactive PR refusal, and CLI/MCP parity.

FR-24: Pull request WorkItem artifact links
- Increment 13 of the pull request extension (plan task T13): `list_pull_request_work_items` / `ado-cli list-pull-request-work-items`, `link_pull_request_work_item` / `ado-cli link-pull-request-work-item`, and `unlink_pull_request_work_item` / `ado-cli unlink-pull-request-work-item`.
- `list_pull_request_work_items` reads Git pull request workitems and pages locally with a scoped cursor.
- `link_pull_request_work_item` and `unlink_pull_request_work_item` read the target pull request to verify scope and canonical `artifactId` (comparing `%2F`, `%2f`, and `/` separators consistently), read the WorkItem via the dedicated `PullRequestLinks` port with `$expand=relations` to verify `System.TeamProject` and current `rev`, and patch WIT with `application/json-patch+json` (`test /rev` first, then `add /relations/-` or `remove /relations/{index}`).
- Duplicate explicit links and already absent explicit relations return `write_outcome: not_applied` without sending a PATCH. Multiple matching relations are refused with `ambiguous_relation`; cross-project or unverified `System.TeamProject` WorkItems are refused with `scope_unverified`; `unlink_pull_request_work_item` requires `confirm: true` (exit 3 in CLI otherwise); HTTP 409/412 maps to `revision_conflict`. Both operations report `explicit_relation_present` separately from `git_associated` because commit-derived associations may remain after removing the explicit link.
- Acceptance: loopback fixtures cover list paging, `test /rev` plus `add /relations/-` and `remove /relations/{index}` with unrelated relations preserved, encoded/plain URI separators, duplicate/absent idempotence, retained `git_associated` state after unlink, confirmation gate, cross-project/missing-project refusals, ambiguous relations, revision conflict, unknown PATCH outcomes, and CLI/MCP parity.

FR-25: Authenticated reviewer voting
- Increment 14 of the pull request extension (plan task T14): `vote_pull_request` / `ado-cli vote-pull-request`, returning `Write<VoteReceipt>`.
- Inputs: project, repository, pull request ID, `vote` (`approve` = 10, `approve_with_suggestions` = 5, `reset` = 0, `wait` = -5, `reject` = -10), and `expected_source_commit` (40-hex SHA-1).
- The caller identity is resolved strictly from `connectionData` (`authenticated_user`); missing/nil identity fails closed with `identity_unavailable`, and group/container impersonation is refused with `access_denied` before any write.
- Before sending a single `PUT` to `/reviewers/{caller_id}` (with only `vote`, never `isRequired`), the pull request must be `active` (`invalid_transition` otherwise) and `verify_head` confirms that both the pull request `source_commit_id` and the live source branch head match `expected_source_commit` (`stale_source` otherwise, 0 PUTs).
- After the PUT, reviewers and source head are re-read; if the source branch or pull request moved during the vote, the receipt reports `head_changed_after_vote: true` and `observed_source_commit` without retrying or casting a second vote.
- Acceptance: loopback fixtures cover all 5 votes in design order `[10, 5, 0, -5, -10]`, stale preflight refusal with 0 PUTs, racing post-write head drift with 1 PUT and no retry, missing identity, group container refusal, invalid SHA input, unknown PUT outcomes, and CLI/MCP parity.

FR-26: Pull request merge readiness and check evaluation
- Increment 15 of the pull request extension (plan task T15): `get_pull_request_checks` / `ado-cli get-pull-request-checks`, returning `Checks`.
- Independently reads the pull request, live source/target branch heads, PR statuses (`GET .../statuses` via `pull_request_statuses()`: `6.0-preview.1` on 6.0, `7.0`/`7.1` on Services), and CodeReview policy evaluations (`GET _apis/policy/evaluations?artifactId=vstfs:///CodeReview/CodeReviewId/{projectId}/{pullRequestId}` using `policy_evaluations()` preview profile, following `continuationToken` and `x-ms-continuationtoken` exhaustively).
- Excludes stale iteration statuses (`iteration_id < latest_iteration_id`), marks standalone statuses without iteration or matching policy with `freshness: unknown` and `requirement: unknown`, keeps optional failed statuses visible, and preserves per-source errors (`statuses_error`, `policy_evaluations_error`, `source_errors`) without treating forbidden or partial collections as empty. Every page requires a `value` array, including empty and continuation pages.
- Pure classifier `classify(&Evidence) -> Readiness` enforces `blocked` > `unknown` > `pending` > `no_known_blockers`: draft, inactive, `conflicts`/`rejectedByPolicy`/`failure`, or `rejected`/`broken` required policy evaluations yield `blocked`; missing evidence, source errors, changed/unverified heads, missing `is_enabled`/`is_blocking` metadata, or unrecognized required outcomes yield `unknown`; `queued`/`running` required evaluations or `mergeStatus: queued` yield `pending`; complete clean reads with `approved`/`notApplicable` required policies yield `no_known_blockers`.
- Acceptance: unit table tests and loopback fixtures cover precedence (`blocked` > `unknown` > `pending` > `no_known_blockers`), `policy_gap` (`403` -> `unknown`, empty -> `no_known_blockers`, `conflicts` -> `blocked`), stale iterations, optional failed statuses, `x-ms-continuationtoken` paging, incomplete continuation loops, `401` statuses, changed heads, `queued`/`broken`/`notApplicable`, missing blocking metadata, draft/inactive PRs, preserved URLs/errors, and CLI/MCP parity.

FR-27: Draft publishing and auto-complete configuration
- Increment 16 of the pull request extension (plan task T16): `set_pull_request_draft` / `ado-cli set-pull-request-draft` returning `Write<PullRequest>`, and `set_pull_request_auto_complete` / `ado-cli set-pull-request-auto-complete` returning `Write<AutoCompleteState>`.
- Profile capability checks gate `isDraft` toggling (`draft_toggle`), auto-complete enabling (`auto_complete_enable`), and auto-complete clearing (`auto_complete_clear`: `NilGuid` on 6.0/7.0/7.1) before dispatch (`unsupported_operation` with `write_outcome: not_applied` when unverified).
- `set_pull_request_draft` requires an active pull request (`invalid_transition` otherwise), refuses converting to draft (`draft: true`) while `auto_complete_set_by` is set, returns `Write::unchanged` when already in the target draft state, and otherwise sends a single `PATCH` with `{"isDraft": bool}`.
- `set_pull_request_auto_complete` requires `confirm: true` (exit 3 in CLI otherwise) in both enable and disable modes. Enabling requires `strategy` (`noFastForward` | `squash` | `rebase` | `rebaseMerge`), `expected_source_commit`, caller identity (`connectionData`), a published (`is_draft: false`) active PR, and live head verification (`verify_head_with_deadline`), and writes `autoCompleteSetBy` plus `completionOptions` with `deleteSourceBranch: false`, `transitionWorkItems: false`, and `bypassPolicy: false`. Disabling forbids `strategy` and `expected_source_commit`, clears `autoCompleteSetBy` via the nil GUID encoding, and both modes read back the pull request to confirm the effective identity or its absence (`write_result_unavailable` with `write_outcome: applied` if readback fails) while warning that enabled auto-complete can merge future pushes once policies pass.
- Acceptance: loopback fixtures across 6.0/7.0/7.1 cover `auto_complete_identity` (`{"isDraft":false}`, `enabled_by == caller`, `disabled_by.is_none()`), draft-while-armed and inactive refusals, confirmation/validation/head-staleness guards, unsupported clear encoding, applied-but-readback-failed, nil-GUID clear readback, and CLI/MCP parity.

FR-28: Verified pull request completion
- Increment 17 of the pull request extension (plan task T17): `complete_pull_request` / `ado-cli complete-pull-request` returning `Write<CompletionReceipt>`.
- Requires `confirm: true` (exit 3 in CLI otherwise), an active published (`is_draft: false`) pull request with `auto_complete_set_by` absent, clean merge readiness (`no_known_blockers` from `evaluate_checks`; mapping `blocked` to `merge_conflict`/`policy_blocked` and `unknown`/`pending` to `checks_incomplete`), and a fresh pre-PATCH comparison against the checked PR. Merge status, source repository, both refs and both commits must be unchanged. Verify both live heads against the checked commits.
- Sends a single `PATCH` with `status: "completed"`, `lastMergeSourceCommit.commitId`, `completionOptions.mergeStrategy` (`noFastForward` | `squash` | `rebase` | `rebaseMerge`), optional `mergeCommitMessage`, and `deleteSourceBranch: false`, `transitionWorkItems: false`, `bypassPolicy: false`.
- Never polls after the `PATCH`: returns `state: pending` for queued/in-progress merges, `completed` when synchronously completed, or `failed` on merge failure; callers reconcile asynchronously via `get_pull_request`.
- Acceptance: loopback fixtures across 6.0/7.0/7.1 cover `completion_is_async` (403 policy gap -> 0 PATCHes, `lastMergeSourceCommit.commitId == expected`, `state == "pending"`), all four merge strategies with unsafe options forced false, confirmation/auto-complete/conflict/stale-last-head refusals, `pending -> completed` and `pending -> failed` reconciliation via separate GETs, lost acknowledgement (`write_outcome: unknown`), and CLI/MCP parity.

## 5. Non-functional requirements (NFR)

NFR-1: Testability and adapter boundaries
- Azure DevOps access is behind `AzureDevOpsClient` for Work Item, project, query, and comment operations, `DashboardClient` for dashboard REST operations, and `PullRequestClient` (with `PullRequestLinks`) for pull request operations. Test doubles and loopback HTTP tests exercise these boundaries without a live Azure DevOps service.

NFR-2: Resource and write safety
- Pull request reads count time waiting for a concurrency permit against the operation deadline. Recalculate the request timeout after admission and never dispatch an expired read. All pull request commands use the structured `configuration_error` envelope when `--json` is requested and configuration is missing.
- Dashboard requests have an 8-second per-request timeout inside a 15-second operation budget. Decoded response bodies are capped at 16 MiB. A read may be retried once when its retry delay fits the remaining budget; a write is never replayed by the dashboard adapter.
- Pull request requests have a 10-second per-request timeout inside a 30-second operation budget. Decoded JSON responses are capped at 8 MiB. At most four concurrent reads are issued; redirects are refused. A transient read may be replayed at most once when `Retry-After` fits the remaining budget; writes are dispatched once and report `write_outcome` (`not_applied` | `unknown` | `applied`).

NFR-3: Observability and logging
- The application uses `tracing` for operation logs. Dashboard operation events include the operation, REST profile, request-attempt count, elapsed time, and result classification. Pull request operation events include the operation and outcome without request or response bodies. Credentials, dashboard descriptions, widget settings, pull request content, and upstream response bodies are excluded.
- Prometheus metrics and OpenTelemetry export are not required.

NFR-4: Security
- A PAT and base URL are required after resolving supported configuration sources (section 3.1). Secrets must not appear in logs or diagnostic errors.
- A `config.yaml` file with group/world write permission (`0o022`) is refused. New configuration directories use mode `0700` on Unix, and saved secrets use mode `0600`. Existing directories are not silently changed.
- Remote endpoint URLs require HTTPS; HTTP is allowed only for loopback. URLs containing user/password information are rejected.
- Human-readable CLI output escapes unsafe control characters from Azure DevOps. JSON output is serialized as structured data.
- CI permissions are least privilege: read-only contents by default; publishing jobs grant only their required write permissions.

## 6. Architecture and design

### Components
1. `rusty_azure_devops` — the MCP server and CLI. It registers tools, handles stdio through `rmcp`, validates tool inputs, routes calls to operations, and embeds the CLI skills.
2. `azure_devops_client` — the `AzureDevOpsClient`, `DashboardClient`, and `PullRequestClient`/`PullRequestLinks` ports. `AzureSdkClient` adapts Work Item and related operations to `azure_devops_rust_api`; `AzureDashboardClient` and `AzurePullRequestClient` use dedicated `reqwest` adapters for their endpoint versions, deadlines, and write outcomes. `RetryStrategy` and `OnPremFallback` serve the existing SDK path.
3. `operations/` — shared application behavior for Work Items, links, comments, projects, queries, dashboards, widgets, and pull request discovery. MCP and CLI adapters call the same operation modules.
4. `domain/` — published DTOs, parameter validation, Work Item Patch Document construction, dashboard result contracts, and errors.
5. `config` — configuration resolution from CLI overrides, environment, and YAML files.
6. `skills/` — agent usage guides embedded in the binary and served by `ado-cli skills`.

### Dataflow
Work Item path: MCP or CLI adapter → shared operation → `AzureDevOpsClient` → SDK adapter → Azure DevOps.

Dashboard path: MCP or CLI adapter → `DashboardOperations` → `DashboardClient` → `AzureDashboardClient` → dashboard REST endpoints. The separate port preserves dashboard-specific API versions, deadlines, and write-outcome semantics.

Pull request path: MCP or CLI adapter → `PullRequestOperations` → `PullRequestClient` → `AzurePullRequestClient` → Git/pull request REST endpoints. The separate port keeps pull request API versions, bounded transport, cursor handling, and write outcomes independent of the SDK and dashboard paths.

### Design decisions
- Use the workspace `rmcp` dependency for MCP stdio transport and tool registration (section 7).
- `AzureDevOpsClient` as a trait for easily testable mock/fake implementations.
- Retry/backoff and the on-prem fallback are two separate seams in `azure_devops_client::resilience`.
- The Work Item SDK path defaults to API 6.0 for Server endpoints per ADR-0005. The dashboard client uses its own profile selection and supports 6.0, 7.0, and 7.1 with endpoint-family preview suffixes.
- The pull request client defaults to Services 7.1 and Server 6.0, accepts explicit 6.0, 7.0, and 7.1, and pins each endpoint family to a supported version (ADR-0019). An unsupported value disables only the pull request surface with `unsupported_api_version`.
- The skill content is embedded at compile time, so it is rebuilt and re-versioned with the CLI it describes.

### Crates in use
- rmcp (MCP protocol, schema validation, stdio transport)
- azure_devops_rust_api (the Azure DevOps client, `wit` and `core` features)
- tokio (async runtime)
- serde / serde_json (serialization)
- schemars (JSON schema generation for tool contracts)
- serde_yaml (config and skill frontmatter)
- clap (CLI argument parsing)
- include_dir (embedding the skill content at compile time)
- tracing (structured logging)
- thiserror (errors)
- wiremock (HTTP-level tests)

## 7. MCP transport and tool contracts

The lockfile records the resolved `rmcp` version. `ado-mcp` serves MCP over stdio; `Tool` in `crates/rusty_azure_devops/src/tools.rs` is the source of truth for the 51 published tools (21 Work Item/project/query/comment/dashboard tools plus 30 pull request tools). All tool schemas are generated from runtime DTOs and checked against both `tools/list` and `docs/schemas/`. Update and get share `get_work_item_result.schema.json`.

Subprocess tests cover initialize, tool discovery, tool calls, and protocol-version-specific behavior for the supported MCP revisions. Those tests exercise the server process and wire format; they do not establish compatibility with every MCP host. Codex CLI host acceptance is deferred.

Reference: https://docs.rs/rmcp/3.15.0/rmcp/

## 7a. WorkItem, project, query and comment tools

Successful calls keep the original object at the root of `structuredContent`.
Failures set `isError: true` and return `ok: false`, `reason`, `detail` and `hint`.
The same JSON is available as text. Each output schema accepts either the
success DTO or a failure. Argument decoding uses `invalid_input`. Operations
can report `revision_conflict`, `not_found`, `configuration_error`,
`unsupported_operation`, `upstream_unavailable`, `operation_failed` or
`write_outcome_unknown`. Unknown tool names remain JSON-RPC errors.

If a comment fails after creation, stop the sequence. Return
`comment_unconfirmed` with the created `work_item_id` and the one-based
comment position in the detail. The CLI reports the same ID and position on
stderr and exits 1. Never create a second WorkItem to reconcile a comment.

## 7b. Dashboard tool contracts

The eleven dashboard tools publish, per tool, an `inputSchema` generated from the
parameter type and an `outputSchema` generated from the envelope
`DashboardToolResult<T>`; both roots are objects, and success/refusal are
discriminated by `ok`. Inputs are closed to unknown properties; the scope is an
internally tagged object (`kind: project|team`), and `position`/`size` are
objects rather than parallel scalar flags in MCP (the CLI uses flags).

A failure carries `reason` (a stable token from the table in section 9), `detail`
(a safe sentence), `hint` (the next step), and for mutations `write_outcome`
(`not_applied` | `unknown` | `applied`) plus `retry_after_seconds` when Azure
DevOps sent a usable `Retry-After`. `write_outcome: unknown` means the change may
have landed: reconcile by reading the target, never by repeating the write.

## 7c. Pull request tool contracts

The published pull request tools (`list_repositories`, `list_branches`, `list_pull_requests`, `get_pull_request`, `create_pull_request`, `update_pull_request`, `abandon_pull_request`, `reactivate_pull_request`, `list_pull_request_threads`, `get_pull_request_thread`, `create_pull_request_thread`, `reply_pull_request_comment`, `update_pull_request_comment`, `delete_pull_request_comment`, `update_pull_request_thread`, `list_pull_request_commits`, `list_pull_request_iterations`, `list_pull_request_changes`, `get_pull_request_diff`, `list_pull_request_reviewers`, `add_pull_request_reviewer`, `remove_pull_request_reviewer`, `vote_pull_request`, `list_pull_request_work_items`, `link_pull_request_work_item`, `unlink_pull_request_work_item`, `get_pull_request_checks`, `set_pull_request_draft`, `set_pull_request_auto_complete`, `complete_pull_request`) use
`PullRequestToolResult<T>` for their output schema and the parameter DTOs for
their input schemas. Both roots are objects; success and refusal are
discriminated by `ok`. Inputs are closed to unknown properties and optional
fields are omittable but not nullable. Lists return `Page<T>` with `items` and
`next_cursor` (nullable). The CLI exposes the same fields as flags and prints
the same envelope.

Every pull request tool publishes MCP `annotations`. Read tools declare
`readOnlyHint:true`, `destructiveHint:false`, `idempotentHint:true`. Create
declares `false,false,false`; update and abandon declare `false,true,true`;
reactivation, thread status changes, draft changes and voting also declare `false,true,true` because they replace existing state. All declare `openWorldHint:true`. The
hints are advisory per the MCP specification: the server still validates scope,
status and transitions itself. Every pull request tool with an `outputSchema` returns a
conforming `structuredContent` object on success and refusal alike.

## 8. StdIO tools (Tool Contracts): schemas (descriptive)

Each tool must have an input and output JSON schema (schemars) and be described in `docs/schemas/`.

Examples (descriptive):

`create_work_item` — input:
```json
{ "project": "Demo", "type": "Task", "fields": {"System.Title": "Verify build"}, "comments": [{"text": "Ready for review"}] }
```
output:
```json
{ "id": 123, "url": "workitems/123", "fields": {"System.Title": "Verify build"} }
```

Comments: MCP reads and writes comments through the Work Item Comments API (the preferred way). Behavior:
- The comments endpoint is `GET|POST /{collection}/{project}/_apis/wit/workItems/{id}/comments`. It needs the project segment: without it the server answers 404, even for a work item with an empty thread. The client uses `ADO_DEFAULT_PROJECT` when set, and otherwise reads `System.TeamProject` from the work item. When neither yields a project it fails with an actionable error rather than a bare 404.
- On on-prem servers this endpoint accepts only `api-version=6.0-preview`, while the SDK sends `7.1-preview` and the downgrade policy rewrites it to the configured version. The client therefore bypasses the SDK for comment reads and writes on-prem.
- `create_work_item` posts comments in the creation project, even when the default differs.
- Follow continuation tokens for up to 100 pages. Reject repeated tokens or IDs, missing comment arrays and conflicting counts. Never report a partial discussion as complete.
- Use `include_comments: true` to fetch comments through the dedicated API. On-prem servers reject `$expand=Comments`. With `$expand=All`, resolve the discussion using the same API and reuse the result when `include_comments` is also true.
- On-prem Comment writes may use the alternate Basic header after an explicit 401 or 403. Only HTTP 405 or 501 permits a `System.History` patch. A missing project, 404, or lost response never triggers a second write route.

`get_work_item` — input:
```json
{ "id": 123, "fields": ["System.Title","System.AssignedTo"], "$expand": "relations", "relations_format": "ids" }
```
The result contains the WorkItem ID, revision, fields and optional Relations and comments.

`update_work_item` — input:
```json
{ "id": 123, "patch": [ {"op":"add","path":"/fields/System.Tags","value":"foo"} ] }
```
output: the updated WorkItem

`search_work_items` — input:
```json
{ "project": "optional", "wiql": "SELECT [System.Id] FROM WorkItems WHERE ...", "details": true }
```
The result contains `ids`, `total`, and `details`. The latter is null when no details were loaded.

## 9. Error handling and retry policy (details)

- A creation must return a positive ID. An update must return the requested ID. A mismatch leaves the write outcome unknown. Batch reads require each requested ID exactly once.
- SDK HTTP 400 and 422 refusals produce `invalid_input`. Keep server messages and response values out of errors.
- WorkItem read retries are independent of write handling. A lost write response produces `WriteOutcomeUnknown` with reconciliation guidance. An acknowledged on-prem comment with an unreadable response body returns the submitted text without a server ID.
- Dashboard reads honor a usable `Retry-After` when one replay fits inside the remaining operation budget. Dashboard writes are never replayed.
- Work Item revision conflicts are returned as structured errors. Dashboard revision conflicts use the stable `revision_conflict` reason and require a fresh read before another write.
- Input validation is reported as an MCP tool error with structured content; the server does not use HTTP status codes for stdio tool results.
- Dashboard operations use their own classification (`invalid_input`, `configuration_error`, `unauthenticated`, `access_denied`, `not_found`, `scope_unverified`, `confirmation_required`, `revision_conflict`, `revision_unavailable`, `layout_conflict`, `widget_type_unavailable`, `unsupported_configuration`, `unsupported_api_version`, `unsupported_operation`, `upstream_rejected`, `upstream_unavailable`, `throttled`, `response_too_large`, `write_outcome_unknown`, `write_result_unavailable`). A read may be replayed once inside the operation budget; a write is dispatched once and never replayed.
- Pull request operations use the shared tokens above plus the pull request-specific tokens `duplicate_pull_request`, `invalid_transition`, `stale_source`, `stale_anchor`, `identity_unavailable`, `ambiguous_relation`, `policy_blocked`, `checks_incomplete`, and `merge_conflict`. A read may be replayed at most once; a write is dispatched once and reports `write_outcome` (`not_applied`, `unknown`, or `applied`). `retry_after_seconds` is emitted only when Azure DevOps sent a usable `Retry-After`.

## 10. Verification status

Automated tests use unit fakes, `wiremock` HTTP servers, sanitized fixtures, CLI subprocesses, and MCP stdio subprocesses. They cover request routing, API-version selection for 6.0/7.0/7.1, dashboard and widget CRUD contracts, pull request repository/branch discovery, pull request search, creation, editing, lifecycle, review threads, comment moderation, thread resolution and revision history, scoped cursors, bounded reads and write outcomes, result classification, schemas, command parity, and shipped skills. The normal CI checks formatting, Clippy, workspace tests, and coverage on Linux.

A Server 2020 session exercised dashboard and widget CRUD. The dashboard client also contains API-profile fixtures for 7.0 and 7.1, but fixtures and wire tests are not live-server acceptance. Server 2022/API 7.0 acceptance, Codex CLI host compatibility, and portal rendering are deferred. Query Tile settings therefore remain opaque; the implementation does not claim that a successful REST write renders as expected in the portal.

Pull request operations across PR-1 through PR-5 (all 30 tools) are verified by loopback HTTP fixtures across API profiles `6.0`, `7.0`, and `7.1` (fixture-tested only; no live-server or on-prem E2E acceptance has been recorded yet):
- PR-1 (Discovery & authoring): `6.0` fixture-tested, `7.0` fixture-tested, `7.1` fixture-tested.
- PR-2 (Discussion & comment moderation): `6.0` fixture-tested, `7.0` fixture-tested, `7.1` fixture-tested.
- PR-3 (Commits, iterations, inline anchors & bounded diffs): `6.0` fixture-tested (with `supportsIterations: false` refusal tested as `unsupported_operation`), `7.0` fixture-tested, `7.1` fixture-tested.
- PR-4 (Reviewers, WorkItem artifact links & authenticated voting): `6.0` fixture-tested, `7.0` fixture-tested, `7.1` fixture-tested.
- PR-5 (Readiness checks, draft publishing, auto-complete & completion): `6.0` fixture-tested, `7.0` fixture-tested, `7.1` fixture-tested (unverified clear encoding gated as `unsupported_operation`).

Windows CLI CI acceptance is deferred. Performance testing is not part of the project checks.

## 11. Risks and limitations

- Azure DevOps Server installations can support different REST API profiles. The dashboard adapter accepts 6.0, 7.0, and 7.1; deployment compatibility depends on the actual server and permissions.
- Dashboard APIs use preview endpoint versions. The local wire tests do not replace acceptance against each target server release.
- Pull request endpoints require Code (Read) and, for pull request writes such as creation, metadata edits, lifecycle changes, review threads and comment moderation, Code (Read & Write) scopes; Work Item or dashboard permissions do not grant repository access. On-prem servers may answer `401` when the scope or version is wrong. Pull request routes on Server are fixture-tested only; live E2E against a specific Server release has not been recorded.
- Dashboard and widget writes are not transactional as a group. A multi-widget dashboard setup can leave confirmed partial state; callers must reconcile by reading before continuing.
- Widget settings are opaque. A successful API response does not prove that the Azure DevOps portal renders a widget or its configuration correctly.
- Work Item attachments are not supported.

## 12. References

- Azure DevOps REST API: https://learn.microsoft.com/en-us/rest/api/azure/devops/
- Azure DevOps Work Item Tracking API: https://learn.microsoft.com/en-us/rest/api/azure/devops/wit/
- Azure DevOps Dashboard API: https://learn.microsoft.com/en-us/rest/api/azure/devops/dashboard/
- Azure DevOps Git (Repositories/Pull Requests) API: https://learn.microsoft.com/en-us/rest/api/azure/devops/git/
- Pull request design: `docs/pull-requests-design.md`; ADR-0019: `docs/adr/0019-pull-request-boundary.md`
- `rmcp` 3.15.0: https://docs.rs/rmcp/3.15.0/rmcp/
- MCP specification: https://modelcontextprotocol.io/specification/
- Architecture Decision Records: `docs/adr/`
