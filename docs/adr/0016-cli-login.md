# Manage credentials through the CLI

**Status:** proposed

Manual edits can leave a plaintext PAT readable by other users.
`ado-cli login` writes a private user configuration. `logout` removes it.
Credential changes stay outside the MCP surface.

Login can read a flag, stdin, the environment or a hidden terminal prompt.
Without a terminal, missing input returns `missing_value`. Prefer stdin for
automation. Validation calls `list_projects` before saving unless explicitly
skipped. A failed validation leaves the existing configuration intact.
Overwriting requires `--force` and otherwise exits 3.

With `--json` an operational failure writes `ok`, `reason`, `detail` and `hint`
to stderr. A successful login suggests a verification command. See the
[security policy](../../SECURITY.md) for storage and file permissions.
