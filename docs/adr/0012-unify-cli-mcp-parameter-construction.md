# Share creation parameters across CLI and MCP

**Status:** proposed

Both adapters need `CreateWorkItemParams`. The CLI accepts flags and strings.
MCP receives typed JSON. A shared raw-input builder was proposed to prevent
drift. The implementation uses `domain/builder.rs` for CLI conversion and
deserializes MCP arguments directly. Both paths use the same domain types,
operation validation and patch construction. Test both input paths when
adding a field.
