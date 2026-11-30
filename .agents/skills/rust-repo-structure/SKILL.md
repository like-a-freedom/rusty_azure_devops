---
name: rust-repo-structure
description: Use when creating new Rust crates, modules, or Cargo workspace members; restructuring existing code into modules; or deciding where new code should live.
---

# Rust Repository Structure

This project uses a **DDD hexagonal layout**: `platform/` → `domain/` → `application/` → `infrastructure/` → `web/`. See `docs/ARCHITECHTURE.MD` for the full dependency graph.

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

## This project's crate separation

- **`platform`** — cross-cutting: ids, clock, config, logging, audit, secrets
- **`domain`** — pure business rules: entities, value objects, domain errors, repository traits
- **`application`** — use cases and service orchestration: depends on domain, never on infrastructure directly
- **`infrastructure`** — adapters: SQLite, HTTP gateways, external service clients
- **`web`** — HTTP layer: Axum routes, handlers, Leptos pages, form processing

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
| `docs/ARCHITECHTURE.MD` | This project's full crate layout, dependency rules |
| `docs/CONCEPT.MD` | Domain vocabulary for module naming |
| https://doc.rust-lang.org/cargo/ | Cargo workspace, features, profiles reference |
| `ripgrep`, `tokio`, `axum`, `clap`, `serde` repos | Mature multi-crate layout examples |
