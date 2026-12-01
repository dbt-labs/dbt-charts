"""`dct serve` shows an engine refusal in its own output, without --verbose."""

from __future__ import annotations

import os
import socket
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

import pytest

# The engine refuses this board by name: a line with a bar layer under `multiples:` is not supported
# (`libs/chart-svg/sweep/refusal_fixtures/line-bind-layer-bar-multiples.yml`).
# When that guard is lifted, pick another fixture whose ledger row is still a `refuse!`.
_REFUSED_BOARD = """\
width: 600
queries:
  q:
    type: values
    columns: [d, y, z, g]
    values:
    - [a, 40, 30, a]
    - [b, 55, 42, b]
    - [c, 48, 36, a]
charts:
  c:
    query: q
    type: line
    x: d
    y: y
    multiples:
      rows: g
    layers:
    - type: bar
      y: z
rows: [c]
"""


def _free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def _get(url: str, timeout: float) -> int:
    with urllib.request.urlopen(url, timeout=timeout) as resp:  # noqa: S310 — localhost
        return int(resp.status)


@pytest.mark.skipif(sys.platform == "win32", reason="POSIX SIGINT delivery")
@pytest.mark.timeout(90)
def test_serve_logs_the_engine_refusal_of_a_board_it_draws(tmp_path: Path) -> None:
    (tmp_path / "charts").mkdir()
    (tmp_path / "charts" / "refused.yml").write_text(_REFUSED_BOARD)
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  local:\n    type: duckdb\n    path: ':memory:'\n"
    )
    port = _free_port()
    base = f"http://127.0.0.1:{port}"
    err_path = tmp_path / "serve.err"
    with err_path.open("w") as err:
        proc = subprocess.Popen(  # noqa: S603 — our own CLI
            [
                sys.executable,
                "-c",
                "from dbt_charts.cli.main import app; app()",
                "serve",
                "--port",
                str(port),
                "--host",
                "127.0.0.1",
                "--no-cache",
            ],
            cwd=tmp_path,
            # The refusal this test reads only exists in `auto`, the default: a shell pinning another mode would change what serve logs.
            env={**os.environ, "DCT_RENDER_ENGINE": "auto"},
            stdout=subprocess.DEVNULL,
            stderr=err,
        )
        try:
            deadline = time.monotonic() + 30
            while True:
                try:
                    _get(f"{base}/health", timeout=1)
                    break
                except OSError:
                    assert time.monotonic() < deadline, "serve never came up"
                    time.sleep(0.2)
            assert _get(f"{base}/refused/", timeout=60) == 200
            deadline = time.monotonic() + 60
            while "engine refused board" not in err_path.read_text():
                assert time.monotonic() < deadline, err_path.read_text()
                time.sleep(0.2)
        finally:
            proc.kill()
            proc.wait()
    assert "ERR-ENGINE-REFUSED" in err_path.read_text()
