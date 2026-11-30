"""A warning the engine also raises is the one its Python detector raises, on the same board.

Each row renders one board twice: through the legacy route, where the detectors
report, and through the engine, whose own copy of the warning (dropped by the
router, `REPORTED_BY_DETECTORS`) is read off `_engine.render_board`'s result. The
detector words its message from the warning's params, so equal messages are equal
params. A row for the next ported warning is one more table entry.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

import pytest

from dbt_charts import _engine
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.diagnostics import REGISTRY, WARN_QUERY_RESULT_TRUNCATED
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.execute.trivial_local_cache import TrivialDuckDBCache
from dbt_charts.core.render import engine_router, render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env
from ..execute.test_cache_ref_composition import _project_with_db_source

_BOARD = """
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
charts:
  c:
    query: q
{chart}    title: {title}
rows:
  - c
"""
_LINE = "    type: line\n    x: x\n    y: y\n"
_MONTHS = [
    {"x": "2024-01-01", "y": 100000},
    {"x": "2024-02-01", "y": 200000},
    {"x": "2024-03-01", "y": 400000},
]
_ONE_MONTH = [{"x": "2024-01-01", "y": 100}]
_BARS = [{"x": "a", "y": 1}, {"x": "b", "y": 2}]
_BAR = "    type: bar\n    x: x\n    y: y\n"
_RED_YELLOW_GREEN = (
    "    style:\n      color:\n        categorical:\n          palette: RdYlGn\n"
)
_HEATMAP = (
    "    type: heatmap\n    x: x\n    y: y\n    color: v\n    style:\n"
    "      color:\n        gradient:\n          palette: parula\n          hinge: 3\n"
)
_TABLE_SCALE = (
    "    type: table\n    style:\n      columns:\n        v:\n          scale:\n"
    "            background:\n              palette: RdYlGn\n"
)
_COUNTS = [
    {"x": "a", "s": "p", "v": 20},
    {"x": "a", "s": "q", "v": 60},
    {"x": "b", "s": "p", "v": 40},
    {"x": "b", "s": "q", "v": 40},
]


def _normalized(kind: str, fmt: str) -> str:
    return (
        f"    type: {kind}\n    x: x\n    y: v\n    color: s\n    style:\n"
        f'      stack: normalize\n      axis_y:\n        labels:\n          format: "{fmt}"\n'
    )


_CENTERED = (
    "    type: bar\n    x: x\n    y: v\n    color: s\n    style:\n      stack: center\n"
)
_UNRESOLVED_LEGEND = (
    "    type: line\n    x: x\n    y: y\n    color: s\n    style:\n      key:\n"
    "        visible: true\n        type: legend\n        legend:\n          values:\n"
    "            - p\n            - Nowhere\n"
)
_SERIES = [
    {"x": "2024-01-01", "y": 1, "s": "p"},
    {"x": "2024-02-01", "y": 2, "s": "p"},
    {"x": "2024-01-01", "y": 3, "s": "q"},
    {"x": "2024-02-01", "y": 4, "s": "q"},
]

# (code, board, rows) of a board that raises the code.
_RAISES = {
    "bar_centered_no_baseline": (
        "WARN-BAR-CENTERED-NO-BASELINE",
        _BOARD.format(chart=_CENTERED, title="T"),
        _COUNTS,
    ),
    "legend_values_unresolved": (
        "WARN-LEGEND-VALUES-UNRESOLVED",
        _BOARD.format(chart=_UNRESOLVED_LEGEND, title="T"),
        _SERIES,
    ),
    "title_unit_mismatch": (
        "WARN-TITLE-UNIT-MISMATCH",
        _BOARD.format(chart=_LINE, title="Revenue in $M"),
        _MONTHS,
    ),
    "temporal_single_point_line": (
        "WARN-TEMPORAL-SINGLE-POINT",
        _BOARD.format(chart=_LINE, title="Revenue"),
        _ONE_MONTH,
    ),
    "temporal_single_point_area": (
        "WARN-TEMPORAL-SINGLE-POINT",
        _BOARD.format(chart=_LINE.replace("line", "area"), title="Revenue"),
        _ONE_MONTH,
    ),
    "palette_chart": (
        "WARN-PALETTE-UNSUPPORTED",
        _BOARD.format(chart=_BAR + _RED_YELLOW_GREEN, title="T"),
        _BARS,
    ),
    "palette_board": (
        "WARN-PALETTE-UNSUPPORTED",
        "style:\n  charts:\n    color:\n      categorical:\n        palette: parula_r\n"
        + _BOARD.format(chart=_BAR, title="T"),
        _BARS,
    ),
    "palette_heatmap_gradient": (
        "WARN-PALETTE-UNSUPPORTED",
        _BOARD.format(chart=_HEATMAP, title="T"),
        [{"x": "a", "y": "b", "v": 1}, {"x": "c", "y": "b", "v": 5}],
    ),
    "palette_table_column_scale": (
        "WARN-PALETTE-UNSUPPORTED",
        _BOARD.format(chart=_TABLE_SCALE, title="T"),
        [{"v": 1}, {"v": 5}],
    ),
    "normalize_percent_bar": (
        "WARN-NORMALIZE-PERCENT-FORMAT-READS-RAW-VALUE",
        _BOARD.format(chart=_normalized("bar", ".0%"), title="T"),
        _COUNTS,
    ),
    "normalize_percent_area": (
        "WARN-NORMALIZE-PERCENT-FORMAT-READS-RAW-VALUE",
        _BOARD.format(chart=_normalized("area", "percent_whole"), title="T"),
        _COUNTS,
    ),
}


def _render(
    board_yaml: str, rows: list[dict[str, Any]], mode: engine_router.EngineMode
) -> Any:
    engine_router.set_engine_mode(mode)
    result = compile_board(board_yaml)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(rows)))
    return render(result.board, run.ctx, run.ledger, format="svg")


@pytest.fixture(autouse=True)
def _restore_mode() -> Any:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


@pytest.mark.parametrize("name", sorted(_RAISES))
def test_the_engine_raises_the_warning_the_detector_raises(
    name: str, monkeypatch: pytest.MonkeyPatch
) -> None:
    code, board_yaml, rows = _RAISES[name]
    detected = [
        w
        for w in _render(board_yaml, rows, engine_router.EngineMode.LEGACY).warnings
        if w.code == code
    ]

    drawn: list[_engine.RenderedBoard] = []
    real = _engine.render_board

    def spy(*args: Any, **kwargs: Any) -> _engine.RenderedBoard:
        drawn.append(real(*args, **kwargs))
        return drawn[-1]

    monkeypatch.setattr(_engine, "render_board", spy)
    _render(board_yaml, rows, engine_router.EngineMode.ENGINE)
    raised = [d for d in drawn[-1].diagnostics if d["code"] == code]

    template = REGISTRY.get(code).message_template
    assert len(detected) == len(raised) == 1, (detected, raised)
    assert detected[0].message == template.format(**raised[0]["params"])
    assert detected[0].chart == raised[0]["params"]["chart_id"]


@pytest.mark.parametrize(
    "code",
    [
        "WARN-TEMPORAL-SINGLE-POINT",
        "WARN-PALETTE-UNSUPPORTED",
        "WARN-NORMALIZE-PERCENT-FORMAT-READS-RAW-VALUE",
        "WARN-QUERY-RESULT-TRUNCATED",
        "WARN-BAR-CENTERED-NO-BASELINE",
        "WARN-LEGEND-VALUES-UNRESOLVED",
    ],
)
def test_the_router_drops_the_engine_copy_the_detector_reports(code: str) -> None:
    """A code the detector reads off the resolved board (not off the engine's own
    geometry warnings, `_GEOMETRY_WARNINGS`) has its engine copy dropped."""
    assert code in engine_router.REPORTED_BY_DETECTORS


_COMPOSED_BOARD = """
source: db
queries:
  upstream:
    sql: SELECT * FROM range(10) AS t(u)
    source: db
  composed:
    sql: SELECT * FROM range(20) AS t(n), {{ queries.upstream.cache }}
    source: db
charts:
  c:
    type: bar
    x: n
    y: n
    query: composed
rows:
  - c
"""


def _truncation_warnings(
    run: Run, board: Any, monkeypatch: pytest.MonkeyPatch
) -> tuple[list[Any], list[Any]]:
    """The detector's `WARN-QUERY-RESULT-TRUNCATED`s of `board` on the legacy route, and the
    engine's own on the engine route, over the same run."""
    engine_router.set_engine_mode(engine_router.EngineMode.LEGACY)
    detected = [
        w
        for w in render(board, run.ctx, run.ledger, format="svg").warnings
        if w.code == "WARN-QUERY-RESULT-TRUNCATED"
    ]
    drawn: list[_engine.RenderedBoard] = []
    real = _engine.render_board

    def spy(*args: Any, **kwargs: Any) -> _engine.RenderedBoard:
        drawn.append(real(*args, **kwargs))
        return drawn[-1]

    monkeypatch.setattr(_engine, "render_board", spy)
    engine_router.set_engine_mode(engine_router.EngineMode.ENGINE)
    render(board, run.ctx, run.ledger, format="svg")
    raised = [
        d for d in drawn[-1].diagnostics if d["code"] == "WARN-QUERY-RESULT-TRUNCATED"
    ]
    return detected, raised


def _same_warnings(detected: list[Any], raised: list[Any]) -> None:
    """Each detector warning has its engine twin (the chart, or the unowned query), and the
    same message, which the engine's params and the registry template word on their own."""
    assert len(detected) == len(raised) >= 1, (detected, raised)
    by_path = {d.path: d for d in detected}
    assert len(by_path) == len(detected)
    for warning in raised:
        params = warning["params"]
        twin = by_path[
            f"charts.{params['chart_id']}.query"
            if "chart_id" in params
            else f"queries.{params['query_name']}"
        ]
        assert twin.message == WARN_QUERY_RESULT_TRUNCATED.message_template.format(
            **warning["params"]
        )


def test_the_engine_raises_the_truncation_warning_of_a_chart_owned_query(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setenv("DCT_MAX_ROWS_CEILING", "2")
    result = compile_board(_BOARD.format(chart=_BAR, title="T"))
    assert result.success and result.board is not None, result.errors
    run = Run(
        result.board,
        env=scripted_env(ScriptedBackend([{"x": "a", "y": 1}] * 3)),
    )
    detected, raised = _truncation_warnings(run, result.board, monkeypatch)
    _same_warnings(detected, raised)
    assert [w.chart for w in detected] == ["c"]


def test_the_engine_raises_the_truncation_warnings_of_a_composed_result_and_its_upstream(
    monkeypatch: pytest.MonkeyPatch,
    local_project: Callable[..., FilesystemProject],
) -> None:
    monkeypatch.setenv("DCT_MAX_ROWS_CEILING", "3")
    result = compile_board(_COMPOSED_BOARD)
    assert result.success and result.board is not None, result.errors
    run = Run(
        result.board,
        build_exec_env(_project_with_db_source(local_project)),
        use_cache=True,
        result_cache=TrivialDuckDBCache(),
    )
    detected, raised = _truncation_warnings(run, result.board, monkeypatch)
    _same_warnings(detected, raised)
    assert sorted(str(w.chart) for w in detected) == ["None", "c"]
    assert any("is built from 'upstream'" in w.message for w in detected)
