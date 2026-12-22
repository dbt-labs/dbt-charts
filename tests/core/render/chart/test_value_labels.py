"""TDD tests: style.marks.<mark>.labels value-label layer injection."""

from __future__ import annotations

import re
from typing import Any

import pytest

from dbt_charts.core.config import reset_config

from ..._engine_render import render_chart_result, render_chart_svg
from ..._kpi_board import kpi_svg

SAMPLE_DATA = [{"month": "Jan", "revenue": 100}, {"month": "Feb", "revenue": 200}]
_LABELS_FIELD_ABSENT = (
    r"labels\.field 'does_not_exist' on the chart names a column not present"
)


@pytest.fixture(autouse=True)
def reset():
    reset_config()
    yield
    reset_config()


class TestBarValueLabels:
    def test_bar_labels_field_unknown_column_raises(self):
        """A labels.field naming a column absent from the data fails fast (no
        silent blank labels) — same contract as channel-column validation."""
        chart = {
            "type": "bar",
            "x": "month",
            "y": "revenue",
            "style": {
                "marks": {
                    "bar": {"labels": {"visible": True, "field": "does_not_exist"}}
                }
            },
        }
        result = render_chart_result(chart, SAMPLE_DATA, width=600)
        assert any(
            re.search(_LABELS_FIELD_ABSENT, e.message) for e in result.chart_errors
        ), result.chart_errors


# =============================================================================
# TestKpiProvenance -- board-default vs chart-local KPI format provenance.
# _resolve_kpi's format_native gate reads the merged style (chart-local
# overriding theme default), so a board-level alias and a chart-local literal
# spec are classified independently of which one authored it.
# =============================================================================


_KPI_MILLIONS_DATA = [{"revenue": 1_200_000}]


class TestKpiProvenance:
    """_resolve_kpi format_native gate: alias vs. literal determines the register.

    format_native=True fires when a literal d3 spec string appears in
    primary.value.format (not a theme alias). Alias -> house (narrative);
    non-alias literal -> native (raw d3).
    """

    def test_kpi_native_svg_has_raw_d3_suffix(self) -> None:
        """KPI with chart-local "~s" format renders SVG with raw d3 suffix "M".

        The rendered SVG must contain a tspan with "M" (capital, unspaced) -- the
        rejected native quadrant -- not "m".
        """
        svg = kpi_svg(
            {"value": "revenue", "style": {"value": {"format": "~s"}}},
            _KPI_MILLIONS_DATA,
        )
        # SVG path data contains literal "M" (moveto) commands, so checking
        # bare "M" in svg is vacuous; the KPI suffix is its own tspan.
        tspan_texts = re.findall(r">([^<]+)<", svg)
        assert any(t.strip() == "M" for t in tspan_texts) and not any(
            t.strip() == "m" for t in tspan_texts
        ), f"native KPI SVG must contain raw d3 'M' in a tspan, not 'm': {tspan_texts}"


# ---------------------------------------------------------------------------
# labels.field pointing at a TEXT column
# ---------------------------------------------------------------------------


# --- Stacked-segment midpoint labels + fit test -----------------------------


# ---------------------------------------------------------------------------
# The fit test measures the plot rectangle, not the slot
# ---------------------------------------------------------------------------

# The "New Starts" shape the plot-rect bug was found on: a 283.68px slot with a
# pinned [0, 800] measure axis. Chrome (title, axis labels, padding) takes the
# real plot rect well below the slot, so a 40-unit segment sits in the wedge
# between the slot-derived threshold and the true one.
#
_SLOT = 283.68
_SPAN = 800.0
_LABEL_FONT_SIZE = 11.0  # authored on the fixture below, not read from the theme


_WEDGE_SEGMENT = 40  # > 35.67, so today it is kept; < the true threshold

_STACKED_ROWS = [
    {"month": "Jan", "seg": "Free", "revenue": 300},
    {"month": "Jan", "seg": "Paid", "revenue": 300},
    {"month": "Aug", "seg": "Free", "revenue": _WEDGE_SEGMENT},
    {"month": "Aug", "seg": "Paid", "revenue": 300},
]
_SINGLE_ROWS = [
    {"month": "Jan", "revenue": 700},
    {"month": "Aug", "revenue": _WEDGE_SEGMENT},
]


def _fit_svg(*, stacked: bool) -> str:
    rows = _STACKED_ROWS if stacked else _SINGLE_ROWS
    bar: dict[str, Any] = {"orientation": "vertical"}
    extra: dict[str, Any] = {}
    if stacked:
        bar["stack"] = "zero"
        extra["color"] = "seg"
    chart = {
        "type": "bar",
        "x": "month",
        "y": "revenue",
        "title": "Monthly starts by plan",
        "height": _SLOT,
        "style": {
            **bar,
            "axis_y": {"scale": {"continuous": {"domain": [0, _SPAN]}}},
            "marks": {
                "bar": {
                    "labels": {
                        "visible": True,
                        "position": "middle",
                        "font": {"size": _LABEL_FONT_SIZE},
                    }
                }
            },
        },
        **extra,
    }
    return render_chart_svg(chart, rows, width=600)


def _svg_texts(svg: str) -> list[str]:
    import html

    # (?<!/) skips a self-closing <text/> — a blanked label.
    pattern = r"<text\b[^>]*(?<!/)>(.*?)</text>"
    return [html.unescape(m) for m in re.findall(pattern, svg, re.S)]


class TestFitTestMeasuresThePlotRect:
    """A segment is measured against the rectangle it is drawn in.

    The slot also holds the title, subtitle, legend, axis labels and padding.
    Dividing by the slot makes the threshold too small — and the threshold
    grows as the height shrinks, so every comparison against the slot
    under-counts what needs hiding. That direction is the bug.
    """

    @pytest.mark.parametrize(("stacked", "roomy"), [(False, "700"), (True, "300")])
    def test_segment_with_real_room_keeps_its_label(self, stacked, roomy):
        """The stricter test must not start eating labels that fit."""
        texts = _svg_texts(_fit_svg(stacked=stacked))
        assert roomy in texts, (
            f"a {roomy}-unit segment has room several times over and must stay "
            f"labeled, got {texts}"
        )

    def test_faceted_bar_keeps_every_label_that_fits(self):
        """A bare `height` reads 0 inside a facet cell — every label would blank.

        A facet root carries `child_width`/`child_height` and no `height` of
        its own, so a literal `height` in a mark expression falls through to a
        root signal the facet root never sets. The threshold would go infinite
        and take every inside label with it.

        Rendered, not spec-level: the whole failure is a signal resolving to
        the wrong value, which a spec assertion cannot see.
        """
        # 287 cannot be an axis tick, so the count is labels and nothing else.
        rows = [
            {"month": "Jan", "region": "East", "revenue": 287},
            {"month": "Feb", "region": "East", "revenue": 287},
            {"month": "Jan", "region": "West", "revenue": 287},
            {"month": "Feb", "region": "West", "revenue": 287},
        ]
        chart = {
            "type": "bar",
            "x": "month",
            "y": "revenue",
            "height": 400,
            "multiples": {"columns": "region"},
            "style": {
                "orientation": "vertical",
                "marks": {"bar": {"labels": {"visible": True, "position": "middle"}}},
            },
        }
        svg = render_chart_svg(chart, rows, width=800)
        assert _svg_texts(svg).count("287") == 4, (
            "all four 287-unit segments must keep their labels in a facet; "
            f"got {_svg_texts(svg)}"
        )


# =============================================================================
# A run of line labels joins the value axis's magnitude or carries its own
# (unit-notation rule 1)
# =============================================================================

_RUN_BASE = [412345, 398210, 421876, 405533, 389740, 430118, 417902, 372460]


def _run_label_texts(
    ys: list[float],
    *,
    series: int = 1,
    axis_format: str = "currency_compact",
    labels: dict[str, Any] | None = None,
    mark: str = "line",
    chart_type: str = "line",
    style: dict[str, Any] | None = None,
) -> tuple[list[str], list[str]]:
    """``(labels, axis ticks)`` of a chart that labels every mark in one run."""
    rows = [
        {"month": f"m{i:02d}", "revenue": y + 1000 * s, "region": f"r{s}"}
        for s in range(series)
        for i, y in enumerate(ys)
    ]
    chart = {
        "type": chart_type,
        "x": "month",
        "y": "revenue",
        **({"color": "region"} if series > 1 else {}),
        "height": 400,
        "style": {
            "axis_y": {"labels": {"format": axis_format}},
            "marks": {mark: {"labels": {"visible": True, **(labels or {})}}},
            **(style or {}),
        },
    }
    texts = _svg_texts(render_chart_svg(chart, rows, width=900))
    number = re.compile(r"\$?\d[\d.]*[kmKM%]?")
    run = [t for t in texts if number.fullmatch(t)]
    return run[: len(rows)], [t for t in texts if t not in run[: len(rows)]]


class TestLineLabelRun:
    def test_run_in_the_axis_magnitude_prints_bare_digits(self) -> None:
        run, ticks = _run_label_texts(_RUN_BASE)
        assert run[:3] == ["412", "398", "422"], run
        assert any(t.startswith("$") and t.endswith("K") for t in ticks), ticks

    @pytest.mark.parametrize("mark", ["line", "point"])
    def test_point_labels_join_the_run_rule(self, mark: str) -> None:
        run, _ = _run_label_texts(_RUN_BASE, mark=mark)
        assert run[0] == "412", run

    def test_a_bare_run_shares_the_decimals_of_its_smallest_label(self) -> None:
        # The stray 8,040 joins the run's whole numbers, not three digits of its own;
        # a label below 1 keeps a single digit.
        run, _ = _run_label_texts(
            [*_RUN_BASE[:6], 8040, 800],
            labels={"position": "top"},
        )
        assert run == ["412", "398", "422", "406", "390", "430", "8", "0.8"], run

    def test_the_decimals_follow_the_smallest_label_in_the_axis_magnitude(
        self,
    ) -> None:
        run, _ = _run_label_texts([45_400, 52_300, 98_100])
        # 45.4 at three significant digits needs one decimal.
        assert run == ["45.4", "52.3", "98.1"], run

    def test_every_series_is_one_run(self) -> None:
        # Alone, the thousands series would carry its own k; the run's majority
        # is millions, the axis's magnitude, so its labels join it as 0.4.
        rows = [
            {"month": f"m{i:02d}", "revenue": y, "region": region}
            for region, ys in (
                ("thousands", [412_345, 398_210, 421_876, 405_533]),
                ("millions", [1_200_000 + 10_000 * i for i in range(8)]),
            )
            for i, y in enumerate(ys)
        ]
        chart = {
            "type": "line",
            "x": "month",
            "y": "revenue",
            "color": "region",
            "height": 400,
            "style": {
                "axis_y": {
                    "labels": {"format": "currency_compact"},
                    "ticks": {"count": 4},
                },
                "marks": {"line": {"labels": {"visible": True}}},
            },
        }
        texts = _svg_texts(render_chart_svg(chart, rows, width=900))
        assert "0.4" in texts and "1.20" in texts, texts
        assert not any(t.endswith(("k", "m")) for t in texts), texts

    @pytest.mark.parametrize("mark", ["line", "point"])
    def test_a_numeric_label_field_is_not_the_measure_run(self, mark: str) -> None:
        # The field paints its own column ($190), never the axis-scaled measure.
        rows = [
            {
                "month": f"m{i:02d}",
                "revenue": 190_000_000 + 1_000_000 * i,
                "unit": 190 + i,
            }
            for i in range(6)
        ]
        chart = {
            "type": "line",
            "x": "month",
            "y": "revenue",
            "height": 400,
            "style": {
                "axis_y": {"labels": {"format": "currency_compact"}},
                "marks": {mark: {"labels": {"visible": True, "field": "unit"}}},
            },
        }
        texts = _svg_texts(render_chart_svg(chart, rows, width=900))
        assert "$190" in texts and "0.0002" not in texts, texts

    def test_an_authored_label_format_is_left_alone(self) -> None:
        run, _ = _run_label_texts(_RUN_BASE, labels={"format": "currency_compact"})
        assert run[0] == "$412K", run

    def test_a_percent_run_prints_bare_percent_digits(self) -> None:
        run, ticks = _run_label_texts([0.12, 0.2, 0.31, 0.4], axis_format="percent")
        assert run == ["12", "20", "31", "40"], (run, ticks)

    def test_a_percent_run_with_a_label_below_a_tenth_keeps_its_percent(self) -> None:
        run, _ = _run_label_texts([0.12, 0.2, 0.31, 0.0004], axis_format="percent")
        assert run[0].endswith("%") and run[1].endswith("%"), run

    def test_a_percent_run_under_an_authored_label_format_is_left_alone(self) -> None:
        run, _ = _run_label_texts(
            [0.12, 0.2, 0.31, 0.4],
            axis_format="percent",
            labels={"format": "percent"},
        )
        assert run[0].endswith("%"), run


class TestTrailingZeroRule:
    """Value labels print a trailing zero only when the run's other labels need it and it is a digit of the raw
    number."""

    def test_a_percent_run_of_whole_values_drops_the_place(self) -> None:
        run, ticks = _run_label_texts([0.25, 0.4, 0.62], axis_format="percent")
        assert run == ["25", "40", "62"], (run, ticks)

    def test_ordinary_labels_keep_the_runs_decimals_but_never_pad_past_the_data(
        self,
    ) -> None:
        run, _ = _run_label_texts([0.398, 0.4, 0.401], axis_format="percent")
        assert run == ["39.8", "40", "40.1"], run

    def test_a_run_keeping_its_percent_still_pads_ordinary_labels(self) -> None:
        run, ticks = _run_label_texts(
            [0.398, 0.4, 0.401, 0.0004], axis_format="percent"
        )
        assert "40.0%" in [*run, *ticks], (run, ticks)

    def test_a_label_outside_the_ordinary_group_trims(self) -> None:
        run, _ = _run_label_texts(
            [0.398, 0.4, 0.401, 0.05],
            axis_format="percent",
            labels={"position": "top"},
        )
        assert run == ["39.8", "40", "40.1", "5"], run

    def test_a_bare_si_run_keeps_the_places_its_labels_share(self) -> None:
        run, _ = _run_label_texts([3_980_000, 4_000_000, 4_120_000, 41_200_000])
        assert run[:4] == ["3.98", "4.00", "4.12", "41.2"], run

    def test_a_bare_si_run_of_whole_values_drops_the_place(self) -> None:
        run, _ = _run_label_texts([2_000_000, 4_000_000, 6_000_000])
        assert run == ["2", "4", "6"], run

    @pytest.mark.parametrize(
        ("axis_format", "value", "painted", "padded"),
        [
            ("percent", 0.4, "40%", "40.0%"),
            ("percent", 0.405, "40.5%", "40.50%"),
            ("percent_delta", 0.04, "+4%", "+4.0%"),
        ],
    )
    def test_a_label_outside_a_run_trims_the_house_percent(
        self, axis_format: str, value: float, painted: str, padded: str
    ) -> None:
        run, ticks = _run_label_texts(
            [0.2, 0.3, value],
            axis_format=axis_format,
            labels={"visible": "last"},
        )
        texts = [*run, *ticks]
        assert painted in texts and padded not in texts, texts

    def test_real_digits_are_never_rounded_away(self) -> None:
        run, _ = _run_label_texts(
            [0.601, 0.399],
            axis_format="percent",
            labels={"visible": "last"},
        )
        assert "39.9%" in run, run

    def test_a_redefined_percent_is_left_alone(self) -> None:
        chart = {
            "type": "line",
            "x": "month",
            "y": "revenue",
            "height": 400,
            "style": {
                "axis_y": {"labels": {"format": "percent"}},
                "marks": {"line": {"labels": {"visible": "last"}}},
            },
        }
        rows = [{"month": f"m{i}", "revenue": y} for i, y in enumerate([0.2, 0.3, 0.4])]
        texts = _svg_texts(
            render_chart_svg(
                chart, rows, width=900, style={"formats": {"percent": ".2%"}}
            )
        )
        assert "40.00%" in texts, texts

    def test_an_authored_label_format_keeps_its_zero(self) -> None:
        run, _ = _run_label_texts(
            [0.2, 0.3, 0.4],
            axis_format="percent",
            labels={"visible": "last", "format": "percent"},
        )
        assert "40.0%" in run, run


class TestBarAreaScatterLabelRun:
    """Every family's value labels follow the rule the line chart's do."""

    @pytest.mark.parametrize("orientation", ["vertical", "horizontal"])
    def test_bar_values_join_the_measure_axis(self, orientation: str) -> None:
        run, ticks = _run_label_texts(
            _RUN_BASE,
            mark="bar",
            chart_type="bar",
            style={"orientation": orientation},
        )
        assert "412" in run, run
        assert not any("$" in t for t in run), run
        assert any(t.startswith("$") and t.endswith("K") for t in ticks), ticks

    def test_a_percent_stack_keeps_its_percent(self) -> None:
        # A share is part of its bar, not a reading of the axis.
        rows = [
            {"month": f"m{i}", "share": share, "plan": plan}
            for i, shares in enumerate([(0.12, 0.2), (0.31, 0.4)])
            for plan, share in zip("ab", shares, strict=True)
        ]
        chart = {
            "type": "bar",
            "x": "month",
            "y": "share",
            "color": "plan",
            "height": 400,
            "style": {
                "axis_y": {"labels": {"format": "percent"}},
                "stack": "normalize",
                "marks": {"bar": {"labels": {"visible": True}}},
            },
        }
        texts = _svg_texts(render_chart_svg(chart, rows, width=900))
        assert {"12%", "20%", "31%", "40%"} <= set(texts), texts
        assert not {"12", "20", "31", "40"} & set(texts), texts

    def test_a_percent_axis_bar_prints_bare_percent_digits(self) -> None:
        run, ticks = _run_label_texts(
            [0.12, 0.2, 0.31, 0.4],
            mark="bar",
            chart_type="bar",
            axis_format="percent",
        )
        assert sorted(run) == ["12", "20", "31", "40"], (run, ticks)

    def test_area_line_labels_join_the_axis(self) -> None:
        run, ticks = _run_label_texts(_RUN_BASE, chart_type="area", mark="line")
        assert "412" in run and not any("$" in t for t in run), (run, ticks)

    def test_scatter_labels_join_the_axis(self) -> None:
        run, ticks = _run_label_texts(_RUN_BASE, chart_type="scatter", mark="point")
        assert "412" in run and not any("$" in t for t in run), (run, ticks)

    def test_a_quantitative_x_does_not_vote_in_the_scatter_run(self) -> None:
        # The labels paint y; an x around 10M must not swing the run's magnitude.
        rows = [
            {"x": 10_000_000 + 1_000_000 * i, "revenue": y}
            for i, y in enumerate(_RUN_BASE)
        ]
        chart = {
            "type": "scatter",
            "x": "x",
            "y": "revenue",
            "height": 400,
            "style": {
                "axis_y": {"labels": {"format": "currency_compact"}},
                "marks": {"point": {"labels": {"visible": True}}},
            },
        }
        texts = _svg_texts(render_chart_svg(chart, rows, width=900))
        assert {"412", "398", "422"} <= set(texts), texts
