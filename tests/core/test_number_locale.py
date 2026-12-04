"""``regional.locale`` sets the number separators on every painted surface."""

from __future__ import annotations

import re

import pytest

from ._svg_render import render_board_to_svg

_BOARD = """
title: Locale
regional:
  locale:
    number: fr-FR
queries:
  q:
    type: values
    rows:
      - {region: North, revenue: 1234567.5}
      - {region: South, revenue: 2345678.25}
charts:
  bars:
    query: q
    type: bar
    x: region
    y: revenue
    style:
      axis_y:
        labels:
          format: ",.0f"
  tbl:
    query: q
    type: table
    style:
      columns:
        revenue:
          format: ",.2f"
  kpi:
    query: q
    type: kpi
    value: revenue
    style:
      value:
        format: ",.1f"
rows:
  - cols: [bars, tbl, kpi]
"""


def test_fr_fr_separators_on_vega_and_python_surfaces() -> None:
    svg = render_board_to_svg(_BOARD)
    assert "2\xa0000\xa0000" in svg  # Vega axis tick
    assert "1\xa0234\xa0567,50" in svg  # Python table cell
    assert "1\xa0234\xa0567,5" in svg  # Python KPI
    assert "1,234,567" not in svg


def test_an_authored_dollar_spec_paints_the_locales_currency() -> None:
    svg = render_board_to_svg(_BOARD.replace('",.2f"', '"$,.2f"'))
    # The table paints the currency symbol as its own aligned element.
    assert ">1\xa0234\xa0567,50<" in svg
    assert ">€<" in svg
    assert ">$<" not in svg


def test_a_money_name_takes_the_locales_separators_and_the_boards_currency() -> None:
    board = _BOARD.replace(
        "    number: fr-FR\n", "    number: fr-FR\n  currency: EUR\n"
    )
    svg = render_board_to_svg(board.replace('",.2f"', "currency_full"))
    # A table column declares its unit once: the currency leads.
    assert ">€<" in svg and ">1\xa0234\xa0567,50<" in svg
    assert ">$<" not in svg


_MAGNITUDE_BOARD = """
title: Magnitudes
regional:
  locale:
    number: de-DE
queries:
  q:
    type: values
    rows:
      - {region: North, revenue: 1500000}
      - {region: South, revenue: 2500000}
  total:
    type: values
    rows:
      - {revenue: 4000000}
charts:
  bars:
    query: q
    type: bar
    x: region
    y: revenue
  kpi:
    query: total
    type: kpi
    value: revenue
rows:
  - cols: [bars, kpi]
"""


def test_a_named_locale_abbreviates_magnitudes_in_its_language() -> None:
    texts = re.findall(r">([^<>]+)<", render_board_to_svg(_MAGNITUDE_BOARD))
    assert "1\xa0Mio." in texts  # Vega axis tick
    assert "Mio." in texts  # KPI suffix lane
    assert not [t for t in texts if re.search(r"(^|\d\s?)(M|m)$", t)], texts


def test_a_table_column_spanning_tiers_prints_each_row_in_its_own_word() -> None:
    board = """
title: Anchors
regional:
  locale:
    number: es-ES
queries:
  q:
    type: values
    rows:
      - {region: A, v: 441200}
      - {region: B, v: 3200000}
      - {region: C, v: 456100}
charts:
  t:
    query: q
    type: table
    style:
      columns:
        v:
          format: number
rows:
  - t
"""
    texts = re.findall(r">([^<>]+)<", render_board_to_svg(board))
    assert texts.count("mil") == 2 and "M" in texts, texts


_BILLIONS_BOARD = """
title: Billions
regional:
  locale:
    number: LOCALE
queries:
  q:
    type: values
    rows:
      - {region: A, v: 300000000}
      - {region: B, v: 9800000000}
charts:
  bars:
    query: q
    type: bar
    x: region
    y: v
    style:
      orientation: vertical
rows:
  - bars
"""


@pytest.mark.parametrize("locale", ["ru-RU", "uk-UA", "es-ES", "mk-MK", "da-DK"])
def test_a_long_locale_word_renders_on_an_axis(locale: str) -> None:
    # Passes when the render does not raise.
    render_board_to_svg(_BILLIONS_BOARD.replace("LOCALE", locale))


def test_a_custom_locale_paints_its_own_words() -> None:
    board = _MAGNITUDE_BOARD.replace(
        "    number: de-DE\n",
        "    number:\n"
        '      decimal: ","\n'
        '      thousands: "."\n'
        "      grouping: [3]\n"
        '      currency: ["", " €"]\n'
        '      analytic: [" Tsd", " Mn", " Mrd", " Bn"]\n'
        '      narrative: ["tsd", "mio", "mrd", "bio"]\n',
    )
    texts = re.findall(r">([^<>]+)<", render_board_to_svg(board))
    assert "1mio" in texts  # Vega axis tick that repeats its unit
    assert "mio" in texts  # KPI suffix lane
