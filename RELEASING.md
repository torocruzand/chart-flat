# Releasing chart-flat

The steps a maintainer follows to cut a release, with 0.2.1 as the
example (0.1.0 was the first). Agents
do not run any of these steps unless a maintainer asks in the current
conversation.

## Before releasing

1. Make sure `main` is green: every CI job, including Miri and
   AddressSanitizer on the latest push.
2. Check the svg-flat dependency. Every dependency needs a version
   requirement: crates.io rejects one with only a `git` or `path` source.
   A `git` source next to `version` is fine, because `cargo publish` drops
   it and keeps `version`, but the svg-flat version it names must already
   be on crates.io (`cargo search svg-flat`). Check that
   `cargo tree --edges normal,dev,build` lists chart-flat and svg-flat
   only.
3. Check that the version in `Cargo.toml` matches the newest section of
   `CHANGELOG.md`. Rename **Unreleased** to `[0.2.1] - YYYY-MM-DD`, add a
   new empty **Unreleased**, and update the link references:

   ```text
   [Unreleased]: https://github.com/torocruzand/chart-flat/compare/v0.2.1...HEAD
   [0.2.1]: https://github.com/torocruzand/chart-flat/compare/v0.2.0...v0.2.1
   ```
4. Check the name is still free: `cargo search chart-flat`.
5. Run the definition of done from `AGENTS.md` on a clean checkout of
   `main`, then inspect the package:

   ```sh
   cargo package --list   # src/, tests/*.rs (no golden images), examples, assets/*.svg, README, CHANGELOG, SECURITY.md, licenses
   cargo package          # builds the crate from the packaged tarball
   cargo publish --dry-run
   ```
6. Freeze the public API: from 0.1.0 on, breaking changes need a minor
   version bump (while the version is 0.x) and a "Changed" entry. Consider
   adding a cargo-semver-checks job against the published version after
   the first release.

## Releasing

Run these in order; each one is hard or impossible to undo.

1. **Make the repository public** (first release only) (GitHub → Settings → General → Danger
   zone → Change visibility), so the `repository` link and docs.rs source
   links work from the start.
2. **Tag the release** on the final commit of `main`:

   ```sh
   git tag -a v0.2.1 -m "chart-flat 0.2.1"
   git push origin v0.2.1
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
   gh release create v0.2.1 --title "chart-flat 0.2.1" --notes-file <notes.md>
   ```

5. Check that docs.rs built the documentation
   (<https://docs.rs/chart-flat>).
6. Turn on GitHub Pages (Settings → Pages → Source: GitHub Actions) and
   run the **Pages** workflow once; later pushes to `main` that touch the
   site, the assets or the library redeploy it. Check
   <https://torocruzand.github.io/chart-flat/> and that the README's
   images render on GitHub and crates.io (they use
   `raw.githubusercontent.com` URLs, so they need the public repository).

## Versioning against svg-flat

chart-flat depends on `svg-flat = "0.1.3"` and re-exports it as
`chart_flat::svg_flat`, so svg-flat's types are part of chart-flat's public
API. Moving to an svg-flat release with a new minor version (0.2) is a
breaking change for chart-flat and needs its own minor bump.
