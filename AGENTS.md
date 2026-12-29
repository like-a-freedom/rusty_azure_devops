# Azure DevOps CLI and MCP

Use [CONTEXT.md](CONTEXT.md) for domain terms and [docs/SPEC.md](docs/SPEC.md)
for behavior. Read the applicable [decisions](docs/adr/README.md) before
changing a boundary. The [tool map](README.md#tools) covers all 51 operations.

## Where to make changes

- `crates/azure_devops_client/src/` owns client traits and adapters.
  `client.rs` builds separate SDK read and write clients. `client/discussion.rs`
  verifies pagination. `resilience.rs` handles read retries and Server fallback.
  `api_version_policy.rs` handles request paths and Server versions.
- `dashboard.rs` and `dashboard/http.rs` own dashboard profiles and transport.
  `pull_request/` handles Git endpoints, request budgets and WorkItem associations.
  Keep their typed errors separate from `AzureError`.
- `crates/rusty_azure_devops/src/` contains `domain/` contracts, conversions
  and validation. `operations/` coordinates use cases. `bootstrap.rs` constructs
  `Modules` once. Keep CLI flags in `bin/cli.rs` and MCP details in `tools.rs`
  and `tools/`. Test operations with `InMemoryAzureClient` or the relevant port.
- The `Tool` enum defines the MCP inventory. Compare it with the running server,
  [schemas](docs/schemas/) and CLI command map. See [Contributing](CONTRIBUTING.md)
  for regeneration and [MCP conformance](docs/mcp-conformance.md) for wire tests.

### Built-in agent skills

The CLI ships agent-facing usage guides **inside the binary**, served by
`ado-cli skills`:

```sh
ado-cli skills list             # what is available
ado-cli skills get core         # the main guide
ado-cli skills get core --full  # with its reference files
```

They live in `crates/rusty_azure_devops/skills/` and are embedded at build
time, so the guidance an agent reads always matches the binary it runs.

**Maintaining the skills is part of changing the project.** A skill is a
shipped artifact, not documentation. Any change to CLI behaviour must land
with the matching skill edit in the same change, or agents will follow
guidance that no longer holds.

| You changed | Update |
|---|---|
| A CLI command, flag, or default | `skills/core/references/commands.md` |
| An exit code or the `--json` shape | `skills/core/references/commands.md` |
| A command added or renamed | `skills/core/references/commands.md` **and** the `CLI_TO_TOOL` / `CLI_ONLY` lists in `crates/rusty_azure_devops/tests/schema_validation.rs` |
| The workflow an agent should follow | `skills/core/SKILL.md` |
| A work item field, or the `System.Description` round-trip | `skills/core/references/fields.md` |
| WIQL support, or the `search` / `get-query-results` split | `skills/core/references/wiql.md` |
| On-prem TFS behaviour | `skills/on-prem/SKILL.md` and `skills/on-prem/references/limitations.md` |
| Error reasons | `skills/core/references/commands.md` (the reason-token list) |

Rules when editing skill content:

- The command map in `skills/core/references/commands.md` is read by a test.
  Every CLI command needs a line that starts with `ado-cli `, and no other
  command name may appear on such a line. The test compares both directions.
- Keep `SKILL.md` short. It is the routing entry point: what the skill is for,
  when to load it, and the workflow. Detail belongs in `references/`, loaded
  only when needed.
- Do not duplicate a fact in two files. The skill and the reference each hold
  one copy of it.
- The `description` in the frontmatter is the routing signal an agent uses to
  choose a skill. Say what the skill covers and when to load it.
- Prefer a command the agent can run over a description of what the command
  does.

Check your work:

```sh
cargo gc test -p rusty_azure_devops --test schema_validation   # the drift guard
cargo gc run --bin ado-cli -- skills get core                   # read it as an agent would
```

### Known On-Prem TFS Limitations

Published as an agent skill that ships with the binary, so it always matches
the installed CLI:

```sh
ado-cli skills get on-prem --ref references/limitations.md
```

The reference covers the `$expand`/`fields` conflict,
`expand=Comments` being unsupported, the comments API version, the project
segment the comments endpoint requires, the `System.History` fallback, and the
API-version downgrade policy. Keep that skill as the single source of truth and
change it here only when the skill changes.

### MCP guides

Update `crates/rusty_azure_devops/mcp-skills/azure-devops/` in the same change
as any affected MCP workflow. Keep the entry point short. Link to the one
reference that explains each task. Test the manifest, resource reads and
tool coverage through `mcp_stdio`. Keep local CLI overrides out of MCP.

# Development Guidelines

## Engineering rules

- Study the specification and a similar implementation first. Update the
  specification and plan as behavior changes. Use small working commits.
- Keep the application modular. Give each function one purpose. Inject
  dependencies through explicit interfaces. Prefer existing libraries and
  remove duplicate or speculative code. Avoid adding services without a need.
- Reproduce the defect or specify the new behavior with a failing test.
  Implement the smallest fix, then refactor. Fix failing tests without disabling them.
- Return descriptive typed errors at the appropriate boundary. Keep upstream
  values and secrets out of diagnostics. Preserve uncertainty after a write.
- Follow project lint, CI and test settings. Keep checks on every pull request.
  Obtain maintainer approval or an RFC before adding new tools.

## Code Exploration with Octocode

**Primary method for exploring repositories and understanding code.** Octocode is faster, more economical, and provides structural understanding compared to direct file reading.

Start with Octocode for unfamiliar code, dependency tracing and review.
Use the indexed repository. If you need a local index, install with
`brew install muvon/tap/octocode`, configure `VOYAGE_API_KEY` securely
and run `octocode index` from the project directory. Refresh after large changes.
Read source directly to confirm details.

```sh
octocode search "WorkItem revision conflict"
octocode signatures crates/azure_devops_client/src/client.rs
octocode list-symbols crates/rusty_azure_devops/src/tools.rs
octocode graphrag get-relationships --node_id crates/azure_devops_client/src/client.rs
octocode graphrag get-references --symbol AzureDevOpsClient
```

### Code Style

- Follow existing conventions in the project
- Refer to linter configurations and .editorconfig, if present
- Text files should always end with an empty line

## MCP Tool Use

- Use Context7 to validate library documentation and dependency information.
- If web searching is required, use the workspace fetch tools or searxng as a fallback.
- When in doubt about library choices, propose options in an issue and confirm with maintainers.

## Important Reminders

**NEVER**:
- Use `--no-verify` to bypass commit hooks
- Disable tests instead of fixing them
- Commit code that doesn't compile
- Make assumptions - verify with existing code

**ALWAYS**:
- Commit working code incrementally
- Update plan documentation as you go
- Learn from existing implementations
- Stop after 3 failed attempts and reassess

**COMMIT MESSAGE GUIDELINES**
- Use the imperative mood: `Add`, `Fix`, `Update`, `Remove`.
- Reference related issue numbers in the commit or PR description (e.g., `Fixes #123`).

## Quality Gates

### Unit tests (automatic)

Run before every commit. Must pass before code review.

```bash
cargo gc fmt --all -- --check
cargo gc test --workspace --locked
cargo gc clippy --all-targets --all-features --locked -- -D warnings
```

### E2E test (manual — requires VPN + credentials)

**DO NOT run automatically.** Only when the user explicitly requests it (e.g. "run E2E", "тестируй на сервере").
Requires on-prem TFS access via VPN. Takes ~30-60 seconds.

```bash
cargo gc build --release -p rusty_azure_devops
CLI=./target/release/ado-cli

# 1. Connection health
$CLI status

# 2. List projects
$CLI list-projects | head -5

# 3. Get work item (default fields)
$CLI get-work-item 9999999

# 4. Get work item with comments (--comments fetches separately on on-prem)
$CLI get-work-item 9999999 --comments

# 5. Get work item with relations (--expand drops fields param on on-prem)
$CLI get-work-item 9999999 --expand relations

# 6. Get comments (dedicated comments API)
$CLI comments 9999999

# 7. Create work item
$CLI create-work-item --project MyProject --type Task --title "E2E test $(date +%s)" --field "System.Description=automated test"

# 8. Set NEW_ID to the ID from step 7 before updating
$CLI update-work-item "$NEW_ID" --field "System.State=Closed"

# 9. Search by WIQL
$CLI search --wiql "SELECT [System.Id] FROM WorkItems WHERE [System.Id] = 9999999"

# 10. JSON output
$CLI get-work-item 9999999 --json | head -5

# 11. Manage links (add, then remove; cleans up after itself)
$CLI manage-link add 9999999 9999998 --link-type System.LinkTypes.Related
$CLI manage-link remove 9999999 9999998 --link-type System.LinkTypes.Related
```

## Rust and async code

- Follow Rust API naming conventions. Use expressive names, modules and
  Rustdoc for public APIs. Keep binaries thin and prefer immutable bindings.
- Model state with enums and strong types. Use builders for complex inputs.
  Prefer pattern matching, `Result`, `Option`, `?` and typed errors.
- Use Tokio for asynchronous I/O. Bound timeouts, retries and concurrency.
  Avoid blocking an executor or holding a lock across network calls.
  Use `spawn_blocking` for blocking work and `select!` for cancellation.
- Prefer bounded channels with backpressure. Use mpsc for one receiver,
  broadcast for fan-out and oneshot for a single reply. Use Mutex or RwLock
  only where shared state is required.
- Prefer the existing HTTP and serde stack. Keep CPU work synchronous where
  practical. Avoid needless allocations. Document measured trade-offs.
- Use `#[tokio::test]` for async behavior and paused time where applicable.
  Place unit tests next to their modules and integration tests in the owning
  crate. Mock external dependencies. Reuse coverage builds when possible.

```sh
cargo llvm-cov -p rusty_azure_devops --lcov --output-path lcov.info --target-dir target/llvm-cov --skip-clean
```

## Security

- Validate the type, size and format of external input before use. Check
  arithmetic for overflow. Never evaluate untrusted data as code.
- Handle errors explicitly. Avoid panics, unchecked unwraps and mutable
  globals. Document and review any unavoidable unsafe code.
- Keep credentials, personal data and server payloads out of logs and
  errors. Use strong types for secrets. Audit dependencies and limit additions.
- See the [security policy](SECURITY.md) for disclosure and configuration rules.

## References

- [The Rust Book](https://doc.rust-lang.org/book/)
- [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/)
- [Rust Style Guide](https://github.com/rust-dev-tools/fmt-rfcs)
- [Tokio Documentation](https://docs.rs/tokio/latest/tokio/)
- [Serde (Serialization Framework)](https://serde.rs/)
- [Clap CLI Framework](https://docs.rs/clap/latest/clap/)
- [Rust Error Handling Patterns](https://docs.rs/anyhow/latest/anyhow/)
- [Rust Testing Guide](https://doc.rust-lang.org/book/ch11-00-testing.html)

## Local Cargo commands

- For local Rust builds, checks, tests, and lints that call Cargo directly, use the `cargo gc` CLI (for example, `cargo gc build`, `cargo gc check`, `cargo gc test`, and `cargo gc clippy`). Preserve the documented arguments and use project-specific wrappers where required.

## Deep research

For deep research, use `keenable` CLI for web sources and `giftsofprometheus` CLI alongside it when AI engineering talks and transcripts are relevant. Follow the `keenable-cli` and `giftsofprometheus` skills for usage.
