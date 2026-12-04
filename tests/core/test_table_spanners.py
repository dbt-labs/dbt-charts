"""Authored ``spanners:`` on flat tables: a label centered over adjacent columns.

Spanners share the pivot group-header painter, so a pivot table and an authored
spanner look identical. Errors never fix: unknown, non-adjacent, or
double-claimed columns raise rather than reorder or drop.
"""

from __future__ import annotations

import re
from typing import Any

import pytest

from ._engine_render import render_chart_result, render_chart_svg

_WIDTH = 700
Authored = dict[str, Any]  # type-state: explicit_any — authored YAML

_DATA = [
    {"region": "West", "q1_rev": 10, "q2_rev": 12, "q1_heads": 3, "q2_heads": 4},
    {"region": "East", "q1_rev": 20, "q2_rev": 22, "q1_heads": 5, "q2_heads": 6},
]
_REVENUE = {"label": "Revenue", "columns": ["q1_rev", "q2_rev"]}
_HEADS = {"label": "Headcount", "columns": ["q1_heads", "q2_heads"]}


def _chart(spanners: list[Authored], style: Authored | None = None) -> Authored:
    chart: Authored = {"type": "table", "style": style or {}}
    if spanners:
        chart["spanners"] = spanners
    return chart


def _render(spanners: list[Authored], style: Authored | None = None) -> str:
    return render_chart_svg(_chart(spanners, style), _DATA, width=_WIDTH)


def _text_x(svg: str, text: str) -> float:
    m = re.search(rf'<text x="([\d.]+)"[^>]*>{text}</text>', svg)
    assert m, f"{text!r} not rendered"
    return float(m.group(1))


def _text_y(svg: str, text: str) -> float:
    m = re.search(rf'<text [^>]*? y="([\d.]+)"[^>]*>{text}</text>', svg)
    assert m, f"{text!r} not rendered"
    return float(m.group(1))


def _svg_height(svg: str) -> float:
    m = re.search(r'<svg[^>]* height="([\d.]+)"', svg)
    assert m
    return float(m[1])


def _rules(svg: str) -> list[tuple[float, float]]:
    """(x, width) of every spanner-sized 1px rule (the full-width header rule excluded)."""
    return [
        (float(x), float(w))
        for x, w in re.findall(
            r'<rect x="([\d.]+)" y="[\d.]+" width="([\d.]+)" height="1(?:\.0)?" '
            r'fill="[^"]+" shape-rendering="crispEdges"/>',
            svg,
        )
        if float(w) < 0.8 * _WIDTH
    ]


class TestRender:
    def test_label_centered_over_span_with_rule(self) -> None:
        svg = _render([_REVENUE])
        (x, w) = _rules(svg)[0]
        assert _text_x(svg, "Revenue") == pytest.approx(x + w / 2, abs=0.01)

    def test_spanner_row_sits_above_leaf_headers_and_grows_height(self) -> None:
        plain = _render([])
        spanned = _render([_REVENUE])
        assert _text_y(spanned, "Revenue") < _text_y(spanned, "Q1 rev")
        assert _svg_height(spanned) > _svg_height(plain)

    def test_adjacent_spanners_have_separate_rules(self) -> None:
        rules = _rules(_render([_REVENUE, _HEADS]))
        assert len(rules) == 2
        (x1, w1), (x2, _) = rules
        assert x1 + w1 < x2, "rules must not touch: the gap reads as a group break"

    def test_unspanned_column_gets_no_rule(self) -> None:
        # region (stub) is outside every spanner: only the two spans are ruled.
        (x, _), _ = _rules(_render([_REVENUE, _HEADS]))
        assert x > _text_x(_render([]), "Region") + 20

    def test_row_numbers_do_not_shift_the_span(self) -> None:
        svg = _render([_REVENUE], {"row_numbers": {"visible": True}})
        x, w = _rules(svg)[0]
        for header in ("Q1 rev", "Q2 rev"):
            assert x <= _text_x(svg, header) <= x + w, header
        assert _text_x(svg, "Region") < x

    def test_hidden_spanned_column_narrows_span(self) -> None:
        full = _rules(_render([_REVENUE]))[0]
        narrowed = _rules(
            _render([_REVENUE], {"columns": {"q2_rev": {"visible": False}}})
        )[0]
        assert narrowed[1] < full[1]

    def test_all_hidden_spanner_is_dropped(self) -> None:
        svg = _render(
            [_REVENUE, _HEADS],
            {
                "columns": {
                    "q1_rev": {"visible": False},
                    "q2_rev": {"visible": False},
                }
            },
        )
        assert "Revenue" not in svg
        assert "Headcount" in svg

    def test_single_all_hidden_spanner_reserves_no_band(self) -> None:
        hide = {
            "columns": {
                "q1_rev": {"visible": False},
                "q2_rev": {"visible": False},
            }
        }
        assert _svg_height(_render([_REVENUE], hide)) == _svg_height(_render([], hide))

    def test_spanners_on_empty_result_render_without_raising(self) -> None:
        result = render_chart_result(_chart([_REVENUE]), [], width=_WIDTH)
        assert result.board_error is None
        assert result.chart_errors == []

    def test_contiguity_is_checked_on_visible_columns(self) -> None:
        # q1_rev and q1_heads are adjacent only once q2_rev is hidden.
        svg = _render(
            [{"label": "Span", "columns": ["q1_rev", "q1_heads"]}],
            {
                "columns": {
                    "q2_rev": {"visible": False},
                }
            },
        )
        assert "Span" in svg


def _error_text(spanners: list[Authored]) -> str:
    result = render_chart_result(_chart(spanners), _DATA, width=_WIDTH)
    errors = [*result.chart_errors, *filter(None, [result.board_error])]
    assert errors, "the render raised nothing"
    return " ".join(error.message for error in errors)


class TestErrors:
    def test_unknown_column(self) -> None:
        assert "nope" in _error_text([{"label": "X", "columns": ["q1_rev", "nope"]}])

    def test_non_contiguous_columns(self) -> None:
        text = _error_text([{"label": "X", "columns": ["q1_rev", "q1_heads"]}])
        assert re.search(r"q1_rev.*q1_heads|adjacent", text)
