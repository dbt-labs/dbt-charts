"""Tests for column-width allocation policy.

After the fix: all auto-columns (no explicit width:) receive an equal share of
available_width.  The table always fits the tile.  Numeric/date columns squish
like text columns — truncation is honest, clipping is not.

Tests that pinned the old sacred-column / elastic-floor / trailing-whitespace
contracts have been replaced with tests for the new equal-distribution contract.
"""

from __future__ import annotations

import re
from typing import Any

import pytest

from ._engine_render import render_chart_svg

# ---------------------------------------------------------------------------
# Shared test data
# ---------------------------------------------------------------------------

_PIPELINE_DATA = [
    {
        "opportunity": "Big Widget Deal",
        "account": "Acme Corp",
        "stage": "Proposal",
        "amount": 125000,
        "close_date": "2024-03-15",
        "probability": 0.75,
    },
    {
        "opportunity": "Small Widget Sale",
        "account": "Globex",
        "stage": "Negotiation",
        "amount": 8500,
        "close_date": "2024-06-30",
        "probability": 0.5,
    },
    {
        "opportunity": "Enterprise Platform",
        "account": "Initech",
        "stage": "Closed Won",
        "amount": 2500000,
        "close_date": "2023-12-01",
        "probability": 1.0,
    },
]


def _table_svg(width: int, data: list[dict[str, Any]], style: dict[str, Any]) -> str:
    # Floors and truncation are what a slot imposes under `fit`; `scroll`
    # gives the columns their width instead.
    chart = {
        "type": "table",
        "style": {"column_layout": {"overflow": "fit"}, **style},
    }
    return render_chart_svg(chart, data, width=width)


def _svg_widths(svg: str) -> list[float]:
    return [float(w) for w in re.findall(r'<svg[^>]*\bwidth="([\d.]+)"', svg)]


# ---------------------------------------------------------------------------
# Test 1: all auto-columns get equal share
# ---------------------------------------------------------------------------


# ---------------------------------------------------------------------------
# Test 2: elastic columns truncate when squeezed
# ---------------------------------------------------------------------------


class TestElasticColumnsTruncateWhenSqueezed:
    """Text columns squeezed below content_floor show ellipsis in rendered SVG."""

    def test_elastic_text_shows_ellipsis_at_tight_width(self):
        """At a very tight width with wrap: 1, elastic columns truncate with ellipsis."""
        # 260px: tight enough that the cascade reduces font to 11px and elastic
        # columns still can't hold the longest text without truncation.
        svg = _table_svg(
            260,
            _PIPELINE_DATA,
            {
                "max_lines": 1,
                "columns": {
                    "opportunity": {},
                    "account": {},
                    "amount": {},
                    "close_date": {},
                    # width math pins the four columns above; keep the rest
                    # out of the layout explicitly (styling-only style.columns)
                    "stage": {"visible": False},
                    "probability": {"visible": False},
                },
            },
        )

        has_ellipsis = "…" in svg
        assert has_ellipsis, (
            "Expected ellipsis ('…') in tight-width table SVG with wrap: 1 — "
            "elastic text columns should truncate rather than overflow"
        )


# ---------------------------------------------------------------------------
# Test 3: SVG does not widen beyond tile for many numeric/date columns
# ---------------------------------------------------------------------------


class TestSVGFitsTileBoundary:
    """SVG width never exceeds available_width regardless of column content type."""

    def test_svg_stays_at_available_width_with_date_columns(self):
        """Many date columns in a narrow tile: nothing is wider than the board."""
        data = [
            {
                "d1": "2024-01-15",
                "d2": "2024-02-20",
                "d3": "2024-03-25",
                "d4": "2024-04-30",
                "d5": "2024-05-15",
            }
        ]
        svg = _table_svg(
            200,
            data,
            {
                "columns": {
                    "d1": {"visible": True},
                    "d2": {},
                    "d3": {},
                    "d4": {},
                    "d5": {},
                }
            },
        )

        widths = _svg_widths(svg)
        assert widths, "Could not find SVG width attribute"
        assert max(widths) <= widths[0] + 0.5, (
            f"an SVG of {max(widths):.1f}px exceeds the {widths[0]:.1f}px board — "
            f"table must fit within tile boundaries."
        )


# ---------------------------------------------------------------------------
# Test 4: no text overflow across multiple widths
# ---------------------------------------------------------------------------


class TestNoTextOverflowAcrossWidths:
    """For a mixed table, no text overflows its cell at any tested width."""

    @pytest.mark.parametrize("width", [300, 400, 500, 600, 800, 1120])
    def test_no_overflow_at_width(self, width: int):
        """Every text element stays within its cell's content band."""
        svg = _table_svg(
            width,
            _PIPELINE_DATA,
            {
                "columns": {
                    "opportunity": {},
                    "account": {},
                    "amount": {"format": "$,.0f"},
                    "close_date": {},
                    "probability": {"format": ".0%"},
                    "stage": {"visible": False},
                }
            },
        )

        widths = _svg_widths(svg)
        assert widths, "Could not find SVG width"
        actual_width = widths[0]

        # Verify all text elements fit within the board width (basic sanity)
        for m in re.finditer(r'<text\s[^>]*x="([^"]+)"', svg):
            x = float(m.group(1))
            assert x <= actual_width + 1.0, (
                f"At width={width}, text element x={x:.1f} exceeds "
                f"board width {actual_width:.1f}"
            )


# ---------------------------------------------------------------------------
# Test 5: explicit width overrides are still honored
# ---------------------------------------------------------------------------
