# CLAUDE.md

All project rules for AI agents live in [AGENTS.md](AGENTS.md). Read it
before making any change. In short:

- Priorities: **correctness and safety > visual craft and layout
  determinism > frame performance > ergonomic API**.
- One runtime dependency (`svg-flat`), `#![forbid(unsafe_code)]`, no panics
  on any data.
- Every data-driven loop, allocation and recursion is bounded by
  `ChartLimits` or a documented constant; long work polls the cancel flag.
- Definition of done: `cargo fmt --all -- --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`
  (debug and `--release`), `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps`,
  `cargo build --target wasm32-unknown-unknown`.
- Conventional Commits. Every bug or feature needs a GitHub issue first,
  an `issue-<N>` branch and a pull request with `Closes #<N>`. Never
  commit directly to `main`.
- No crates.io release (version bump, release changelog section, tag,
  publish) until svg-flat is field-tested and a maintainer decides.
- Never push, tag or publish unless a maintainer asks.
