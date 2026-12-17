"""A render executes only the queries of the tabs it draws."""

import re
from collections.abc import Callable
from dataclasses import replace
from pathlib import Path
from typing import Any

import duckdb
import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.board import prefetch_dashboard, render_dashboard
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.execute import run as run_stage
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.execute.lookup import Ledger, Miss
from dbt_charts.core.execute.plan import ExecContext
from dbt_charts.core.project import InMemoryBoard
from dbt_charts.core.render.render_result import RenderResult
from dbt_charts.core.render.renderer import (
    EVERY_TAB_FORMATS,
    prefetch_tab_queries,
    render,
)

from ..._run import Run, plan_of

LocalProject = Callable[..., FilesystemProject]

# An untitled board's tab variable.
_TAB = "_tab_untitled_board"

_TWO_TAB_BOARD = """
cache:
  prefetch: true
queries:
  shown:
    columns: [month, revenue]
    values:
      - [Jan, 100]
      - [Feb, 140]
  hidden:
    columns: [month, revenue]
    values:
      - [Jan, 7]
      - [Feb, 9]
charts:
  shown_chart:
    query: shown
    type: bar
    x: month
    y: revenue
  hidden_chart:
    query: hidden
    type: bar
    x: month
    y: revenue
tabs:
  Shown:
    rows: [shown_chart]
  Hidden:
    rows: [hidden_chart]
"""

_NESTED_TABS_BOARD = """
cache:
  prefetch: true
queries:
  a:
    columns: [x, y]
    values:
      - [p, 1]
  b1:
    columns: [x, y]
    values:
      - [p, 2]
  b2:
    columns: [x, y]
    values:
      - [p, 3]
    cache:
      prefetch: false
charts:
  a_chart:
    query: a
    type: bar
    x: x
    y: y
  b1_chart:
    query: b1
    type: bar
    x: x
    y: y
  b2_chart:
    query: b2
    type: bar
    x: x
    y: y
tabs:
  A:
    rows: [a_chart]
  B:
    tabs:
      B1:
        rows: [b1_chart]
      B2:
        rows: [b2_chart]
"""


def _spied_render(
    yaml_content: str,
    local_project: LocalProject,
    monkeypatch: pytest.MonkeyPatch,
    planned_variables: dict[str, Any] | None = None,
    **render_kwargs: Any,
) -> tuple[RenderResult, list[str], str, Run]:
    env = build_exec_env(local_project(Path.cwd()))
    executor = Run(yaml_content, env=env)
    # A render plans the tab it draws only (every tab for a walking format).
    planned = plan_of(
        yaml_content,
        env,
        executor.ctx.rendered_at,
        planned_variables,
        active_tab_only=render_kwargs["format"] not in EVERY_TAB_FORMATS,
    )
    executor.ctx = replace(executor.ctx, plan=planned.plan, compiled=planned.compiled)
    seen: list[str] = []
    original = run_stage.execute_miss

    def spy(ctx: ExecContext, ledger: Ledger, miss: Miss) -> Any:
        seen.append(miss.name)
        return original(ctx, ledger, miss)

    monkeypatch.setattr(run_stage, "execute_miss", spy)
    rendered = render(executor.ctx, executor.ledger, **render_kwargs)
    return rendered, seen, yaml_content, executor


def _prefetch(board: str, executor: Run) -> dict[str, Exception | None]:
    """Prefetch what the drawn render's plan listed, over a plan of every tab: the
    active-tab plan omits the hidden tabs' queries."""
    ctx = executor.ctx
    planned = plan_of(board, ctx.env, ctx.rendered_at, active_tab_only=False)
    every_tab = replace(ctx, plan=planned.plan, compiled=planned.compiled)
    return prefetch_tab_queries(
        every_tab, executor.ledger, ctx.plan["prefetch"], max_workers=2
    )


def test_drawn_render_never_executes_the_hidden_tab(
    local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    rendered, seen, _board, _executor = _spied_render(
        _TWO_TAB_BOARD, local_project, monkeypatch, format="svg"
    )

    assert rendered.board_error is None
    assert "shown" in seen
    assert "hidden" not in seen


def test_selected_tab_is_the_one_executed(
    local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    rendered, seen, _board, _executor = _spied_render(
        _TWO_TAB_BOARD,
        local_project,
        monkeypatch,
        format="svg",
        planned_variables={_TAB: "hidden"},
        variables={_TAB: "hidden"},
    )

    assert rendered.board_error is None
    assert "hidden" in seen
    assert "shown" not in seen


@pytest.mark.parametrize("fmt", ["json", "yaml", "text", "data", "terminal"])
def test_formats_that_walk_every_tab_execute_every_tab(
    fmt: str, local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    rendered, seen, _board, _executor = _spied_render(
        _TWO_TAB_BOARD, local_project, monkeypatch, format=fmt
    )

    assert rendered.board_error is None
    assert {"shown", "hidden"} <= set(seen)


def test_a_tab_with_an_id_is_selected_by_its_id_not_its_title(
    local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    board = _TWO_TAB_BOARD.replace("  Hidden:\n", "  Hidden:\n    id: later\n")
    rendered, seen, _board, _executor = _spied_render(
        board,
        local_project,
        monkeypatch,
        format="svg",
        planned_variables={_TAB: "later"},
        variables={_TAB: "later"},
    )
    assert rendered.board_error is None
    assert "hidden" in seen
    assert "shown" not in seen

    first, _seen, _board, _executor = _spied_render(
        board, local_project, monkeypatch, format="svg"
    )
    assert f"{_TAB}=later" in str(first.output)


def test_unknown_tab_is_refused_by_the_plan_before_any_query(
    local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    with pytest.raises(DbtChartsError) as refused:
        _spied_render(
            _TWO_TAB_BOARD,
            local_project,
            monkeypatch,
            planned_variables={_TAB: "nope"},
            format="svg",
            variables={_TAB: "nope"},
        )

    assert refused.value.code is not None
    assert refused.value.code.code == "ERR-TAB-UNKNOWN"


def test_render_reports_foreground_query_time(
    local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    rendered, _seen, _board, _executor = _spied_render(
        _TWO_TAB_BOARD, local_project, monkeypatch, format="svg"
    )

    assert rendered.query_ms is not None
    assert rendered.query_ms >= 0


def test_prefetch_runs_only_the_hidden_tabs(
    local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    _rendered, seen, board, executor = _spied_render(
        _TWO_TAB_BOARD, local_project, monkeypatch, format="svg"
    )
    seen.clear()

    prefetched = _prefetch(board, executor)

    assert prefetched == {"hidden": None}
    assert seen == ["hidden"]


def test_prefetch_skips_queries_already_cached(
    local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    _rendered, _seen, board, executor = _spied_render(
        _TWO_TAB_BOARD, local_project, monkeypatch, format="svg"
    )
    _prefetch(board, executor)

    assert _prefetch(board, executor) == {}


def test_prefetch_dashboard_warms_the_hidden_tab(
    local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    project = local_project(Path.cwd())
    seen: list[str] = []
    original = run_stage.execute_miss

    def spy(ctx: ExecContext, ledger: Ledger, miss: Miss) -> Any:
        seen.append(miss.name)
        return original(ctx, ledger, miss)

    monkeypatch.setattr(run_stage, "execute_miss", spy)

    prefetched = prefetch_dashboard(
        InMemoryBoard(_TWO_TAB_BOARD, path=None),
        {},
        project=project,
        env=build_exec_env(project),
        result_cache=None,
    )

    assert prefetched == {"hidden": None}
    assert seen == ["hidden"]


def test_a_query_that_opts_out_of_prefetch_stays_cold(
    local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    _rendered, seen, board, executor = _spied_render(
        _NESTED_TABS_BOARD, local_project, monkeypatch, format="svg"
    )
    assert set(seen) == {"a"}

    prefetched = _prefetch(board, executor)

    assert set(prefetched) == {"b1"}


def test_nothing_is_prefetched_unless_the_cache_policy_asks(
    local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    board_yaml = _TWO_TAB_BOARD.replace("cache:\n  prefetch: true\n", "", 1)
    rendered, _seen, board, executor = _spied_render(
        board_yaml, local_project, monkeypatch, format="svg"
    )

    assert rendered.prefetch_query_names == frozenset()
    assert _prefetch(board, executor) == {}


def test_render_reports_only_hidden_queries_that_prefetch(
    local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    rendered, _seen, _board, _executor = _spied_render(
        _NESTED_TABS_BOARD, local_project, monkeypatch, format="svg"
    )

    assert rendered.prefetch_query_names == {"b1"}


def test_prefetch_failure_is_returned_not_raised(
    local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    _rendered, _seen, board, executor = _spied_render(
        _TWO_TAB_BOARD, local_project, monkeypatch, format="svg"
    )

    def boom(ctx: ExecContext, ledger: Ledger, miss: Miss) -> Any:
        raise RuntimeError("warehouse down")

    monkeypatch.setattr(run_stage, "execute_miss", boom)

    prefetched = _prefetch(board, executor)

    assert isinstance(prefetched["hidden"], RuntimeError)


_WIDE_COLUMNS = [f"column_with_a_long_name_{i}" for i in range(4)]
_UNEVEN_TABS_BOARD = f"""
queries:
  shown:
    columns: [month, revenue]
    values:
      - [Jan, 100]
  wide:
    columns: [{", ".join(_WIDE_COLUMNS)}]
    values:
      - [{", ".join("1" for _ in _WIDE_COLUMNS)}]
charts:
  shown_chart:
    query: shown
    type: bar
    x: month
    y: revenue
  wide_table:
    query: wide
    type: table
tabs:
  Shown:
    rows: [shown_chart]
  Table:
    rows: [wide_table]
"""


def _svg_width(svg: str) -> float:
    match = re.search(r'viewBox="0 0 ([0-9.]+) ', svg)
    assert match is not None
    return float(match.group(1))


def test_board_width_does_not_depend_on_the_open_tab(
    local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    widths = set()
    for tab in ("shown", "table"):
        rendered, seen, _board, _executor = _spied_render(
            _UNEVEN_TABS_BOARD,
            local_project,
            monkeypatch,
            format="svg",
            planned_variables={_TAB: tab},
            variables={_TAB: tab},
        )
        assert isinstance(rendered.output, str)
        assert ("wide" in seen) == (tab == "table")
        widths.add(_svg_width(rendered.output))

    assert len(widths) == 1


_HIDDEN_PROBE_BOARD = _TWO_TAB_BOARD.replace(
    "  hidden:\n",
    "  flags:\n    columns: [show_it]\n    values:\n      - [true]\n  hidden:\n",
).replace(
    "    rows: [hidden_chart]",
    "    rows:\n      - visible:\n          query: flags\n          column: show_it\n"
    "        text: Shown only when flagged\n      - hidden_chart",
)


def test_hidden_tab_visibility_probe_is_not_executed(
    local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    rendered, seen, _board, _executor = _spied_render(
        _HIDDEN_PROBE_BOARD, local_project, monkeypatch, format="svg"
    )

    assert rendered.board_error is None
    assert "flags" not in seen
    assert {"flags", "hidden"} <= rendered.prefetch_query_names


def test_hidden_tab_with_nested_board_queries_renders(
    local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    board_yaml = """
queries:
  shown:
    columns: [x, y]
    values:
      - [p, 1]
charts:
  shown_chart:
    query: shown
    type: bar
    x: x
    y: y
tabs:
  One:
    rows: [shown_chart]
  Two:
    rows:
      - queries:
          nested:
            columns: [a]
            values:
              - [1]
        charts:
          nested_chart:
            query: nested
            type: table
        rows: [nested_chart]
"""
    rendered, _seen, _board, _executor = _spied_render(
        board_yaml, local_project, monkeypatch, format="svg"
    )

    assert rendered.board_error is None
    assert rendered.prefetch_query_names == frozenset()


_PROBED_TABS_BOARD = """
queries:
  flags:
    columns: [show]
    values:
      - [false]
tabs:
  Open:
    text: open body
  Admin:
    visible:
      query: flags
      column: show
    text: admin body
  Closed:
    tabs:
      Inner:
        text: inner body
      Probed:
        visible:
          query: flags
          column: show
        text: probed body
"""


def test_a_tab_probe_runs_its_query_on_an_active_tab_plan(
    local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    rendered, seen, _board, _executor = _spied_render(
        _PROBED_TABS_BOARD, local_project, monkeypatch, format="svg"
    )

    assert rendered.board_error is None
    assert "flags" in seen
    assert isinstance(rendered.output, str)
    assert "Admin" not in rendered.output


def test_a_probe_on_a_tab_inside_a_closed_pane_is_not_read(
    local_project: LocalProject, monkeypatch: pytest.MonkeyPatch
) -> None:
    board = _PROBED_TABS_BOARD.replace(
        "  Admin:\n    visible:\n      query: flags\n      column: show\n"
        "    text: admin body\n",
        "",
    )

    rendered, seen, _board, _executor = _spied_render(
        board, local_project, monkeypatch, format="svg"
    )

    assert rendered.board_error is None
    assert seen == []


_LATER_TAB_VARIABLE_BOARD = """
title: Tab var
queries:
  totals:
    source: db
    sql: SELECT 100 AS revenue
  region_rows:
    source: db
    sql: SELECT '{{ region }}' AS region, 12 AS orders
  region_options:
    columns: [region]
    values:
      - [East]
      - [West]
charts:
  revenue:
    type: kpi
    query: totals
    value: revenue
  orders:
    type: table
    query: region_rows
tabs:
  Overview:
    rows: [revenue]
  Detail:
    rows:
      - title: Section
        variables:
          region:
            input: select
            options:
              query: region_options
            default: East
        rows: [orders]
"""


@pytest.mark.parametrize("fmt", ["svg", "html", "text"])
def test_a_value_for_a_variable_under_a_later_tab_renders_the_first_tab(
    tmp_path: Path, local_project: LocalProject, fmt: str
) -> None:
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  db:\n    type: duckdb\n    path: local.duckdb\n"
    )
    duckdb.connect(str(tmp_path / "local.duckdb")).close()
    project = local_project(tmp_path)

    result = render_dashboard(
        board=InMemoryBoard(
            _LATER_TAB_VARIABLE_BOARD, path=project.path("charts/tab_var.yml")
        ),
        project=project,
        env=build_exec_env(project),
        result_cache=None,
        variables={"region": "West"},
        format=fmt,
    )

    assert result.status == "ok", (result.board_error, result.chart_errors)
