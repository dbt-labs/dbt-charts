"""End-to-end: endpoint-label rail degradations fire their warnings through
the real render pipeline, instead of piling every label onto the domain
edges or silently dropping some with no signal.

Proves the full seam — compile -> render() -> RenderResult.warnings — not a
hand-built WarningContext, matching the pattern in
``test_table_overflow_warning_e2e.py``.
"""

from __future__ import annotations

import re

from dbt_charts.core.compile import compile
from dbt_charts.core.render import render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_CODE = "WARN-ENDPOINT-LABEL-GAP-OVERFLOW"

# Eight series, endpoints packed into a 1.0-wide band — (n-1) * 18px cannot
# possibly fit into an 80px-tall card, forcing the overflow degradation.
_SERIES = [f"s{i}" for i in range(8)]


def _rows() -> list[dict[str, object]]:
    rows: list[dict[str, object]] = []
    for i, s in enumerate(_SERIES):
        rows.append({"date": "2024-01-01", "value": 100.0, "series": s})
        rows.append({"date": "2024-02-01", "value": 100.0 + i * 0.1, "series": s})
    return rows


def _make_executor(
    board: object, query_registry: object, rows: list[dict[str, object]]
):
    mock_registry = scripted_env(ScriptedBackend(rows))
    return Run(board, env=mock_registry)


_CRAMPED = """
title: Cramped rail
charts:
  trend:
    query: q
    type: line
    x: date
    y: value
    color: series
    style:
      legend:
        position:
          edge: endpoints
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
rows:
  - height: 80
    cols:
      - trend
"""

_ROOMY = """
title: Roomy rail
charts:
  trend:
    query: q
    type: line
    x: date
    y: value
    color: series
    style:
      legend:
        position:
          edge: endpoints
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
rows:
  - height: 600
    cols:
      - trend
"""

# Same fixture as _CRAMPED, but sized via chart-root `height:` instead of
# `rows: - height:`. Chart-root height is fully deterministic at compile
# time (see sizing.py's get_chart_content_height, step 1), so the main SVG
# pass computes the identical (chart_id, width, height) the render-first
# sizing pass already rendered and cached, and reuses that cached SVG
# instead of re-rendering — the seam that let this overflow go unwarned.
_CRAMPED_CHART_ROOT_HEIGHT = """
title: Cramped rail (chart-root height)
charts:
  trend:
    query: q
    type: line
    x: date
    y: value
    color: series
    height: 80
    style:
      legend:
        position:
          edge: endpoints
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
rows:
  - cols:
      - trend
"""


def test_cramped_rail_warns_and_folds_the_rest_into_plus_n_more() -> None:
    result = compile(_CRAMPED)
    assert result.success and result.board is not None, result.errors
    executor = _make_executor(result.board, result.query_registry, _rows())

    render_result = render(result.board, executor.ctx, executor.ledger, format="svg")

    codes = {w.code for w in render_result.warnings}
    assert _CODE in codes, (
        "eight series crammed into an 80px rail cannot fit (n-1)*18px of "
        "intended gap — the overflow warning must fire"
    )
    warning = next(w for w in render_result.warnings if w.code == _CODE)
    assert warning.chart == "trend"
    assert warning.fix

    assert render_result.output is not None
    ys = sorted(
        float(y)
        for y in re.findall(
            r'concat_1_marks"[^>]*><text x="0" y="([\-0-9.]+)"', render_result.output
        )
    )
    assert ys
    more = re.search(r">\+(\d+) more</text>", render_result.output)
    assert more is not None, "the labels with no room are listed under '+N more'"
    assert int(more.group(1)) == len(_SERIES) - len(ys)
    gaps = [b - a for a, b in zip(ys, ys[1:], strict=False)]
    assert all(gap >= 11 for gap in gaps), (
        f"kept labels never overprint; got gaps {gaps}"
    )


def test_roomy_rail_silent() -> None:
    result = compile(_ROOMY)
    assert result.success and result.board is not None, result.errors
    executor = _make_executor(result.board, result.query_registry, _rows())

    render_result = render(result.board, executor.ctx, executor.ledger, format="svg")

    codes = {w.code for w in render_result.warnings}
    assert _CODE not in codes


def test_cramped_rail_warns_via_chart_root_height() -> None:
    """A chart-root `height:` overflow must warn exactly like a row-height one.

    The main SVG pass reuses the sizing pass's cached render for this shape
    (see module docstring on ``_CRAMPED_CHART_ROOT_HEIGHT``), so
    ``record_endpoint_label_gap_overflow`` is only ever called during the
    sizing pass — a sink open only around the main pass would silently
    drop this warning even though the identical overflow occurred.
    """
    result = compile(_CRAMPED_CHART_ROOT_HEIGHT)
    assert result.success and result.board is not None, result.errors
    executor = _make_executor(result.board, result.query_registry, _rows())

    render_result = render(result.board, executor.ctx, executor.ledger, format="svg")

    codes = {w.code for w in render_result.warnings}
    assert _CODE in codes, (
        "eight series crammed into an 80px chart-root height cannot fit "
        "(n-1)*18px of intended gap — the overflow warning must fire "
        "regardless of whether the height was authored on the row or the "
        "chart root"
    )
    warning = next(w for w in render_result.warnings if w.code == _CODE)
    assert warning.chart == "trend"
    assert warning.fix


_OVERFLOW_CODE = "WARN-ENDPOINT-LABEL-RAIL-OVERFLOW"

# 10 series clustered near the domain floor plus one isolated anchor (TOP)
# at the domain's own top edge: the global (n-1)*gap <= domain_span check
# passes, but the greedy cascade still runs out of *local* room within the
# cluster — the shape that used to pile several labels onto one pixel, or
# (pre this task's cascade fix) drop the isolated TOP anchor just because
# cascade order put it last. TOP has genuine room and must always be drawn.
_CLUSTERED_SERIES = [f"s{i:02d}" for i in range(10)] + ["TOP"]


def _clustered_rows() -> list[dict[str, object]]:
    rows: list[dict[str, object]] = []
    for i, s in enumerate(_CLUSTERED_SERIES[:-1]):
        rows.append({"date": "2024-01-01", "value": i * 0.1, "series": s})
        rows.append({"date": "2024-02-01", "value": i * 0.1, "series": s})
    rows.append({"date": "2024-01-01", "value": 50.0, "series": "TOP"})
    rows.append({"date": "2024-02-01", "value": 50.0, "series": "TOP"})
    return rows


_LOCAL_OVERFLOW = """
title: Locally overflowed rail
charts:
  trend:
    query: q
    type: line
    x: date
    y: value
    color: series
    style:
      legend:
        position:
          edge: endpoints
      axis_y:
        scale:
          continuous:
            domain: [-5, 55]
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
rows:
  - height: 250
    cols:
      - trend
"""


def test_a_clustered_rail_keeps_the_isolated_and_bottom_labels_and_folds_the_rest() -> (
    None
):
    result = compile(_LOCAL_OVERFLOW)
    assert result.success and result.board is not None, result.errors
    executor = _make_executor(result.board, result.query_registry, _clustered_rows())

    render_result = render(result.board, executor.ctx, executor.ledger, format="svg")

    rail_warnings = [
        w for w in render_result.warnings if w.code in {_CODE, _OVERFLOW_CODE}
    ]
    assert [w.code for w in rail_warnings] == [_CODE], (
        "11 anchors folded to fit warn with the one gap-overflow code"
    )
    warning = rail_warnings[0]
    assert warning.chart == "trend"
    assert warning.fix
    assert "11 endpoint labels" in warning.message

    assert render_result.output is not None
    # Each label is its own text mark group; a rail label reads "{value} {name}".
    groups = re.findall(
        r"concat_1_marks[^>]*>(.*?)</g>", render_result.output, re.DOTALL
    )
    drawn_names = {
        text.split(" ", 1)[1]
        for group in groups
        for text in re.findall(r">([^<]+)</text>", group)
    }
    # Each kept label stands at its own end: the isolated anchor with genuine room
    # and the bottom series stay, and the cluster between them folds.
    assert {"TOP", "s00"} <= drawn_names, sorted(drawn_names)
    more = re.search(r">\+(\d+) more</text>", render_result.output)
    assert more is not None
    assert int(more.group(1)) == 11 - len(drawn_names)


# 21 series, no domain override: the render-first sizing pass's early trials
# (aspect-ratio estimate, then the row's own slot-fixed height) are cramped
# for this many series, but cols-alignment then stretches `trend` to match
# `filler`'s explicit 900px chart-root height, and the LAST recascade at that
# final height genuinely fits. A sink that only ever assigns (never clears
# on a later `fit`) keeps the discarded cramped trial's record — a false
# WARN-ENDPOINT-LABEL-GAP-OVERFLOW for a rail that shipped with room to
# spare.
_STRETCHED_SERIES = [f"s{i}" for i in range(21)]


def _stretched_rows() -> list[dict[str, object]]:
    rows: list[dict[str, object]] = []
    for i, s in enumerate(_STRETCHED_SERIES):
        rows.append({"date": "2024-01-01", "value": float(i), "series": s})
        rows.append({"date": "2024-02-01", "value": float(i) + 0.1, "series": s})
    return rows


_COLS_ALIGNMENT_STRETCHES_TO_FIT = """
title: Cols alignment stretches a cramped trial into a fitting final render
charts:
  trend:
    query: q
    type: line
    x: date
    y: value
    color: series
    style:
      legend:
        position:
          edge: endpoints
  filler:
    query: q
    type: line
    x: date
    y: value
    color: series
    height: 900
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
cols:
  - trend
  - filler
"""


def test_cols_alignment_stretch_does_not_leave_a_stale_overflow() -> None:
    """A chart cols-alignment stretches to a fitting height must stay silent.

    The discarded, cramped sizing-pass trial that ran before cols-alignment
    stretched `trend` to match `filler`'s 900px must not leak into
    RenderResult.warnings once the final, shipped render actually fits.
    """
    result = compile(_COLS_ALIGNMENT_STRETCHES_TO_FIT)
    assert result.success and result.board is not None, result.errors
    executor = _make_executor(result.board, result.query_registry, _stretched_rows())

    render_result = render(result.board, executor.ctx, executor.ledger, format="svg")

    codes = {w.code for w in render_result.warnings}
    assert _CODE not in codes, (
        "cols-alignment stretched this chart to a height where all 21 "
        "endpoints fit — a warning here means a discarded, cramped sizing "
        "trial leaked through instead of the render that actually shipped"
    )


_WIDE_BAR = """
title: Wide bar rail
charts:
  trend:
    query: q
    type: bar
    x: month
    y:
      - units_sold
      - units_returned
      - units_refunded
      - units_exchanged
      - units_credited
      - units_voided
    height: 80
    style:
      key:
        type: direct
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
rows:
  - cols:
      - trend
"""


def test_a_wide_bars_more_node_lists_the_display_names_of_the_folded_measures() -> None:
    result = compile(_WIDE_BAR)
    assert result.success and result.board is not None, result.errors
    rows: list[dict[str, object]] = [
        {
            "month": "2024-01-01",
            "units_sold": 100.0,
            "units_returned": 90.0,
            "units_refunded": 80.0,
            "units_exchanged": 70.0,
            "units_credited": 60.0,
            "units_voided": 50.0,
        }
    ]
    executor = _make_executor(result.board, result.query_registry, rows)

    render_result = render(result.board, executor.ctx, executor.ledger, format="svg")

    assert render_result.output is not None
    more = re.search(r'data-dbt-more-series="([^"]*)"', render_result.output)
    assert more is not None, "the cramped rail folds some measures under '+N more'"
    assert "units_" not in more.group(1), more.group(1)
    assert "Units" in more.group(1), more.group(1)
