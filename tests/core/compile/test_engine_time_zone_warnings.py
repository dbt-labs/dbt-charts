"""The engine reports a source that cannot honor the board's time zone."""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile.engine import engine_compile
from dbt_charts.core.diagnostics.codes_execute import (
    WARN_SESSION_TIME_ZONE_UNSUPPORTED,
    WARN_SOURCE_TIME_ZONE_OVERRIDDEN,
)

_SOURCES = """
sources:
  lite:
    type: sqlite
    path: x.db
  duck:
    type: duckdb
    path: ":memory:"
  duck_tokyo:
    type: duckdb
    path: ":memory:"
    settings:
      TimeZone: Asia/Tokyo
  trino_tokyo:
    type: trino
    host: trino.example.com
    catalog: lake
    schema: public
    user: ana
    timezone: Asia/Tokyo
"""

_BOARD = """
regional:
  time_zone: {zone}
queries:
  q:
    source: {source}
    sql: SELECT 1 AS n
charts:
  c:
    query: q
    type: table
rows:
  - c
"""


def _codes(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    source: str,
    zone: str = "America/New_York",
) -> list[str]:
    (tmp_path / "dbt_charts.yml").write_text(_SOURCES)
    (tmp_path / "charts").mkdir()
    (tmp_path / "charts/board.yml").write_text(_BOARD.format(zone=zone, source=source))
    project = local_project(tmp_path)
    compiled = engine_compile(project.path("charts/board.yml"))
    return [d["code"] for d in compiled.diagnostics() if "TIME-ZONE" in d["code"]]


@pytest.mark.parametrize(
    ("source", "zone", "codes"),
    [
        ("lite", "America/New_York", [WARN_SESSION_TIME_ZONE_UNSUPPORTED.code]),
        ("lite", "UTC", []),
        ("duck", "America/New_York", []),
        ("duck_tokyo", "America/New_York", [WARN_SOURCE_TIME_ZONE_OVERRIDDEN.code]),
        ("trino_tokyo", "America/New_York", [WARN_SOURCE_TIME_ZONE_OVERRIDDEN.code]),
    ],
)
def test_the_engine_reports_the_source_time_zone_warnings(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    source: str,
    zone: str,
    codes: list[str],
) -> None:
    assert _codes(tmp_path, local_project, source, zone) == codes
