# Organize operations by domain

**Status:** accepted

Changes to one domain should stay local to it. Put use cases in
`src/operations/` in the application crate. Re-export public types at the
module boundary so callers do not depend on file layout. Keep shared field
normalization in `helpers.rs`. Put transport mapping in the client crate.
