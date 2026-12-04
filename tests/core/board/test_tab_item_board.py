"""`tabs` maps each tab's label to a nested board."""

from __future__ import annotations

import re

from dbt_charts.core.migrations import (
    migrate_yaml_text,
)
from dbt_charts.core.migrations.migrations import package_schemas
from dbt_charts.core.parse.parser import load_yaml_mapping

from .._svg_render import render_board_to_svg


def test_a_pane_takes_its_authored_width_and_height() -> None:
    svg = render_board_to_svg(
        """
queries:
  q:
    type: values
    columns: [a]
    values:
      - [1]
charts:
  c:
    type: bar
    query: q
    x: a
    y: a
tabs:
  A:
    width: 300
    height: 120
    rows:
      - c
  B:
    text: there
"""
    )

    chart = re.search(
        r'data-chart-id="c"[^>]*data-chart-width="([\d.]+)" data-chart-height="([\d.]+)"',
        svg,
    )
    assert chart
    assert (float(chart[1]), float(chart[2])) == (300, 120)


def test_text_rewrite_turns_the_tab_list_into_the_tabs_mapping() -> None:
    out = migrate_yaml_text(
        "tabs:\n  items:\n    - title: Overview\n      text: hi\n",
        stop_target=package_schemas().dev.version,
    )

    assert load_yaml_mapping(out)["tabs"] == {"Overview": {"text": "hi"}}


def test_text_rewrite_converts_a_compact_tab_list_in_a_row() -> None:
    out = migrate_yaml_text(
        "rows:\n  - tabs:\n      items:\n      - title: A\n        icon: x\n        text: a\n"
        "      - title: B\n        text: b\n  - text: after\n",
        stop_target=package_schemas().dev.version,
    )

    assert load_yaml_mapping(out)["rows"] == [
        {"tabs": {"A": {"text": "a"}, "B": {"text": "b"}}},
        {"text": "after"},
    ]


def test_text_rewrite_moves_position_to_style_and_drops_id_and_default() -> None:
    out = migrate_yaml_text(
        "tabs:\n  id: view\n  default: B\n  position: left\n  items:\n"
        "    - title: A\n      text: a\n    - title: B\n      text: b\n",
        stop_target=package_schemas().dev.version,
    )

    board = load_yaml_mapping(out)
    assert board["tabs"] == {"A": {"text": "a"}, "B": {"text": "b"}}
    assert board["style"] == {"layout": {"tabs": {"position": "left"}}}
