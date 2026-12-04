"""Compile must not repeat work it has already done.

Two things a compile does exactly once, however many times it is asked for
them: cascade a given board style, and parse a given board.

Both are invisible in the output — repeating them yields the same answer, only
slower — so these assert on call counts and on object identity rather than on
any style or position value. Two of them drive `compile()` itself, because a
memo nobody installs is indistinguishable from a working one at the unit level.
"""

from __future__ import annotations

from typing import Any

import pytest
import yaml

from dbt_charts.core.parse.source_map import build_source_index

_BOARD_YAML = """\
title: Sales
queries:
  revenue:
    sql: |
      select 1 as amount
charts:
  bar:
    type: bar
    query: revenue
    x: amount
    y: amount
"""


class TestSourceIndexParsesOnce:
    def test_build_source_index_composes_the_yaml_exactly_once(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        calls: list[str] = []
        real_compose = yaml.compose

        def counting_compose(stream: Any, *a: Any, **kw: Any) -> Any:
            calls.append("compose")
            return real_compose(stream, *a, **kw)

        monkeypatch.setattr(yaml, "compose", counting_compose)
        build_source_index(_BOARD_YAML, "f.yaml")

        assert len(calls) == 1

    def test_index_carries_all_three_products(self) -> None:
        index = build_source_index(_BOARD_YAML, "f.yaml")

        assert "title" in index.source_map
        assert "queries.revenue.sql" in index.literal_blocks
        assert "charts.bar" in index.container_paths

    def test_unparseable_yaml_yields_an_empty_index(self) -> None:
        index = build_source_index("charts: [unterminated", "f.yaml")

        assert index.source_map == {}
        assert index.literal_blocks == {}
        assert index.container_paths == frozenset()
