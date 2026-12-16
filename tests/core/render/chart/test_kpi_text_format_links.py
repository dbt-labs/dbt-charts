"""A KPI value under an ``email`` / ``url`` format links."""

from __future__ import annotations

from pathlib import Path

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.execute.env import build_exec_env

from ...._run import Run
from ..._text_format_board import text_format_board


def test_yaml_output_emits_no_link_for_a_format_implied_one() -> None:
    chart = "    type: kpi\n    value: email\n"
    rows = "      - {email: 'ann@example.com'}\n"
    run = Run(
        text_format_board(rows, chart, formats="      email: email\n"),
        env=build_exec_env(FilesystemProject(Path.cwd())),
    )
    out = run.render(format="yaml").output
    assert "link:" not in out
    assert "mailto" not in out
