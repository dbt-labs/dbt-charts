"""Rendering a board never fetches a remote image over the network.

A render worker that GETs whatever URL a board author typed is blind SSRF on
Cloud, and every unreachable host stalls the render. Every surface that
paints markdown -- title, text block (paragraph, list item, table cell) and
callout -- is exercised.
"""

from pathlib import Path
from unittest.mock import patch

from dbt_charts.core.board import render_dashboard
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.project import InMemoryBoard

from ...conftest import InMemoryProject

_BOARD = """\
title: '![t](https://example.invalid/title.png) Sales'
text: |
  Intro ![p](https://example.invalid/para.png) text

  - ![l](https://example.invalid/list.png) item

  | a | b |
  | --- | --- |
  | ![c](https://example.invalid/cell.png) | x |
rows:
  - note:
      type: callout
      title: '![ct](https://example.invalid/callout-title.png) Heads up'
      message: 'See ![m](https://example.invalid/message.png)'
"""


def test_rendering_a_board_never_fetches_a_remote_image() -> None:
    project = InMemoryProject(Path("/proj"), {})

    with patch("urllib.request.urlopen") as mock_urlopen:
        result = render_dashboard(
            board=InMemoryBoard(_BOARD, path=None),
            project=project,
            env=build_exec_env(project, read_only=False),
            result_cache=None,
            format="svg",
        )

    assert result.status == "ok", result.chart_errors or result.board_error
    assert isinstance(result.data, str)
    for name in ("title", "para", "list", "cell", "callout-title", "message"):
        assert f'href="https://example.invalid/{name}.png"' in result.data, name
    mock_urlopen.assert_not_called()
