"""A dbt column's ``meta.format`` prints through board SQL, end to end."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any, Literal
from unittest.mock import MagicMock

import duckdb

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.board import plan_for_board
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.compile.config import ProjectSourcesConfig
from dbt_charts.core.compile.host_facts import parse_host_facts
from dbt_charts.core.compile.models.board.normalized import Board
from dbt_charts.core.execute.column_formats import dbt_column_formats
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.execute.lookup import Ledger
from dbt_charts.core.execute.plan import ExecContext, make_context, utc_now
from dbt_charts.core.execute.plan_reader import env_sources
from dbt_charts.core.project import InMemoryBoard
from dbt_charts.core.render import engine_router, render
from dbt_charts.core.render.render_result import RenderResult

from ..._run import Run

_BOARD = """
title: T
style:
  formats:
    currency: '$,.0f'
    integer: ',.0f'
queries:
  q:
    source: s
    sql: |
      select month, sum(amount) as revenue
      from {{ ref('orders') }}
      group by 1
      order by 1
%(formats)s
charts:
  c:
    query: q
%(chart)s
rows:
  - c
"""
_BAR = "    type: bar\n    x: month\n    y: revenue\n"
_TABLE = "    type: table\n"


def _manifest(amount_meta: dict[str, object]) -> str:
    return json.dumps(
        {
            "metadata": {
                "dbt_schema_version": (
                    "https://schemas.getdbt.com/dbt/manifest/v12.json"
                )
            },
            "nodes": {
                "model.p.orders": {
                    "resource_type": "model",
                    "name": "orders",
                    "schema": "main",
                    "relation_name": "orders",
                    "columns": {"amount": {"name": "amount", "meta": amount_meta}},
                }
            },
            "sources": {},
        }
    )


def _prepare(tmp_path: Path, meta: dict[str, object]) -> ProjectSourcesConfig:
    (tmp_path / "target").mkdir(exist_ok=True)
    (tmp_path / "target" / "manifest.json").write_text(_manifest(meta))
    db = tmp_path / "w.duckdb"
    if not db.exists():
        con = duckdb.connect(str(db))
        con.execute(
            "create table orders as select * from (values "
            "(date '2026-01-01', 1234567), (date '2026-02-01', 2345678)) "
            "t(month, amount)"
        )
        con.close()
    (tmp_path / "dbt_charts.yml").write_text(
        f"sources:\n  s:\n    type: duckdb\n    path: {db}\n"
    )
    return ProjectSourcesConfig(sources={"s": {"type": "duckdb", "path": str(db)}})


def _render(
    tmp_path: Path,
    chart: str,
    *,
    meta: dict[str, object],
    template: str = _BOARD,
    formats: str = "",
    output_format: Literal["svg", "json", "yaml", "text"] = "svg",
) -> RenderResult:
    sources = _prepare(tmp_path, meta)
    result = compile_board(
        template % {"chart": chart, "formats": formats},
        project_sources=sources,
    )
    assert result.board is not None, result.errors
    executor = Run(
        result.board,
        env=build_exec_env(FilesystemProject(tmp_path)),
    )
    return render(result.board, executor.ctx, executor.ledger, format=output_format)


def _svg(tmp_path: Path, chart: str, **kwargs: Any) -> str:
    result = _render(tmp_path, chart, **kwargs)
    assert result.output is not None, result.chart_errors
    return result.output


def test_a_summed_dbt_column_prints_in_its_format_on_an_axis_and_a_table(
    tmp_path: Path,
) -> None:
    meta = {"format": "currency"}
    assert "$1,000,000" in _svg(tmp_path, _BAR, meta=meta)
    table = _svg(tmp_path, _TABLE, meta=meta)
    assert ">$</tspan>" in table and "1,234,567" in table


_KPI_BOARD = """
title: T
style:
  formats:
    currency: '$,.0f'
queries:
  q:
    source: s
    sql: |
      select sum(amount) as revenue
      from {{ ref('orders') }}
charts:
  c:
    query: q
    type: kpi
    value: revenue
rows:
  - c
"""


def test_a_dbt_columns_format_reaches_the_engine_for_a_kpi_and_a_chart_axis(
    tmp_path: Path,
) -> None:
    """The lineage-derived format is a query format the engine reads: a kpi cell prints
    it, and a cartesian chart's axis reads it as the axis format's column rung."""
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    before = engine_router.routing_counts()
    meta = {"format": "currency"}
    assert "$1,000,000" in _svg(tmp_path, _BAR, meta=meta)
    kpi = _svg(tmp_path, "", meta=meta, template=_KPI_BOARD)
    assert ">$</tspan>" in kpi and "3,580,245" in kpi
    assert "3,580,245" not in _svg(tmp_path, "", meta={}, template=_KPI_BOARD)
    after = engine_router.routing_counts()
    assert after["fallback"] == before["fallback"]
    assert after["engine"] == before["engine"] + 3


_MIXED_BOARD = """
title: T
style:
  formats:
    currency: '$,.0f'
queries:
  monthly:
    source: s
    sql: |
      select month, sum(amount) as revenue
      from {{ ref('orders') }}
      group by 1
      order by 1
  total:
    source: s
    sql: |
      select sum(amount) as revenue
      from {{ ref('orders') }}
charts:
  bars:
    query: monthly
    type: bar
    x: month
    y: revenue
  headline:
    query: total
    type: kpi
    value: revenue
rows:
  - cols:
      - bars
      - headline
"""


def test_a_kpi_beside_a_bar_prints_the_derived_format(
    tmp_path: Path,
) -> None:
    """The engine draws the board's bar and its kpi's cell, both under the same derived format."""
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    before = engine_router.routing_counts()["fallback"]
    svg = _svg(tmp_path, "", meta={"format": "currency"}, template=_MIXED_BOARD)
    assert engine_router.routing_counts()["fallback"] == before
    assert ">$</tspan>" in svg and "3,580,245" in svg


def test_without_meta_format_the_engine_number_prints(tmp_path: Path) -> None:
    assert "$1,000,000" not in _svg(tmp_path, _BAR, meta={})


def test_the_querys_own_formats_beat_the_dbt_column(tmp_path: Path) -> None:
    svg = _svg(
        tmp_path,
        _TABLE,
        meta={"format": "currency"},
        formats="    formats:\n      revenue: integer\n",
    )
    assert ">$</tspan>" not in svg and "1,234,567" in svg


def test_a_meta_format_the_board_lacks_fails_the_chart_that_reads_it(
    tmp_path: Path,
) -> None:
    result = _render(tmp_path, _BAR, meta={"format": "curency"})
    [error] = result.chart_errors
    assert error.code == "ERR-DBT-COLUMN-FORMAT-UNKNOWN"
    assert "orders" in error.message and "amount" in error.message
    assert "curency" in error.message


def test_a_sibling_chart_still_renders_beside_the_failed_one(tmp_path: Path) -> None:
    template = (
        _BOARD.replace(
            "queries:\n  q:",
            "queries:\n  v:\n    type: values\n    rows:\n      - {n: 1}\n  q:",
        )
        .replace(
            "charts:\n  c:",
            "charts:\n  d:\n    query: v\n    type: kpi\n    value: n\n"
            "    label: SIBLINGTITLE\n  c:",
        )
        .replace("rows:\n  - c\n", "rows:\n  - c\n  - d\n")
    )
    result = _render(tmp_path, _BAR, meta={"format": "curency"}, template=template)
    assert result.output is not None, result.board_error
    assert "SIBLINGTITLE" in result.output
    assert [e.code for e in result.chart_errors] == ["ERR-DBT-COLUMN-FORMAT-UNKNOWN"]


def test_a_non_string_meta_format_fails_only_the_chart_that_reads_it(
    tmp_path: Path,
) -> None:
    broken = _render(tmp_path, _BAR, meta={"format": None})
    assert [e.code for e in broken.chart_errors] == ["ERR-DBT-COLUMN-FORMAT-UNKNOWN"]
    unrelated = _BOARD.replace("sum(amount) as revenue", "count(*) as revenue")
    result = _render(tmp_path, _TABLE, meta={"format": None}, template=unrelated)
    assert result.output is not None and result.chart_errors == []


def test_a_bad_meta_format_under_a_column_the_query_overrides_never_raises(
    tmp_path: Path,
) -> None:
    svg = _svg(
        tmp_path,
        _TABLE,
        meta={"format": "curency"},
        formats="    formats:\n      revenue: integer\n",
    )
    assert "1,234,567" in svg


def test_the_text_format_resolves_the_dbt_format_too(tmp_path: Path) -> None:
    result = _render(tmp_path, _BAR, meta={"format": "currency"}, output_format="text")
    assert result.output is not None, result.board_error
    assert "$" in result.output


def _planned(tmp_path: Path, text: str) -> Any:
    """The engine's compile and plan of *text*, planned as a render plans it."""
    project = FilesystemProject(tmp_path)
    return plan_for_board(
        InMemoryBoard(text, path=None),
        project,
        None,
        None,
        utc_now(),
        False,
        False,
        sources=env_sources(build_exec_env(project)),
    )


def test_a_derived_column_takes_the_casing_the_result_returns(
    tmp_path: Path,
) -> None:
    _prepare(tmp_path, {"format": "currency"})
    planned = _planned(
        tmp_path,
        _BOARD.replace("sum(amount) as revenue", "sum(amount) as Revenue")
        % {"chart": _TABLE, "formats": ""},
    )
    results = MagicMock()
    results.base_column_formats.return_value = {"orders": {"amount": "currency"}}
    results.execute_query.return_value = [{"month": "2026-01-01", "revenue": 1}]

    gained = dbt_column_formats(planned.compiled, planned.plan, results, {})

    assert gained == {"q": {"revenue": "currency"}}


_ALIAS_STYLE = "style:\n  formats:\n    arr_money: '$,.1f'\n"
_BASE_STYLE = "style:\n  formats:\n    currency: '$,.0f'\n    integer: ',.0f'\n"


def _two_boards(
    tmp_path: Path, meta: dict[str, object], nested_style: str
) -> tuple[Board, ExecContext]:
    sources = _prepare(tmp_path, meta)
    nested = _BOARD.replace(_BASE_STYLE, nested_style) % {
        "chart": _TABLE,
        "formats": "",
    }
    (tmp_path / "nested.yml").write_text(
        nested.replace("  q:\n", "  q2:\n")
        .replace("query: q\n", "query: q2\n")
        .replace("  c:\n", "  c2:\n")
        .replace("  - c\n", "  - c2\n")
    )
    project = FilesystemProject(tmp_path)
    root_text = (_BOARD % {"chart": _TABLE, "formats": ""}).replace(
        "  - c\n", "  - c\n  - nested.yml\n"
    )
    root = compile_board(
        root_text, base_dir=project.directory(), project_sources=sources
    )
    tree = root.board
    assert tree is not None, root.errors
    env = build_exec_env(project)
    # The nested file resolves against the root board's location, which a
    # compiled board's recorded text does not carry: plan it from its path.
    plan = plan_for_board(
        InMemoryBoard(root_text, path=project.path("root.yml")),
        project,
        None,
        None,
        utc_now(),
        False,
        False,
        all_queries=True,
        sources=env_sources(env),
    )
    return tree, make_context(plan, env)


def test_a_name_only_a_nested_board_defines_fails_the_chart_in_every_placement(
    tmp_path: Path,
) -> None:
    tree, ctx = _two_boards(tmp_path, {"format": "arr_money"}, _ALIAS_STYLE)

    result = render(tree, ctx, Ledger(), format="svg")

    assert result.chart_errors
    assert {e.code for e in result.chart_errors} == {"ERR-DBT-COLUMN-FORMAT-UNKNOWN"}


def _imported(tmp_path: Path, meta: dict[str, object]) -> tuple[Board, ExecContext]:
    """A root board whose one chart is imported from another file, which reads a dbt node."""
    sources = _prepare(tmp_path, meta)
    (tmp_path / "f.yml").write_text(_BOARD % {"chart": _TABLE, "formats": ""})
    project = FilesystemProject(tmp_path)
    root_text = (
        "style:\n  formats:\n    currency: '$,.0f'\n"
        "charts:\n  c: f.yml.charts.c\nrows:\n  - c\n"
    )
    root = compile_board(
        root_text, base_dir=project.directory(), project_sources=sources
    )
    assert root.board is not None, root.errors
    env = build_exec_env(project)
    planned = plan_for_board(
        InMemoryBoard(root_text, path=project.path("root.yml")),
        project,
        None,
        None,
        utc_now(),
        False,
        False,
        all_queries=True,
        sources=env_sources(env),
    )
    return root.board, make_context(planned, env)


def test_an_imported_charts_dbt_column_prints_in_its_format(tmp_path: Path) -> None:
    tree, ctx = _imported(tmp_path, {"format": "currency"})

    result = render(tree, ctx, Ledger(), format="svg")

    assert result.output is not None, result.chart_errors
    assert "$" in result.output


def test_an_imported_charts_dbt_column_prints_in_its_format_on_the_legacy_draw(
    tmp_path: Path,
) -> None:
    tree, ctx = _imported(tmp_path, {"format": "currency"})
    engine_router.set_engine_mode(engine_router.EngineMode.LEGACY)
    try:
        result = render(tree, ctx, Ledger(), format="svg")
    finally:
        engine_router.set_engine_mode(engine_router.EngineMode.AUTO)

    assert result.output is not None, result.chart_errors
    assert "$" in result.output


def test_an_imported_charts_unknown_meta_format_fails_that_chart(
    tmp_path: Path,
) -> None:
    tree, ctx = _imported(tmp_path, {"format": "arr_money"})

    result = render(tree, ctx, Ledger(), format="svg")

    assert {e.code for e in result.chart_errors} == {"ERR-DBT-COLUMN-FORMAT-UNKNOWN"}


_GRAIN_BOARD = """
title: T
{style}
queries:
  q:
    columns: [a]
    values: [[1]]
charts:
  c:
    query: q
    type: table
rows:
  - c
"""


def test_the_engine_kind_names_are_known_and_a_grain_name_only_once_redefined(
    tmp_path: Path,
) -> None:
    def names(style: str) -> set[str]:
        compiled = _planned(tmp_path, _GRAIN_BOARD.format(style=style)).compiled
        return set(parse_host_facts(compiled.host_facts_json())["format_names"])

    plain = names("")
    assert {"id", "duration", "bytes", "latitude", "longitude", "rating"} <= plain
    assert "date_month" not in plain

    redefined = names('style:\n  formats:\n    date_month: "%b %Y"')
    assert "date_month" in redefined
    assert "date_week" not in redefined
