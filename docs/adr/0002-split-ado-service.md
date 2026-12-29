# Share operations across adapters

**Status:** accepted

Both the CLI and MCP need the same rules for patches and returned fields.
Placing them in either adapter would couple the other adapter to its protocol.

Group use cases by domain. `ProjectLookup` owns status and project listing.
`WorkItemOperations` owns creation, updates, reads and search. Bootstrap
injects the client and configuration. See [ADR-0011](0011-split-workitem-operations.md)
for the later split of links and comments.
