"""A native or grain format name never reaches a painter that cannot read it:
each board below renders correct text or fails with a coded diagnostic, never
ERR-INTERNAL."""

from __future__ import annotations

import re
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.board import BoardRenderResult, render_dashboard
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.project import InMemoryBoard

_NAMES = ["duration", "bytes"]


def _render(yaml_content: str, tmp_path: Path) -> BoardRenderResult:
    project = FilesystemProject(tmp_path)
    return render_dashboard(
        board=InMemoryBoard(yaml_content, path=project.path("charts/_t.yml")),
        project=project,
        env=build_exec_env(project, read_only=False),
        result_cache=None,
        format="svg",
    )


def _svg(result: BoardRenderResult) -> str:
    assert isinstance(result.data, str)
    return result.data


def _codes(result: BoardRenderResult) -> list[str]:
    diagnostics = [
        *result.validation_errors,
        *result.chart_errors,
        *([result.board_error] if result.board_error is not None else []),
    ]
    return [d.code for d in diagnostics]


def _board(
    chart: str, *, style: str = "", query_formats: str = "", rows: str | None = None
) -> str:
    values = rows or '[["60", 60], ["120", 7200000], ["3600", 950]]'
    return f"""
title: T
{style}
queries:
  q:
    columns: [a, secs]
    values: {values}
{query_formats}
charts:
  c:
    query: q
{chart}
rows:
  - c
"""


@pytest.mark.parametrize("name", _NAMES)
@pytest.mark.parametrize("chart_type", ["bar", "line"])
def test_a_category_axis_of_number_labels_paints_a_native(
    name: str, chart_type: str, tmp_path: Path
) -> None:
    orientation = "      orientation: vertical\n" if chart_type == "bar" else ""
    chart = (
        f"    type: {chart_type}\n    x: a\n    y: secs\n    style:\n{orientation}"
        f"      axis_x:\n        labels:\n          format: {name}\n"
    )
    assert _codes(_render(_board(chart), tmp_path)) == []


_TABLE = "    type: table\n"
_TABLE_ROWS = '[["a", 3600], ["b", 7200000], ["c", 950]]'


def _text(result: BoardRenderResult) -> str:
    """The text the SVG paints, tags stripped, glyph runs joined."""
    runs = re.findall(r"<text\b[^>]*>(.*?)</text>", _svg(result), flags=re.S)
    return "".join(re.sub(r"<[^>]+>", "", run) for run in runs)


# A table declares a unit once (`symbol_mode: anchors`), so `bytes` keeps its
# unit on the first row only; `duration` spells its units in the number.
_NATIVE_PAINTED = {
    "duration": ["1h", "83d 8h", "15m 50s"],
    "bytes": ["3.6 kB", "7.2", "950"],
}


@pytest.mark.parametrize("name", _NAMES)
@pytest.mark.parametrize("where", ["column", "default", "query"])
def test_a_table_paints_a_native(name: str, where: str, tmp_path: Path) -> None:
    chart, style, query_formats = _TABLE, "", ""
    if where == "column":
        chart += (
            f"    style:\n      columns:\n        secs:\n          format: {name}\n"
        )
    elif where == "default":
        style = f"style:\n  formats:\n    number: {name}"
    else:
        query_formats = f"    formats:\n      secs: {name}"
    result = _render(
        _board(chart, style=style, query_formats=query_formats, rows=_TABLE_ROWS),
        tmp_path,
    )
    assert _codes(result) == []
    painted = _text(result)
    for expected in _NATIVE_PAINTED[name]:
        assert expected in painted
