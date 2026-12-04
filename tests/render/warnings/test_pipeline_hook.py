"""render() returns the engine's warnings on RenderResult and the render_board tool relays them."""

from __future__ import annotations

from pathlib import Path

from dbt_charts.core.board import BoardRenderResult
from dbt_charts.core.diagnostics import WARN_REDUNDANT_ENCODING, Diagnostic

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_BOARD_YAML = """
title: Test
charts:
  c:
    query: q
    type: bar
    x: category
    y: value
queries:
  q:
    sql: SELECT 'a' AS category, 1 AS value
    source: test_source
rows:
  - c
"""

_PIE_YAML = """
title: Test
charts:
  p:
    query: q
    type: pie
    theta: value
    color: category
queries:
  q:
    sql: SELECT 1
    source: test_source
rows:
  - p
"""


def _run(board: str, rows: list[dict[str, object]]) -> Run:
    return Run(board, env=scripted_env(ScriptedBackend(rows)))


def test_render_result_has_render_warnings_field_empty_by_default() -> None:
    run = _run(_BOARD_YAML, [{"category": "a", "value": 1}])

    assert run.render(format="json").warnings == []


def test_seven_slice_pie_with_no_dominant_slice_emits_no_pie_warning() -> None:
    """A pie's slice count alone is not a defect: wheel-first labeling handles it."""
    rows = [{"category": f"c{i}", "value": 10 + i} for i in range(7)]

    warnings = _run(_PIE_YAML, rows).render(format="json").warnings

    assert [w.code for w in warnings if w.code.startswith("WARN-PIE-")] == []


def test_rendered_dashboard_model_dump_includes_warnings() -> None:
    """BoardRenderResult.model_dump() serializes warnings — covers MCP wire."""
    warning = Diagnostic.from_code(WARN_REDUNDANT_ENCODING, message="m")

    dumped = BoardRenderResult(status="ok", warnings=[warning]).model_dump()

    assert dumped["warnings"] == [warning.model_dump()]


_INLINE_KPI_YAML = (
    "title: T\nqueries:\n  q:\n    columns: [v]\n    values:\n      - [1]\n"
    "charts:\n  c:\n    query: q\n    type: kpi\n    value: v\nrows:\n  - c\n"
)


def test_dispatch_render_board_wire_includes_warnings_key(tmp_path: Path) -> None:
    from dbt_charts.agent_api import ProjectSession
    from dbt_charts.ai.context import DbtChartsAIContext
    from dbt_charts.ai.tools import dispatch_tool_call

    context = DbtChartsAIContext(
        project_session=ProjectSession.open(tmp_path, read_only=False)
    )
    result = dispatch_tool_call(
        "render_board",
        {"yaml_content": _INLINE_KPI_YAML},
        context=context,
    )
    assert result["status"] == "ok"
    assert result["warnings"] == []
