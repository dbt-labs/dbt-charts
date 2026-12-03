# Vendored crates

Patched copies of upstream crates, wired in with `[patch.crates-io]`. Each
directory is the published crate source plus `dbt-charts.patch`, the diff
against that release. Drop a copy once upstream ships its patch: delete the
directory and its `[patch.crates-io]` entry.

| Crate | Base | Patch |
|---|---|---|
| `usvg` | 0.50.0 | Font fallback walks the span's CSS `font-family` list before the font database and replaces whole clusters, so one missing glyph no longer reshapes the line in another font and emoji with U+FE0F or ZWJ sequences resolve. Applies `font-feature-settings` and `font-variant-numeric`. Accepts any numeric `font-weight` in [1, 1000]. |
| `krilla-svg` | 0.8.1 | Builds against usvg 0.50 / resvg 0.50 / fontdb 0.24 (krilla-svg 0.8.1 pins usvg 0.47). `plus-lighter` has no PDF blend mode and draws as `screen`. |

To change a patch: edit the source here, then regenerate `dbt-charts.patch`
with `diff -ruN` against the pristine release from `~/.cargo/registry/src`.
