"""Misplaced or mistyped keys fail with the one edit that fixes them."""

from __future__ import annotations

from pathlib import Path

import pytest
from typer.testing import CliRunner

from dbt_charts.cli.main import app

_HEAD = """\
{board_head}source: d
queries:
  q:
    type: values
    columns: [origin, n]
    values:
      - [USA, 3]
      - [Japan, 2]
charts:
  c:
    type: bar
    query: q
    x: origin
    y: n
{chart_tail}rows:
  - c
"""


@pytest.fixture(autouse=True)
def in_project(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    (tmp_path / "dbt_charts.yml").write_text("{}\n")
    monkeypatch.chdir(tmp_path)


def _check(tmp_path: Path, board_head: str = "title: T\n", chart_tail: str = "") -> str:
    board = tmp_path / "b.yml"
    board.write_text(_HEAD.format(board_head=board_head, chart_tail=chart_tail))
    result = CliRunner().invoke(app, ["render", str(board), "--format", "text"])
    return " ".join(result.output.split())


def test_root_subtitle_names_text_with_the_authors_value(tmp_path: Path) -> None:
    out = _check(tmp_path, 'title: T\nsubtitle: "Cars: by origin"\n')

    assert 'text: "Cars: by origin"' in out
    assert "no `subtitle`" in out
    assert "Allowed keys" not in out


def test_root_subtitle_fix_is_clean(tmp_path: Path) -> None:
    out = _check(tmp_path, 'title: T\ntext: "Cars by origin"\n')

    assert "ERR-" not in out


def _check_file(tmp_path: Path, text: str) -> str:
    board = tmp_path / "b.yml"
    board.write_text(text)
    result = CliRunner().invoke(app, ["render", str(board), "--format", "text"])
    return " ".join(result.output.split())


_TABLE_BOARD = """\
title: T
source: d
queries:
  q:
    type: values
    columns: [n]
    values:
      - [3]
charts:
  t:
    type: table
    query: q
{tail}rows:
  - t
"""


def test_table_height_key_names_the_chart_height(tmp_path: Path) -> None:
    out = _check_file(
        tmp_path,
        "title: T\nstyle:\n  charts:\n    table:\n      default_height: 300\n",
    )

    assert "delete `default_height:`" in out
    assert "belongs at `style.charts.kpi`" not in out


def test_double_alias_after_a_query_reference_says_to_drop_the_alias(
    tmp_path: Path,
) -> None:
    (tmp_path / "data.csv").write_text("n\n1\n")
    out = _check_file(
        tmp_path,
        "title: T\nsource: data.csv\nqueries:\n  base: SELECT 1 AS n\n"
        "  q: SELECT n FROM {{ queries.base }} AS b\n"
        "charts:\n  k:\n    type: kpi\n    query: q\n    value: n\nrows:\n  - k\n",
    )

    assert "delete the `AS" in out
    assert "to alias it, wrap it: (SELECT * FROM {{ queries.base }}) AS b" in out


@pytest.mark.parametrize(
    "cte",
    [
        "WITH annual AS ({{ queries.base }}) SELECT n FROM annual",
        "WITH annual AS {{ queries.base }} SELECT n FROM annual",
    ],
)
def test_query_reference_used_as_a_cte_body_is_named_at_the_warehouse(
    tmp_path: Path, cte: str
) -> None:
    (tmp_path / "data.csv").write_text("n\n1\n")
    out = _check_file(
        tmp_path,
        "title: T\nsource: data.csv\nqueries:\n  base: SELECT 1 AS n\n"
        f"  q: {cte}\n"
        "charts:\n  k:\n    type: kpi\n    query: q\n    value: n\nrows:\n  - k\n",
    )

    assert "not a CTE body" in out
    assert "FROM {{ queries.base }}" in out


def test_number_format_on_a_year_axis_names_the_time_spec(tmp_path: Path) -> None:
    out = _check_file(
        tmp_path,
        "title: T\nsource: d\nqueries:\n  q:\n    type: values\n"
        "    columns: [day, n]\n    values:\n      - [2020-01-01, 3]\n"
        "      - [2021-01-01, 4]\ncharts:\n  c:\n    type: line\n    query: q\n"
        "    x: day\n    y: n\n    style:\n      axis_x:\n        labels:\n"
        "          format: d\nrows:\n  - c\n",
    )

    assert 'format: "%Y"' in out
