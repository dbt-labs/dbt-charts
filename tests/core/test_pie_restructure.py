"""TDD tests for the pie style restructure.

Covers:
- style.slice gap
- type:donut alias normalizes to style.inner_radius
- total copy vs paint split
- total.format theme-alias resolution
- total.format FormatConfig acceptance
- minimal pie compile regression
- default theme pie shape
"""

from __future__ import annotations

import html
import re

import pytest

from .._run import planned
from ._engine_render import render_chart_svg


@pytest.fixture(autouse=True)
def _reset():
    from dbt_charts.core.config import reset_config

    reset_config()
    yield
    reset_config()


# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def _paints_total(svg: str, text: str) -> bool:
    """Whether the center total paints `text` (a slice label is a `tspan` pair, so a
    bare `text` element holding exactly this is the total)."""
    return f">{html.escape(text, quote=False)}</text>" in svg


_MINIMAL_PIE_YAML = """
queries:
  q:
    columns: [cat, val]
    values:
      - [A, 40]
      - [B, 60]
charts:
  c:
    query: q
    type: pie
    theta: val
    color: cat
rows:
  - c
"""

# ---------------------------------------------------------------------------
# 2. style.slice gap
# ---------------------------------------------------------------------------


class TestSliceGap:
    """style.marks.slice.gap reaches the drawn wedges."""

    def test_style_slice_gap_reaches_the_wedges(self):
        """Regression: marks.slice.gap (formerly pad_angle) reaches the drawn wedges."""
        rows = [{"cat": "A", "val": 1}, {"cat": "B", "val": 2}]

        def wedges(gap: float) -> list[str]:
            svg = render_chart_svg(
                {
                    "type": "pie",
                    "theta": "val",
                    "color": "cat",
                    "style": {"marks": {"slice": {"gap": gap}}},
                },
                rows,
                width=400,
            )
            return re.findall(r'<path d="([^"]+)"', svg)

        assert wedges(0.07) != wedges(0.0)


# ---------------------------------------------------------------------------
# 5. type:donut alias → style.inner_radius
# ---------------------------------------------------------------------------


class TestDonutAlias:
    """type:donut normalizes to type:pie with style.inner_radius=0.6."""

    def test_donut_compiles_successfully(self):
        planned(
            """
queries:
  q:
    columns: [cat, val]
    values:
      - [A, 40]
charts:
  c:
    query: q
    type: donut
    theta: val
    color: cat
rows:
  - c
"""
        )


# ---------------------------------------------------------------------------
# 6. chart-root total (copy) vs style.total (paint)
# ---------------------------------------------------------------------------


class TestTotalCopyVsPaint:
    """chart.total holds copy (label only); style.total.value holds paint + format."""

    def test_chart_root_total_label_compiles(self):
        planned(
            """
queries:
  q:
    columns: [cat, val]
    values: [[A, 40]]
charts:
  c:
    query: q
    type: pie
    theta: val
    color: cat
    total:
      label: "Total"
rows:
  - c
"""
        )

    def test_chart_root_total_format_migrates_to_style(self):
        """The old chart-root total.format grammar still compiles -- migrated in
        memory to style.total.value.format, not rejected outright."""
        planned(
            """
queries:
  q:
    columns: [cat, val]
    values: [[A, 40]]
charts:
  c:
    query: q
    type: pie
    theta: val
    color: cat
    total:
      label: "Total"
      format: "$,.0f"
rows:
  - c
"""
        )


# ---------------------------------------------------------------------------
# 7. total.format theme-alias resolution
# ---------------------------------------------------------------------------


class TestTotalFormatResolution:
    """style.total.value.format routes through resolve_format so aliases work."""

    def test_total_format_currency_alias_paints_resolved(self):
        """style.total.value.format: 'currency' paints through the theme alias."""
        svg = render_chart_svg(
            {
                "type": "pie",
                "theta": "val",
                "color": "cat",
                "total": {"label": "Total"},
                "style": {
                    "inner_radius": 0.6,
                    "total": {"value": {"format": "currency"}},
                },
            },
            [{"cat": "A", "val": 100}, {"cat": "B", "val": 200}],
            width=400,
        )
        assert _paints_total(svg, "$300")

    def test_total_format_d3_string_passes_through(self):
        """A literal d3 format string paints unchanged."""
        svg = render_chart_svg(
            {
                "type": "pie",
                "theta": "val",
                "color": "cat",
                "total": {},
                "style": {
                    "inner_radius": 0.6,
                    "total": {"value": {"format": "$,.2f"}},
                },
            },
            [{"cat": "A", "val": 100}],
            width=400,
        )
        assert _paints_total(svg, "$100.00")

    def test_sub_dollar_total_and_tooltip_format_as_plain_digits(self):
        """A donut whose slices sum below $1 must not misread as SI milli.

        $0.67 painted "$670m" (d3's SI milli prefix colliding case-only with
        the house million grammar) before the whole slot (theta values + their
        sum) voted to the plain-digit fallback.
        """
        data = [{"cat": "A", "cents": 0.42}, {"cat": "B", "cents": 0.25}]
        svg = render_chart_svg(
            {
                "type": "pie",
                "theta": "cents",
                "color": "cat",
                "total": {"label": "Total"},
                "style": {
                    "inner_radius": 0.6,
                    "total": {"value": {"format": "currency"}},
                },
            },
            data,
            width=600,
            style={"charts": {"tooltip": {"format": "currency"}}},
        )
        assert _paints_total(svg, "$0.67")
        assert "670m" not in svg

    @pytest.mark.parametrize(
        ("fmt", "data", "expected"),
        [
            ("currency", [0.42, 0.25], ["$0.42", "$0.25"]),
            ("currency_full", [1234.5, 1000.0], ["$1,234.50", "$1,000.00"]),
            (None, [1234, 1000], ["1,234", "1,000"]),
            ("usd", [1234, 1000], ["1,234 USD", "1,000 USD"]),
            ("'>8,.0f", [1234, 1000], ["'''1,234", "'''1,000"]),
        ],
        ids=[
            "sub-dollar-currency",
            "authored-format",
            "unauthored-default",
            "suffix-carried",
            "quote-fill-spec",
        ],
    )
    def test_default_slice_label_follows_the_slice_format(self, fmt, data, expected):
        """The default 2-line label's value line is formatted like the slice's
        tooltip, not a hardcoded integer: $0.42 must not paint as ``0`` or
        ``$420m``."""
        style = (
            {
                "formats": {"usd": {"spec": ",.0f", "suffix": " USD"}},
                "charts": {"tooltip": {"format": fmt}},
            }
            if fmt
            else None
        )
        rows = [{"cat": name, "v": v} for name, v in zip("AB", data, strict=True)]
        svg = render_chart_svg(
            {"type": "pie", "theta": "v", "color": "cat"}, rows, width=600, style=style
        )
        labels = re.findall(
            r'aria-roledescription="text mark"[^>]*><tspan[^>]*>[^<]*</tspan>'
            r"<tspan[^>]*>([^<]*)</tspan>",
            svg,
        )
        assert [html.unescape(label) for label in labels] == expected


# ---------------------------------------------------------------------------
# 8. style.total.value.format accepts FormatConfig
# ---------------------------------------------------------------------------


class TestTotalFormatConfig:
    """style.total.value.format accepts FormatConfig (not just plain strings)."""

    def test_total_format_config_prefix_paints(self):
        """A FormatConfig prefix d3's grammar cannot hold paints ahead of the
        digits."""
        svg = render_chart_svg(
            {
                "type": "pie",
                "theta": "val",
                "color": "cat",
                "total": {},
                "style": {
                    "inner_radius": 0.6,
                    "total": {"value": {"format": {"spec": ",.2s", "prefix": "▲ "}}},
                },
            },
            [{"cat": "A", "val": 100}],
            width=400,
        )
        assert _paints_total(svg, "▲ 100")


# ---------------------------------------------------------------------------
# 9. Minimal pie compile regression
# ---------------------------------------------------------------------------


class TestMinimalPieCompile:
    """A minimal pie chart compiles after restructure without errors."""

    def test_minimal_pie_compiles(self):
        planned(_MINIMAL_PIE_YAML)

    def test_pie_with_style_slice_compiles(self):
        # aspect_ratio is excluded from PieChartStylePatch (geometry lives at chart
        # root for cartesian charts only). Pie sizing is theme-controlled via
        # PieChartStyle.aspect_ratio. Only paint-only fields belong in style: here.
        planned(
            """
queries:
  q:
    columns: [cat, val]
    values: [[A, 40], [B, 60]]
charts:
  c:
    query: q
    type: pie
    theta: val
    color: cat
    style:
      marks:
        slice:
          gap: 0.01
          corner_radius: 4
      inner_radius: 0.0
rows:
  - c
"""
        )

    def test_pie_with_style_total_compiles(self):
        planned(
            """
queries:
  q:
    columns: [cat, val]
    values: [[A, 40], [B, 60]]
charts:
  c:
    query: q
    type: pie
    theta: val
    color: cat
    total:
      label: "Total"
      format: "$,.0f"
    style:
      total:
        value:
          font:
            size: 20
rows:
  - c
"""
        )
