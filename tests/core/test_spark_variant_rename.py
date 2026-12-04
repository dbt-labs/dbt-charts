"""Renamed spark variants (M2): bar / bar-normalize / columns.

Locks the rename table from the M2 in-cell visual encodings task:

| New             | Replaces           | Semantics                                                   |
|---|---|---|
| `bar`           | `progress` (no max) | single horizontal bar, scaled to column-max, no track       |
| `bar-normalize` | `progress` (w/ max) | single horizontal bar, scaled to explicit max, track on     |
| `columns`       | `bars` + `histogram`| multi-value vertical bars                                   |
"""

from __future__ import annotations

import math
import re
from typing import Any

from ._engine_render import render_chart_svg

# ---------------------------------------------------------------------------
# Direct renderer tests — new variant names
# ---------------------------------------------------------------------------


# ---------------------------------------------------------------------------
# Dispatcher tests
# ---------------------------------------------------------------------------


# ---------------------------------------------------------------------------
# Table-rendering integration: new variants flow through the table pipeline
# ---------------------------------------------------------------------------


def _table_svg(
    columns: dict[str, Any],  # type-state: explicit_any — authored column YAML
    data: list[dict[str, Any]],  # type-state: explicit_any — test rows
) -> str:
    return render_chart_svg(
        {"type": "table", "style": {"columns": columns}}, data, width=600
    )


def _rects(svg: str) -> int:
    return len(re.findall(r"<rect\b", svg))


def _spark_rects(
    spark: dict[str, Any],  # type-state: explicit_any — authored spark YAML
    data: list[dict[str, Any]],  # type-state: explicit_any — test rows
) -> int:
    """The rects a spark cell adds: the table with it minus the same table plain."""
    column = next(k for k in data[0] if k != "name")
    with_spark = _table_svg({"name": {}, column: {"spark": spark}}, data)
    plain = _table_svg({"name": {}, column: {}}, data)
    return _rects(with_spark) - _rects(plain)


class TestSparkBarVariantInTable:
    """`spark.type: bar` — auto-scale to column max, no background track."""

    def test_no_background_track_rendered(self) -> None:
        data = [{"name": "a", "val": 10}, {"name": "b", "val": 20}]
        # One fill rect per row, no track.
        assert _spark_rects({"type": "bar"}, data) == len(data)


class TestSparkBarNormalizeVariantInTable:
    """`spark.type: bar-normalize` — scale to explicit max, background track on."""

    def test_background_track_rendered(self) -> None:
        data = [{"name": "a", "pct": 25}, {"name": "b", "pct": 75}]
        # Background + fill per row.
        assert _spark_rects({"type": "bar-normalize", "max": 100}, data) == 2 * len(
            data
        )

    def test_widths_scale_to_explicit_max(self) -> None:
        data = [
            {"name": "a", "pct": 10},
            {"name": "b", "pct": 50},
            {"name": "c", "pct": 100},
        ]
        svg = _table_svg(
            {"name": {}, "pct": {"spark": {"type": "bar-normalize", "max": 100}}}, data
        )
        widths = [float(w) for w in re.findall(r'<rect\b[^>]*\swidth="([\d.]+)"', svg)]

        def has(width: float) -> bool:
            return any(math.isclose(w, width, abs_tol=0.06) for w in widths)

        # The track is as wide as the fill of the row at the max: one track per row
        # plus that fill, with the other two fills at their share of it.
        tracks = [
            w
            for w in set(widths)
            if sum(math.isclose(x, w, abs_tol=0.06) for x in widths) >= 4
            and has(w * 0.1)
            and has(w * 0.5)
        ]
        assert tracks, f"no track width with 10% and 50% fills among {sorted(widths)}"


class TestSparkColumnsVariantInTable:
    """`spark.type: columns` — multi-value vertical bars, one per array element."""

    def test_renders_rect_per_value(self) -> None:
        data = [{"name": "a", "trend": [1, 2, 3, 4, 5]}]
        assert _spark_rects({"type": "columns"}, data) == 5
