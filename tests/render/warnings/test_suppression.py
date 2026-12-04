"""Tests for render-warning suppression: partition helper + three ignore layers.

TDD: failing tests written before implementation.

Suppression layers (union semantics — a warning is dropped if it appears in ANY layer):
  1. CLI / caller: `ignore_codes` parameter on render() / render_dashboard()
  2. Project: `warnings: { ignore: [CODE] }` in dbt_charts.yml
  3. Per-chart: `warnings_ignore: [CODE]` on a chart object in board yaml

Per-chart suppression only drops warnings whose `chart` field matches that
chart id.  Board-level warnings (chart: None) are NOT suppressed by per-chart
ignore lists.
"""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

import pytest

from dbt_charts._engine import CompileError
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.config import (
    get_project_warnings_ignore,
)
from dbt_charts.core.diagnostics import (
    WARN_REAGGREGATION,
    WARN_REDUNDANT_ENCODING,
    Diagnostic,
)
from dbt_charts.core.diagnostics.suppression import partition
from dbt_charts.core.errors import CompilationError
from dbt_charts.core.render import render
from dbt_charts.core.render.render_result import RenderResult

from ..._run import Run, planned
from ..._scripted_env import ScriptedBackend, scripted_env

# ---------------------------------------------------------------------------
# partition() unit tests
# ---------------------------------------------------------------------------


def test_partition_empty_inputs() -> None:
    """No warnings, no codes → both lists empty."""
    active, suppressed = partition([], set(), set(), {})
    assert active == []
    assert suppressed == []


def test_partition_cli_suppresses_by_code() -> None:
    w = Diagnostic.from_code(WARN_REDUNDANT_ENCODING, message="m", chart="c1")
    active, suppressed = partition(
        [w],
        cli_codes={WARN_REDUNDANT_ENCODING.code},
        project_codes=set(),
        per_chart_codes={},
    )
    assert active == []
    assert suppressed == [w]


def test_partition_project_suppresses_by_code() -> None:
    w = Diagnostic.from_code(WARN_REDUNDANT_ENCODING, message="m", chart="c1")
    active, suppressed = partition(
        [w],
        cli_codes=set(),
        project_codes={WARN_REDUNDANT_ENCODING.code},
        per_chart_codes={},
    )
    assert active == []
    assert suppressed == [w]


def test_partition_per_chart_suppresses_matching_chart() -> None:
    w = Diagnostic.from_code(WARN_REDUNDANT_ENCODING, message="m", chart="c1")
    active, suppressed = partition(
        [w],
        cli_codes=set(),
        project_codes=set(),
        per_chart_codes={"c1": {WARN_REDUNDANT_ENCODING.code}},
    )
    assert active == []
    assert suppressed == [w]


def test_partition_per_chart_does_not_suppress_different_chart() -> None:
    """Per-chart suppression on c2 must not suppress a warning tagged to c1."""
    w = Diagnostic.from_code(WARN_REDUNDANT_ENCODING, message="m", chart="c1")
    active, suppressed = partition(
        [w],
        cli_codes=set(),
        project_codes=set(),
        per_chart_codes={"c2": {WARN_REDUNDANT_ENCODING.code}},
    )
    assert active == [w]
    assert suppressed == []


def test_partition_per_chart_does_not_suppress_board_level_warning() -> None:
    """Per-chart suppression must NOT reach warnings with chart=None."""
    w = Diagnostic.from_code(WARN_REDUNDANT_ENCODING, message="m", chart=None)
    active, suppressed = partition(
        [w],
        cli_codes=set(),
        project_codes=set(),
        per_chart_codes={"c1": {WARN_REDUNDANT_ENCODING.code}},
    )
    assert active == [w]
    assert suppressed == []


def test_partition_union_project_alone_is_sufficient() -> None:
    """Even if per-chart ignore is empty, project ignore suppresses the warning."""
    w = Diagnostic.from_code(WARN_REDUNDANT_ENCODING, message="m", chart="c1")
    active, suppressed = partition(
        [w],
        cli_codes=set(),
        project_codes={WARN_REDUNDANT_ENCODING.code},
        per_chart_codes={"c1": set()},
    )
    assert active == []
    assert suppressed == [w]


def test_partition_multiple_warnings_mixed() -> None:
    """Only the warning whose code is in an ignore set is suppressed."""
    w_fake = Diagnostic.from_code(WARN_REDUNDANT_ENCODING, message="m1", chart="c1")
    w_other = Diagnostic.from_code(WARN_REAGGREGATION, message="m2", chart="c1")
    active, suppressed = partition(
        [w_fake, w_other],
        cli_codes={WARN_REDUNDANT_ENCODING.code},
        project_codes=set(),
        per_chart_codes={},
    )
    assert active == [w_other]
    assert suppressed == [w_fake]


# ---------------------------------------------------------------------------
# validate_suppression_codes() unit tests — typo'd codes must not silently no-op
# ---------------------------------------------------------------------------


def test_validate_suppression_codes_accepts_registered_codes() -> None:
    from dbt_charts.core.diagnostics.suppression import validate_suppression_codes

    validate_suppression_codes(
        ["WARN-MISSING-JOIN-PREDICATE", "WARN-REAGGREGATION"], source="x"
    )


def test_validate_suppression_codes_rejects_unknown_code() -> None:
    from dbt_charts.core.diagnostics.suppression import validate_suppression_codes

    with pytest.raises(ValueError, match="WARN-PIE-TOO-MANY-SEGMENT"):
        validate_suppression_codes(["WARN-PIE-TOO-MANY-SEGMENT"], source="chart 'c'")


@pytest.mark.parametrize(
    "code",
    ["WARN-FANOUT-RISK", "WARN-PIE-TOO-MANY-SEGMENTS"],
)
def test_validate_suppression_codes_keeps_a_retired_code_loading_with_a_warning(
    code: str,
) -> None:
    """A code a release removed still loads, and says it no longer exists."""
    from dbt_charts.core.diagnostics.suppression import validate_suppression_codes

    with pytest.warns(UserWarning, match=f"{code}.*no longer"):
        validate_suppression_codes([code], source="dbt_charts.yml")


def test_validate_suppression_codes_error_names_the_source() -> None:
    from dbt_charts.core.diagnostics.suppression import validate_suppression_codes

    with pytest.raises(ValueError, match="chart 'revenue'"):
        validate_suppression_codes(["NOT-A-CODE"], source="chart 'revenue'")


def test_validate_suppression_codes_rejects_error_level_code() -> None:
    """Suppressing an ERR-* code gets a distinguishable message, not 'unknown'."""
    from dbt_charts.core.diagnostics.suppression import validate_suppression_codes

    with pytest.raises(ValueError, match="error code, not a warning code"):
        validate_suppression_codes(["ERR-NO-LAYOUT"], source="x")


# ---------------------------------------------------------------------------
# The three suppression surfaces reject an unregistered code at compile time
# ---------------------------------------------------------------------------


def test_project_warnings_ignore_yaml_rejects_unregistered_code(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    """A typo'd code in dbt_charts.yml warnings.ignore fails loud, not silently."""
    (tmp_path / "dbt_charts.yml").write_text(
        "warnings:\n  ignore:\n    - WARN-PIE-TOO-MANY-SEGMENT\n"  # missing trailing S
    )
    with pytest.raises(CompilationError, match="WARN-PIE-TOO-MANY-SEGMENT"):
        get_project_warnings_ignore(local_project(tmp_path))


def test_chart_warnings_ignore_rejects_unregistered_code() -> None:
    """A typo'd code in a chart's warnings_ignore: fails compile, not silently."""
    board_yaml = """
title: Test
charts:
  c:
    query: q
    type: bar
    x: category
    y: value
    warnings_ignore:
      - WARN-PIE-TOO-MANY-SEGMENT
queries:
  q:
    sql: SELECT 'a' AS category, 1 AS value
    source: test_source
rows:
  - c
"""
    with pytest.raises(CompileError, match="WARN-PIE-TOO-MANY-SEGMENT"):
        planned(board_yaml)


def test_query_ignore_rejects_unregistered_code() -> None:
    """A typo'd code in a query's ignore: fails compile, not silently."""
    board_yaml = """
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
    ignore:
      - WARN-PIE-TOO-MANY-SEGMENT
rows:
  - c
"""
    with pytest.raises(CompileError, match="WARN-PIE-TOO-MANY-SEGMENT"):
        planned(board_yaml)


# ---------------------------------------------------------------------------
# render() integration: ignore_codes parameter (CLI seam)
# ---------------------------------------------------------------------------

_CODE = "WARN-AXIS-TITLE-TRUNCATED"
_CONTRAST_CODE = "WARN-LOW-TEXT-CONTRAST"

_LONG_TITLE = (
    "Connections Timeline Count Connections Observed Across All Categories "
    "Over The Past Twelve Months"
)

_ROWS = [{"month": "Jan", "revenue": 10}]

_QUERY = """
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
"""


def _chart(chart_id: str, extra: str = "") -> str:
    return f"""
  {chart_id}:
    query: q
    type: bar
    x: month
    y: revenue
    y_label: "{_LONG_TITLE}"
{extra}"""


_IGNORE_AXIS_TITLE = f"""    warnings_ignore:
      - {_CODE}
"""

_BOARD_YAML = "charts:" + _chart("c") + _QUERY + "rows:\n  - c\nwidth: 300\n"


def _render(
    board_yaml: str,
    ignore_codes: set[str] | None = None,
    warnings_ignore: frozenset[str] = frozenset(),
) -> RenderResult:
    executor = Run(board_yaml, env=scripted_env(ScriptedBackend(_ROWS)))
    return render(
        executor.ctx,
        executor.ledger,
        format="svg",
        ignore_codes=ignore_codes,
        warnings_ignore=warnings_ignore,
    )


def _codes(diagnostics: list[Diagnostic]) -> set[str]:
    return {d.code for d in diagnostics}


def test_the_board_raises_the_warning_unsuppressed() -> None:
    """Baseline for every suppression test below: the engine raises the warning."""
    rendered = _render(_BOARD_YAML)
    assert _CODE in _codes(rendered.warnings)
    assert rendered.suppressed_warnings == []


def test_render_ignore_codes_suppresses_matching_warning() -> None:
    """CLI-style: ignore_codes={code} moves the warning to suppressed_warnings."""
    rendered = _render(_BOARD_YAML, ignore_codes={_CODE})
    assert _CODE not in _codes(rendered.warnings)
    assert _codes(rendered.suppressed_warnings) == {_CODE}


def test_render_ignore_codes_does_not_suppress_unmatched() -> None:
    """A code not in ignore_codes stays in warnings."""
    rendered = _render(_BOARD_YAML, ignore_codes={WARN_REDUNDANT_ENCODING.code})
    assert _CODE in _codes(rendered.warnings)
    assert rendered.suppressed_warnings == []


# ---------------------------------------------------------------------------
# Project-level ignore (dbt_charts.yml warnings.ignore)
# ---------------------------------------------------------------------------


def test_project_warnings_ignore_suppresses_code() -> None:
    """warnings_ignore=frozenset({code}) suppresses matching render warnings."""
    rendered = _render(_BOARD_YAML, warnings_ignore=frozenset({_CODE}))
    assert _CODE not in _codes(rendered.warnings)
    assert _codes(rendered.suppressed_warnings) == {_CODE}


def test_project_warnings_ignore_does_not_suppress_other_codes() -> None:
    """A code not in warnings_ignore stays active."""
    rendered = _render(
        _BOARD_YAML, warnings_ignore=frozenset({WARN_REAGGREGATION.code})
    )
    assert _CODE in _codes(rendered.warnings)
    assert rendered.suppressed_warnings == []


def test_get_project_warnings_ignore_reads_fresh_per_call(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    """Edits to dbt_charts.yml must be visible on the next call.

    get_project_warnings_ignore no longer caches; each call re-reads disk.
    """
    dbt_charts_yml = tmp_path / "dbt_charts.yml"
    dbt_charts_yml.write_text("warnings:\n  ignore:\n    - WARN-REAGGREGATION\n")

    first = get_project_warnings_ignore(local_project(tmp_path))
    assert "WARN-REAGGREGATION" in first

    # Edit the file in place — no invalidation call.
    dbt_charts_yml.write_text(
        "warnings:\n  ignore:\n    - WARN-MISSING-JOIN-PREDICATE\n"
    )

    second = get_project_warnings_ignore(local_project(tmp_path))
    assert "WARN-MISSING-JOIN-PREDICATE" in second
    assert "WARN-REAGGREGATION" not in second, (
        "get_project_warnings_ignore returned stale cached data; FR-005 requires fresh read"
    )


def test_get_project_warnings_ignore_requires_project() -> None:
    """project is required — no cwd fallback."""
    with pytest.raises(TypeError):
        get_project_warnings_ignore()  # type: ignore[call-arg]


def test_get_project_warnings_ignore_rejects_non_string_entries(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    """Mirror the chart-side Pydantic strict-str check: int/bool entries must raise.

    Without this, a `dbt_charts.yml` typo like `- True` (unquoted) silently becomes
    the string "True" and the user's ignore list quietly no-ops.
    """
    dbt_charts_yml = tmp_path / "dbt_charts.yml"
    dbt_charts_yml.write_text("warnings:\n  ignore:\n    - 42\n    - good_code\n")

    with pytest.raises(
        CompilationError, match="warnings.ignore entries must be strings"
    ):
        get_project_warnings_ignore(local_project(tmp_path))


# ---------------------------------------------------------------------------
# Per-chart ignore (warnings_ignore: [CODE] on chart in board yaml)
# ---------------------------------------------------------------------------

_BOARD_WITH_WARNINGS_IGNORE = (
    "charts:" + _chart("c", _IGNORE_AXIS_TITLE) + _QUERY + "rows:\n  - c\nwidth: 300\n"
)

_BOARD_WITH_WARNINGS_IGNORE_OTHER_CHART = (
    "charts:"
    + _chart("c")
    + _chart("c2", _IGNORE_AXIS_TITLE)
    + _QUERY
    + "rows:\n  - c\n  - c2\nwidth: 300\n"
)

_BOARD_LEVEL_CONTRAST_WARNING = (
    "charts:"
    + """
  c:
    query: q
    type: bar
    x: month
    y: revenue
    warnings_ignore:
      - WARN-LOW-TEXT-CONTRAST
"""
    + _QUERY
    + """style:
  background: "#FFFFFF"
rows:
  - c
  - style:
      background: "#0B1F3A50"
      font:
        color: "#FFFFFF"
    rows:
      - text: Body text here.
"""
)


def test_per_chart_warnings_ignore_suppresses_own_chart_warning() -> None:
    """warnings_ignore on chart c suppresses a warning tagged to chart c."""
    rendered = _render(_BOARD_WITH_WARNINGS_IGNORE)
    assert _CODE not in _codes(rendered.warnings)
    assert [(d.code, d.chart) for d in rendered.suppressed_warnings] == [(_CODE, "c")]


def test_per_chart_warnings_ignore_does_not_suppress_different_chart() -> None:
    """warnings_ignore on c2 suppresses c2's warning and leaves c's active."""
    rendered = _render(_BOARD_WITH_WARNINGS_IGNORE_OTHER_CHART)
    assert [d.chart for d in rendered.warnings if d.code == _CODE] == ["c"]
    assert [d.chart for d in rendered.suppressed_warnings] == ["c2"]


def test_per_chart_warnings_ignore_does_not_suppress_board_level_warning() -> None:
    """Per-chart warnings_ignore must NOT suppress board-level warnings (chart=None)."""
    rendered = _render(_BOARD_LEVEL_CONTRAST_WARNING)
    contrast = [d for d in rendered.warnings if d.code == _CONTRAST_CODE]
    assert [d.chart for d in contrast] == [None]
    assert rendered.suppressed_warnings == []


def test_chart_warnings_ignore_rejects_query_domain_code() -> None:
    """A query-domain code (WARN-REAGGREGATION) in a chart's warnings_ignore:
    fails compile with an actionable message, instead of silently no-oping.

    Query-lint diagnostics never carry a chart id —
    a query can back more than one chart — so chart-scoped suppression can
    never match one of these codes; without this guard the author sees a
    clean compile and an unsuppressed warning (FR-79)."""
    board_yaml = """
title: Test
charts:
  c:
    query: q
    type: bar
    x: category
    y: value
    warnings_ignore:
      - WARN-REAGGREGATION
queries:
  q:
    sql: SELECT 'a' AS category, 1 AS value
    source: test_source
rows:
  - c
"""
    with pytest.raises(CompileError, match="WARN-REAGGREGATION"):
        planned(board_yaml)


# ---------------------------------------------------------------------------
# BoardRenderResult.suppressed_warnings field
# ---------------------------------------------------------------------------


def test_rendered_dashboard_has_suppressed_warnings_field() -> None:
    """BoardRenderResult carries suppressed_warnings and it serializes."""
    from dbt_charts.core.board import BoardRenderResult

    warning = Diagnostic.from_code(WARN_REDUNDANT_ENCODING, message="m")
    dashboard = BoardRenderResult(
        status="ok",
        warnings=[],
        suppressed_warnings=[warning],
    )
    dumped = dashboard.model_dump()
    assert "suppressed_warnings" in dumped
    assert dumped["suppressed_warnings"] == [warning.model_dump()]


_INLINE_BOARD_YAML = (
    "title: T\nqueries:\n  q:\n    columns: [month, revenue]\n    values:\n"
    "      - [Jan, 10]\n"
    "charts:\n  c:\n    query: q\n    type: bar\n    x: month\n    y: revenue\n"
    f'    y_label: "{_LONG_TITLE}"\n'
    "rows:\n  - c\nwidth: 300\n"
)


def test_render_dashboard_threads_suppressed_warnings(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
) -> None:
    """render_dashboard() with ignore_codes propagates suppressed_warnings."""
    from dbt_charts.core.board import render_dashboard
    from dbt_charts.core.execute.env import build_exec_env
    from dbt_charts.core.project import InMemoryBoard

    project = local_project(tmp_path)
    env = build_exec_env(project, read_only=False)

    result = render_dashboard(
        board=InMemoryBoard(_INLINE_BOARD_YAML, path=project.path("charts/_t.yml")),
        env=env,
        format="json",
        ignore_codes={_CODE},
        project=project,
        result_cache=None,
    )
    assert result.status == "ok"
    assert _CODE not in _codes(result.warnings)
    assert _codes(result.suppressed_warnings) == {_CODE}


def test_render_dashboard_honors_project_warnings_ignore(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
) -> None:
    """project.warnings_ignore (dbt_charts.yml) is the sole source of project-level
    suppression — render_dashboard applies it with no override argument."""
    from dbt_charts.core.board import render_dashboard
    from dbt_charts.core.execute.env import build_exec_env
    from dbt_charts.core.project import InMemoryBoard

    (tmp_path / "dbt_charts.yml").write_text(f"warnings:\n  ignore:\n    - {_CODE}\n")

    project = local_project(tmp_path)
    env = build_exec_env(project, read_only=False)

    result = render_dashboard(
        board=InMemoryBoard(_INLINE_BOARD_YAML, path=project.path("charts/_t.yml")),
        env=env,
        format="json",
        project=project,
        result_cache=None,
    )
    assert result.status == "ok"
    assert _CODE not in _codes(result.warnings)
    assert _codes(result.suppressed_warnings) == {_CODE}
