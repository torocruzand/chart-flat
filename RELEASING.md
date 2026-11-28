# Releasing chart-flat

The steps a maintainer follows to cut a release, written for 0.1.0. Agents
do not run any of these steps unless a maintainer asks in the current
conversation.

## Before releasing

1. Make sure `main` is green: every CI job, including Miri and
   AddressSanitizer on the latest push.
2. Check that `[dependencies]` is still only `svg-flat = "0.1"` (no path
   dependency) and that `cargo tree --edges normal,dev,build` lists
   chart-flat and svg-flat only.
3. Check that the version in `Cargo.toml` matches the newest section of
   `CHANGELOG.md`. Rename **Unreleased** to `[0.1.0] - YYYY-MM-DD`, add a
   new empty **Unreleased**, and add the link references:

   ```text
   [Unreleased]: https://github.com/torocruzand/chart-flat/compare/v0.1.0...HEAD
   [0.1.0]: https://github.com/torocruzand/chart-flat/releases/tag/v0.1.0
   ```
4. Check the name is still free: `cargo search chart-flat`.
5. Run the definition of done from `AGENTS.md` on a clean checkout of
   `main`, then inspect the package:

   ```sh
   cargo package --list   # src/, tests/, Cargo.toml, README, CHANGELOG, SECURITY.md, licenses
   cargo package          # builds the crate from the packaged tarball
   ```
6. Freeze the public API: from 0.1.0 on, breaking changes need a minor
   version bump (while the version is 0.x) and a "Changed" entry. Consider
   adding a cargo-semver-checks job against the published version after
   the first release.

## Releasing

Run these in order; each one is hard or impossible to undo.

1. **Make the repository public** (GitHub → Settings → General → Danger
   zone → Change visibility), so the `repository` link and docs.rs source
   links work from the start.
2. **Tag the release** on the final commit of `main`:

   ```sh
   git tag -a v0.1.0 -m "chart-flat 0.1.0"
   git push origin v0.1.0
   ```

3. **Publish to crates.io** (a published version can be yanked but never
   deleted or overwritten):

   ```sh
   cargo publish --dry-run
   cargo publish
   ```

4. **Create the GitHub release** from the tag, with the changelog section
   as its notes:

   ```sh
   gh release create v0.1.0 --title "chart-flat 0.1.0" --notes-file <notes.md>
   ```

5. Check that docs.rs built the documentation
   (<https://docs.rs/chart-flat>).

## Versioning against svg-flat

chart-flat depends on `svg-flat = "0.1"` and re-exports it as
`chart_flat::svg_flat`, so svg-flat's types are part of chart-flat's public
API. Moving to an svg-flat release with a new minor version (0.2) is a
breaking change for chart-flat and needs its own minor bump.
