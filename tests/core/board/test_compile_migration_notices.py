"""In-memory migration notices surface as WARN-SCHEMA-MIGRATED diagnostics.

A notice that escapes as a Python warning reaches stderr as raw text and
corrupts `--diagnostics-json` streams.
"""

from __future__ import annotations

import threading

import pytest

from dbt_charts.core.migrations import (
    SchemaMigrationWarning,
    collect_migration_notices,
    prepare_board_mapping,
)
from dbt_charts.core.migrations.migrations import warn_migration
from dbt_charts.core.parse.parser import load_yaml_mapping

_RETIRED_BOARD = """\
title: t
queries:
  q:
    type: values
    columns: [n]
    values:
      - [1]
charts:
  revenue:
    type: bar
    query: q
    x: n
    y: n
    style:
      axis_y:
        format: currency_whole
rows:
  - revenue
"""


def test_migration_outside_compile_still_warns() -> None:
    with pytest.warns(SchemaMigrationWarning, match="migrated this YAML in memory"):
        prepare_board_mapping(load_yaml_mapping(_RETIRED_BOARD))


def test_collectors_are_isolated_across_threads() -> None:
    barrier = threading.Barrier(2)
    collected: dict[str, list[str]] = {}

    def run(name: str) -> None:
        with collect_migration_notices() as notices:
            barrier.wait()
            warn_migration(name, stacklevel=1)
            barrier.wait()
        collected[name] = [n.message for n in notices]

    threads = [threading.Thread(target=run, args=(n,)) for n in ("a", "b")]
    for t in threads:
        t.start()
    for t in threads:
        t.join()

    assert collected == {"a": ["a"], "b": ["b"]}
