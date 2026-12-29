# Build JSON Patch documents in the domain

**Status:** accepted

`domain/conversions.rs` shares field and Relation conversion across adapters.
Create uses `add`. A field update uses `replace`. Explicit JSON Patch input
keeps the caller's operations.

`LinkOperations` owns indexed removal because it reads the Relation and
revision together. It requires one exact match and tests `/rev` before
removing `/relations/{index}`. Keep the Server `System.History` fallback in
the transport crate to avoid a dependency on application DTOs.
