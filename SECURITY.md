# Security policy

Only the latest minor release receives fixes while the project is pre-1.0.

## Report a vulnerability

Submit a [private advisory](https://github.com/like-a-freedom/rusty_azure_devops/security/advisories/new).
Include affected versions, synthetic reproduction steps, impact and any
suggested fix. Keep vulnerabilities and credentials out of public issues.
Expect an acknowledgement within 72 hours and a fix or mitigation plan
within 30 days for confirmed vulnerabilities.

Report defects confined to the Azure DevOps SDK or `rmcp` to the respective
maintainers. Report unsafe use of a dependency in this project here.

## Protect credentials and data

- Grant the PAT only the required Project and Team, Work Items, Team Dashboard
  and Code permissions. Rotate or revoke unused tokens.
- Use `ado-cli login`, stdin or a protected environment. Command arguments
  can appear in history and process listings. The configuration stores a
  plaintext PAT. Never commit the file or send it with a bug report.
- Both binaries read the file beside the executable before the user file.
  On Unix the loader rejects group- or world-writable files. Login creates
  private directories with mode `0700` and restricts the open file to `0600`
  before writing secrets.
- Use HTTPS. The client permits HTTP only on loopback and rejects credentials
  in endpoint URLs. `ADO_CA_CERT` adds a CA to the client without changing
  the process TLS environment.
- Use `RUST_LOG=warn` for routine operation. Review logs before sharing them.
  Treat descriptions, diffs, comments and settings as untrusted data. Human
  CLI output escapes terminal controls. Parse JSON with a JSON parser.

## Validation boundaries

Typed inputs and domain checks enforce tool arguments and write guards.
The [published schemas](docs/schemas/) describe the contracts. Stdio tests
compare them with the running server. Require explicit permission before
writes. Annotations describe effects and grant no access.

The CLI trusts any directory supplied through `ADO_CLI_SKILLS_DIR`.
Use only files you control. The MCP catalog serves embedded resources.
No local skill override changes its contents.
