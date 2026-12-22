"""``regional`` sets the board's d3 locale; ``regional.currency`` swaps the symbol
its currency template prints, at the locale's placement."""

from __future__ import annotations

import re
from typing import Any

import pytest
import yaml

from .._svg_render import render_board_to_svg

_NBSP = "\u00a0"


_CUSTOM: dict[str, Any] = {
    "decimal": ",",
    "thousands": ".",
    "grouping": [3],
    "currency": ["", " EUR"],
    "percent": " %",
}


_PLACEMENT_BOARD = """
title: P
regional:
  locale:
    number: de-DE
queries:
  q:
    type: values
    rows:
      - {{m: 2024-01-01, v: 441200000}}
      - {{m: 2024-02-01, v: 448900000}}
      - {{m: 2024-03-01, v: 456100000}}
  one:
    type: values
    rows:
      - {{v: 1234567}}
charts:
  c:
{chart}
rows:
  - c
"""


def test_an_axis_that_repeats_its_unit_follows_the_locale() -> None:
    board = yaml.safe_load(_PLACEMENT_BOARD.format(chart="    query: q"))
    board["queries"]["q"]["rows"] = [
        {"c": "A", "v": 1234.5},
        {"c": "B", "v": 2345.5},
    ]
    board["charts"]["c"] = {
        "query": "q",
        "type": "bar",
        "x": "c",
        "y": "v",
        "style": {"number_format": "currency_whole"},
    }
    svg = render_board_to_svg(yaml.safe_dump(board))
    cells = [c for c in re.findall(r"<text[^>]*>([^<]*)</text>", svg) if "€" in c]
    assert len(cells) > 1 and all(c.endswith(f"{_NBSP}€") for c in cells), cells


def test_a_ruler_axis_that_repeats_its_unit_trails_the_magnitude() -> None:
    board = yaml.safe_load(_PLACEMENT_BOARD.format(chart="    query: q"))
    board["queries"]["q"]["rows"] = [
        {"c": "A", "v": 1234567},
        {"c": "B", "v": 987654},
    ]
    board["charts"]["c"] = {
        "query": "q",
        "type": "bar",
        "x": "c",
        "y": "v",
        "style": {"number_format": "currency", "axis_y": {"ticks": {"count": 4}}},
    }
    svg = render_board_to_svg(yaml.safe_dump(board))
    cells = [c for c in re.findall(r"<text[^>]*>([^<]*)</text>", svg) if "€" in c]
    assert len(cells) > 1, cells
    assert all(re.fullmatch(rf"[\d.,]+{_NBSP}Mio.{_NBSP}€", c) for c in cells), cells


@pytest.mark.parametrize(("locale", "symbol"), [("en-US", "$"), ("de-DE", "€")])
def test_a_left_axis_support_table_prints_bare_cells_and_names_the_currency(
    locale: str, symbol: str
) -> None:
    chart = (
        "    query: q\n    type: bar\n    x: m\n    y: v\n    style:\n"
        "      axis_y:\n        position: left\n    support_table:\n"
        "      - source: v\n        format: currency_whole\n        label: V\n"
    )
    board = _PLACEMENT_BOARD.format(chart=chart).replace("de-DE", locale)
    svg = render_board_to_svg(board)
    strip = svg.split('class="mark-text role-mark strip"', 1)[1].split("</g>", 1)[0]
    cells = [
        re.sub(r"<[^>]+>", "", c) for c in re.findall(r"<text[^>]*>(.*?)</text>", strip)
    ]
    assert len(cells) == 3, cells
    assert not any(symbol in c for c in cells), cells
    assert re.search(rf">V, {re.escape(symbol)}[^<]*<", svg), svg


def test_a_negative_anchored_tick_leads_with_the_currency_then_the_sign() -> None:
    board = yaml.safe_load(_PLACEMENT_BOARD.format(chart="    query: q"))
    board["queries"]["q"]["rows"] = [
        {"m": "2024-01-01", "v": -441200000},
        {"m": "2024-02-01", "v": -248900000},
        {"m": "2024-03-01", "v": -156100000},
    ]
    board["charts"]["c"] = {
        "query": "q",
        "type": "line",
        "x": "m",
        "y": "v",
        "style": {"number_format": "currency"},
    }
    svg = render_board_to_svg(yaml.safe_dump(board))
    cells = [c for c in re.findall(r"<text[^>]*>([^<]*)</text>", svg) if "€" in c]
    assert cells == [c for c in cells if c.startswith("€−")], cells
    assert cells, svg


def _board(
    chart: dict[str, Any],
    regional: dict[str, Any] | None,
    rows: list[list[Any]] | None = None,
) -> str:
    values = rows or [["A", 1234567, 9], ["B", 2345678, 8]]
    board: dict[str, Any] = {
        "title": "t",
        "style": {},
        "queries": {
            "q": {"columns": ["channel", "v", "w"], "values": values},
            "one": {"columns": ["channel", "v", "w"], "values": values[:1]},
        },
        "charts": {"c": chart},
        "rows": ["c"],
    }
    if regional is not None:
        board["regional"] = regional
    return yaml.safe_dump(board, sort_keys=False, allow_unicode=True)


_FMT = {"format": "currency"}


_BAR = {"type": "bar", "query": "q", "x": "channel", "y": "v"}


_DESTINATIONS: dict[str, dict[str, Any]] = {
    "table": {"type": "table", "query": "q", "style": {"columns": {"v": _FMT}}},
    "kpi_headline": {
        "type": "kpi",
        "query": "one",
        "value": "v",
        "style": {"value": _FMT},
    },
    "kpi_support": {
        "type": "kpi",
        "query": "one",
        "value": "w",
        "support": {"value": "v", "label": "vs", "format": "currency"},
    },
    "bar_axis": _BAR | {"style": {"number_format": "currency"}},
    "line_axis": {"type": "line", "query": "q", "x": "channel", "y": "v"}
    | {"style": {"number_format": "currency"}},
    "mirror_axis": {"type": "line", "query": "q", "x": "channel", "y": "v"}
    | {"style": {"number_format": "currency", "axis_y": {"mirror": True}}},
    "tooltip": _BAR | {"style": {"number_format": "currency"}},
    "mark_label": _BAR
    | {
        "style": {"marks": {"bar": {"labels": {"visible": True, "format": "currency"}}}}
    },
    "support_table": _BAR
    | {"support_table": {"entries": [{"source": "v", "label": "V", **_FMT}]}},
}


_PAINTED = re.compile(r"<text[^>]*>(.*?)</text>|aria-label=\"([^\"]*)\"", re.S)


def _painted(svg: str) -> str:
    # An axis's `aria-label` summary quotes the raw scale domain, never a formatted value.
    svg = re.sub(r'aria-label="[XY]-axis[^"]*"', "", svg)
    return " ".join(re.sub(r"<[^>]+>", "", a or b) for a, b in _PAINTED.findall(svg))


_REGIONALS: dict[str, tuple[dict[str, Any] | None, str]] = {
    "en-US": (None, "$"),
    "en-US-EUR": ({"currency": "EUR"}, "€"),
    "de-DE": ({"locale": {"number": "de-DE"}}, "€"),
    "sv-SE-USD": ({"locale": {"number": "sv-SE"}, "currency": "USD"}, "$"),
}


def _placement_cells(chart: str) -> list[str]:
    svg = render_board_to_svg(_PLACEMENT_BOARD.format(chart=chart))
    cells = re.findall(r"<text[^>]*>(.*?)</text>", svg, re.S)
    return [re.sub(r"<[^>]+>", "", c) for c in cells if "€" in c]


@pytest.mark.parametrize("regional", sorted(_REGIONALS))
@pytest.mark.parametrize("name", sorted(_DESTINATIONS))
def test_the_currency_reaches_every_destination(name: str, regional: str) -> None:
    authored, symbol = _REGIONALS[regional]
    text = _painted(render_board_to_svg(_board(_DESTINATIONS[name], authored)))
    assert symbol in text
    assert all(other not in text for other in {"$", "€", "kr"} - {symbol}), text


@pytest.mark.parametrize("name", sorted(_DESTINATIONS))
def test_under_one_swaps_to_plain_digits_in_every_destination(name: str) -> None:
    rows = [["A", 0.67, 1], ["B", 0.42, 2]]
    text = _painted(
        render_board_to_svg(
            _board(_DESTINATIONS[name], {"locale": {"number": "de-DE"}}, rows)
        )
    )
    assert "€" in text
    assert not re.search(r"\d+m\b", text), text
    assert re.search(r"0,[0-9]+", text)


def test_a_board_alias_to_a_money_name_prints_the_currency() -> None:
    board = yaml.safe_load(_board(_DESTINATIONS["table"], {"currency": "EUR"}))
    board["style"]["formats"] = {"money": "currency"}
    board["charts"]["c"]["style"]["columns"]["v"]["format"] = "money"
    text = _painted(render_board_to_svg(yaml.safe_dump(board)))
    assert "€" in text and "$" not in text


def test_a_custom_locale_reaches_the_painted_text() -> None:
    chart = _BAR | {"style": {"number_format": "currency_whole"}}
    text = _painted(render_board_to_svg(_board(chart, {"locale": {"number": _CUSTOM}})))
    assert " EUR" in text and "$" not in text, text
    assert re.search(r"\d\.\d{3}", text), text


def test_a_table_column_in_anchors_mode_leads_with_the_currency() -> None:
    cells = _placement_cells(
        "    query: q\n    type: table\n    style:\n      columns:\n"
        "        v:\n          format: currency\n"
    )
    assert cells == ["€441M"]


def test_a_table_column_that_repeats_follows_the_locale() -> None:
    cells = _placement_cells(
        "    query: q\n    type: table\n    style:\n      columns:\n        v:\n"
        "          format:\n            spec: currency\n            repeat: every\n"
    )
    assert cells == [f"441M{_NBSP}€", f"449M{_NBSP}€", f"456M{_NBSP}€"]


def test_a_support_row_names_the_currency_in_its_label_and_prints_bare_cells() -> None:
    cells = _placement_cells(
        "    query: q\n    type: bar\n    x: m\n    y: v\n    support_table:\n"
        "      - source: v\n        format: currency\n        label: V\n"
    )
    assert cells == [f"V, €{_NBSP}M"]


def test_a_kpi_follows_the_locale() -> None:
    cells = _placement_cells(
        "    query: one\n    type: kpi\n    value: v\n    style:\n      value:\n"
        "        format: currency\n"
    )
    assert cells == [f"1,23Mio.{_NBSP}€"]


def test_an_axis_that_anchors_its_unit_leads_with_the_currency() -> None:
    cells = _placement_cells(
        "    query: q\n    type: line\n    x: m\n    y: v\n    style:\n"
        "      number_format: currency\n"
    )
    assert cells and all(c.startswith("€") for c in cells), cells


def test_a_comma_decimal_locale_pads_trimmed_digits_on_their_decimal_mark() -> None:
    board = yaml.safe_load(_PLACEMENT_BOARD.format(chart="    query: q"))
    board["queries"]["q"]["rows"] = [
        {"m": "2024-01-01", "v": 1234.5},
        {"m": "2024-02-01", "v": 2.75},
    ]
    trimmed = {"format": ",.2~f"}
    board["charts"]["c"] = {
        "query": "q",
        "type": "table",
        "style": {"columns": {"v": trimmed}},
    }
    table = _painted(render_board_to_svg(yaml.safe_dump(board)))
    assert "1.234,5" in table and "2,75" in table, table
    board["charts"]["c"] = {
        "query": "q",
        "type": "bar",
        "x": "m",
        "y": "v",
        "support_table": [{"source": "v", "label": "V", **trimmed}],
    }
    strip = _painted(render_board_to_svg(yaml.safe_dump(board)))
    assert "1.234,5" in strip and "2,75" in strip, strip


@pytest.mark.parametrize(
    ("name", "header"), [("currency_whole", "V, €"), ("currency", f"V, €{_NBSP}M")]
)
def test_a_support_strip_names_its_unit_whatever_its_repeat(
    name: str, header: str
) -> None:
    """An entry's own `currency_whole` prints whole units; `repeat` does not touch its bare cells."""
    cells = _placement_cells(
        "    query: q\n    type: bar\n    x: m\n    y: v\n    support_table:\n"
        f"      - source: v\n        format:\n          spec: {name}\n"
        "          repeat: every\n        label: V\n"
    )
    assert cells == [header], cells


def test_a_nested_board_draws_in_its_roots_currency() -> None:
    board = """
title: Root
regional:
  currency: EUR
queries:
  q:
    type: values
    rows:
      - {v: 1234.5}
charts:
  c:
    query: q
    type: kpi
    value: v
    style:
      value:
        format: currency_full
rows:
  - title: Inner
    rows:
      - c
"""
    assert "€" in render_board_to_svg(board)
    assert "€" not in render_board_to_svg(
        board.replace("  currency: EUR\n", "  currency: USD\n")
    )
