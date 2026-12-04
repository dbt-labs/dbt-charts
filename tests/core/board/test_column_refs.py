"""Board column references match the result's columns, ignoring letter case.

A warehouse spells a result column its own way (BigQuery keeps the alias,
Snowflake upper-cases an unquoted one); a board may spell it another. Exact
spelling wins, else the one column equal ignoring case; two such columns raise.
"""

from __future__ import annotations

from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.diagnostics.codes_compile import ERR_COLUMN_REF_AMBIGUOUS
from dbt_charts.core.errors import CompilationError
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.query.column_match import match_column
from dbt_charts.core.render import render

from ..._run import Run
from .._engine_render import render_chart_result
from .._svg_render import render_board_svg_result

# ---------------------------------------------------------------------------
# The rule
# ---------------------------------------------------------------------------


def test_exact_spelling_wins_over_a_case_only_match() -> None:
    assert match_column("revenue", ["Revenue", "revenue"], where="x") == "revenue"


def test_the_one_case_only_match_is_the_column() -> None:
    assert match_column("revenue", ["Month", "REVENUE"], where="x") == "REVENUE"
    assert match_column("cost", ["Month", "REVENUE"], where="x") is None


def test_two_case_only_matches_raise_naming_both() -> None:
    with pytest.raises(CompilationError) as exc:
        match_column("revenue", ["Revenue", "REVENUE"], where="chart 'c' y")
    assert exc.value.code is ERR_COLUMN_REF_AMBIGUOUS
    assert "'Revenue'" in str(exc.value)
    assert "'REVENUE'" in str(exc.value)
    assert "chart 'c' y" in str(exc.value)


# ---------------------------------------------------------------------------
# Every reference on a chart
# ---------------------------------------------------------------------------


def test_a_reference_matching_two_columns_by_case_raises_naming_the_field() -> None:
    result = render_chart_result(
        {"type": "bar", "x": "month", "y": "revenue"},
        [{"month": "Jan", "Revenue": 1, "REVENUE": 2}],
    )
    (error,) = result.chart_errors
    assert error.code == ERR_COLUMN_REF_AMBIGUOUS.code
    assert "chart 'c' y" in error.message
    assert "'Revenue'" in error.message
    assert "'REVENUE'" in error.message


# ---------------------------------------------------------------------------
# End to end
# ---------------------------------------------------------------------------


def test_a_bigquery_alias_referenced_lowercase_in_table_columns_renders() -> None:
    svg = render_board_svg_result(
        """
queries:
  q:
    columns: [Region, Q3-25]
    values:
      - [EMEA, 10]
charts:
  c:
    type: table
    query: q
    style:
      columns:
        q3-25:
          label: Third quarter
rows:
  - c
"""
    )
    assert not svg.chart_errors
    assert isinstance(svg.output, str)
    assert "Third quarter" in svg.output


def _kpi_board(formats_key: str, value: str) -> str:
    return f"""
queries:
  q:
    columns: [MAU Seat Util %]
    values:
      - [0.5]
    formats:
      {formats_key}: percent
charts:
  c:
    type: kpi
    query: q
    value: {value}
rows:
  - c
"""


def test_a_snowflake_alias_referenced_lowercase_in_formats_renders() -> None:
    lowercase = render_board_svg_result(
        _kpi_board("mau seat util %", "mau seat util %")
    )
    exact = render_board_svg_result(_kpi_board("MAU Seat Util %", "MAU Seat Util %"))
    plain = render_board_svg_result(
        _kpi_board("other", "MAU Seat Util %").replace(
            "    formats:\n      other: percent\n", ""
        )
    )
    assert not lowercase.chart_errors
    assert lowercase.output == exact.output
    assert lowercase.output != plain.output


_OWN_QUERY_LAYER = """
queries:
  q:
    columns: [month, revenue]
    values:
      - [Jan, 100]
      - [Feb, 150]
  q2:
    columns: [month, TARGET]
    values:
      - [Jan, 120]
      - [Feb, 130]
charts:
  c:
    query: q
    type: line
    x: month
    y: revenue
    layers:
      - type: line
        query: q2
        y: target
rows:
  - c
"""


@pytest.mark.parametrize("fmt", ["svg", "json"])
def test_an_own_query_layer_matches_its_columns_in_every_export(fmt: str) -> None:
    run = Run(
        _OWN_QUERY_LAYER,
        env=build_exec_env(FilesystemProject(Path.cwd())),
    )
    rendered = render(run.ctx, run.ledger, format=fmt)
    assert not rendered.chart_errors
