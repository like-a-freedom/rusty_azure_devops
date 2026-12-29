# Ship versioned guides and load references on demand

**Status:** proposed

External instructions can outlive a flag or command. Compile the CLI guides
with the binary and test the command reference against the executable.
`ado-cli skills list` shows the catalog. `skills get core` reads the workflow.
Use `--ref references/commands.md` for a single file or `--full` for an
explicit export. `skills path` identifies the source.

`ADO_CLI_SKILLS_DIR` replaces the whole CLI catalog for local editing.
An invalid directory must fail visibly. Catalog operations need neither
credentials nor the Azure client. The CLI maps catalog errors to exit codes.

The later MCP implementation uses a separate embedded tree. `skills/list`
returns a manifest, `resources/list` exposes discovery and `resources/read`
serves one file. This keeps command flags out of tool guidance and avoids
loading every reference into the host context.
