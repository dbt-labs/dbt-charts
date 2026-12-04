"""A chart-local color token no palette resolves errors in that chart's tile."""

from __future__ import annotations

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render

from ..._run import Run

BOARD = """
queries:
  q:
    type: values
    rows:
      - {{a: x, b: 1}}
      - {{a: y, b: 2}}
charts:
  good:
    type: bar
    query: q
    x: a
    y: b
  bad:
    query: q
{bad_chart}
rows:
  - good
  - bad
"""

BAD_CHARTS = {
    "style": """
    type: bar
    x: a
    y: b
    style:
      marks:
        bar:
          color: nosuch.shade
""",
    "conditional_formatting": """
    type: table
    conditional_formatting:
      b:
        when:
          - gt: 0
            background: nosuch.shade
""",
    "layer": """
    type: bar
    x: a
    y: b
    layers:
      - type: line
        y: b
        style:
          marks:
            line:
              stroke:
                color: nosuch.shade
""",
}


@pytest.mark.parametrize("path", BAD_CHARTS)
def test_unknown_chart_local_color_token_errors_only_that_chart(
    tmp_path, path: str
) -> None:
    project = FilesystemProject(tmp_path)
    executor = Run(
        BOARD.format(bad_chart=BAD_CHARTS[path].rstrip("\n")),
        env=build_exec_env(project),
        base_dir=project.directory(),
    )
    out = render(executor.ctx, executor.ledger, format="svg")

    assert out.board_error is None
    assert [d.code for d in out.chart_errors] == ["ERR-COLOR-TOKEN"]
    message = out.chart_errors[0].message
    assert "'bad'" in message
    assert "nosuch.shade" in message
