# MCP stdio audit, 2026-12-29

Scope covers the shipped `ado-mcp` process, the 51 tool descriptors, their
argument and result contracts, and the embedded MCP and CLI guides. The
reference is [MCP 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28/server/tools).
The audit includes legacy handshakes from 2024-11-05 through 2025-11-25.
It does not cover HTTP transport, hosted agent compatibility or a live Azure
DevOps deployment.

## Findings and disposition

| Area | Observed before the fix | Verified behavior |
|---|---|---|
| Discovery | Both lifecycles identified the SDK as the server. | Legacy initialization and modern discovery report `ado-mcp` and the package version. |
| Arguments | Nine tools allowed unknown keys. A misspelled `expectedRev` could send an unguarded write. | All 51 reject unknown top-level arguments before backend dispatch. Custom WorkItem field names and the documented link comment shorthand remain valid. |
| Definitions | Published schemas permitted missing IDs, titles, update data and incomplete saved-query selectors. | The schema and dispatch tests cover invalid inputs and valid alternatives. Descriptions distinguish WIQL from saved queries, WorkItem from PR discussions, and explain write recovery. |
| Results | Ten tools returned text-only failures despite the project's structured error contract. | The original success shapes remain intact. Failure JSON in text and structured content agrees with the published schemas. A nonexistent tool yields JSON-RPC -32602. |
| Partial writes | A failed follow-up comment lost the ID of an already-created WorkItem. | Both adapters report the ID and stop the sequence. MCP reports `comment_unconfirmed`. Rust callers of `WorkItemOperations::create_work_item` now receive `CreateWorkItemError`, distinguishing creation from comment failure. |
| Reconciliation | A partial discussion or stale Relation snapshot could appear complete. | Both profiles follow comment tokens and reject incomplete pages. An old readback leaves the applied-write warning visible. |
| Error details | SDK errors exposed upstream values. | CLI and stdio tests use synthetic markers to detect leaks. Rejected field values map to `invalid_input`. |
| Annotations | Ten descriptors lacked hints. Four PR state changes were marked additive. | All four hints are explicit for all 51 tools. There are 24 reads, 9 additive writes and 18 potentially destructive writes. All contact an external service. |
| Progressive disclosure | Discovery repeated the inventory. CLI guides existed, but MCP could not serve them. The CLI entry point repeated command recipes. | Discovery points to one MCP guide. Five references cover the 51 tools. The CLI guides link to separately loadable references. |

[Tool annotations](https://modelcontextprotocol.io/specification/2026-07-28/schema#toolannotations)
and the [Skills extension](https://modelcontextprotocol.io/extensions/skills/overview)
are optional. Missing hints and guides were usability findings. The explicit
classification is conservative for tools with multiple actions. Hints do
not authorize writes. Structured error reasons are a project guarantee
beyond the protocol's `isError` signal.

## Verification

The subprocess tests exercise modern requests and legacy negotiation. They
compare all 51 published input/output pairs with the server, including the
shared WorkItem read/update result. All 51 refusal paths receive malformed
arguments. Representative successful calls and write outcomes use loopback
HTTP fixtures. This does not exercise every successful operation end to end.

[Progressive disclosure](https://agentskills.io/specification#progressive-disclosure)
uses manifest metadata, then the entry point, then one reference. Tests
verify file integrity, frontmatter, exact URI matching and isolation from
CLI overrides. Modern and legacy missing-resource codes follow their
respective [2026](https://modelcontextprotocol.io/specification/2026-07-28/server/resources)
and [2025](https://modelcontextprotocol.io/specification/2025-11-25/server/resources)
contracts.

Run locally from the workspace root with no real token or VPN.

```sh
cargo test --workspace --locked
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo fmt --all -- --check
git diff --check
```
