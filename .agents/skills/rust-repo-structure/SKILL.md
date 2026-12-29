---
name: rust-repo-structure
description: Use when creating new Rust crates, modules, or Cargo workspace members; restructuring existing code into modules; or deciding where new code should live.
---

# Choose a Rust module

Read [the glossary](../../../CONTEXT.md) and the related
[decision](../../../docs/adr/README.md) before moving code.

1. Put Azure SDK calls, REST profiles, response decoding and client ports
   in `crates/azure_devops_client`. Keep WorkItem, dashboard and Git
   transports independent.
2. Put domain types and conversions in `crates/rusty_azure_devops/src/domain/`.
   Use `operations/` for workflows and `bootstrap.rs` to inject client ports.
3. Keep MCP registration in `tools.rs` and `tools/`. Parse command flags and
   render terminal results in `bin/cli.rs`. Share operations across adapters.
4. Place unit tests next to code and integration tests in the owning crate.
   Follow [Contributing](../../../CONTRIBUTING.md) for test selection and
   schema regeneration. Update both embedded guides when workflows change.

Prefer a module and a focused subdirectory for related code. Add a crate
only when the dependency boundary justifies one.
