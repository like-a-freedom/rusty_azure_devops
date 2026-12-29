# Command surface

Every `ado-cli` command, one per line. The line format is fixed: each
command starts a line with `ado-cli `, so the drift guard can read this
file directly.

ado-cli login --base-url https://host/tfs/Coll --token-stdin
ado-cli logout
ado-cli status --json
ado-cli list-projects --json
ado-cli get-work-item 42 --json
ado-cli create-work-item --project P --type Task --title T
ado-cli update-work-item 42 --field 'System.Tags=urgent'
ado-cli manage-link add 42 43 --link-type System.LinkTypes.Related
ado-cli search P --wiql "SELECT [Id] FROM WorkItems" --details
ado-cli comments 42 --json
ado-cli add-comment 42 'Build passed'
ado-cli get-query-results --project P --query-id GUID
ado-cli list-teams --project P
ado-cli list-dashboards --project P --name-contains release
ado-cli get-dashboard D --project-id UUID --scope project
ado-cli create-dashboard --project-id UUID --scope project --name 'Release sync'
ado-cli update-dashboard D --project-id UUID --scope project --if-revision 7 --name 'Release sync 2027'
ado-cli delete-dashboard D --project-id UUID --scope project --if-delete-revision TOKEN --confirm-name 'Release sync'
ado-cli list-dashboard-widget-types --project-id UUID --search 'Query Tile'
ado-cli get-dashboard-widget D W --project-id UUID --scope project --include-settings
ado-cli add-dashboard-widget D --project-id UUID --scope project --contribution-id ID --name NAME --row 0 --column 0 --rows 1 --columns 1
ado-cli update-dashboard-widget D W --project-id UUID --scope project --if-revision 3 --row 1 --column 0
ado-cli delete-dashboard-widget D W --project-id UUID --scope project --if-revision 3 --confirm-name NAME
ado-cli list-repositories --project P --limit 50
ado-cli list-branches --project P --repository R --prefix release/
ado-cli list-pull-requests --project P --repository R --status all --limit 50
ado-cli get-pull-request --project P --repository R --pull-request-id 42
ado-cli create-pull-request --project P --repository R --source feature/x --target main --title T --description D
ado-cli update-pull-request --project P --repository R --pull-request-id 42 --title T
ado-cli abandon-pull-request --project P --repository R --pull-request-id 42 --confirm
ado-cli reactivate-pull-request --project P --repository R --pull-request-id 42
ado-cli list-pull-request-threads --project P --repository R --pull-request-id 42 --status active
ado-cli get-pull-request-thread --project P --repository R --pull-request-id 42 --thread-id 7
ado-cli create-pull-request-thread --project P --repository R --pull-request-id 42 --content C
ado-cli reply-pull-request-comment --project P --repository R --pull-request-id 42 --thread-id 9 --parent-comment-id 1 --content C
ado-cli update-pull-request-comment --project P --repository R --pull-request-id 42 --thread-id 9 --comment-id 8 --content C
ado-cli delete-pull-request-comment --project P --repository R --pull-request-id 42 --thread-id 9 --comment-id 8 --confirm
ado-cli update-pull-request-thread --project P --repository R --pull-request-id 42 --thread-id 9 --status fixed
ado-cli list-pull-request-commits --project P --repository R --pull-request-id 42 --limit 50
ado-cli list-pull-request-iterations --project P --repository R --pull-request-id 42 --limit 50
ado-cli list-pull-request-changes --project P --repository R --pull-request-id 42 --iteration 2 --compare-to 0
ado-cli get-pull-request-diff --project P --repository R --pull-request-id 42 --iteration 2 --compare-to 0 --change-tracking-id 3
ado-cli list-pull-request-reviewers --project P --repository R --pull-request-id 42 --limit 50
ado-cli add-pull-request-reviewer --project P --repository R --pull-request-id 42 --reviewer-id 30000000-0000-4000-8000-000000000001
ado-cli remove-pull-request-reviewer --project P --repository R --pull-request-id 42 --reviewer-id 30000000-0000-4000-8000-000000000001 --confirm
ado-cli vote-pull-request --project P --repository R --pull-request-id 42 --vote approve --expected-source-commit 0123456789abcdef0123456789abcdef01234567
ado-cli list-pull-request-work-items --project P --repository R --pull-request-id 42 --limit 50
ado-cli link-pull-request-work-item --project P --repository R --pull-request-id 42 --work-item-id 77
ado-cli unlink-pull-request-work-item --project P --repository R --pull-request-id 42 --work-item-id 77 --confirm
ado-cli get-pull-request-checks --project P --repository R --pull-request-id 42
ado-cli set-pull-request-draft --project P --repository R --pull-request-id 42 --draft false
ado-cli set-pull-request-auto-complete --project P --repository R --pull-request-id 42 --enabled true --strategy squash --expected-source-commit 0123456789abcdef0123456789abcdef01234567 --confirm
ado-cli complete-pull-request --project P --repository R --pull-request-id 42 --strategy squash --expected-source-commit 0123456789abcdef0123456789abcdef01234567 --confirm
ado-cli skills get core
ado-cli help skills

## Authentication

`ado-cli login` saves a PAT and the server URL to
`~/.config/rusty_azure_devops/config.yaml` (mode 0600). It is CLI-only, with
no MCP tool behind it.

Resolution order, highest first: `--token`, `--token-stdin`, the `ADO_TOKEN`
environment variable, then a hidden prompt (TTY only).

For automation, prefer the environment variable or `--token-stdin` over
`--token`: an argument is visible in `ps` and in shell history.

`ado-cli login` refuses to overwrite an existing config without `--force`.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Success |
| 1 | Runtime failure |
| 2 | Usage error |
| 3 | Confirmation required: re-run `login` with `--force`, or supply the exact `--confirm-name` for a dashboard delete |

## JSON output

For `login`, `logout` and `skills`, `--json` writes operational errors to
stderr. The error object contains `ok: false`, `reason`, `detail` and `hint`.
Stdout stays empty. The `reason`
is a stable token: `missing_value`, `confirmation_required`,
`validation_failed`, `not_logged_in`, `io_error`, `skill_not_found`,
`reference_not_found`. The exit code is 1, except `confirmation_required`,
which exits 3. For login, the next call needs `--force`; for a dashboard delete,
the next call needs the exact observed `--confirm-name`.

**Usage errors are not JSON.** An unknown flag, a missing argument, or
`--full` together with `--ref` produces clap's plain-text usage message on
stderr with exit code 2, with or without `--json`.

Success output uses `{"ok":true,...}` for the CLI-only commands (`login`,
`logout`, `skills`). The WorkItem commands that mirror an MCP tool return the
bare result object. A WorkItem failure can write plain text to stderr even
with `--json`. Check the exit code before parsing stdout.

Dashboard and pull request commands with `--json` use `{"ok":true,"data":...}` on stdout and, for a
refusal, `{"ok":false,"reason","detail","hint","write_outcome"?,
"retry_after_seconds"?}` on stderr with an empty stdout. That is the same
object the MCP tools return, so an agent can use one parser for both. `write_outcome` is `not_applied`,
`unknown` or `applied`; an `unknown` outcome means the change may have landed and
must be reconciled by reading the target, not by repeating the write.

Every pull request command reports missing configuration with the same
`configuration_error` envelope.

For WorkItem and Comment writes, a `write outcome unknown` error means the
server may have applied the change. Search for a new WorkItem or read the
existing WorkItem and its discussion before retrying.

If creation reports a WorkItem ID and an unconfirmed comment number, the
WorkItem exists. Later comments were not attempted. Check the discussion
with `ado-cli comments <ID>` and inspect System.History on Server. Post only
missing comments. Never repeat the create to recover a comment.

## Command details

### `ado-cli status`

Connection health, project count, and the configured default project.
`--show-secrets` adds the non-sensitive config summary (token presence, base
URL, default project). It never prints the token.

### `ado-cli list-projects`

Lists team projects. `--offset` and `--limit` page through a large list.

### `ado-cli get-work-item`

Returns a curated field set by default: id, rev, type, state, title,
assignee, dates, tags, team project.

- `--fields` selects specific fields, `--fields '*'` returns all.
- `--description` includes `System.Description`, converted from HTML to
  Markdown.
- `--comments` fetches the discussion thread.
- `--expand relations` or `--expand All` includes Relations. Use `--format urls` to retain full URLs or `--format ids` for WorkItem IDs.

The Markdown that `--description` returns can be fed straight back into
`--description` or `--field 'System.Description=...'` on create and update;
it is converted back to HTML on the way out.

### `ado-cli create-work-item`

Requires `--project`, `--type`, and `--title`. `--field` sets any field by
reference name and may be repeated. `--relation` adds a relation at creation
time; `--comment` adds a discussion comment.

### `ado-cli update-work-item`

`--field KEY=VALUE` generates a `replace` op and may be repeated.
`--patch` takes a JSON Patch array for anything `--field` cannot express.
`--expected-rev` guards against overwriting a concurrent edit: pass the
revision you read, and the update fails on a mismatch.

`--field` **overwrites**. To set a field to a new value, pass the whole new
value.

### `ado-cli manage-link`

`add` creates a relation, `remove` deletes one. The action, the source ID,
and the target are positional:

```
ado-cli manage-link add 42 43 --link-type System.LinkTypes.Related --comment linked
ado-cli manage-link remove 42 43 --link-type System.LinkTypes.Related
```

Link types: `System.LinkTypes.Related` (the default),
`System.LinkTypes.Hierarchy-Forward`, `System.LinkTypes.Dependency-Forward`,
`Microsoft.VSTS.Common.Implementation`, `Hyperlink`.

For `Hyperlink`, pass `--link-type Hyperlink` and the entire URL. A numeric
suffix does not identify a hyperlink. Removal stops if multiple Relations
match. Read with `--format urls` and check the exact target.

Removal requires a matching WorkItem ID and a positive revision from the
read that supplied the Relation index. On conflict, read
the WorkItem again before deciding whether to remove the Relation. A success
with a readback warning means the change was applied. Re-read with
`--expand relations` to see the current list.

### `ado-cli search`

Pass the project as the first positional argument or omit it to use the
configured default. Use `--wiql` for the query. `--limit` caps the number of
distinct IDs. `--details` fetches records with Relations, `--format urls`
keeps full Relation URLs, and `--description` includes `System.Description`.
The terminal lists Relations under each result. Use `--json` for all fields.

### `ado-cli comments` and `ado-cli add-comment`

`comments` reads the discussion thread of a work item. `add-comment` appends
to it. On Azure DevOps Server, `add-comment` falls back to `System.History`
only when the server explicitly rejects the comments route as unsupported.
`comments` has no such fallback and reports the failure.
The client reads up to 100 pages. If it cannot verify the full discussion,
check Azure DevOps before posting again. Comments sent during creation use
the project from `create-work-item`.

### `ado-cli get-query-results`

Runs a saved query, by `--url` or by `--project` plus `--query-id GUID`.
`--offset` and `--limit` page through the results. Both `_queries/query/GUID`
and `_queries/query-edit/GUID` URL shapes are accepted.

### `ado-cli skills`

Run `ado-cli skills list` to discover guides and `ado-cli skills get <NAME>` to
read an entry point. Add `--ref references/<file>.md` to load one reference.
Use `--full` to load all references or `ado-cli skills path` to see the catalog source.

### `ado-cli list-repositories` and `ado-cli list-branches`

Read-only discovery for Azure Repos pull requests. `list-repositories`
lists Git repositories in a project; `list-branches` lists branch heads
under `refs/heads/` in one repository.

- `--project` is a project name or non-nil GUID; `--repository` is a
  repository name or GUID resolved inside that verified project. Names are
  resolved to canonical GUIDs before any branch request.
- `--prefix` narrows branches to a branch-name prefix such as `release/`.
  It is not a full ref: `refs/heads/...` and `heads/...` are refused.
- `--limit` is 1..100 (default 50). `--cursor` is the opaque token from a
  previous page's `next_cursor` (human output prints `Next cursor:`). Omit it
  on the first page. A cursor is bound to the API profile, operation,
  project, repository and prefix; using it with another scope fails with
  `invalid_input` before reading that scope.
- Branches return full 40-character SHA-1 object IDs and full
  `refs/heads/...` names. Refs outside `refs/heads/` or outside the prefix
  are excluded.

### `ado-cli list-pull-requests` and `ado-cli get-pull-request`

Read-only search and inspection of pull requests.

- `list-pull-requests` needs `--project`. `--repository` narrows the search
  to one repository (name or GUID); without it the whole project is searched.
- `--status` is `active` (default), `abandoned`, `completed` or `all`.
- `--creator-id` and `--reviewer-id` take identity GUIDs. `--source` and
  `--target` take a short (`feature/x`) or full (`refs/heads/feature/x`)
  branch name. Tags and other namespaces are refused with `invalid_input`.
- `--limit` is 1..100 (default 50). `--cursor` is the opaque `next_cursor`
  of the previous page. A cursor is bound to the project, repository and
  every filter, so changing a filter needs a new first page.
- List items carry a description preview of at most 400 characters and
  `description_truncated`. Read the pull request for the full text.
- `get-pull-request` needs `--project`, `--repository` and
  `--pull-request-id`. It returns the full description, source and target
  commit IDs, merge status, reviewers with votes, auto-complete and
  completion settings when present. Absent upstream values stay absent.
- A pull request that belongs to another repository or project than the one
  addressed is refused with `scope_unverified`.

### `ado-cli create-pull-request`

Create one pull request between two existing branches of one repository.

- `--project`, `--repository`, `--source`, `--target` and `--title` are
  required. Source and target take a short (`feature/x`) or full
  (`refs/heads/feature/x`) name, are normalized to `refs/heads/...`, and must
  differ. Both branches must exist in the verified repository.
- `--title` is 1..400 characters on a single line. `--description` is literal
  Markdown of at most 4000 characters. `--draft` creates the pull request as a
  draft (default: published).
- The command refuses with `duplicate_pull_request` before writing when an
  active pull request already connects the exact branch pair.
- The write is a single POST and is never retried. Success prints
  `write_outcome: applied` beside the new pull request. A lost response is
  `write_outcome_unknown` with `write_outcome: unknown`; search by branch pair
  instead of repeating the create. A 2xx response with an unreadable body is
  `write_result_unavailable` with `write_outcome: applied`; search by branch
  pair to confirm the stored pull request before acting again.

### `ado-cli update-pull-request`

Edit the title, description or target branch of an active pull request.

- `--project`, `--repository` and `--pull-request-id` select the pull request.
  Supply at least one of `--title`, `--description` or `--target`; an empty
  `--description ''` clears the text.
- Only supplied fields are sent. The source branch is immutable. `--target`
  must exist and differ from the source branch. A target equal to the current
  branch is ignored when other fields change and refused when it is the only
  change.
- The command reads the pull request first and refuses anything that is not
  active with `invalid_transition`. The PATCH is sent once; a lost response is
  `write_outcome_unknown` with `write_outcome: unknown`. Read the pull request
  before editing again.

### `ado-cli abandon-pull-request` and `ado-cli reactivate-pull-request`

Move a pull request between active and abandoned. It is never deleted; its ID
and history are kept. A completed pull request is terminal.

- `abandon-pull-request` requires `--confirm`. Without it the command refuses
  with `confirmation_required`, exits 3 and touches nothing.
- `reactivate-pull-request` takes no confirmation.
- A transition from the wrong state is `invalid_transition` before the PATCH.
  A lost response is `write_outcome_unknown`; read the pull request before
  acting again.

### `ado-cli list-pull-request-threads`, `get-pull-request-thread` and `create-pull-request-thread`

Read and start review threads on a pull request.

- `list-pull-request-threads` filters by `--status` (`active`, `fixed`,
  `wont-fix`, `closed`, `by-design`, `pending`) and omits fully deleted threads
  unless `--include-deleted` is set. Deleted comment content is never returned,
  but the tombstone and its parent link stay so replies remain connected.
  Paging is local over the filtered list; `--limit` is 1..100 and `--cursor`
  is bound to the pull request, status and include-deleted choice.
- `get-pull-request-thread` returns one thread with system events, timestamps
  and any code anchor. Unknown upstream statuses are preserved.
- `create-pull-request-thread` starts a general or inline thread with one
  text root comment (`--content`, 1..10000 characters, literal Markdown).
  Omit `--anchor-*` for a general thread, or supply all nine flags
  (`--anchor-iteration`, `--anchor-compare-to`, `--anchor-change-tracking-id`,
  `--anchor-path`, `--anchor-side` `left`|`right`, `--anchor-start-line`,
  `--anchor-start-offset`, `--anchor-end-line`, `--anchor-end-offset`) for an
  inline comment on the latest iteration. Stale iterations are refused with
  `stale_anchor`; missing sides or mismatched paths are refused with
  `invalid_input`; inactive pull requests refuse with `invalid_transition`.
  The POST is sent once; a lost response is `write_outcome_unknown`, so read
  the threads before posting again.

### `ado-cli reply-pull-request-comment`, `update-pull-request-comment` and `delete-pull-request-comment`

Moderate comments inside a review thread of an active pull request.

- `reply-pull-request-comment` needs `--thread-id`, `--parent-comment-id` and
  `--content` (1..10000 characters). The parent must be a live text comment in
  that thread; the reply is sent once.
- `update-pull-request-comment` and `delete-pull-request-comment` need
  `--thread-id` and `--comment-id`. Only the authenticated author's live text
  comments can be changed; system events, deleted comments and other authors'
  comments are refused (`access_denied` or `invalid_transition`).
- `delete-pull-request-comment` requires `--confirm`. Without it the command
  refuses with `confirmation_required`, exits 3 and touches nothing. The
  result names whether the comment or thread remained as a tombstone.
- Ownership is resolved through `connectionData`; when the authenticated user
  cannot be read the command refuses with `identity_unavailable` before any
  write.

### `ado-cli update-pull-request-thread`

Resolve, reopen or retag a review thread.

- `--status` accepts `active` (reopen), `fixed` (resolve), `wont-fix`,
  `closed`, `by-design` or `pending`. Any other value is a usage error
  (exit 2).
- The PATCH carries only `status`. The pull request must be active; a deleted
  thread is refused with `invalid_transition`. A lost response is
  `write_outcome_unknown`; read the thread before repeating.

### `ado-cli list-pull-request-commits`, `list-pull-request-iterations` and `list-pull-request-changes`

Read the revision history of a pull request.

- `list-pull-request-commits` returns full SHA-1 commit IDs with author,
  committer, message and subject. `list-pull-request-iterations` returns each
  iteration's source, target and common commits.
- `list-pull-request-changes` needs `--iteration` (at least 1). `--compare-to`
  is an earlier iteration, or `0` (default) for the common base. Each change
  carries a tracking ID, type, old and new paths, object IDs and folder flag.
- List paging is local: `--limit` is 1..100 and `--cursor` is bound to the
  pull request and, for changes, to the iteration comparison. The upstream
  change pages are followed to exhaustion before paging.
- Malformed commit or object IDs are refused with `upstream_rejected` rather
  than repaired.

### `ado-cli get-pull-request-diff`

Render a deterministic UTF-8 unified diff with three context lines for one
tracked change in an iteration comparison.

- Resolves the old and new commits from `--iteration` and `--compare-to`
  (`0` by default for the common base), locates `--change-tracking-id` in the
  change list, and fetches Git Items at those exact commits (using an empty
  side for add/delete).
- Each side is capped at 512 KiB, generated patch output at 1 MiB, and LCS work
  at 2,000,000 cells. Binary, non-UTF-8, LFS, submodule, `size_limit`, and
  `work_limit` changes return metadata with `omission_reason` and no
  `unified_diff`; patches are never truncated. Folders are refused with
  `invalid_input`.

### `ado-cli list-pull-request-reviewers`, `add-pull-request-reviewer` and `remove-pull-request-reviewer`

Inspect and manage reviewer assignments on a pull request.

- `list-pull-request-reviewers` lists assigned reviewers, their `is_required`
  and `is_container` flags, recorded votes, and group attribution (`voted_for`),
  with local `--limit`/`--cursor` paging.
- `add-pull-request-reviewer` assigns an explicit reviewer GUID to an active
  pull request with initial vote `0` and `--required` (`false` by default). An
  existing compatible assignment keeps its vote (`write_outcome: not_applied`,
  no `PUT`); an incompatible assignment or missing `is_required` flag is
  refused.
- `remove-pull-request-reviewer` requires `--confirm` (exit 3 otherwise).
  Policy-required reviewers (`is_required: true`) and entries without a
  verified `is_required` flag are refused before any `DELETE`.

### `ado-cli vote-pull-request`

Cast or reset the authenticated caller's reviewer vote on an active pull request.

- `--vote` accepts `approve` (`10`), `approve_with_suggestions` (`5`),
  `reset` (`0`), `wait` (`-5`), or `reject` (`-10`).
- `--expected-source-commit` must be a 40-character hexadecimal SHA-1 matching
  both the pull request `source_commit_id` and the live source branch head
  before the PUT (`stale_source` otherwise, zero PUTs).
- Caller identity is resolved from `connectionData` (`identity_unavailable` if
  missing) and group/container impersonation is refused.
- After the single PUT, reviewers and source head are re-read; post-write head
  drift is reported in `head_changed_after_vote` and `observed_source_commit`
  without retrying.

### `ado-cli list-pull-request-work-items`, `link-pull-request-work-item` and `unlink-pull-request-work-item`

Inspect and manage explicit pull request artifact links on same-project Work Items.

- `list-pull-request-work-items` lists Git pull request work-item
  associations with local `--limit`/`--cursor` paging.
- `link-pull-request-work-item` and `unlink-pull-request-work-item` verify the
  Work Item belongs to the same project (`System.TeamProject`), guard the WIT
  `application/json-patch+json` edit with a `/rev` test, and refuse
  cross-project Work Items (`scope_unverified`) or duplicate matching relations
  (`ambiguous_relation`) before patching.
- Duplicate links and already absent explicit relations return
  `write_outcome: not_applied` with zero PATCH requests.
- `unlink-pull-request-work-item` requires `--confirm` (exit 3 otherwise).
  Results report `explicit_relation_present` separately from `git_associated`
  because commit-derived associations may remain after removing the explicit link.

### `ado-cli get-pull-request-checks`

Evaluate merge readiness from PR state, live source/target branch heads,
current PR statuses, and CodeReview policy evaluations.

- Classifies readiness with precedence `blocked` > `unknown` > `pending` >
  `no_known_blockers`.
- Excludes stale iteration statuses (`iteration_id < latest_iteration_id`),
  keeps optional failures visible, preserves `target_url`/`details_url` and
  per-source errors, and never treats forbidden (`401`/`403`) or incomplete
  pages as empty.

### `ado-cli set-pull-request-draft` and `set-pull-request-auto-complete`

Publish or convert an active pull request's draft state, or arm/clear
auto-complete for the authenticated caller.

- `set-pull-request-draft` takes `--draft false` to publish or `--draft true`
  to convert back to draft. Inactive pull requests fail with
  `invalid_transition`, and converting to draft while auto-complete is enabled
  is refused until auto-complete is disabled explicitly.
- `set-pull-request-auto-complete` requires `--confirm` (exit 3 otherwise) in
  both `--enabled true` and `--enabled false` modes. Enabling requires caller
  identity, a published active pull request, `--strategy` (`noFastForward`,
  `squash`, `rebase`, `rebaseMerge`), and `--expected-source-commit`; disabling
  forbids `--strategy` and `--expected-source-commit`.
- Both modes read back the pull request to verify `auto_complete_set_by` (and
  absence on disable). When enabled, auto-complete can merge **future pushes**
  to the source branch automatically once all policies pass.

### `ado-cli complete-pull-request`

Complete a published active pull request with auto-complete disabled.

- Requires `--confirm` (exit 3 otherwise), `--strategy` (`noFastForward`,
  `squash`, `rebase`, `rebaseMerge`), and `--expected-source-commit`, plus
  optional `--merge-message`.
- Verifies `no_known_blockers` via `get-pull-request-checks` (`policy_blocked`,
  `merge_conflict`, or `checks_incomplete` otherwise) and re-checks both branch names, commits and live
  heads right before dispatching one PATCH.
- Never deletes source branches, transitions WorkItems, bypasses policies, or
  polls indefinitely; an accepted asynchronous merge returns `state: pending`
  to reconcile via `ado-cli get-pull-request`.

All discovery, read, authoring, lifecycle and discussion commands use the shared envelope. Their reason tokens include
`invalid_input`, `configuration_error`, `unauthenticated`, `access_denied`,
`not_found`, `scope_unverified`, `unsupported_api_version`,
`unsupported_operation`, `upstream_rejected`, `upstream_unavailable`,
`throttled`, `response_too_large`, `revision_conflict`,
`revision_unavailable`, `duplicate_pull_request`, `invalid_transition`,
`stale_source`, `stale_anchor`, `identity_unavailable`,
`ambiguous_relation`, `policy_blocked`, `checks_incomplete`,
`merge_conflict`, `write_outcome_unknown`, `write_result_unavailable` and
`confirmation_required`. A read returns only the applicable read tokens; a
create adds `duplicate_pull_request`; the writes add `write_outcome_unknown`
and `write_result_unavailable`; update and the lifecycle commands add
`invalid_transition`, and update also reports `revision_conflict`.
`abandon-pull-request` can report `confirmation_required`; discussion writes
add `invalid_transition`, and comment moderation also reports `access_denied`
and `identity_unavailable`. The pull request reference lists the recovery step
for each.

### Dashboard commands

Dashboard operations need the dashboard scope on the PAT. Azure DevOps Server
labels it **Team Dashboard**: `Read` to list and read, `Read & manage` to
write (`vso.dashboards` / `vso.dashboards_manage` on cloud). A Server without it
answers `401` with an empty body while work item reads still work; the CLI
reports `unauthenticated`.

Selection rules:

- Commands that read or change a dashboard or widget require an explicit scope:
  `--project-id <UUID> --scope project|team`, plus `--team-id <UUID>` for a
  team. `list-dashboards` is discovery: `--project` selects a project and its
  default `--scope-kind all` includes project and team dashboards there. A
  default project is not an implicit target for object commands.
- Two dashboards may share a name. Carry the scope and the ID forward, never
  the name alone.
- `get-dashboard` returns `revision` (for `--if-revision`) and, when every
  required revision is available for the full snapshot, `delete_revision` (for
  `--if-delete-revision`). See the dashboards reference for how a missing
  widget revision is handled by each mutation.
- `update-dashboard` and `update-dashboard-widget` write only the flags you
  pass. An update that matches the stored object reports `changed: false` and
  writes nothing.
- `delete-dashboard` and `delete-dashboard-widget` compare the confirmation
  name literally, then re-read the object and compare the revision. The CLI
  prompts only when stdin is a terminal and `--json` is off; otherwise
  `--confirm-name` is required, and the refusal exits 3.

Grid coordinates are zero-based from the top-left corner on every profile; the
CLI translates them to the basis the server stores (a Server stores the first
cell as 1/1). `--row/--column` place the widget, `--rows/--columns` size it. Both must be offered by the
widget type (`list-dashboard-widget-types`), and the target cells must be free:
touching edges are allowed, overlap is refused before the write.

Configuration flags:

| Flag | Meaning |
|---|---|
| (none) | Let the widget apply its own defaults |
| `--settings-file FILE` | Opaque settings payload passed through unchanged; `-` reads stdin (piped only), at most 64 KiB |
| `--clear-settings` | Update only, and refused: a Server answers `200` and keeps the stored settings |
| `--settings-version MAJOR.MINOR.PATCH` | Settings format version; requires a file or `--clear-settings` |

Reason tokens specific to these commands: `scope_unverified`,
`revision_conflict`, `revision_unavailable`, `layout_conflict`,
`widget_type_unavailable`, `unsupported_configuration`,
`unsupported_api_version`, `unsupported_operation`, `write_outcome_unknown`,
`write_result_unavailable`. The generic ones (`invalid_input`,
`configuration_error`, `unauthenticated`, `access_denied`, `not_found`,
`throttled`, `upstream_rejected`, `upstream_unavailable`,
`response_too_large`, `confirmation_required`) keep their meaning.

Recovery after a broken run: a dashboard is built from independent writes. Keep
the IDs of what was confirmed, then reconcile from observed state. For
`write_outcome_unknown` or `write_result_unavailable`, a create may have no
returned ID: search with `list-dashboards`; for an add, inspect its parent with
`get-dashboard`; for update or delete, read the object by ID. Do not repeat the
write blindly. If multiple candidates make the result ambiguous, report the
ambiguity before writing again.
