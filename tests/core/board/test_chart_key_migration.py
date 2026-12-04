"""The 0.11.0 `legend` / `endpoint_labels` / `series_label` grammar migrates to `style.key`."""

from __future__ import annotations

from dbt_charts.core.migrations.migrations import migrate_yaml_text
from dbt_charts.core.parse.parser import load_yaml_mapping

_BOARD = """
queries:
  q:
    type: values
    rows:
      - {{m: "2024-01-01", s: a, v: 1}}
      - {{m: "2024-02-01", s: a, v: 2}}
charts:
  c:
    type: {kind}
    query: q
    x: m
    y: v
    color: s
    style:
{style}
rows:
  - c
"""


def test_a_hidden_legend_on_a_line_is_dropped() -> None:
    migrated = migrate_yaml_text(
        _BOARD.format(kind="line", style="      legend:\n        visible: false\n")
    )

    assert "key:" not in migrated


def test_a_legend_holding_values_and_a_position_rewrites_as_text() -> None:
    """The entry list sits at the legend's own column, beside a `position` the
    `edge` rewrite splits across two parents."""
    text = _BOARD.format(
        kind="line",
        style=(
            "      legend:\n"
            "        position: top\n"
            "        direction: horizontal\n"
            "        values:\n"
            "        - Solar\n"
            "        - Natural gas"
        ),
    )

    migrated = load_yaml_mapping(migrate_yaml_text(text))

    assert migrated["charts"]["c"]["style"] == {
        "key": {
            "legend": {
                "position": {"edge": "top", "overlay": False},
                "direction": "horizontal",
                "values": ["Solar", "Natural gas"],
            }
        }
    }
