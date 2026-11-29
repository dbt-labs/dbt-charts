"""Compile and render a board's YAML to its SVG text, for baseline measurements."""

from __future__ import annotations

import tempfile
from pathlib import Path

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile.compiler import compile as compile_board
from dbt_charts.core.compile.config import get_theme_style
from dbt_charts.core.compile.resolve.style.board import resolve_style
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render

from .._run import Run


def body_line() -> float:
    rs = resolve_style(get_theme_style())
    size, line_height = rs.text.font.size, rs.text.font.line_height
    assert size is not None and line_height is not None
    return float(size) * float(line_height)


def render_board_svg_text(yaml_text: str) -> str:
    with tempfile.TemporaryDirectory() as tmp:
        result = compile_board(yaml_text)
        assert result.success, result.errors
        assert result.board is not None
        executor = Run(
            result.board,
            build_exec_env(FilesystemProject(Path(tmp))),
        )
        rendered = render(result.board, executor.ctx, executor.ledger, format="svg")
        assert isinstance(rendered.output, str), rendered.board_error
        return rendered.output
