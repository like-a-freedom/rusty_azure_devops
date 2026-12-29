# Assemble operation modules in one place

**Status:** proposed

Both binaries need the same client configuration. `create_modules` in
`bootstrap.rs` constructs `Modules` and injects the required ports.
Adding a domain requires a field, construction and adapter wiring. Keep these
dependencies visible in Rust so missing wiring fails to compile.
