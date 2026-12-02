"""Every page `dct serve` sends names an icon, so no page load probes /favicon.ico."""

from __future__ import annotations

import base64
import re
from pathlib import Path

from fastapi.testclient import TestClient

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.serve.server import _serve_template, create_server

_BOARD = """\
title: Overview
queries:
  q:
    type: values
    rows:
      - n: 1
charts:
  t:
    query: q
    type: table
rows:
  - t
"""
_PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
_ICON_HREF = re.compile(r'<link rel="icon"[^>]*href="data:image/png;base64,([^"]+)"')


def _icon_png(page: str) -> bytes:
    match = _ICON_HREF.search(page)
    assert match, "page head declares no icon"
    return base64.b64decode(match.group(1))


def test_board_page_declares_a_png_icon(tmp_path: Path) -> None:
    (tmp_path / "charts").mkdir()
    (tmp_path / "charts" / "overview.yml").write_text(_BOARD)
    with TestClient(create_server(FilesystemProject(tmp_path))) as client:
        page = client.get("/overview/")
    assert page.status_code == 200, page.text
    assert _icon_png(page.text).startswith(_PNG_SIGNATURE)


def test_empty_project_intro_page_declares_an_icon(tmp_path: Path) -> None:
    with TestClient(create_server(FilesystemProject(tmp_path))) as client:
        page = client.get("/")
    assert "No boards yet" in page.text
    assert _icon_png(page.text)


def test_invalid_board_error_page_declares_an_icon(tmp_path: Path) -> None:
    (tmp_path / "charts").mkdir()
    (tmp_path / "charts" / "broken.yml").write_text("title: Broken\nrows:\n  - t\n")
    with TestClient(
        create_server(FilesystemProject(tmp_path)), raise_server_exceptions=False
    ) as client:
        page = client.get("/broken/")
    assert page.status_code == 422
    assert _icon_png(page.text)


def test_streamed_loading_chunk_declares_an_icon() -> None:
    # The loading chunk reaches the browser before any query runs, so the
    # browser decides about /favicon.ico from this head alone.
    assert _icon_png(_serve_template("loading.html.j2").render(chrome=""))
