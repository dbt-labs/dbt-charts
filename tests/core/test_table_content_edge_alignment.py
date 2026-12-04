"""Geometry pins for table chrome rectangles.

Two surface classes:
- **Edge-to-edge fills** (header bg, row stripe, per-role row bg,
  scale/when cell fills): paint to the full table or cell extent —
  no cell_pad inset. Tests in TestEdgeToEdgeFills.
- **Inset rules** (continuous header rule, summary rule, row rule):
  paint at the cell-content span (cell_x + cell_pad) — line accents
  inside the chrome surface. Tests in TestContentEdgeAlignment.

The two classes intentionally disagree by exactly cell_pad on each
side — fills extend past the rule's right edge by cell_pad. Prior
to PR #1650 fills and rules disagreed in unprincipled ways across
multiple lane-based extents; PR #1650 unified them at the content
span; this round adopts edge-to-edge for fills only and leaves rules
on the content span.
"""

from __future__ import annotations

import re
from typing import Any

from ._engine_render import render_chart_svg

# ---------------------------------------------------------------------------
# SVG extraction helpers
# ---------------------------------------------------------------------------


def _rects_with_width(svg: str) -> list[tuple[float, float, float, float, str]]:
    """Return (x, y, width, height, fill) for every rect in the SVG."""
    return [
        (
            float(m.group(1)),
            float(m.group(2)),
            float(m.group(3)),
            float(m.group(4)),
            m.group(5).lower(),
        )
        for m in re.finditer(
            r'<rect x="([\d.]+)" y="([\d.]+)" width="([\d.]+)" height="([\d.]+)"'
            r'(?:[^/]*?)fill="(#[0-9a-fA-F]{6,8}|[a-zA-Z]+)"',
            svg,
        )
    ]


def _filled(svg: str, fill: str) -> list[tuple[float, float, float, float, str]]:
    return [r for r in _rects_with_width(svg) if r[4] == fill]


def _text_x(svg: str, content: str) -> float:
    """The x of the text run that paints `content` (a left-aligned cell)."""
    m = re.search(
        rf'<text x="([\d.]+)"[^>]*>(?:<tspan[^>]*>)?{re.escape(content)}<', svg
    )
    assert m is not None, f"no text run for {content!r}"
    return float(m.group(1))


_COLUMNS = {"columns": {"label": {}, "amount": {}}}


def _table(
    style: dict[str, Any],  # type-state: explicit_any — authored table style YAML
    data: list[dict[str, Any]],  # type-state: explicit_any — test rows
    width: int = 600,
    **chart: Any,  # type-state: explicit_any — authored chart YAML
) -> str:
    return render_chart_svg(
        {"type": "table", "style": {**_COLUMNS, **style}, **chart}, data, width=width
    )


def _render_with_summary(width: int = 600) -> str:
    """Render a table with a summary row, header fill, stripes, and summary rule."""
    return _table(
        {
            "header": {"background": "#e0e0e0"},
            "row": {"stripe": {"color": "#f0f0f0"}},
        },
        [
            {"label": "Alpha", "amount": 100, "kind": "data"},
            {"label": "Beta", "amount": 200, "kind": "data"},
            {"label": "Total", "amount": 300, "kind": "summary"},
        ],
        width,
        row_role="kind",
    )


# ---------------------------------------------------------------------------
# The tolerance used throughout — 0.5px covers sub-pixel rounding without
# allowing meaningful misalignment.
# ---------------------------------------------------------------------------
_TOL = 0.5


class TestContentEdgeAlignment:
    """Header bg, header rule, stripes, and summary rule share one content edge."""

    def test_bg_rule_stripe_right_edges_agree(self):
        """Header bg, row stripes, and summary rule right edges all agree."""
        svg = _render_with_summary(width=600)

        header_bg = _filled(svg, "#e0e0e0")
        assert len(header_bg) == 1, f"Expected 1 header bg rect, got {header_bg}"

        stripe_rects = _filled(svg, "#f0f0f0")
        assert len(stripe_rects) >= 1, (
            f"Expected at least 1 stripe rect, got {stripe_rects}"
        )

        bg_right = header_bg[0][0] + header_bg[0][2]
        stripe_right = max(r[0] + r[2] for r in stripe_rects)

        assert abs(bg_right - stripe_right) <= _TOL, (
            f"Header bg right edge ({bg_right}) != stripe right edge ({stripe_right}); "
            f"diff={abs(bg_right - stripe_right):.2f}px"
        )

    def test_bg_rule_stripe_left_edges_agree(self):
        """Header bg and row stripes left edges all agree."""
        svg = _render_with_summary(width=600)

        header_bg = _filled(svg, "#e0e0e0")
        stripe_rects = _filled(svg, "#f0f0f0")

        bg_left = header_bg[0][0]
        stripe_left = min(r[0] for r in stripe_rects)

        assert abs(bg_left - stripe_left) <= _TOL, (
            f"Header bg left edge ({bg_left}) != stripe left edge ({stripe_left}); "
            f"diff={abs(bg_left - stripe_left):.2f}px"
        )

    def test_right_edges_agree_at_multiple_widths(self):
        """Edges agree at 400, 600, 800, and 1120px widths."""
        for width in (400, 600, 800, 1120):
            svg = _render_with_summary(width=width)

            header_bg = _filled(svg, "#e0e0e0")
            stripe_rects = _filled(svg, "#f0f0f0")

            assert header_bg, f"width={width}: no header bg rect found"
            assert stripe_rects, f"width={width}: no stripe rects found"

            bg_right = header_bg[0][0] + header_bg[0][2]
            stripe_right = max(r[0] + r[2] for r in stripe_rects)

            assert abs(bg_right - stripe_right) <= _TOL, (
                f"width={width}: bg_right={bg_right} != stripe_right={stripe_right}; "
                f"diff={abs(bg_right - stripe_right):.2f}px"
            )

    def test_right_edges_agree_with_numeric_last_column(self):
        """With a numeric last column, lane-based extent used to be narrower.

        After the fix both the header bg and any stripes/rules extend to
        cell_pad from the right edge of the last cell — not to the numeric
        lane boundary.
        """
        # last column is numeric so it gets a lane position
        svg = _table(
            {
                "header": {"background": "#d0d0d0"},
                "row": {"stripe": {"color": "#ebebeb"}},
            },
            [
                {"label": "Alpha", "amount": 1234.5},
                {"label": "Beta", "amount": 5678.9},
                {"label": "Gamma", "amount": 0.0},
                {"label": "Delta", "amount": -50.0},
            ],
        )

        header_bg = _filled(svg, "#d0d0d0")
        stripe_rects = _filled(svg, "#ebebeb")

        assert header_bg, "Expected header bg rect"
        assert stripe_rects, "Expected at least one stripe rect"

        bg_right = header_bg[0][0] + header_bg[0][2]
        stripe_right = max(r[0] + r[2] for r in stripe_rects)

        assert abs(bg_right - stripe_right) <= _TOL, (
            f"Numeric last col: bg_right={bg_right} != stripe_right={stripe_right}; "
            f"diff={abs(bg_right - stripe_right):.2f}px"
        )

    def test_continuous_header_rule_narrower_than_bg(self):
        """Header bg is edge-to-edge; continuous rule stays inset (rules are out of scope).

        After adopting C+, fills paint edge-to-edge but line accents (rules)
        retain the cell_pad inset. The bg right edge must be strictly right of
        the rule right edge.
        """
        svg = _table(
            {
                "header": {
                    "background": "#c8c8c8",
                    "divider": {"continuous": True, "width": 2.0},
                }
            },
            [
                {"label": "X", "amount": 10},
                {"label": "Y", "amount": 20},
            ],
        )
        rects = _rects_with_width(svg)

        header_bg = _filled(svg, "#c8c8c8")
        # Continuous header rule is a thin rect (height == rule_width) just below header
        header_rules = [r for r in rects if abs(r[3] - 2.0) < 0.5 and r[1] > 20]

        assert header_bg, "Expected header bg rect"
        assert header_rules, f"Expected continuous header rule rect; got rects={rects}"

        bg_right = header_bg[0][0] + header_bg[0][2]
        rule_right = max(r[0] + r[2] for r in header_rules)

        # bg is edge-to-edge (wider); rule is inset (narrower).
        # Exact delta depends on render-time cell_pad (subject to fit-cascade
        # and font-size scaling); just pin the strict inequality.
        assert bg_right > rule_right, (
            f"Header bg right ({bg_right}) must exceed rule right ({rule_right}); "
            f"bg is edge-to-edge, rule stays inset."
        )


class TestEdgeToEdgeFills:
    """Header bg, stripes, and scale fills all paint edge-to-edge (no cell_pad inset).

    After adopting C+, every fill surface paints from the cell/table edge,
    not from the inset content span: the fill starts left of the cell's text,
    which sits one cell_pad inside the cell.
    """

    def test_header_bg_starts_left_of_the_cell_text(self):
        """Header bg left edge is the cell edge, not the cell text's inset.

        Old model: bg_left = text_x (inset by cell_pad).
        New model: bg_left < text_x.
        This test fails under old code.
        """
        svg = _table(
            {"header": {"background": "#b0b0b0"}},
            [{"label": "Alpha", "amount": 100}, {"label": "Beta", "amount": 200}],
        )

        header_bg = _filled(svg, "#b0b0b0")
        assert len(header_bg) == 1, f"Expected 1 header bg rect, got {header_bg}"

        bg_left = header_bg[0][0]
        text_x = _text_x(svg, "Alpha")
        assert bg_left < text_x - _TOL, (
            f"Header bg left={bg_left} must precede the cell text at {text_x} "
            "(edge-to-edge), not coincide with it."
        )

    def test_stripe_starts_left_of_the_cell_text(self):
        """Stripe left edge is the cell edge, not the cell text's inset."""
        svg = _table(
            {"row": {"stripe": {"color": "#d8d8d8"}}},
            [{"label": "Alpha", "amount": 100}, {"label": "Beta", "amount": 200}],
        )

        stripe_rects = _filled(svg, "#d8d8d8")
        assert stripe_rects, "Expected at least one stripe rect"

        stripe_left = min(r[0] for r in stripe_rects)
        text_x = _text_x(svg, "Alpha")
        assert stripe_left < text_x - _TOL, (
            f"Stripe left={stripe_left} must precede the cell text at {text_x} "
            "(edge-to-edge), not coincide with it."
        )

    def test_scale_fill_matches_static_fill_left_edge(self):
        """Scale (conditional) fill left edge equals static column.background left edge.

        Both must be edge-to-edge (cell_x). Under the old model, scale fills
        were inset by cell_pad while static fills were edge-to-edge — they
        differed by exactly cell_pad px. This test catches that regression.
        """
        # Use the explicit scale syntax: {"background": {"palette": [...], "domain": [min, max]}}
        data = [
            {"score": 100},
            {"score": 0},
        ]  # row 0 = max → full red; row 1 = min → white
        svg_scale = render_chart_svg(
            {
                "type": "table",
                "style": {
                    "columns": {
                        "score": {
                            "scale": {
                                "background": {
                                    "palette": ["#ffffff", "#ff0000"],
                                    "domain": [0, 100],
                                }
                            },
                        },
                    }
                },
            },
            data,
            width=400,
        )

        # The max-value row (score=100) gets fill=#ff0000.
        scale_fills = _filled(svg_scale, "#ff0000")
        assert scale_fills, f"Expected scale fill rects with #ff0000; svg={svg_scale}"
        scale_left = scale_fills[0][0]
        scale_right = scale_fills[0][0] + scale_fills[0][2]

        # Render with a static background on the same column — reference geometry.
        svg_static = render_chart_svg(
            {
                "type": "table",
                "style": {"columns": {"score": {"background": "#ccbbaa"}}},
            },
            data,
            width=400,
        )

        static_fills = _filled(svg_static, "#ccbbaa")
        assert static_fills, f"Expected static fill rects; svg={svg_static}"
        static_left = static_fills[0][0]
        static_right = static_fills[0][0] + static_fills[0][2]

        # Under C+, scale and static fills share the same geometry (edge-to-edge).
        # Under old code, scale fill was inset by cell_pad → scale_left > static_left.
        assert abs(scale_left - static_left) <= _TOL, (
            f"Scale fill left={scale_left} != static fill left={static_left}; "
            f"diff={abs(scale_left - static_left):.2f}px. "
            f"Under old code, scale fills were inset by cell_pad, static were not."
        )
        assert abs(scale_right - static_right) <= _TOL, (
            f"Scale fill right={scale_right} != static fill right={static_right}; "
            f"diff={abs(scale_right - static_right):.2f}px."
        )

    def test_role_bg_starts_left_of_the_cell_text(self):
        """Per-role row background left edge is the cell edge, not the text's inset."""
        svg = _table(
            {"row": {"roles": {"summary": {"background": "#aabbcc"}}}},
            [
                {"label": "Alpha", "amount": 100, "kind": "data"},
                {"label": "Total", "amount": 100, "kind": "summary"},
            ],
            row_role="kind",
        )

        role_bg_rects = _filled(svg, "#aabbcc")
        assert role_bg_rects, "Expected per-role background rect with #aabbcc"

        role_bg_left = role_bg_rects[0][0]
        text_x = _text_x(svg, "Total")
        assert role_bg_left < text_x - _TOL, (
            f"Role bg left={role_bg_left} must precede the cell text at {text_x} "
            "(edge-to-edge), not coincide with it."
        )
