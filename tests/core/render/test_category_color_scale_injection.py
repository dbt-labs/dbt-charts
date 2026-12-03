"""Board-wide category colors reach every chart's color scale.

The feature re-scales a color channel a chart already has; it never adds one.
These tests drive the whole pipeline, YAML in and SVG out, because the defect
being fixed is only observable across *two* charts at once.
"""

from __future__ import annotations

import re
from typing import Any

from .._svg_render import render_board_to_svg

# Two series (status) across three categories, so a `color:` channel is
# natural and the category set can differ between charts.
_ROWS_ALL = """
      - {category: Accessories, status: Open, revenue: 10}
      - {category: Electronics, status: Won, revenue: 30}
      - {category: Tools, status: Open, revenue: 20}
"""
_ROWS_NO_ACCESSORIES = """
      - {category: Electronics, status: Won, revenue: 30}
      - {category: Tools, status: Open, revenue: 20}
"""


def _wedge_fill(svg: str, value: str) -> str:
    """The fill of the wedge whose tooltip header is ``value``."""
    match = re.search(rf'fill="([^"]+)"[^>]*aria-label="\u2064{re.escape(value)};', svg)
    assert match is not None, f"no wedge for {value!r}"
    return match.group(1)


def _slice_label_ink(svg: str, value: str) -> str:
    """The fill of the direct slice label whose tooltip header is ``value``."""
    match = re.search(
        rf'<text [^>]*fill="([^"]+)"[^>]*aria-label="\u2064{re.escape(value)};', svg
    )
    assert match is not None, f"no slice label for {value!r}"
    return match.group(1)


def _board(charts: str, extra_queries: str = "", style: str = "") -> str:
    return f"""
{style}
queries:
  all:
    type: values
    rows:{_ROWS_ALL}
  subset:
    type: values
    rows:{_ROWS_NO_ACCESSORIES}
{extra_queries}
charts:
{charts}
"""


_TWO_SERIES_BARS = _board(
    """
  full:
    query: all
    type: bar
    x: status
    y: revenue
    color: category
  partial:
    query: subset
    type: bar
    x: status
    y: revenue
    color: category
rows:
  - full
  - partial
"""
)


class TestOneChartPlacedTwiceIsStillOneChart:
    """The threshold counts charts, not placements.

    `_placed_charts` walks layout items, and a board may place the same chart
    in two slots. Counting each placement let a single-chart board bind — the
    exact case `_MIN_CHARTS_FOR_BINDING` exists to decline — which re-seats
    its colors from Vega-Lite's sorted domain to board first-seen order.
    """

    _QUERIES = """
  q:
    type: values
    rows:
      - {x: A, category: Tools, revenue: 10}
      - {x: B, category: Electronics, revenue: 20}
"""

    _ONE_CHART = """
  sales:
    query: q
    type: bar
    x: x
    y: revenue
    color: category
"""


class TestGeoshapeValueFieldDoesNotWidenTheDomain:
    """A choropleth whose fill comes from `value:` paints nothing from the binding.

    `_resolve_choropleth_value_field` resolves `value or color`, so a geoshape
    authoring both takes its fill from `value:` and its `color:` field names
    nothing that chart paints. Counting it anyway pushed a lone sibling over
    the two-chart threshold: the sibling's colors were re-seated by a chart
    that then painted none of them, and an authored pin on that field could
    push the domain past palette capacity and raise on a board that rendered
    before.
    """

    _QUERIES = """
  bars:
    type: values
    rows:
      - {state_id: "6", category: Electronics, revenue: 10}
      - {state_id: "48", category: Tools, revenue: 20}
  geo:
    type: values
    rows:
      - {state_id: "6", category: Electronics, revenue: 10}
      - {state_id: "36", category: Accessories, revenue: 30}
"""

    _BAR = """
  sales:
    query: bars
    type: bar
    x: state_id
    y: revenue
    color: category
"""

    _GEO_WITH_VALUE = """
  choropleth:
    query: geo
    type: geoshape
    geo_source: us-states
    lookup: state_id
    value: revenue
    color: category
"""


class TestGeoshapeScaleTypeIsChartLocal:
    """A choropleth's nominal-vs-quantitative shape must come from its OWN
    data, never from whether some OTHER chart happens to bind the same
    field. `_emit_choropleth` used to select the categorical branch purely
    on `category_scale_for(...) is not None` -- so the identical string
    data rendered as a quantitative gradient (with a numeric legend and a
    numeric tooltip format) when the geoshape chart was alone on a board,
    and as a nominal discrete scale (a swatch legend, a bare-string
    tooltip) once a sibling chart bound the same field. Only the RANGE
    (which color a value paints) may legitimately differ between "alone"
    and "with company" -- the scale TYPE, legend shape, and tooltip format
    must be identical either way.
    """

    _GEO_CHART = """
  choropleth:
    query: q
    type: geoshape
    geo_source: us-states
    lookup: state_id
    color: category
"""
    _GEO_QUERY = """
  q:
    type: values
    rows:
      - {state_id: "6", category: Electronics}
      - {state_id: "48", category: Tools}
      - {state_id: "36", category: Accessories}
"""

    def _shape(self, spec: dict[str, Any]) -> tuple[str, bool, bool]:
        """(color encoding type, legend has 'values', tooltip has 'format')."""
        choropleth_layer = spec["layer"][1]
        color_enc = choropleth_layer["encoding"]["color"]
        tooltip_fields = choropleth_layer["encoding"].get("tooltip", [])
        category_tooltip = next(f for f in tooltip_fields if f["field"] == "category")
        return (
            color_enc["type"],
            "values" in (color_enc.get("legend") or {})
            or isinstance(color_enc.get("scale", {}).get("domain"), list),
            "format" in category_tooltip,
        )


_TWO_DONUTS = _board(
    """
  d1:
    query: all
    type: donut
    theta: revenue
    color: category
  d2:
    query: subset
    type: donut
    theta: revenue
    color: category
rows:
  - d1
  - d2
"""
)


class TestAuthoredBinding:
    _PINNED = _board(
        """
  full:
    query: all
    type: bar
    x: status
    y: revenue
    color: category
  partial:
    query: subset
    type: bar
    x: status
    y: revenue
    color: category
rows:
  - full
  - partial
""",
        style="""
style:
  charts:
    category_colors:
      category:
        values:
          Tools: "#abcdef"
          Electronics: "#123456"
""",
    )


class TestAuthoredYearStringPins:
    """Pins on year-shaped text ("2020") are authored intent, not a time axis.

    Year strings infer as an ordinal color encoding, and the planner treats
    an unauthored, unanimously date-like field as a time axis it must not
    bind. Neither may veto a field the author pinned: those values are
    categories by the author's own word.
    """

    _ROWS = """
  years:
    type: values
    rows:
      - {region: East, year: "2020", revenue: 10}
      - {region: East, year: "2021", revenue: 12}
      - {region: West, year: "2020", revenue: 8}
      - {region: West, year: "2021", revenue: 9}
"""
    _STYLE = """
style:
  charts:
    category_colors:
      year:
        values:
          "2020": "#abcdef"
          "2021": "#123456"
"""

    def _board(self, chart_type: str, extra: str = "") -> str:
        return _board(
            f"""
  a:
    query: years
    type: {chart_type}
    x: region
    y: revenue
    color: year
{extra}
rows:
  - a
""",
            extra_queries=self._ROWS,
            style=self._STYLE,
        )

    def _assert_pinned(self, board: str) -> None:
        svg = render_board_to_svg(board)
        for year, color in (("2020", "#abcdef"), ("2021", "#123456")):
            fills = re.findall(
                rf'fill="([^"]+)"[^>]*aria-label="[^"]*\u2062{year};', svg
            )
            assert fills and set(fills) == {color}, (year, fills)

    def test_a_bar_paints_its_pinned_years(self) -> None:
        self._assert_pinned(self._board("bar"))

    def test_a_grouped_bar_paints_its_pinned_years(self) -> None:
        grouped = "    style:\n      stack: none"
        self._assert_pinned(self._board("bar", grouped))

    def test_a_horizontal_bar_paints_its_pinned_years(self) -> None:
        horizontal = "    style:\n      orientation: horizontal"
        self._assert_pinned(self._board("bar", horizontal))

    def test_a_line_paints_its_pinned_years(self) -> None:
        # Named in the plot, points mark only labeled ends: the stroke carries the pin.
        svg = render_board_to_svg(self._board("line"))
        for year, color in (("2020", "#abcdef"), ("2021", "#123456")):
            strokes = re.findall(
                rf'<path [^>]*stroke="([^"]+)"[^>]*data-dbt-series="{year}"', svg
            )
            assert strokes and set(strokes) == {color}, (year, strokes)

    def test_a_scatter_paints_its_pinned_years(self) -> None:
        self._assert_pinned(self._board("scatter"))


class TestLegendStaysHonest:
    _SERIES = _TWO_SERIES_BARS


class TestNestedTheme:
    """A nested board keeps its own theme's hex; the board still agrees on the slot."""

    _NESTED = """
title: Root board
theme: cream

queries:
  q:
    type: values
    rows:
      - {seg: A, x: a, y: 1}
      - {seg: B, x: a, y: 2}

charts:
  root_chart:
    type: bar
    query: q
    x: x
    y: y
    color: seg
  nested_chart:
    type: bar
    query: q
    x: x
    y: y
    color: seg

rows:
  - root_chart
  - theme: stark
    style:
      background: "#ffffff"
    cols:
      - nested_chart
"""


# 10 distinct categories (fills vivid-10 exactly), pinned in the REVERSE of
# their row (data) order — so slot 0 is the *last*-seen value and slot 9 the
# *first*-seen one. Three rows repeat early categories so every share sits at
# ~7.7%, under WEDGE_LABEL_MIN_SHARE (8%): every slice is unlabeled, which is
# the documented "full_table" trigger (`labeled_mode == "none"`)
# -- the honest way to force the attached table on, not internals-poking.
_SWATCH_CATEGORIES = [f"V{i}" for i in range(10)]
_SWATCH_DATA_ROWS = "\n".join(
    f"      - {{category: {c}, revenue: 1}}"
    for c in _SWATCH_CATEGORIES + ["V0", "V1", "V2"]
)
_SWATCH_PIN_LINES = "\n".join(
    f'          {v}: "#{i + 1:02x}{i + 1:02x}{i + 1:02x}"'
    for i, v in enumerate(reversed(_SWATCH_CATEGORIES))
)
_SWATCH_MATCH_BOARD = _board(
    """
  d:
    query: many
    type: donut
    theta: revenue
    color: category
rows:
  - d
""",
    extra_queries=f"""
  many:
    type: values
    rows:
{_SWATCH_DATA_ROWS}
""",
    style=f"""
style:
  charts:
    category_colors:
      category:
        values:
{_SWATCH_PIN_LINES}
""",
)
