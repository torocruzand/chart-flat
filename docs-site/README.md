# chart-flat website

The static site published at <https://torocruzand.github.io/chart-flat/>
by `.github/workflows/pages.yml`. It is one HTML file with no framework
and no build step; the chart gallery is rendered by chart-flat itself.

Preview it locally from the repository root:

```sh
cargo run --release --example generate_site_svgs -- docs-site/gallery
mkdir -p docs-site/assets && cp assets/*.svg docs-site/assets/
python3 -m http.server --directory docs-site 8000
```

`docs-site/gallery/` and `docs-site/assets/` are generated and ignored by
git. Each chart is written in the light and dark themes, at rest and
with the pointer on one mark (`<stem>-<theme>[-hover].svg`); the page
picks the files for the current theme and swaps in the hover state on
pointer or keyboard focus.

Colors follow `docs/DESIGN_SYSTEM.md` (chrome, palette slots and the
brand accent); the logos come from `assets/`.
