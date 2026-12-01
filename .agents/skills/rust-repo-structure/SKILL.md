---
name: rust-repo-structure
description: Use when creating new Rust crates, modules, or Cargo workspace members; restructuring existing code into modules; or deciding where new code should live.
---

# Rust Repository Structure

This workspace has two crates with clear domain and adapter boundaries. See
`CONTEXT.md`, `CONTRIBUTING.md`, `docs/SPEC.md`, and `docs/adr/` for the
project's vocabulary, layout, and architecture decisions.

## Principles

- **Entry points stay thin.** `main.rs` parses args, builds config, calls `run()`. All logic lives in `lib.rs` and below.
- **Modules map to domain concepts**, not technical layers. Split when a concept grows its own vocabulary and rules.
- **Shared types, traits, and errors** live in the crate closest to where they're defined — platform for cross-cutting, domain for business rules.
- **Feature flags are additive only.** Never use features to remove functionality. `default = []` in libraries.
- **Build profiles in workspace root only.** Never duplicate profile config in member crates.

## Layout decision tree

| Project shape | Layout |
|---|---|
| Single binary | `src/main.rs` (thin) + `src/lib.rs` (logic) + `src/` modules |
| Library + binaries | `src/lib.rs` + `src/bin/*.rs` (entry points only) |
| Multi-crate (this project) | Cargo workspace with `crates/` or top-level crate dirs |

## This workspace's crate separation

- **`azure_devops_client`** — client ports, Azure SDK adapter, resilient on-prem
  fallback, HTTP errors, and the dedicated dashboard REST adapter.
- **`rusty_azure_devops`** — shared domain contracts and operation services,
  application bootstrap, CLI and MCP adapters, embedded agent skills, and the
  `ado-cli` / `ado-mcp` binaries.
- **`domain/`** — published DTOs, validation rules, conversions, and domain
  errors shared by the CLI and MCP adapters.
- **`operations/`** — use cases and orchestration over client traits. Keep
  Azure wire DTOs and MCP/clap types out of this layer.
- **`tools.rs` and `bin/cli.rs`** — protocol and command adapters. They map
  inputs to shared operations and render their results.
- **`bootstrap.rs`** — composition root that constructs clients and operation
  modules from `Config`.

There is no `platform/`, `application/`, `infrastructure/`, or `web/` crate in
this repository. Do not introduce layers or frameworks solely to mirror a
generic template.

## Module style

Prefer `src/utils.rs` + `src/utils/` over `src/utils/mod.rs`. Flatter structure, easier navigation.

## Feature flags

```toml
[features]
default = []
async   = ["dep:tokio"]
tls     = ["dep:rustls", "async"]
```

- Each feature adds behavior; none removes it.
- `default = []` prevents implicit dependencies in libraries.
- In workspaces, verify feature combos with `cargo test -p <crate> --all-features`.

## Reference — consult, don't duplicate

| Resource | When |
|---|---|
| `CONTEXT.md` | Canonical domain vocabulary and module responsibilities |
| `CONTRIBUTING.md` | Workspace layout and development checks |
| `docs/adr/` | Accepted and proposed architectural decisions |
| https://doc.rust-lang.org/cargo/ | Cargo workspace, features, profiles reference |
| `ripgrep`, `tokio`, `axum`, `clap`, `serde` repos | Mature multi-crate layout examples |
