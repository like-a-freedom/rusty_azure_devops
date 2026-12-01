# Dashboard REST client boundary

**Status:** accepted

## Context

The generated `azure_devops_rust_api` Dashboard client is not a safe fit for
the dashboard contract in this repository. Its generated routes require a team
segment, apply one API version across endpoint families, and normalize an
absent widget list into an empty list. The operations also need to preserve
write outcome, bound decoded response bodies, disable redirect and transport
retries, and distinguish a read replay from a write that must never be
replayed. Those details affect whether the caller can safely update or delete
a dashboard.

The repository already depends on `reqwest` for on-prem fallback behavior.
Dashboard access uses the same configured endpoint, PAT and custom CA, while
leaving the existing Work Item SDK path unchanged.

## Decision

Add a typed `DashboardClient` port and an `AzureDashboardClient` adapter in
`azure_devops_client`. The adapter uses `reqwest`, builds endpoint-specific
API versions, validates collection/project/team scope, applies per-attempt and
whole-operation deadlines, caps decoded response bodies, and exposes typed
write outcomes. Reads may be replayed once for a retryable failure if the
`Retry-After` delay fits the remaining deadline. Writes are dispatched once.

`DashboardOperations` owns user-facing validation and orchestration. CLI and
MCP call the same operations instance, while configuration failure disables
only the dashboard surface and does not prevent the existing WorkItem
operations from starting.

## Consequences

- Dashboard wire behavior is isolated from the generated WorkItem SDK and its
  global API-version policy.
- The dashboard REST contract has a focused port, fake, and loopback HTTP
  integration suite.
- The repository now has two HTTP client construction paths. Their endpoint,
  credential and CA validation must stay aligned; changes to shared
  connection policy should update both adapters and their tests.
- The durable API contract and profile notes live in
  `docs/dashboard-crud-design.md`; sanitized wire shapes and their provenance
  live alongside the integration tests. A fixture profile is not live-server
  acceptance.

## References

- [Dashboard contract](../dashboard-crud-design.md)
- `crates/azure_devops_client/src/dashboard.rs`
- `crates/azure_devops_client/src/dashboard/http.rs`
- `crates/rusty_azure_devops/src/operations/dashboard.rs`
