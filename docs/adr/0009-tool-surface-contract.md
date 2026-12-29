# Keep one tool inventory

**Status:** accepted

`Tool` defines the MCP inventory. Each CLI command maps to a tool or an
explicit CLI-only entry. Login, logout and the local skill catalog stay local.
The command reference and executable must agree in both directions.

The server advertises its identity and routes hosts to a short Skill entry.
Use `tools/list` for schemas, annotations and descriptions. Compare the
running server, enum and published contracts in tests. See the
[stdio audit](../mcp-conformance.md) for coverage.
