"""Integration tests for spark charts in tables.

Tests the table rendering with spark columns through a one-chart board render.
"""

import re
from typing import Any
from xml.etree import ElementTree

import pytest

from ..core._engine_render import render_chart_result, render_chart_svg


def _make_chart(
    title: str = "",
    subtitle: str = "",
    link: str | None = None,
    style: dict[str, Any] | None = None,
    row_role: str | None = None,
) -> dict[str, Any]:  # type-state: explicit_any — authored chart YAML
    """The authored table chart: only the keys a test sets."""
    authored: dict[str, Any] = {  # type-state: explicit_any — authored chart YAML
        "type": "table",
        "title": title,
        "subtitle": subtitle,
        "link": link,
        "row_role": row_role,
        "style": style,
    }
    return {key: value for key, value in authored.items() if value}


_MARK_TAGS = {"rect", "polyline", "polygon", "line", "circle"}
_TRANSLATE = re.compile(r"translate\(\s*(-?[\d.]+)[,\s]+(-?[\d.]+)\s*\)")


def _tag(element: ElementTree.Element) -> str:
    return element.tag.rpartition("}")[2]


def _render_table(
    chart: dict[str, Any],  # type-state: explicit_any — authored chart YAML
    data: list[dict[str, Any]],  # type-state: explicit_any — test rows
    width: float | None = None,
) -> ElementTree.Element:
    """The rendered table chart's own subtree: the board's chrome (styles,
    footer, background and card rects, wrapper groups) is left out."""
    root = ElementTree.fromstring(render_chart_svg(chart, data, width=width))
    tables = [e for e in root.iter() if e.get("data-chart-id") == "c"]
    assert tables, "no chart `c` in the board svg"
    return tables[0]


def _data_rows(scope: ElementTree.Element) -> list[ElementTree.Element]:
    """The table's data-row groups, in document order."""
    return [
        e for e in scope.iter() if "dbt-table-row" in (e.get("class") or "").split()
    ]


def _spark_groups(scope: ElementTree.Element) -> list[ElementTree.Element]:
    """Each spark mark's `<g transform=translate(...)>` wrapper inside a data row,
    in row then column order. A cell with no mark (null, zero bar) has none."""
    return [
        group
        for row in _data_rows(scope)
        for group in row
        if _tag(group) == "g"
        and group.get("transform", "").startswith("translate")
        and any(_tag(mark) in _MARK_TAGS for mark in group)
    ]


def _spark_marks(scope: ElementTree.Element, tag: str) -> list[ElementTree.Element]:
    """Every `tag` element drawn by the table's spark cells."""
    return [m for g in _spark_groups(scope) for m in g if _tag(m) == tag]


def _translate(group: ElementTree.Element) -> tuple[float, float]:
    match = _TRANSLATE.fullmatch(group.attrib["transform"])
    assert match, group.attrib["transform"]
    return float(match[1]), float(match[2])


class TestSparkAlignmentInvariant:
    """Pins the spark-x = header-x invariant (chart AGENTS.md center-on-midpoint).

    The header text anchor and the spark mark's center must sit on the same
    cell midpoint, regardless of ``col_config.align``. ``align`` is a text /
    digit-positioning knob — it shifts the digit tspan within a numeric cell
    so columns of numbers line up by their ones digit; it must not move the
    spark mark, or the mark visually drifts away from its own header.

    This regression came from a real bug: an earlier `column` (singular)
    spark implementation honored ``col_config.align`` for spark positioning,
    which pushed the mark to the cell's right edge when ``align: right`` was
    set on a numeric column, while the header stayed centered. The two read
    as different columns.
    """

    def test_column_spark_centers_under_header_even_with_align_right(self) -> None:
        """`align: right` on a numeric column must not move the spark mark.

        Header anchors at cell midpoint (numeric column invariant). Spark
        mark must anchor to the same midpoint; ``align`` only shifts text.
        """
        chart = _make_chart(
            title="Spark Alignment",
            style={
                "columns": {
                    "label": {},
                    "value": {
                        "align": "right",  # text-only — must NOT move the spark
                        "spark": {"type": "column", "max": 100},
                    },
                }
            },
        )
        data = [{"label": "A", "value": 75}]

        table = _render_table(chart, data)

        # The "Value" header's x position (text-anchor="middle").
        headers = [
            e
            for e in table.iter()
            if _tag(e) == "text"
            and e.get("text-anchor") == "middle"
            and "".join(e.itertext()).strip() == "Value"
        ]
        assert headers, (
            "Header 'Value' not found with text-anchor='middle' "
            "(numeric-column invariant broken)"
        )
        header_x = float(headers[0].attrib["x"])

        # The spark mark's center is its group's translate-x plus half its width.
        groups = _spark_groups(table)
        assert groups, "No spark <g translate> found"
        spark_mid_xs = [
            _translate(group)[0] + float(group[0].attrib["width"]) / 2
            for group in groups
        ]
        # At least one spark should be centered on the header midpoint.
        assert any(abs(sx - header_x) <= 1.0 for sx in spark_mid_xs), (
            f"No spark midpoint matches header_x={header_x}; "
            f"spark midpoints found: {spark_mid_xs}. "
            "The center-on-midpoint invariant is broken: header text-anchor "
            "is at the cell midpoint but the spark sits elsewhere — likely "
            "an `align` value is incorrectly moving the spark."
        )


class TestSparkTableRendering:
    """Tests for table with spark columns rendering."""

    def test_table_with_line_sparkline(self) -> None:
        """Table with line sparkline renders correctly."""
        chart = _make_chart(
            title="Regional Trends",
            style={
                "columns": {
                    "region": {},
                    "trend": {"spark": "line"},
                }
            },
        )
        data = [
            {"region": "North", "trend": [10, 20, 15, 30, 25]},
            {"region": "South", "trend": [15, 18, 22, 25, 28]},
        ]

        svg_output = render_chart_svg(chart, data)

        assert "<svg" in svg_output
        assert "Regional Trends" in svg_output
        # One polyline per row's spark
        table = _render_table(chart, data)
        assert len(_spark_marks(table, "polyline")) == 2

    def test_table_with_progress_bar(self) -> None:
        """Table with progress bar renders correctly."""
        chart = _make_chart(
            title="Task Progress",
            style={
                "columns": {
                    "task": {},
                    "progress": {"spark": {"type": "bar-normalize", "max": 100}},
                }
            },
        )
        data = [
            {"task": "Task A", "progress": 75},
            {"task": "Task B", "progress": 45},
        ]

        svg_output = render_chart_svg(chart, data)

        assert "<svg" in svg_output
        assert "Task Progress" in svg_output
        # Each row's progress bar draws a track and a fill
        table = _render_table(chart, data)
        assert len(_spark_marks(table, "rect")) == 4

    def test_table_with_multiple_spark_columns(self) -> None:
        """Table with multiple spark columns renders correctly."""
        chart = _make_chart(
            title="Multi Spark Demo",
            style={
                "columns": {
                    "name": {},
                    "trend": {"spark": "line"},
                    "progress": {"spark": {"type": "bar-normalize", "max": 100}},
                }
            },
        )
        data = [
            {"name": "Item 1", "trend": [10, 20, 30], "progress": 85},
            {"name": "Item 2", "trend": [15, 25, 35], "progress": 60},
        ]

        table = _render_table(chart, data)

        # Both polyline (line spark) and rect (progress track + fill) marks
        assert len(_spark_marks(table, "polyline")) == 2
        assert len(_spark_marks(table, "rect")) == 4

    def test_table_with_custom_column_labels(self) -> None:
        """Table with custom column labels renders correctly."""
        chart = _make_chart(
            title="Sales Summary",
            style={
                "columns": {
                    "region": {"label": "Region Name"},
                    "total_sales": {"label": "Total Sales ($)"},
                }
            },
        )
        data = [{"region": "North", "total_sales": 125000}]

        svg_output = render_chart_svg(chart, data)

        assert isinstance(svg_output, str)
        # Custom labels should appear in the output
        # Auto-wrap may split across tspans; both words should be present
        assert "Region" in svg_output and "Name" in svg_output
        assert "Total Sales" in svg_output

    def test_table_with_bar_normalize_thresholds(self) -> None:
        """Table with bar-normalize thresholds renders correctly."""
        chart = _make_chart(
            title="Threshold Progress",
            style={
                "columns": {
                    "name": {},
                    "value": {
                        "spark": {
                            "type": "bar-normalize",
                            "max": 100,
                            "thresholds": {0: "#ef4444", 50: "#f59e0b", 80: "#22c55e"},
                        },
                    },
                }
            },
        )
        data = [
            {"name": "Low", "value": 30},
            {"name": "Medium", "value": 60},
            {"name": "High", "value": 90},
        ]

        table = _render_table(chart, data)

        # Each row draws its track, then a fill in the color of the threshold
        # its value reaches
        fills = [rect.get("fill") for rect in _spark_marks(table, "rect")]
        assert fills[1::2] == [
            "#ef4444",  # Red for low
            "#f59e0b",  # Yellow for medium
            "#22c55e",  # Green for high
        ]

    def test_table_without_spark_config(self) -> None:
        """Table without spark config still renders normally."""
        data = [
            {"region": "North", "sales": 125000},
            {"region": "South", "sales": 98000},
        ]
        chart = _make_chart(title="Sales by Region")

        svg_output = render_chart_svg(chart, data)

        assert "Sales by Region" in svg_output
        assert "North" in svg_output
        assert "South" in svg_output

    def test_table_with_area_sparkline(self) -> None:
        """Table with area sparkline renders correctly."""
        chart = _make_chart(
            title="Area Spark Demo",
            style={
                "columns": {
                    "name": {},
                    "values": {
                        "spark": {
                            "type": "area",
                            "color": "#06b6d4",
                            "fill_opacity": 0.3,
                        },
                    },
                }
            },
        )
        data = [
            {"name": "Series A", "values": [10, 20, 15, 30, 25]},
            {"name": "Series B", "values": [15, 18, 22, 25, 28]},
        ]

        table = _render_table(chart, data)

        assert len(_spark_marks(table, "polygon")) == 2  # Area fills use polygon
        assert len(_spark_marks(table, "polyline")) == 2  # Area also has line

    def test_table_with_columns_sparkline(self) -> None:
        """Table with columns sparkline renders correctly."""
        chart = _make_chart(
            title="Columns Spark Demo",
            style={
                "columns": {
                    "name": {},
                    "values": {"spark": {"type": "columns", "color": "#8b5cf6"}},
                }
            },
        )
        data = [
            {"name": "Series A", "values": [10, 20, 15, 30, 25]},
        ]

        table = _render_table(chart, data)

        # One bar per value
        assert len(_spark_marks(table, "rect")) == 5

    def test_table_with_empty_spark_data(self) -> None:
        """An empty array draws a dashed rule and a null draws no mark."""
        chart = _make_chart(
            title="Empty Data Demo",
            style={
                "columns": {
                    "name": {},
                    "trend": {"spark": "line"},
                }
            },
        )
        # A values column types from its elements: the third row gives the
        # empty array's column its type.
        data = [
            {"name": "Item 1", "trend": []},  # Empty array
            {"name": "Item 2", "trend": None},  # None value
            {"name": "Item 3", "trend": [10, 20, 30]},
        ]

        result = render_chart_result(chart, data)

        assert not result.chart_errors
        assert isinstance(result.output, str)
        table = _render_table(chart, data)
        empty, line = _spark_groups(table)
        assert [m.get("stroke-dasharray") is not None for m in empty] == [True]
        assert [_tag(m) for m in line] == ["polyline"]


def _bar_normalize_fractions(scope: ElementTree.Element) -> list[float]:
    """For `bar-normalize`: ratio of fill-rect width / track-rect width per cell.

    Cells where the fill rect is omitted (fill_width == 0) contribute 0.0.
    Order matches top-to-bottom row order in the rendered table.
    """
    fracs: list[float] = []
    for group in _spark_groups(scope):
        widths = [float(m.attrib["width"]) for m in group if _tag(m) == "rect"]
        track = widths[0]
        fill = widths[1] if len(widths) >= 2 else 0.0
        fracs.append(round(fill / track, 2) if track > 0 else 0.0)
    return fracs


def _bar_fractions(scope: ElementTree.Element) -> list[float]:
    """For `bar` (no track): each cell renders a single fill rect or nothing.

    The largest fill in the column reads as 100% (auto-max). A cell with no fill
    draws no spark group at all, so it contributes no entry.
    """
    widths = [float(m.attrib["width"]) for m in _spark_marks(scope, "rect")]
    if not widths:
        return []
    return [round(w / max(widths), 2) for w in widths]


class TestBarNormalizeExplicitMax:
    """`bar-normalize` with explicit `max:` — width = value/max."""

    def test_explicit_max_preserved(self) -> None:
        chart = _make_chart(
            style={
                "columns": {
                    "name": {},
                    "pct": {"spark": {"type": "bar-normalize", "max": 100}},
                }
            }
        )
        data = [
            {"name": "A", "pct": 10},
            {"name": "B", "pct": 50},
            {"name": "C", "pct": 100},
        ]
        table = _render_table(chart, data)
        fracs = _bar_normalize_fractions(table)
        assert fracs == [pytest.approx(0.1), pytest.approx(0.5), pytest.approx(1.0)]


class TestBarAutoMax:
    """`bar` (absolute magnitude, no track) — width auto-scales to column max."""

    def test_auto_max_scales_to_column_max(self) -> None:
        chart = _make_chart(
            style={
                "columns": {
                    "name": {},
                    "val": {"spark": {"type": "bar"}},
                }
            }
        )
        data = [
            {"name": "A", "val": 10},
            {"name": "B", "val": 50},
            {"name": "C", "val": 100},
        ]
        table = _render_table(chart, data)
        fracs = _bar_fractions(table)
        assert fracs == [pytest.approx(0.1), pytest.approx(0.5), pytest.approx(1.0)]

    def test_auto_max_large_values(self) -> None:
        """Large-valued columns scale proportionally (not clamped to 100)."""
        chart = _make_chart(
            style={
                "columns": {
                    "name": {},
                    "val": {"spark": {"type": "bar"}},
                }
            }
        )
        data = [
            {"name": "A", "val": 5000},
            {"name": "B", "val": 25000},
            {"name": "C", "val": 50000},
        ]
        table = _render_table(chart, data)
        fracs = _bar_fractions(table)
        assert fracs == [pytest.approx(0.1), pytest.approx(0.5), pytest.approx(1.0)]

    def test_all_zero_column_no_bars(self) -> None:
        """All-zero column with `bar` (no track): no rects rendered.

        `bar` is magnitude only — there is no track to draw when the data has
        no magnitude. Authors who want a visible 0-state should use
        `bar-normalize`, where the background track always renders.
        """
        chart = _make_chart(
            style={
                "columns": {
                    "name": {},
                    "val": {"spark": {"type": "bar"}},
                }
            }
        )
        data = [{"name": "A", "val": 0}, {"name": "B", "val": 0}]
        table = _render_table(chart, data)
        assert _bar_fractions(table) == []

    def test_single_row_full_width_bar(self) -> None:
        """Single-row column: bar renders at 100% (value == column max)."""
        chart = _make_chart(
            style={
                "columns": {
                    "name": {},
                    "val": {"spark": {"type": "bar"}},
                }
            }
        )
        data = [{"name": "A", "val": 42}]
        table = _render_table(chart, data)
        assert _bar_fractions(table) == [pytest.approx(1.0)]

    def test_mixed_null_numeric_uses_non_null_max(self) -> None:
        """Mixed null + numeric: max computed over non-null values."""
        chart = _make_chart(
            style={
                "columns": {
                    "name": {},
                    "val": {"spark": {"type": "bar"}},
                }
            }
        )
        data = [
            {"name": "A", "val": None},
            {"name": "B", "val": 20},
            {"name": "C", "val": 40},
        ]
        table = _render_table(chart, data)
        fracs = _bar_fractions(table)
        assert fracs == [pytest.approx(0.5), pytest.approx(1.0)]


def _spark_group_rects(scope: ElementTree.Element) -> list[dict[str, float]]:
    """First `<rect>` inside each spark `<g translate>` group, in row order."""
    firsts = [
        next(m for m in group if _tag(m) == "rect") for group in _spark_groups(scope)
    ]
    return [
        {k: float(rect.attrib[k]) for k in ("x", "y", "width", "height")}
        for rect in firsts
    ]


class TestBarSignedMidline:
    """`type: bar` / `type: column` render negatives from a midline once the
    table column actually contains one."""

    def test_negative_value_falls_through_to_a_bar_not_text(self) -> None:
        """The bug this fixes: -0.184 used to clamp to an empty bar and fall
        through to the default text cell ('-184m'). It must render a rect
        for every row, including the negative one."""
        chart = _make_chart(
            style={"columns": {"name": {}, "val": {"spark": {"type": "bar"}}}}
        )
        data = [{"name": "A", "val": -0.184}, {"name": "B", "val": 0.2}]
        table = _render_table(chart, data)
        rects = _spark_group_rects(table)
        assert len(rects) == 2, (
            f"expected a rect for every row including the negative one, got {rects}"
        )

    def test_negative_column_scales_by_magnitude_not_signed_max(self) -> None:
        """auto-max must use the largest magnitude, not the largest signed
        value — otherwise -100 would clamp against a smaller positive max
        and lose its true extent."""
        chart = _make_chart(
            style={"columns": {"name": {}, "val": {"spark": {"type": "bar"}}}}
        )
        data = [{"name": "A", "val": -100}, {"name": "B", "val": 50}]
        table = _render_table(chart, data)
        rects = _spark_group_rects(table)
        assert len(rects) == 2
        # -100 is the largest magnitude: full half-width, twice the 50 row.
        assert rects[0]["width"] == pytest.approx(2 * rects[1]["width"], rel=0.01)

    def test_positive_and_negative_bars_anchor_at_the_same_midline(self) -> None:
        chart = _make_chart(
            style={"columns": {"name": {}, "val": {"spark": {"type": "bar"}}}}
        )
        data = [{"name": "A", "val": -10}, {"name": "B", "val": 10}]
        table = _render_table(chart, data)
        rects = _spark_group_rects(table)
        assert len(rects) == 2
        negative_row, positive_row = rects
        # Negative bar ends where the positive bar starts: same midline.
        assert negative_row["x"] + negative_row["width"] == pytest.approx(
            positive_row["x"], abs=0.2
        )

    def test_all_positive_column_keeps_full_width_no_midline_halving(self) -> None:
        """Regression: an all-positive `bar` column must not silently lose
        half its width to a midline layout it never needed."""
        chart = _make_chart(
            style={"columns": {"name": {}, "val": {"spark": {"type": "bar"}}}}
        )
        data = [{"name": "A", "val": 10}, {"name": "B", "val": 100}]
        table = _render_table(chart, data)
        fracs = _bar_fractions(table)
        assert fracs == [pytest.approx(0.1), pytest.approx(1.0)]
        rects = _spark_group_rects(table)
        assert all(r["x"] == 0.0 for r in rects)

    def test_column_type_negative_grows_downward_positive_grows_upward(self) -> None:
        chart = _make_chart(
            style={
                "columns": {
                    "name": {},
                    "val": {"spark": {"type": "column", "max": 100}},
                }
            }
        )
        data = [{"name": "A", "val": -50}, {"name": "B", "val": 50}]
        table = _render_table(chart, data)
        rects = _spark_group_rects(table)
        assert len(rects) == 2
        negative_row, positive_row = rects
        assert negative_row["y"] > positive_row["y"]

    def test_single_negative_row_scales_to_full_half_width(self) -> None:
        # Explicit width small enough to never get capped by the column-layout
        # pass (which sizes the cell from the rendered text, so "-42" vs "42"
        # would otherwise widen/narrow the two renders' columns differently
        # and confound a cross-render width comparison).
        chart = _make_chart(
            style={
                "columns": {"name": {}, "val": {"spark": {"type": "bar", "width": 40}}}
            }
        )
        negative_rects = _spark_group_rects(
            _render_table(chart, [{"name": "A", "val": -42}])
        )
        positive_rects = _spark_group_rects(
            _render_table(chart, [{"name": "A", "val": 42}])
        )
        assert len(negative_rects) == 1
        assert len(positive_rects) == 1
        # -42 is the sole (and thus largest-magnitude) value: full half-width
        # — exactly half the same value's all-positive, unsigned full-width bar.
        assert negative_rects[0]["width"] == pytest.approx(
            positive_rects[0]["width"] / 2, rel=0.02
        )

    def test_mixed_null_and_negative_uses_non_null_magnitude_max(self) -> None:
        chart = _make_chart(
            style={"columns": {"name": {}, "val": {"spark": {"type": "bar"}}}}
        )
        data = [
            {"name": "A", "val": None},
            {"name": "B", "val": -20},
            {"name": "C", "val": 40},
        ]
        table = _render_table(chart, data)
        rects = _spark_group_rects(table)
        # Null row renders no spark group at all (existing contract).
        assert len(rects) == 2
        negative_row, positive_row = rects
        # 40 is the largest magnitude: full half-width, twice the -20 row.
        assert positive_row["width"] == pytest.approx(
            2 * negative_row["width"], rel=0.01
        )

    def test_all_zero_column_no_bars_even_with_signed_support(self) -> None:
        """Zero is not negative — stays on the existing all-zero no-bars
        contract (`bar` draws no track)."""
        chart = _make_chart(
            style={"columns": {"name": {}, "val": {"spark": {"type": "bar"}}}}
        )
        data = [{"name": "A", "val": 0}, {"name": "B", "val": 0}]
        table = _render_table(chart, data)
        assert _spark_group_rects(table) == []


class TestBarNormalizeExcludedFromSignedLayout:
    """HIGH-3: `bar-normalize`'s background track is a fixed "% of max"
    ruler — giving it signed/midline layout would halve the fill against an
    unchanged track (50% would silently read as 25%). It must keep the
    original clamp-to-zero behavior for negatives, table-wide."""

    def test_negative_value_clamps_to_zero_not_a_midline_bar(self) -> None:
        chart = _make_chart(
            style={
                "columns": {
                    "name": {},
                    "val": {"spark": {"type": "bar-normalize", "max": 100}},
                }
            }
        )
        data = [{"name": "A", "val": -30}, {"name": "B", "val": 50}]
        table = _render_table(chart, data)
        widths = _bar_normalize_fractions(table)
        # -30 clamps to 0% (background track only, no fill) — not a
        # midline-anchored fill at 15% (30/100 of the half-width).
        assert widths == [0.0, pytest.approx(0.5)]


class TestSignedLayoutScopedToFullDataset:
    """HIGH-1: bar/column spark layout must come from the FULL dataset, not
    whichever page is currently rendering, or the same value's bar anchor
    and width flip between pages of one static-paginated table."""

    def test_same_value_renders_identically_on_every_page(self) -> None:
        chart = _make_chart(
            style={
                "columns": {"name": {}, "val": {"spark": {"type": "bar"}}},
                "pagination": {"mode": "pages", "page_rows": 3},
            }
        )
        # Page 1 (rows 0-2) is all-positive on its own; the negative only
        # shows up on page 2. A per-page scan would render page 1's 30s at
        # full (unsigned) width and page 2's 30 at half (signed) width.
        data = [{"name": f"R{i}", "val": 30} for i in range(5)] + [
            {"name": "R5", "val": -5}
        ]
        table = _render_table(chart, data)
        pages = {
            e.get("data-page"): e
            for e in table.iter()
            if e.get("class") == "dbt-table-page"
        }
        page1, page2 = pages["1"], pages["2"]
        page1_rects = _spark_group_rects(page1)
        page2_rects = _spark_group_rects(page2)
        assert len(page1_rects) == 3
        assert len(page2_rects) == 3
        # Row 0 (page 1, val=30) and row 3 (page 2, val=30) must render the
        # exact same width and x — both scaled/anchored against the full
        # dataset's negative, not just their own page's rows.
        assert page1_rects[0]["width"] == pytest.approx(page2_rects[0]["width"])
        assert page1_rects[0]["x"] == pytest.approx(page2_rects[0]["x"])


class TestSparkColumnLayoutExcludesSummaryRows:
    """`_spark_column_layout`'s has_negative/auto-max scan must skip
    summary/total rows, exactly like the sibling column-wide scan in
    `_render_data_rows` (scale_rows) — a grand-total row's sign or
    magnitude must never re-anchor or rescale the detail rows above it."""

    def test_negative_total_row_does_not_flip_detail_rows_to_midline(self) -> None:
        chart = _make_chart(
            row_role="r",
            style={
                "columns": {
                    "name": {},
                    # An explicit width keeps the mark independent of how the
                    # "Total" label's text re-divides the columns.
                    "val": {"spark": {"type": "bar", "width": 40}},
                    "r": {"visible": False},
                },
            },
        )
        detail_only = [
            {"name": "A", "val": 50, "r": "value"},
            {"name": "B", "val": 100, "r": "value"},
        ]
        with_negative_total = detail_only + [{"name": "Total", "val": -5, "r": "total"}]

        baseline_rects = _spark_group_rects(_render_table(chart, detail_only))
        with_total_rects = _spark_group_rects(_render_table(chart, with_negative_total))

        # A summary row draws no mark of its own.
        assert len(with_total_rects) == 2

        # The two detail rows must render identically whether or not a
        # negative total row follows them — edge-anchored, full magnitude
        # width — not midline-anchored/halved by a total row's sign.
        assert with_total_rects[0] == baseline_rects[0]
        assert with_total_rects[1] == baseline_rects[1]
        assert with_total_rects[0]["x"] == 0.0
        assert with_total_rects[1]["x"] == 0.0


class TestBarSparkDashboard842Style:
    """Regression: dashboard 842 emits spark on 3 columns in a 12-column table
    with row_numbers and pagination. Bars must render.

    The style structure (columns + table + pagination at the same level) is
    the shape the migrator emits for every Looker tile with
    series_cell_visualizations.
    """

    def _chart(self) -> Any:
        return _make_chart(
            title="Customers - Revenue Below 100% of Commit",
            style={
                "columns": {
                    "accounts_salesforce_account_name": {},
                    "revenue_became_cbp_month": {},
                    "revenue_revenue_percent_of_commit": {},
                    "accounts_owner_name": {},
                    "revenue_percent_commit_tier": {},
                    "revenue_blended_rate": {
                        "scale": {"background": {"palette": ["#FFFFFF", "#62BAD4"]}},
                    },
                    "revenue_count_services": {"spark": {"type": "bar"}},
                    "revenue_count_connections": {},
                    "revenue_annualized_monthly_usage_dollars_spent": {},
                    "revenue_annual_recurring_revenue": {},
                    "revenue_annual_recurring_revenue_combined": {
                        "spark": {"type": "bar"}
                    },
                    "revenue_count_connectors": {"spark": {"type": "bar"}},
                },
                "row_numbers": {"visible": True},
                "pagination": {"mode": "pages", "page_rows": 12},
            },
        )

    def _data(self) -> list[dict[str, Any]]:
        return [
            {
                "accounts_salesforce_account_name": "Acme Corp",
                "revenue_became_cbp_month": "2024-01",
                "revenue_revenue_percent_of_commit": 0.75,
                "accounts_owner_name": "John",
                "revenue_percent_commit_tier": "2",
                "revenue_blended_rate": 1234.5,
                "revenue_count_services": 42,
                "revenue_count_connections": 10,
                "revenue_annualized_monthly_usage_dollars_spent": 50000.0,
                "revenue_annual_recurring_revenue": 100000.0,
                "revenue_annual_recurring_revenue_combined": 95000.0,
                "revenue_count_connectors": 8,
            },
            {
                "accounts_salesforce_account_name": "Beta Inc",
                "revenue_became_cbp_month": "2024-02",
                "revenue_revenue_percent_of_commit": 0.60,
                "accounts_owner_name": "Jane",
                "revenue_percent_commit_tier": "1",
                "revenue_blended_rate": 987.6,
                "revenue_count_services": 21,
                "revenue_count_connections": 5,
                "revenue_annualized_monthly_usage_dollars_spent": 30000.0,
                "revenue_annual_recurring_revenue": 60000.0,
                "revenue_annual_recurring_revenue_combined": 55000.0,
                "revenue_count_connectors": 4,
            },
        ]

    def _spark_rect_widths(self, table: ElementTree.Element) -> list[float]:
        """Widths of every rect inside a spark group, in row then column order."""
        return [float(m.attrib["width"]) for m in _spark_marks(table, "rect")]

    def test_three_bar_columns_each_render(self) -> None:
        """All three spark:bar columns produce a rect per cell — 6 in total."""
        table = _render_table(self._chart(), self._data())
        widths = self._spark_rect_widths(table)
        # 3 columns × 2 rows = 6 spark cells; each `bar` cell emits one rect.
        assert len(widths) == 6, f"expected 6 spark rects, got {len(widths)}"

    def test_per_column_max_fills_full_width(self) -> None:
        """Each column's larger-value row draws the wider bar.

        Row 1 has the larger value in all three spark columns. With auto-max
        per column, the larger-value row produces a width strictly greater
        than the smaller-value row in the same column.
        """
        table = _render_table(self._chart(), self._data())
        widths = self._spark_rect_widths(table)
        assert len(widths) == 6
        row_1, row_2 = widths[:3], widths[3:]
        assert all(a > b for a, b in zip(row_1, row_2, strict=True)), (
            f"auto-max scaling should draw row 1 wider in every column: {widths}"
        )

    def test_row_numbers_and_pagination_do_not_suppress_sparks(self) -> None:
        """table.row_numbers + pagination keys in style do not interfere with spark lookup."""
        table = _render_table(self._chart(), self._data())
        assert self._spark_rect_widths(table), "no spark bar cells rendered"


def _spark_ys(scope: ElementTree.Element) -> list[float]:
    """Y of each spark wrapper's `translate(x, y)`, in row order."""
    return [_translate(group)[1] for group in _spark_groups(scope)]


def _first_baselines(scope: ElementTree.Element) -> list[float]:
    """The baseline of the first line of each data row's first text cell."""
    baselines: list[float] = []
    for row in _data_rows(scope):
        text = next(e for e in row.iter() if _tag(e) == "text")
        first_line = next((e for e in text if _tag(e) == "tspan"), text)
        baselines.append(float(first_line.attrib["y"]))
    return baselines


class TestSparkVerticalCentering:
    """Spark mark vertical position centers on the row's first line, so a row
    grown by wrapped text in another column keeps its spark beside that text's
    first line. The mark stays a fixed visual size.
    """

    # Long, distinctive value chosen so a narrow text column wraps to 3+
    # lines at the default body font. Each word is well above the per-line
    # width budget collectively.
    _WRAP_TEXT = "Acme Corporation Annual Strategic Opportunity Review Pipeline Deal Renewal Forecast"
    _SHORT_TEXT = "Acme"

    def _chart(self) -> Any:
        return _make_chart(
            style={
                "columns": {
                    # Narrow column forces wrap on long values.
                    "description": {"width": 90},
                    "progress": {
                        "spark": {"type": "bar-normalize", "max": 100},
                    },
                }
            },
        )

    def test_wrapped_row_spark_sits_on_its_first_line(self) -> None:
        """Row 1 wraps to several lines. Its spark keeps the same offset from
        the row's first text baseline as row 0's one-line spark does.
        """
        chart = self._chart()
        data = [
            {"description": self._SHORT_TEXT, "progress": 80},
            {"description": self._WRAP_TEXT, "progress": 40},
        ]
        table = _render_table(chart, data, width=320.0)
        spark_ys = _spark_ys(table)
        text_ys = _first_baselines(table)
        assert len(spark_ys) == 2, f"expected 2 spark groups, got {spark_ys!r}"
        assert len(text_ys) == 2, f"expected 2 first lines, got {text_ys!r}"
        one_line = spark_ys[0] - text_ys[0]
        wrapped = spark_ys[1] - text_ys[1]
        assert wrapped == pytest.approx(one_line, abs=0.01)

    def test_unwrapped_rows_spark_step_equals_row_height(self) -> None:
        """Sanity check: when no row wraps, successive spark y values step
        by the nominal row height exactly. Ensures the centering math
        doesn't regress the simple case.
        """
        chart = self._chart()
        data = [
            {"description": self._SHORT_TEXT, "progress": 80},
            {"description": self._SHORT_TEXT, "progress": 40},
        ]
        table = _render_table(chart, data, width=320.0)
        ys = _spark_ys(table)
        text_ys = _first_baselines(table)
        assert len(ys) == 2, f"expected 2 spark groups, got {ys!r}"
        # Both rows render at the nominal height, so the spark steps down by
        # a positive row height, the same step as the rows' first baselines.
        diff = ys[1] - ys[0]
        assert diff > 0, (
            f"unwrapped two-row table should step by a positive row height; "
            f"got diff={diff}"
        )
        assert diff == pytest.approx(text_ys[1] - text_ys[0], abs=0.01)

    def test_explicit_spark_height_shifts_with_centering_formula(self) -> None:
        """Single-line centering check — isolates the original task's
        "bottom-anchored" symptom from the wrapped-row symptom.

        With an explicit `spark.height`, the spark Y position must shift
        according to `(row_height - spark_height) / 2`. Render the same
        single-row data with two different explicit spark heights:

        - height=8  → spark_y = row_y + (row_height - 8) / 2
        - height=20 → spark_y = row_y + (row_height - 20) / 2

        Under the fix, the difference y_small − y_large = (20 − 8) / 2 = 6
        for any row_height. Under the buggy `row_y + 2` code, both spark
        Y values equal row_y + 2 regardless of explicit height, so the
        difference collapses to 0. row_y is theme-dependent but cancels
        out of the differential.
        """

        def _render_with_height(spark_h: int) -> float:
            chart = _make_chart(
                style={
                    "columns": {
                        "name": {},
                        "value": {
                            "spark": {
                                "type": "bar-normalize",
                                "max": 100,
                                "height": spark_h,
                            }
                        },
                    }
                },
            )
            table = _render_table(chart, [{"name": "A", "value": 50}])
            ys = _spark_ys(table)
            assert len(ys) == 1, f"expected 1 spark, got {ys!r} for height={spark_h}"
            return ys[0]

        y_small = _render_with_height(8)
        y_large = _render_with_height(20)
        shift = y_small - y_large
        # Under fix: shift == (20 - 8) / 2 == 6 (independent of row_height,
        # since row_y is the same in both renders). Under bug: shift == 0.
        # Allow ±1 for any integer rounding inside the spark sizing path.
        assert 5 <= shift <= 7, (
            f"spark Y must shift with explicit spark height "
            f"(centering formula). Got y_small={y_small}, y_large={y_large}, "
            f"shift={shift}; expected ~6. The buggy fixed-offset code "
            f"would give shift=0."
        )
