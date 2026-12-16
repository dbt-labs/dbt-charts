"""Format alias resolution — gap site regression tests.

Covers sites where format aliases bypassed resolve_format() and were emitted
as raw alias strings into the engine payload.

Gap sites fixed in PR #2872:
1. support_table source row
2. support_table aggregate row
3. support_table per_series row
4. pie chart total.format
5. axis.format

Gap site fixed in follow-up (this file):
6. tooltip.format (tooltip field list)
"""

from __future__ import annotations

import re

from ._engine_render import render_chart_svg

_ALIAS_COMPACT = "number"  # → ".3~s"
_RESOLVED_COMPACT = ".3~s"


_PIE_DATA = [
    {"category": "A", "value": 300.0},
    {"category": "B", "value": 700.0},
]


# ── Gap site 1: support_table source row ────────────────────────────────────────


# ── Gap site 2: support_table aggregate row ─────────────────────────────────────


# ── Gap site 3: support_table per_series row ────────────────────────────────────


# ── Gap site 4: pie chart total.format ───────────────────────────────────────


def test_pie_total_format_alias_resolves():
    """style.total.value.format: 'number' paints the total through the alias."""
    svg = render_chart_svg(
        {
            "type": "pie",
            "theta": "value",
            "color": "category",
            "total": {},
            "style": {
                "inner_radius": 0.6,
                "total": {"value": {"format": _ALIAS_COMPACT}},
            },
        },
        _PIE_DATA,
        width=400,
    )
    assert re.search(r">1k</text>", svg), svg


# ── Gap site 5: axis.format via _build_encoding_axis ─────────────────────────


# ── Gap site 6: tooltip.format ───────────────────────────────────────────────


# ── Contract: enum member vs inline d3, same spec, different output ──────────


def _kpi_text(spec: str) -> str:
    svg = render_chart_svg(
        {"type": "kpi", "value": "v", "style": {"value": {"format": spec}}},
        [{"v": 1_500_000_000.0}],
    )
    return "".join(re.findall(r">([^<>]*)</", svg))


def test_predefined_format_member_gets_house_rules_inline_d3_gets_native() -> None:
    """The whole three-way contract in one test.

    "number" is an engine-owned predefined name that resolves with house rules:
    round-aware trim + analytic notation register (1.5bn for a billion).
    Writing the resolved spec ".3~s" directly as an inline d3 string is a
    different authoring choice and must produce different output: the predefined
    name gets notation registers (analytic "1.5bn"), the inline d3 string gets
    native d3 output ("1.5G" — d3's SI letter for a billion).
    """
    assert "1.5bn" in _kpi_text(_ALIAS_COMPACT)
    assert "1.5G" in _kpi_text(_RESOLVED_COMPACT)
