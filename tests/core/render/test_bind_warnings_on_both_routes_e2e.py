"""The warnings the engine's bind decides (a trend over bars, a field bound twice, a second y scale, a tick
under every bar) are the same diagnostic, code, chart, path, related locations and
text, on the whole-board engine and on the current renderer the engine's refusals fall back to."""

from __future__ import annotations

from collections.abc import Iterator
from datetime import date
from typing import Any

import pytest

from dbt_charts.core.compile import compile
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import engine_router, render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_QUERY = """
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
"""

_MONTHS = [
    {
        "month": m,
        "revenue": 5.0 + i,
        "heads": 10.0 * i,
        "all": 3 + 2 * i,
        "fix-linked": 4 + i,
    }
    for i, m in enumerate(("Jan", "Feb", "Mar"))
]

_BOARDS: dict[str, tuple[str, list[dict[str, Any]]]] = {
    "WARN-Y-ENCODING-MOSTLY-NULL": (
        """
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
rows:
  - c
width: 600
""",
        [
            {"month": "Jan", "revenue": None},
            {"month": "Feb", "revenue": None},
            {"month": "Mar", "revenue": 3.0},
        ],
    ),
    "WARN-QUERY-RETURNED-ZERO-ROWS": (
        """
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
rows:
  - c
width: 600
""",
        [],
    ),
    "WARN-SCATTER-STACKED-IN-COLUMNS": (
        """
charts:
  c:
    query: q
    type: scatter
    x: tier
    y: spend
rows:
  - c
width: 600
""",
        [{"tier": i % 2, "spend": 1.5 * i} for i in range(12)],
    ),
    "WARN-PIE-DOMINANT-SEGMENT": (
        """
charts:
  c:
    query: q
    type: donut
    theta: amount
    color: category
rows:
  - c
width: 600
""",
        [
            {"category": "A", "amount": 970},
            {"category": "B", "amount": 20},
            {"category": "C", "amount": 10},
        ],
    ),
    "WARN-TEMPORAL-SINGLE-POINT": (
        """
charts:
  c:
    query: q
    type: line
    x: day
    y: revenue
rows:
  - c
width: 600
""",
        [{"day": date(2024, 1, 1), "revenue": 5.0}],
    ),
    "WARN-DIRECT-OVERLAY-X-UNSEEN": (
        """
charts:
  c:
    query: q
    type: line
    x: month
    y: revenue
    color: region
    style:
      key:
        type: direct
        direct:
          overlay_x:
            Oceania: max()
rows:
  - c
width: 600
""",
        [
            {"month": m, "region": r, "revenue": 1.0 + i}
            for i, m in enumerate(("Jan", "Feb"))
            for r in ("EMEA", "APAC")
        ],
    ),
    "WARN-TREND-ON-BARS": (
        """
charts:
  c:
    query: q
    type: bar
    x: n
    y: revenue
    annotations:
      - type: trend
        fit: linear()
rows:
  - c
width: 600
""",
        [{"n": i, "revenue": 5.0 + i} for i in (1, 2, 3)],
    ),
    "WARN-REDUNDANT-ENCODING": (
        """
charts:
  c:
    query: q
    type: scatter
    x: month
    y: revenue
    color: revenue
rows:
  - c
width: 600
""",
        _MONTHS,
    ),
    "WARN-DUAL-AXIS-COMPETING-SCALES": (
        """
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
    layers:
      - type: line
        y: heads
        axis_y:
          position: right
rows:
  - c
width: 600
""",
        _MONTHS,
    ),
    "WARN-PALETTE-UNSUPPORTED": (
        """
charts:
  c:
    query: q
    type: heatmap
    x: month
    y: month
    color: revenue
    style:
      color:
        gradient:
          palette: RdYlGn
rows:
  - c
width: 600
""",
        _MONTHS,
    ),
    "WARN-BAR-CENTERED-NO-BASELINE": (
        """
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
    color: month
    style:
      stack: center
rows:
  - c
width: 600
""",
        _MONTHS,
    ),
    "WARN-CATEGORY-COLOR-PIN-UNSEEN": (
        """
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
    color: month
rows:
  - c
width: 600
style:
  charts:
    category_colors:
      month:
        values:
          Jan: "#ff0000"
          Zed: "#0000ff"
""",
        _MONTHS,
    ),
    "WARN-WIDE-MEASURE-LABEL-COLLISION": (
        """
charts:
  c:
    query: q
    type: line
    x: month
    y: [all, fix-linked]
    field_labels:
      all: Fix linked
rows:
  - c
width: 600
""",
        _MONTHS,
    ),
    "WARN-GRADIENT-HINGE-MISMATCH": (
        """
charts:
  c:
    query: q
    type: heatmap
    x: month
    y: month
    color: revenue
    style:
      color:
        gradient:
          palette: redblue
rows:
  - c
width: 600
""",
        _MONTHS,
    ),
    "WARN-LOW-TEXT-CONTRAST": (
        """
rows:
  - text: |
      # Sales overview

      Body line here.
    style:
      background: "#FFFFFF"
      font:
        color: "#CCCCCC"
      title:
        font:
          color: "#DDDDDD"
width: 600
""",
        _MONTHS,
    ),
    "WARN-VARIABLE-BUTTONS-OVERFLOW": (
        """
width: 320
style:
  variables:
    overflow: menu
variables:
  first:
    input: radio
    options:
      static: [Alpha segment, Bravo segment, Charlie segment, Delta segment]
text: Buttons.
""",
        _MONTHS,
    ),
    "WARN-BAR-CATEGORY-TICKS": (
        """
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
    style:
      orientation: vertical
      axis_x:
        ticks:
          visible: true
rows:
  - c
width: 600
""",
        [{"month": m, "revenue": r} for m, r in (("Jan", 3), ("Feb", 5), ("Mar", 4))],
    ),
}


def _warnings(case: str, mode: engine_router.EngineMode) -> list[Diagnostic]:
    yaml, rows = _BOARDS[case]
    engine_router.set_engine_mode(mode)
    result = compile(_QUERY + yaml)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(rows)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    assert rendered.board_error is None and rendered.output
    return [w for w in rendered.warnings if w.code == case]


@pytest.fixture(autouse=True)
def _auto_mode() -> Iterator[None]:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


@pytest.mark.parametrize("case", sorted(_BOARDS))
def test_a_bind_warning_is_the_same_diagnostic_on_both_routes(case: str) -> None:
    legacy = _warnings(case, engine_router.EngineMode.LEGACY)
    assert legacy
    assert _warnings(case, engine_router.EngineMode.AUTO) == legacy


_TWO_QUERIES = """
queries:
  good:
    sql: SELECT * FROM good
    source: test_source
  bad:
    sql: SELECT * FROM bad
    source: test_source
charts:
  ok:
    query: good
    type: scatter
    x: month
    y: revenue
    color: revenue
  broken:
    query: bad
    type: bar
    x: month
    y: revenue
rows:
  - ok
  - broken
width: 600
"""


@pytest.mark.parametrize(
    "mode", [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]
)
def test_a_failed_query_leaves_the_other_charts_their_bind_warnings(
    mode: engine_router.EngineMode,
) -> None:
    def answer(source: Any, query: Any) -> list[dict[str, Any]]:
        if "FROM bad" in str(query):
            raise RuntimeError("warehouse exploded")
        return _MONTHS

    engine_router.set_engine_mode(mode)
    result = compile(_TWO_QUERIES)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(side_effect=answer)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    assert [
        w.chart for w in rendered.warnings if w.code == "WARN-REDUNDANT-ENCODING"
    ] == ["ok"]


def _palette_warned(yaml: str, mode: engine_router.EngineMode) -> list[str | None]:
    engine_router.set_engine_mode(mode)
    result = compile(_QUERY + yaml)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(_MONTHS)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    return [w.chart for w in rendered.warnings if w.code == "WARN-PALETTE-UNSUPPORTED"]


_BARS = """
    type: bar
    query: q
    x: month
    y: revenue
    style:
      color:
        categorical:
          palette: RdYlGn
"""

_TABS = f"""
charts:
  shown:{_BARS}  hidden:{_BARS}tabs:
  items:
    - title: One
      rows:
        - shown
    - title: Two
      rows:
        - hidden
width: 600
"""


@pytest.mark.parametrize(
    "mode", [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]
)
def test_a_palette_warning_is_for_a_chart_the_render_draws(
    mode: engine_router.EngineMode,
) -> None:
    assert _palette_warned(_TABS, mode) == ["shown"]


_STARVED = """
charts:
  c:
    query: q
    type: bar
    title: Quarterly revenue by region
    subtitle: Grouped by region across four fiscal quarters
    x: month
    y: revenue
    color: region
    x_label: Fiscal quarter
    y_label: Revenue (USD)
    style:
      key:
        legend:
          compact_columns: 2
rows:
  - c
width: 300
"""


@pytest.mark.parametrize(
    "mode", [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]
)
def test_a_starved_bar_warns_of_its_plot_height_on_both_routes(
    mode: engine_router.EngineMode,
) -> None:
    """A layout warning: the legacy route asks the engine to lay the board out, and gets the engine route's own diagnostic."""
    rows = [
        {"month": m, "region": r, "revenue": 100.0}
        for m in ("Q1", "Q2", "Q3", "Q4")
        for r in ("NA", "EMEA", "APAC", "LATAM", "Other")
    ]

    def warned(mode: engine_router.EngineMode) -> list[Diagnostic]:
        engine_router.set_engine_mode(mode)
        result = compile(_QUERY + _STARVED)
        assert result.success and result.board is not None, result.errors
        run = Run(result.board, env=scripted_env(ScriptedBackend(rows)))
        rendered = render(result.board, run.ctx, run.ledger, format="svg")
        return [
            w for w in rendered.warnings if w.code == "WARN-PLOT-HEIGHT-BELOW-MINIMUM"
        ]

    found = warned(mode)
    assert [w.chart for w in found] == ["c"]
    assert found == warned(engine_router.EngineMode.AUTO)


@pytest.mark.parametrize(
    "case",
    [
        "WARN-BAR-CENTERED-NO-BASELINE",
        "WARN-CATEGORY-COLOR-PIN-UNSEEN",
        "WARN-WIDE-MEASURE-LABEL-COLLISION",
    ],
)
def test_a_board_with_a_bind_warning_is_drawn_by_the_engine(case: str) -> None:
    """The engine's warning has a host relay, so the board is not refused to the fallback for lack of a sink."""
    before = engine_router.routing_counts()
    _warnings(case, engine_router.EngineMode.AUTO)
    after = engine_router.routing_counts()
    assert after["fallback"] == before["fallback"]
    assert after["engine"] == before["engine"] + 1


@pytest.mark.parametrize(
    "mode", [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]
)
def test_stacked_scatter_columns_name_the_channel_and_field(
    mode: engine_router.EngineMode,
) -> None:
    (found,) = _warnings("WARN-SCATTER-STACKED-IN-COLUMNS", mode)
    assert (found.chart, found.path, found.field) == ("c", "charts.c.x", "tier")
    assert "x has 2 distinct values across 12 points" in found.message


@pytest.mark.parametrize(
    "mode", [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]
)
def test_a_dominant_pie_segment_names_its_share_and_anchors_on_the_type(
    mode: engine_router.EngineMode,
) -> None:
    (found,) = _warnings("WARN-PIE-DOMINANT-SEGMENT", mode)
    assert (found.chart, found.path, found.field) == ("c", "charts.c.type", "amount")
    assert found.message == (
        "Pie chart 'c': 'amount' holds 97% of the total; the chart conveys a single value."
    )


@pytest.mark.parametrize(
    "mode", [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]
)
def test_a_pie_that_fails_to_resolve_raises_no_dominant_segment_warning(
    mode: engine_router.EngineMode,
) -> None:
    yaml, _ = _BOARDS["WARN-PIE-DOMINANT-SEGMENT"]
    engine_router.set_engine_mode(mode)
    result = compile(_QUERY + yaml)
    assert result.success and result.board is not None, result.errors
    rows = [
        {"category": "A", "amount": None},
        {"category": "B", "amount": 970},
        {"category": "C", "amount": 10},
    ]
    run = Run(result.board, env=scripted_env(ScriptedBackend(rows)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    assert "ERR-PIE-NULL-THETA" in str(rendered.output)
    assert not [w for w in rendered.warnings if w.code == "WARN-PIE-DOMINANT-SEGMENT"]
