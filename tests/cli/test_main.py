"""Regression test: CLI entrypoint reconfigures stdout/stderr to UTF-8.

On Windows, sys.stdout/sys.stderr default to the legacy cp1252 console
codepage. Diagnostic text containing non-ASCII glyphs (e.g. an arrow) then
raises UnicodeEncodeError when printed — crashing the very code path meant
to report an error (the render command's per-board error handler).
`dbt_charts.cli.main._reconfigure_console_encoding()`
forces both streams to UTF-8 so this never happens; it is a no-op on
Linux/macOS, where the streams are already UTF-8.

These tests build an explicit cp1252 stream rather than relying on the
process locale, so they fail deterministically on every platform before the
fix and pass on every platform after it — no Windows-only gating needed.
"""

from __future__ import annotations

import io
import os
import subprocess
import sys
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

import pytest
import typer
from typer.core import TyperCommand

from dbt_charts.cli.main import _reconfigure_console_encoding, main


def _cp1252_stream() -> io.TextIOWrapper:
    return io.TextIOWrapper(io.BytesIO(), encoding="cp1252")


def test_cp1252_stream_raises_before_reconfigure() -> None:
    """Sanity check: printing a non-ASCII glyph to a raw cp1252 stream raises."""
    stream = _cp1252_stream()
    with pytest.raises(UnicodeEncodeError):
        print("→", file=stream)


def test_reconfigure_console_encoding_fixes_cp1252_stream(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """After reconfigure, a cp1252 stdout/stderr accepts non-ASCII output."""
    stdout = _cp1252_stream()
    stderr = _cp1252_stream()
    monkeypatch.setattr("sys.stdout", stdout)
    monkeypatch.setattr("sys.stderr", stderr)

    _reconfigure_console_encoding()

    assert stdout.encoding is not None and stdout.encoding.lower() == "utf-8"
    assert stderr.encoding is not None and stderr.encoding.lower() == "utf-8"
    print("Error rendering board.yml: → boom", file=stderr)  # must not raise


def test_reconfigure_console_encoding_skips_non_reconfigurable_stream(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """A stream without reconfigure() (e.g. one swapped in under test capture) is left alone."""
    monkeypatch.setattr("sys.stdout", object())
    monkeypatch.setattr("sys.stderr", object())

    _reconfigure_console_encoding()  # must not raise


def test_main_callback_reconfigures_through_real_entrypoint(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Drive the real Typer callback, not the helper in isolation.

    This guards the wiring itself: `main()` must call
    `_reconfigure_console_encoding()`. Removing that call fails here even
    though the helper's own unit tests above keep passing.
    """
    stdout = _cp1252_stream()
    stderr = _cp1252_stream()
    monkeypatch.setattr("sys.stdout", stdout)
    monkeypatch.setattr("sys.stderr", stderr)

    main(ctx=typer.Context(TyperCommand("dct")), version=None)

    assert stdout.encoding is not None and stdout.encoding.lower() == "utf-8"
    assert stderr.encoding is not None and stderr.encoding.lower() == "utf-8"


_MAP_BOARD = """\
queries:
  pts:
    columns: [lat, lon]
    values:
      - [42.0, -71.0]
charts:
  m:
    query: pts
    type: point_map
    latitude: lat
    longitude: lon
    projection: mercator
    geo_source: {url}
rows:
  - m
"""

_EMPTY_TOPOLOGY = (
    b'{"type": "Topology", "arcs": [], "objects":'
    b' {"features": {"type": "GeometryCollection", "geometries": []}}}'
)


def test_dct_render_fetches_a_url_geo_source(tmp_path: Path) -> None:
    hits: list[str] = []

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self) -> None:
            hits.append(self.path)
            self.send_response(200)
            self.send_header("Content-Length", str(len(_EMPTY_TOPOLOGY)))
            self.end_headers()
            self.wfile.write(_EMPTY_TOPOLOGY)

    server = HTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    (tmp_path / "dbt_charts.yml").write_text("")
    url = f"http://127.0.0.1:{server.server_port}/geo.json"
    (tmp_path / "board.yml").write_text(_MAP_BOARD.format(url=url))
    try:
        result = subprocess.run(
            [sys.executable, "-m", "dbt_charts.cli.main", "render", "board.yml"]
            + ["-o", "out.svg"],
            cwd=tmp_path,
            env={**os.environ, "DO_NOT_TRACK": "1", "DCT_NO_WORKSPACE_GUARD": "1"},
            capture_output=True,
            text=True,
            check=False,
        )
    finally:
        server.shutdown()

    assert result.returncode == 0, result.stderr
    assert "ERR-GEO-SOURCE-UNAVAILABLE" not in result.stderr
    assert hits == ["/geo.json"]
