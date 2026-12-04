"""The words a board generates print from its language's catalog, in every
group the catalog covers: controls, tooltips and spans, time axes, units,
humanized names, letter case, and theme text."""

from __future__ import annotations

import pytest

from dbt_charts.core.text.case import apply_case
from dbt_charts.core.text.format_d3 import board_word, language_scope
from dbt_charts.core.text.humanize import slug_to_text
from dbt_charts.core.text.predefined_formats import (
    PREDEFINED_NATIVE,
    PredefinedNumberFormat,
)


def test_humanized_names_speak_the_board_language() -> None:
    assert slug_to_text("avg_orders_cnt") == "Avg orders (Count)"
    with language_scope("de"):
        assert slug_to_text("avg_orders_cnt") == "Ø orders (Anzahl)"
        assert slug_to_text("revenue_usd") == "Revenue ($)"


@pytest.mark.parametrize(
    ("language", "text", "title"),
    [
        ("en", "revenue per region", "Revenue per Region"),
        ("de", "umsatz pro Region", "Umsatz pro Region"),
        ("ja", "売上 by region", "売上 by region"),
    ],
)
def test_title_case_is_the_languages_own_rule(
    language: str, text: str, title: str
) -> None:
    with language_scope(language):
        assert apply_case(text, "title") == title
        assert apply_case(text, "upper") == text.upper()


@pytest.mark.parametrize(
    ("language", "word", "count", "text"),
    [
        ("de", "series.count", 3, "3 Serien"),
        ("de", "series.count", 1, "1 Serie"),
        ("de", "tooltip.series", None, "Serie"),
        ("de", "tooltip.latitude", None, "Breitengrad"),
        ("ja", "tooltip.longitude", None, "経度"),
    ],
)
def test_generated_words_speak_the_board_language(
    language: str, word: str, count: int | None, text: str
) -> None:
    with language_scope(language):
        assert board_word(word, count) == text


def test_keyed_words_fill_their_placeholders_in_the_board_language() -> None:
    with language_scope("ja"):
        assert board_word("controls.field_label", label="x") == "x："
    with language_scope("de"):
        assert board_word("placard.image_error", message="m") == "Bildfehler: m"


def test_humanized_ratio_and_quantity_read_in_the_board_language() -> None:
    with language_scope("de"):
        assert slug_to_text("win_ratio") == "Win (Verhältnis)"
        assert slug_to_text("order_qty") == "Order (Menge)"


_DONUT = "type: pie\n{pad}query: q\n{pad}theta: val\n{pad}color: cat\n{pad}style:\n{pad}  inner_radius: 0.6\n"


def _rendered_svg(board_yaml: str) -> str:
    from pathlib import Path

    from dbt_charts.core.board import render_dashboard
    from dbt_charts.core.execute.env import build_exec_env
    from dbt_charts.core.project import InMemoryBoard

    from ..conftest import InMemoryProject

    project = InMemoryProject(Path("/proj"), {})
    result = render_dashboard(
        board=InMemoryBoard(board_yaml, path=None),
        variables=None,
        project=project,
        env=build_exec_env(project, read_only=False),
        result_cache=None,
        format="svg",
    )
    assert isinstance(result.data, str), result.validation_errors
    return result.data


_WIDE_SCATTER = """regional:
  language: de
queries:
  q:
    type: values
    rows:
      - {team: A, a: 1, b: 2}
      - {team: B, a: 3, b: 4}
charts:
  c:
    type: scatter
    query: q
    x: team
    y: [a, b]
rows:
  - c
"""


def test_unit_letters_and_words_come_from_the_catalog() -> None:
    native = PREDEFINED_NATIVE
    assert native[PredefinedNumberFormat.duration].python(3725) == ("1h 2m", "")
    assert native[PredefinedNumberFormat.bytes].python(1_530_000) == ("1.53", " MB")
    with language_scope("fr"):
        assert native[PredefinedNumberFormat.duration].python(3725) == ("1h 2min", "")
        assert native[PredefinedNumberFormat.bytes].python(1_530_000) == ("1.53", " Mo")


@pytest.mark.parametrize(
    "layout",
    [
        "charts:\n  donut:\n    " + _DONUT.format(pad="    ") + "rows: [donut]\n",
        "rows:\n  - donut:\n      " + _DONUT.format(pad="      "),
        "rows:\n  - " + _DONUT.format(pad="    "),
    ],
    ids=["registry", "named_inline", "bare_inline"],
)
def test_a_donut_total_label_reads_in_the_boards_language(layout: str) -> None:
    svg = _rendered_svg(
        "regional:\n  language: de\nqueries:\n"
        "  q:\n    type: values\n    rows:\n      - {val: 1, cat: A}\n" + layout
    )
    assert "Gesamt Val" in svg


def test_a_wide_scatter_names_its_series_in_the_board_language() -> None:
    svg = _rendered_svg(_WIDE_SCATTER)
    assert "Serie" in svg and "Series" not in svg


def test_an_image_error_reads_in_the_board_language() -> None:
    svg = _rendered_svg("regional:\n  language: de\ntext: '![l](missing.svg)'\n")
    assert "Bildfehler" in svg and "Image error" not in svg


def test_point_map_tooltip_titles_read_in_the_board_language() -> None:
    svg = _rendered_svg(
        """regional:
  language: de
queries:
  q:
    type: values
    rows:
      - {lat: 34.05, lng: -118.25}
      - {lat: 40.71, lng: -74.01}
charts:
  c:
    query: q
    type: point_map
    latitude: lat
    longitude: lng
    projection: mercator
rows:
  - c
"""
    )
    assert "Breitengrad" in svg and "Längengrad" in svg
    assert "Latitude" not in svg


def test_an_overlay_legend_with_comma_series_counts_them_in_the_board_language() -> (
    None
):
    svg = _rendered_svg(
        """regional:
  language: de
queries:
  q:
    type: values
    rows:
      - {status: x, revenue: 1, category: "Alpha, Inc"}
      - {status: y, revenue: 2, category: "Beta"}
charts:
  c:
    type: bar
    query: q
    x: status
    y: revenue
    color: category
    layers:
      - type: line
        query: q
        x: status
        y: revenue
        label: Trend
rows:
  - c
"""
    )
    assert "Serien" in svg and "series" not in svg


def test_a_chart_wrapper_announces_itself_in_the_board_language() -> None:
    svg = _rendered_svg(_WIDE_SCATTER)
    assert 'aria-roledescription="Diagramm"' in svg
    assert 'aria-roledescription="chart"' not in svg
