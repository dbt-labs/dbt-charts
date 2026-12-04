"""A support-table entry prints in the format its query gives the column."""

from __future__ import annotations

import re

from ._svg_render import render_board_to_svg

_AGGREGATES = """title: t
queries:
  q:
    type: values
    columns: [month, series, n, share]
    values:
      - ["2025-01", p, 1200.0, 0.123]
      - ["2025-01", q, 800.0, 0.123]
      - ["2025-02", p, 1500.0, 0.2567]
      - ["2025-02", q, 300.0, 0.2567]
    formats:
      n: integer
      share: percent_whole
charts:
  c:
    type: bar
    query: q
    x: month
    y: n
    color: series
    support_table:
%s
rows: [c]
"""

_SOURCE = """title: t
queries:
  q:
    type: values
    columns: [month, value, cost]
    values:
      - ["2025-01", 1.0, 1500.0]
      - ["2025-02", 2.0, 2500.0]
    formats:
      cost: currency
charts:
  c:
    type: line
    query: q
    x: month
    y: value
    support_table:
      - source: cost
rows: [c]
"""


def _texts(svg: str) -> set[str]:
    return {
        a or b
        for a, b in re.findall(
            r"<tspan[^>]*>([^<]*)</tspan>|<text[^>]*>([^<]*)</text>", svg
        )
    }


def test_a_source_entry_follows_the_query_format() -> None:
    texts = _texts(render_board_to_svg(_SOURCE))

    assert "Cost, $K" in texts
    assert "1.5" in texts


def test_an_aggregate_entry_follows_the_query_format() -> None:
    entries = (
        "      - {aggregate: sum, source: n}\n      - {aggregate: max, source: share}"
    )

    texts = _texts(render_board_to_svg(_AGGREGATES % entries))

    assert {"2", "1.8"} <= texts, "the column's whole digits print compact"
    assert {"12", "26"} <= texts, "a percent column prints its shares as percents"


def test_a_count_aggregate_ignores_the_source_column_format() -> None:
    """A count reads rows, not the column's unit: it prints the engine's number."""
    texts = _texts(
        render_board_to_svg(_AGGREGATES % "      - {aggregate: count, source: share}")
    )

    assert "2" in texts
    assert "12" not in texts
    assert "26" not in texts


def test_a_per_series_entry_follows_the_query_format() -> None:
    texts = _texts(render_board_to_svg(_AGGREGATES % "      - {per_series: n}"))

    assert {"1,200", "1,500", "800", "300"} <= texts
