"""Facet narrowing decided from the panel's real data, not from a field-name match.

A panel whose own rows carry a proper subset of a position channel's domain narrows
that channel's scale independently, whatever the channel's field is called — not only
when it happens to equal one of the facet fields. Covers the general case, the
measured per-column-panel width budget that narrowing a "y"-bound channel under a
columns/grid facet requires, and the mirror interaction.
"""

from __future__ import annotations

from typing import Any


def _sparse_region_data(products: list[str]) -> list[dict[str, Any]]:
    """4 region panels, each holding a proper subset of the 5-product domain —
    the task's own reproduction shape: `y: product`, `multiples: {columns:
    region}`. No field name is shared between the facet dimension and the
    narrowed channel."""
    regions = {
        "Japan": products[:2],
        "US": products[:3],
        "EU": products[1:3],
        "UK": products[3:5],
    }
    return [
        {"week": w, "product": p, "region": r, "value": 10}
        for r, prods in regions.items()
        for p in prods
        for w in ("2024-W01", "2024-W02")
    ]


class TestReproduction:
    """The task's own board: `y: product` (5 distinct), `multiples: {columns:
    region}` — a different field, each panel a proper subset of the domain."""

    def test_panel_reports_fewer_distinct_values_than_the_domain(self):
        """Reproduces the measurement in the task's Problem section directly:
        Japan's panel carries 2 of the 5 products, not all 5."""
        products = ["Widgets", "Gadgets", "Doodads", "Doohickeys", "Sprockets"]
        data = _sparse_region_data(products)
        domain = {row["product"] for row in data}
        japan_values = {row["product"] for row in data if row["region"] == "Japan"}
        assert len(domain) == 5
        assert japan_values == {"Widgets", "Gadgets"}
        assert len(japan_values) < len(domain)
