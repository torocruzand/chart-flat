# Contributing to chart-flat

Thanks for your interest. chart-flat charts untrusted data and promises
identical output on every backend, so the bar for robustness is high, but
the workflow is simple.

## Ground rules

1. Read [AGENTS.md](AGENTS.md), the project rules (they apply to humans
   too), [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and, for anything
   visual, [docs/DESIGN_SYSTEM.md](docs/DESIGN_SYSTEM.md).
2. Priorities: **correctness and safety > visual craft and layout
   determinism > frame performance > ergonomic API**.
3. No new dependencies beyond `svg-flat` and no `unsafe`. These are hard
   constraints.
4. By contributing you agree that your work is dual-licensed under
   MIT OR Apache-2.0, like the rest of the project, and you agree to follow
   the [Code of Conduct](CODE_OF_CONDUCT.md).

## Getting started

```sh
git clone https://github.com/torocruzand/chart-flat
cd chart-flat
cargo test            # rust-toolchain.toml selects Rust 1.100 automatically
```

## Before opening a pull request

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo test --release --all-targets
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps
cargo build --target wasm32-unknown-unknown
```

Checklist:

- [ ] One issue per branch; Conventional Commit messages (`feat:`, `fix:`,
      `docs:`, …).
- [ ] A hostile-data case in `tests/sanitization.rs` for every new loop,
      allocation or input.
- [ ] Analytic tests for layout and rendering changes (expected values
      computed from geometry).
- [ ] `docs/DESIGN_SYSTEM.md` updated with any change to theme defaults.
- [ ] `CHANGELOG.md` updated under **Unreleased**.
- [ ] README tables updated if user-visible.

## Reporting bugs

- **Security issues** (panic, hang, memory blow-up from data): **do not
  open a public issue.** Follow [SECURITY.md](SECURITY.md).
- **Layout or rendering bugs**: open an issue with the data, the chart
  configuration, the canvas size, the output you expected and the output
  you got (attach the PNG or SVG from `to_png` / `to_svg`).
