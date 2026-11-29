"""A board whose text writes a project image reaches the real engine with no host image,
which refuses it by name; the router draws that board with the current renderer."""

from __future__ import annotations

import logging
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import engine_router, render

from ..._run import Run

_YAML = """
title: Logo
text: |
  ![logo](/assets/images/logo.png)
"""


@pytest.fixture(autouse=True)
def auto_mode() -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


def test_a_board_text_image_the_host_cannot_supply_falls_back_and_logs_the_refusal(
    tmp_path: Path, caplog: pytest.LogCaptureFixture
) -> None:
    result = compile_board(_YAML)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, build_exec_env(FilesystemProject(tmp_path)))
    before = engine_router.routing_counts()
    with caplog.at_level(logging.WARNING, logger=engine_router.__name__):
        rendered = render(result.board, run.ctx, run.ledger, format="svg")
    after = engine_router.routing_counts()
    assert rendered.board_error is None, rendered.board_error
    assert "ERR-ENGINE-REFUSED" in caplog.text
    assert "that the host neither read nor reported unreadable" in caplog.text
    assert after["fallback"] == before["fallback"] + 1
    assert after["engine"] == before["engine"]
