# Copilot instructions

Follow [AGENTS.md](../AGENTS.md); it is the single source of truth for this
repository.

Key points:
- One runtime dependency (`svg-flat`), `#![forbid(unsafe_code)]`, no panics
  on hostile data (NaN, infinities, empty series, mismatched lengths,
  extreme scales).
- Priorities: correctness and safety > visual craft and layout determinism
  > frame performance > ergonomic API.
- Bound every data-driven loop, allocation and recursion (see the
  "Resource limits" table in AGENTS.md).
- Add a hostile-data test for every new loop, and an analytic test for
  every layout or rendering change.
- Use only svg-flat APIs that exist; check them against its source.
- Workflow while the repository is private: atomic Conventional Commits
  directly on `main`, each after `cargo fmt --all -- --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`,
  `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps` and
  `cargo build --target wasm32-unknown-unknown` pass. Once it is public: a
  GitHub issue first, an `issue-<N>` branch and a pull request with
  `Closes #<N>`; never commit directly to `main`.
- No crates.io release (version bump, release changelog section, tag,
  publish) until svg-flat is field-tested and a maintainer decides.
