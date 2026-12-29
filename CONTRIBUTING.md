# Contributing

Start with the [glossary](CONTEXT.md) and [specification](docs/SPEC.md).
Use Rust 1.100 or later with the 2024 edition. CI runs standard Cargo. In a checkout
with the local `cargo gc` wrapper, insert `gc` after `cargo` for direct
build, test, format, run and lint commands.

## Make a change

1. Create a branch from `main`. Link the issue or describe the problem.
2. Write a failing test at the boundary that exposes the behavior.
3. Implement the change and refactor once the test passes.
4. Update examples, contracts, embedded guides and [decisions](docs/adr/README.md)
   affected by the change. Record user-visible changes in the changelog.
5. Run the checks. Open a focused pull request with verification evidence.
   Call out breaking changes, migration steps and untested environments.

```sh
cargo fmt --all -- --check
cargo test --workspace --locked
cargo clippy --all-targets --all-features --locked -- -D warnings
```

## Choose a test boundary

- Put unit tests beside the module. Use `InMemoryAzureClient` for state and
  revision checks. Inject the dashboard or Git port for those domains.
- Put SDK and REST fixtures in `crates/azure_devops_client/tests/`. Use a
  loopback server and synthetic credentials. Verify the path, request count,
  body and result. Include the case where a write loses its response.
- Put CLI and MCP subprocess tests in `crates/rusty_azure_devops/tests/`.
  Verify stdout, stderr, exit status, schema and actual backend calls.
- Live Azure DevOps tests require an explicit request and disposable targets.
  Follow [AGENTS.md](AGENTS.md) for the manual procedure. Keep private data
  out of fixtures and report the profiles you actually tested.

## Maintain the contracts

`azure_devops_client` owns the ports and transports. `rusty_azure_devops`
owns shared domain types, operations, bootstrap and the two adapters.
Keep business rules in operations and wire formats in adapters.

When a tool changes, update `Tool`, the handler, the CLI command map and the
typed contracts. Regenerate schemas from the workspace root. Review the diff
and run the tests again without the environment variable.

```sh
REGEN_SCHEMAS=1 cargo test -p rusty_azure_devops --test schema_validation
cargo test -p rusty_azure_devops --test schema_validation --test mcp_stdio --test skill_content
```

The CLI catalog lives in [skills](crates/rusty_azure_devops/skills/).
MCP serves [a separate guide](crates/rusty_azure_devops/mcp-skills/azure-devops/SKILL.md).
Keep each entry point short and link to details. Inspect a shipped reference
with `ado-cli skills get core --ref references/commands.md`.

Report vulnerabilities [privately](SECURITY.md). Contributions use the
[MIT license](LICENSE).
