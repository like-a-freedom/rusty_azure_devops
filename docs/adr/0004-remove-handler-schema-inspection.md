# Test schemas through the public MCP interface

**Status:** accepted

A schema inspection API on the handler would exist only for tests.
Generate schemas from typed contracts. Compare committed files with generated
values in `schema_validation`. Use `mcp_stdio` to inspect `tools/list` and
exercise dispatch through the running process. This detects drift in registration
as well as DTO changes.
