"""A KPI's conditional rules live at ``style.conditional``.

Each rule is one predicate plus the card style it applies, restricted to the
fields a rule may set. Rules evaluate in order: every matching rule
applies its keys, the later match wins per key, and ``default`` applies only
when nothing else in its column matched. The body path names the row it styles.
"""

from __future__ import annotations

import re
from typing import Any

import pytest

from dbt_charts.core.migrations import migrate_yaml_text
from dbt_charts.core.parse.parser import load_yaml_mapping

from ._kpi_board import kpi_svg, render_kpi_board

_OLD = """\
queries:
  q:
    type: values
    columns: [total, change]
    values:
      - [100, 12]
charts:
  k:
    query: q
    type: kpi
    value: total
    support:
      value: change
    background:
      column: total
      scale:
        palette: ["#ffffff", "#3366cc"]
    conditional_formatting:
      total:
        when:
          - gt: 50
            background: "#166534"
            font:
              color: "#ffffff"
      change:
        when:
          - lt: 0
            font:
              color: "#aa0000"
rows:
  - k
"""


def _migrate(text: str) -> str:
    return migrate_yaml_text(text)


def _migrated(text: str) -> dict[str, Any]:
    return load_yaml_mapping(_migrate(text))["charts"]["k"]


def test_old_kpi_board_migrates() -> None:
    k = _migrated(_OLD)
    assert "conditional_formatting" not in k and "background" not in k
    assert k["style"]["background"]["column"] == "total"
    assert k["style"]["conditional"]["total"] == [
        {"gt": 50, "background": "#166534", "value": {"font": {"color": "#ffffff"}}}
    ]
    assert k["style"]["conditional"]["change"] == [
        {"lt": 0, "support": {"font": {"color": "#aa0000"}}}
    ]


def test_a_support_rule_glyph_cannot_migrate() -> None:
    text = _OLD.replace(
        '            font:\n              color: "#aa0000"',
        '            glyph: "v"',
    )
    with pytest.raises(Exception, match=r"support\.good"):
        _migrate(text)


def test_a_support_rule_tone_migrates_to_support_tone() -> None:
    text = _OLD.replace(
        '            font:\n              color: "#aa0000"',
        "            tone: negative",
    )
    assert _migrated(text)["style"]["conditional"]["change"] == [
        {"lt": 0, "support": {"tone": "negative"}}
    ]


def test_a_headline_rule_tone_cannot_migrate() -> None:
    text = _OLD.replace(
        '            background: "#166534"\n',
        '            background: "#166534"\n            tone: positive\n',
    )
    with pytest.raises(Exception, match=r"headline"):
        _migrate(text)


def test_both_background_spellings_cannot_migrate() -> None:
    text = (
        _OLD.replace("rows:\n  - k", "").replace(
            "    support:\n", "    style:\n      background: '#fff'\n    support:\n"
        )
        + "rows:\n  - k\n"
    )
    with pytest.raises(Exception, match=r"style\.background"):
        _migrate(text)


def _background_fills(value: int) -> set[str]:
    svg = kpi_svg(
        {
            "value": "revenue",
            "style": {
                "background": {
                    "column": "revenue",
                    "scale": {"palette": ["#ffffff", "#3366cc"], "domain": [0, 100]},
                }
            },
        },
        [{"revenue": value}],
    )
    return {f.lower() for f in re.findall(r'fill="(#[0-9a-fA-F]{6})"', svg)}


def test_a_kpi_background_gradient_paints_a_card_that_varies_with_the_value() -> None:
    assert "#3366cc" in _background_fills(100)
    assert "#3366cc" not in _background_fills(0)
    assert "#99b3e6" in _background_fills(50)


def test_a_kpi_background_gradient_refuses_a_key_it_does_not_read() -> None:
    with pytest.raises(Exception, match="unknown_key"):
        render_kpi_board(
            {"value": "revenue", "style": {"background": {"unknown_key": "bad"}}},
            [{"revenue": 1}],
        )
