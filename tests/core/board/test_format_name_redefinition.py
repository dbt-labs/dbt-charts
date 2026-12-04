"""A board restyles an engine format by redefining its name in ``style.formats``."""

from __future__ import annotations

import pytest

from dbt_charts.core.format import column_format, resolve_format_parts
from dbt_charts.core.format_value import format_value
from dbt_charts.core.models.primitives import FormatConfig, FormatTable

from .._svg_render import render_board_to_svg


def test_redefined_currency_prints_its_own_spec_below_one() -> None:
    assert format_value(0.67, "currency", {"currency": "$.3~s"}) == "$670m"
    assert format_value(0.67, "currency", None) == "$0.67"


def test_engine_currency_swaps_to_the_boards_own_currency_full() -> None:
    formats = FormatTable(aliases={"currency_full": "$,.3f"}, currency="USD")
    assert format_value(0.67, "currency", formats) == "$0.670"
    parts = column_format("number", formats, "currency", values=[0.67])
    assert parts.spec == "$,.3f"


def test_redefined_name_is_not_house() -> None:
    redefined = resolve_format_parts("currency", {"currency": "$,.0f"})
    assert not redefined.is_house
    assert resolve_format_parts("currency", None).is_house


def test_a_destination_default_name_the_board_redefined_prints_whole() -> None:
    formats = {"integer": FormatConfig(spec=",.0f", suffix=" units")}
    total = column_format("number", formats, None, engine_default=lambda: "integer")
    assert (total.spec, total.suffix) == (",.0f", " units")


_BOARD = """
title: T
{style}
queries:
  q:
    type: values
    rows:
      - {{month: 2026-01-01, revenue: 1234567, d: 2026-03-04}}
      - {{month: 2026-02-01, revenue: 2345678, d: 2026-03-05}}
  one:
    type: values
    rows:
      - {{revenue: 1234567, d: 2026-03-04}}
charts:
{chart}
rows:
  - c
"""


def _board(style: str, chart: str) -> str:
    return _BOARD.format(style=style, chart=chart)


_BAR = """
  c:
    query: q
    type: bar
    x: month
    y: revenue
"""


_TABLE = """
  c:
    query: q
    type: table
"""


_KPI = """
  c:
    query: one
    type: kpi
    value: revenue
"""


_KPI_DATE = """
  c:
    query: one
    type: kpi
    value: d
"""


_CURRENCY = "style:\n  formats:\n    currency: '$,.0f'"


_NUMBER = "style:\n  formats:\n    number: ',.0f'"


def _currency_svg(extra_chart: str) -> str:
    chart = _BAR + "    style:\n      number_format: currency\n" + extra_chart
    return render_board_to_svg(_board(_CURRENCY, chart))


_DATE_SHORT_ISO = "style:\n  formats:\n    date_short: '%Y-%m-%d'"


_DONUT = """
  c:
    query: q
    type: donut
    theta: revenue
    color: month
    total:
      label: Total
"""


def _donut_total_svg(style: str, total_format: str = "") -> str:
    chart = _DONUT + (f"      format: {total_format}\n" if total_format else "")
    return render_board_to_svg(_board(style, chart))


def test_redefined_number_reaches_axis_table_cell_and_kpi() -> None:
    style = "style:\n  formats:\n    number: ',.0f'"
    assert "1,000,000" in render_board_to_svg(_board(style, _BAR))
    assert "1,234,567" in render_board_to_svg(_board(style, _TABLE))
    assert "1,234,567" in render_board_to_svg(_board(style, _KPI))


def test_redefined_currency_reaches_a_formatless_currency_slot() -> None:
    chart = _BAR + "    style:\n      number_format: currency\n"
    assert "$1,000,000" in render_board_to_svg(_board(_CURRENCY, chart))
    table = (
        _TABLE
        + "    style:\n      columns:\n        revenue:\n          format: currency\n"
    )
    svg = render_board_to_svg(_board(_CURRENCY, table))
    assert ">$</tspan>" in svg and "1,234,567" in svg


def test_redefined_date_short_reaches_kpi_and_table_dates() -> None:
    style = "style:\n  formats:\n    date_short: '%Y-%m-%d'"
    assert "2026-03-04" in render_board_to_svg(_board(style, _KPI_DATE))
    assert "2026-03-04" in render_board_to_svg(_board(style, _TABLE))


@pytest.mark.parametrize(
    "chart",
    [
        _BAR + "    style:\n      number_format: '.0%'\n",
        _BAR + "    style:\n      axis_y:\n        labels:\n          format: '.0%'\n",
        _TABLE
        + "    style:\n      columns:\n        revenue:\n          format: '.0%'\n",
    ],
    ids=["number_format", "labels.format", "slot format"],
)
def test_a_slots_own_format_beats_the_redefinition(chart: str) -> None:
    redefined = render_board_to_svg(_board(_NUMBER, chart.replace(".0%", ",.0f")))
    own = render_board_to_svg(_board(_NUMBER, chart))
    assert "%" in own and "%" not in redefined
    assert "1,234,567" not in own


def test_redefined_currency_reaches_a_tooltip() -> None:
    assert "$1,234,567" in _currency_svg("")


def test_redefined_currency_reaches_a_mark_label() -> None:
    svg = _currency_svg(
        "      marks:\n        bar:\n          labels:\n"
        "            visible: true\n            format: currency\n"
    )
    assert svg.count("$1,234,567") > _currency_svg("").count("$1,234,567")


def test_redefined_currency_reaches_a_data_table_strip() -> None:
    svg = _currency_svg(
        "    support_table:\n      - source: revenue\n        format: currency\n"
    )
    assert ">1,234,567<" in svg and ">Revenue, $<" in svg


def test_a_redefined_full_digit_name_keeps_its_digits_in_a_strip() -> None:
    """A redefined name prints exactly its own digits: the strip never compacts it."""
    style = "style:\n  formats:\n    currency_whole: '$,.1f'"
    strip = (
        "    support_table:\n      - source: revenue\n        format: currency_whole\n"
    )
    svg = render_board_to_svg(_board(style, _BAR + strip))
    assert ">1,234,567.0<" in svg and ">Revenue, $<" in svg


def test_one_redefined_number_looks_the_same_on_kpi_cell_axis_and_mark_label() -> None:
    style = (
        "style:\n  formats:\n    number:\n      spec: ',.0f'\n      suffix: ' widgets'"
    )
    labeled = (
        _BAR + "    style:\n      marks:\n        bar:\n          labels:\n"
        "            visible: true\n"
    )
    kpi = render_board_to_svg(_board(style, _KPI))
    cell = render_board_to_svg(_board(style, _TABLE))
    chart = render_board_to_svg(_board(style, labeled))
    assert "1,234,567" in kpi and "widgets" in kpi
    assert "1,234,567" in cell and "widgets" in cell
    assert "1,000,000 widgets" in chart  # axis tick
    assert "1,234,567 widgets" in chart  # mark label


def test_a_cascaded_number_format_on_a_date_kpi_falls_back_to_the_redefined_date_short() -> (
    None
):
    style = (
        _DATE_SHORT_ISO + "\n  charts:\n    kpi:\n      value:\n        format: ',.0f'"
    )
    assert "2026-03-04" in render_board_to_svg(_board(style, _KPI_DATE))


def test_an_unformatted_donut_total_is_an_integer() -> None:
    assert "3,580,245" in _donut_total_svg("")


def test_a_spec_less_affix_donut_total_is_an_integer_too() -> None:
    svg = _donut_total_svg("", "{prefix: '#'}")
    assert "3,580,245" in svg


def test_a_redefined_number_reaches_both_donut_totals() -> None:
    style = "style:\n  formats:\n    number: ',.1f'"
    assert "3,580,245.0" in _donut_total_svg(style)
    assert "3,580,245.0" in _donut_total_svg(style, "{prefix: '#'}")
