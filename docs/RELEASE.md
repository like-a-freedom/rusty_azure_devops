# Release guide

Both crates inherit the workspace version. Before 1.0, use a minor bump for
features or breaking dependency upgrades. Use a patch bump for fixes.
After 1.0, follow semantic versioning.

1. Update `workspace.package.version` in the root manifest. Run
   `cargo check --workspace` and review both package versions in `Cargo.lock`.
2. Move unreleased entries into a dated [changelog](../CHANGELOG.md) section.
   Include migration steps for changed CLI flags, schemas and errors.
3. Run the [quality checks](../CONTRIBUTING.md). Verify schema parity and
   the bundled guides. Record any live testing separately.
4. Commit the manifest, lockfile and notes with `chore: release vX.Y.Z`.
   Check the branch and publish the reviewed commit before publishing the tag.
5. Create the tag and release using the matching notes. Replace the version
   and path below. Push only the release tag.

```sh
git tag vX.Y.Z
git push origin refs/tags/vX.Y.Z
gh release create vX.Y.Z --verify-tag --title vX.Y.Z --notes-file release-notes.md
```

## Before announcing the release

The [workflow](../.github/workflows/ci.yml) publishes assets on release creation.
A tag push alone does not publish binaries. Inspect checks and build logs.
CI may run a newer stable toolchain. Resolve failures before announcing.

Verify both `ado-cli` and `ado-mcp` with their individual `.sha256` files
on Linux x86_64, macOS x86_64 and arm64, and Windows x86_64.
Verify the `linux/amd64` and `linux/arm64` manifests for
`ghcr.io/like-a-freedom/rusty-azure-devops` under `latest` and the release tag.
The image includes only `ado-mcp`.
