"""What the Rust render engine draws for one chart in a one-chart board: cell
values, chart errors, finished warnings and annotations."""

from __future__ import annotations

import datetime
import re
from typing import Any

import pytest
import yaml

from dbt_charts import _engine
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import render
from dbt_charts.core.render.engine_warnings import (
    collect_engine_warnings,
    record_engine_warnings,
)

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env
from .._engine_render import render_chart_result, render_chart_svg
from .._svg_render import render_board_to_svg

_KPI = {"type": "kpi", "query": "q", "value": "revenue"}
_REVENUE = [{"revenue": 128_000}]


def _warnings(
    chart_def: dict[str, Any],
    data: list[dict[str, Any]],
    width: int,
    height: int | None = None,
) -> dict[str, Diagnostic]:
    """The warnings of `chart_def` on a one-chart board `width` wide, by code."""
    board = {
        "width": width,
        "queries": {"q": {"sql": "SELECT * FROM t", "source": "test_source"}},
        "charts": {"c1": chart_def},
        "rows": [
            {"height": f"{height}px", "rows": ["c1"]} if height else "c1",
        ],
    }
    board_text = yaml.safe_dump(board, sort_keys=False)
    run = Run(board_text, env=scripted_env(ScriptedBackend(data)))
    warnings = render(run.ctx, run.ledger, format="svg").warnings
    return {w.code: w for w in warnings if w.chart == "c1"}


def _texts(svg: str) -> list[str]:
    return re.findall(r">([^<>]+)</(?:tspan|text)>", svg)


def test_a_table_prints_an_aware_cell_in_the_board_zone_and_a_naive_one_as_written() -> (
    None
):
    instant = datetime.datetime(2024, 3, 10, 7, 30, tzinfo=datetime.UTC)
    rows = [{"at": instant, "wall": instant.replace(tzinfo=None)}]
    table = {
        "type": "table",
        "style": {
            "columns": {
                "at": {"format": "%H:%M %Z"},
                "wall": {"format": "%H:%M %Z"},
            }
        },
    }
    svg = render_chart_svg(
        table,
        rows,
        width=400,
        board={"regional": {"time_zone": "America/New_York"}},
    )
    texts = _texts(svg)
    assert "03:30 EDT" in texts
    assert "07:30" in [text.strip() for text in texts]


def test_kpi_and_spark_bar_numbers_print_under_the_active_number_locale() -> None:
    rows = [{"revenue": 4_820_000.5, "category": "a", "count": 1_234_567}]
    kpi = {"type": "kpi", "value": "revenue", "label": "Revenue"}
    spark = {"type": "spark_bar", "x": "count", "y": "category"}

    def texts(chart: dict[str, str], number_locale: str | None = None) -> list[str]:
        board = (
            {}
            if number_locale is None
            else {"regional": {"locale": {"number": number_locale}}}
        )
        return _texts(render_chart_svg(chart, rows, width=300, board=board))

    assert texts(kpi)[:2] == ["4.8", "m"]
    assert "1,234,567" in texts(spark)
    assert texts(kpi, "de-DE")[:2] == ["4,8", "Mio."]
    assert "1.234.567" in texts(spark, "de-DE")


_SPARK = {
    "type": "spark_bar",
    "title": "Spark",
    "subtitle": "sub",
    "x": "revenue",
    "y": "category",
}
_SPARK_ROWS = [{"revenue": 5, "category": "a"}, {"revenue": 9, "category": "b"}]


def test_a_spark_bar_link_is_ignored_as_it_always_was() -> None:
    svg = render_chart_svg({**_SPARK, "link": "../other"}, _SPARK_ROWS, width=300)
    assert 'href="../other"' not in svg


def test_spark_bar_labels_print_str_of_the_cell() -> None:
    rows = [
        {"revenue": 5, "category": datetime.datetime(2024, 1, 1, 12, 0, 0)},
        {"revenue": 9, "category": datetime.datetime(2024, 1, 2)},
    ]
    svg = render_chart_svg(
        {**_SPARK, "style": {"label": {"width": 200}}}, rows, width=400
    )
    labels = re.findall(r'fill="#[0-9a-f]+" font-family="[^"]*">([^<]+)</text>', svg)
    assert labels == ["2024-01-01 12:00:00", "2024-01-02 00:00:00"]


def test_kpi_multirow_raises_the_registry_error() -> None:
    result = render_chart_result(_KPI, _REVENUE * 2, width=300)
    (error,) = result.chart_errors
    assert error.code == "ERR-KPI-MULTIROW"
    assert error.fields == {
        "chart_id": "c",
        "row_count": 2,
        "source_path": "charts.c",
    }
    assert "2" in error.message


def test_spark_bar_names_a_missing_value_column() -> None:
    result = render_chart_result(
        {"type": "spark_bar", "x": "revenu", "y": "category"},
        [{"category": "A", "revenue": 100}],
        width=300,
    )
    (error,) = result.chart_errors
    assert error.code == "ERR-CHART-COLUMN-NOT-IN-RESULT"


def test_engine_refusal_fails_the_render_instead_of_falling_back() -> None:
    point_map = {
        "type": "point_map",
        "latitude": "lat",
        "longitude": "lon",
        "color": "kind",
        "projection": "mercator",
    }
    result = render_chart_result(
        point_map, [{"lat": 40.7, "lon": -74.0, "kind": ["a"]}], width=600
    )
    assert result.chart_errors == []
    error = result.board_error
    assert error is not None
    assert error.code == "ERR-ENGINE-REFUSED"
    assert "a point map color value that is a list is not supported" in error.message


def test_kpi_label_truncation_reaches_the_result() -> None:
    label = "A Very Long KPI Label That Cannot Possibly Fit"
    warnings = _warnings({**_KPI, "label": label}, _REVENUE, width=120)
    assert repr(label) in warnings["WARN-KPI-LABEL-TRUNCATED"].message


def test_kpi_inline_fallback_reaches_the_result() -> None:
    chart = {
        **_KPI,
        "label": "Revenue this quarter",
        "style": {"variant": "inline"},
    }
    warnings = _warnings(chart, _REVENUE, width=120)
    assert "'inline'" in warnings["WARN-KPI-INLINE-VARIANT-FALLBACK-TO-STACKED"].message


def test_kpi_align_overflow_reaches_the_result() -> None:
    chart = {**_KPI, "style": {"align": "right"}}
    rows = [{"revenue": 123_456_789_012_345}]
    assert "WARN-KPI-ALIGN-OVERFLOW" in _warnings(chart, rows, width=40)


def test_kpi_support_truncation_reaches_the_result() -> None:
    chart = {
        **_KPI,
        "support": {"value": "revenue", "label": "an explainer far too long to fit"},
    }
    warnings = _warnings(chart, _REVENUE, width=120)
    assert (
        "'an explainer far too long to fit'"
        in warnings["WARN-KPI-SUPPORT-TRUNCATED"].message
    )


def test_spark_label_truncation_reaches_the_result_with_its_count() -> None:
    rows = [
        {"category": "A label long enough to be cut off", "revenue": 100},
        {"category": "Another label long enough to be cut", "revenue": 50},
    ]
    warnings = _warnings(
        {"type": "spark_bar", "query": "q", "x": "revenue", "y": "category"},
        rows,
        width=160,
    )
    assert "2 spark-bar label(s)" in warnings["WARN-SPARK-LABEL-TRUNCATED"].message


# These tables probe the squeeze a slot imposes, which only `fit` applies.
_FIT = {"column_layout": {"overflow": "fit"}}


def test_table_text_truncation_reaches_the_result_naming_each_cut_column() -> None:
    table = {
        "type": "table",
        "query": "q",
        "style": {**_FIT, "max_lines": 1},
    }
    warning = _warnings(table, [_WIDE_ROW], width=200)["WARN-TABLE-TEXT-TRUNCATED"]
    assert all(column in warning.message for column in _WIDE_ROW)
    assert {str(related.path) for related in warning.related} == {
        f"charts.c1.style.columns.{column}" for column in _WIDE_ROW
    }


def test_callout_truncation_reaches_the_result() -> None:
    callout = {"type": "callout", "message": "word " * 200}
    warnings = _warnings(callout, [], width=120, height=40)
    assert "'message'" in warnings["WARN-CALLOUT-TEXT-TRUNCATED"].message


_WIDE_ROW = {f"column_number_{i}": "A fairly long cell value" for i in range(10)}
_SQUEEZE_ROWS = [{"service": f"svc_{i}", "cost": i * 100} for i in range(1, 5)]


def test_table_page_squeeze_reaches_the_result() -> None:
    table = {
        "type": "table",
        "query": "q",
        "style": {"pagination": {"enabled": True, "mode": "pages"}},
    }
    warning = _warnings(table, _SQUEEZE_ROWS, width=600, height=100)[
        "WARN-TABLE-PAGE-SQUEEZED"
    ]
    assert "of the 4 rows a page holds (4 rows total)" in warning.message


def test_table_columns_overflow_reaches_the_result() -> None:
    table = {
        "type": "table",
        "query": "q",
        "style": {
            **_FIT,
            "columns": {"org_id": {"width": 300}, "table_name": {"width": 300}},
        },
    }
    row = {"org_id": "act_2zGAXPCi8w3MckVTMpVT3OSQ3Ni", "table_name": "weekly"}
    warning = _warnings(table, [row], width=400)["WARN-TABLE-COLUMNS-OVERFLOW"]
    assert "overflows its slot" in warning.message


def test_table_overflow_names_the_header_word_that_forced_it() -> None:
    table = {"type": "table", "query": "q", "style": _FIT}
    rows = [
        {
            "Incomprehensibilities": f"Renewal expected next quarter pending sign-off {i}",
            "seats": i,
        }
        for i in range(4)
    ]
    warning = _warnings(table, rows, width=130)["WARN-TABLE-COLUMNS-OVERFLOW"]
    assert (
        "The 'Incomprehensibilities' column cannot go below" in warning.message
        and "the word 'Incomprehensibilities' in its header" in warning.message
    )


def test_table_header_extra_wrap_reaches_the_result() -> None:
    table = {
        "type": "table",
        "query": "q",
        "style": {"columns": {"a_long_header_name": {"width": 70}}},
    }
    warning = _warnings(table, [{"a_long_header_name": "1,234", "b": 2}], width=420)[
        "WARN-TABLE-HEADER-EXTRA-WRAP"
    ]
    assert "'a_long_header_name' column header" in warning.message
    assert "Only 70px were allocated" in warning.message


_MONTHS = [{"month": m, "revenue": i * 10} for i, m in enumerate(["Jan", "Feb"], 1)]


@pytest.mark.parametrize("chart_type", ["bar", "line", "area", "scatter", "heatmap"])
def test_cartesian_chart_title_truncation_reaches_the_result(
    chart_type: str,
) -> None:
    title = "Quarterly Revenue Growth " * 12
    chart = {"type": chart_type, "query": "q", "x": "month", "y": "revenue"}
    if chart_type == "heatmap":
        chart["color"] = "revenue"
    warnings = _warnings({**chart, "title": title}, _MONTHS, width=600, height=320)
    assert "'title'" in warnings["WARN-CHART-TITLE-TRUNCATED"].message


@pytest.mark.parametrize(
    ("currency", "unit"),
    [("latitude", "°"), ("',.4f'", None)],
)
def test_a_table_column_follows_the_board_alias_chain(
    currency: str, unit: str | None
) -> None:
    """`number: currency` on a board that redefines `currency` paints the
    board's `currency` in a default-formatted table column, as a KPI does."""
    svg = render_board_to_svg(
        f"""
title: T
style:
  formats:
    number: currency
    currency: {currency}
queries:
  q:
    columns: [lat]
    values:
      - [37.7749]
charts:
  t:
    query: q
    type: table
rows:
  - t
"""
    )
    assert ">37.7749</tspan>" in svg
    assert (f'"start">{unit}</tspan>' in svg) == (unit is not None)


def test_a_redefined_number_beats_the_integer_default_in_a_table() -> None:
    """An integer column prints the board's redefined `number`, not the
    whole-number type default, so the board's affix survives."""
    svg = render_board_to_svg(
        """
title: T
style:
  formats:
    number: currency
    currency: latitude
queries:
  q:
    columns: [lat]
    values:
      - [37]
charts:
  t:
    query: q
    type: table
rows:
  - t
"""
    )
    assert '"start">\u00b0</tspan>' in svg


def test_a_chain_ending_at_an_engine_name_keeps_that_names_rules() -> None:
    """`currency: compact` keeps `compact`'s below-1 plain digits in a table
    column, as a KPI paints it."""
    svg = render_board_to_svg(
        """
title: T
style:
  formats:
    number: currency
    currency: compact
queries:
  q:
    columns: [rate]
    values:
      - [0.0042]
charts:
  t:
    query: q
    type: table
rows:
  - t
"""
    )
    assert ">0.0042</tspan>" in svg


_MONTHLY = [
    {"month": f"2024-{m:02d}-01", "revenue": float(v)}
    for m, v in enumerate([10, 12, 11, 15, 14, 18, 17, 21], start=1)
]


@pytest.mark.parametrize("family", ["line", "area"])
def test_a_resolved_annotation_draws_in_the_engine(family: str) -> None:
    chart_def = {
        "type": family,
        "x": "month",
        "y": "revenue",
        "annotations": [
            {"type": "band", "x": {"from": "2024-03-01", "to": "2024-05-01"}},
            {"type": "rule", "y": "avg()", "text": "Average"},
            *(
                [{"type": "trend", "fit": "linear()", "interval": "confidence(95)"}]
                if family == "line"
                else []
            ),
        ],
    }
    svg = render_chart_svg(chart_def, _MONTHLY, width=480)
    background = svg.index("annotations-background")
    foreground = svg.index("annotations-foreground")
    # The data stroke is the last line mark; a halo under it paints before the band.
    assert background < svg.rindex('class="mark-line role-mark') < foreground
    assert ">Average</text>" in svg


_POINTS = [
    {"spend": float(s), "signups": float(v)}
    for s, v in zip(range(10, 70, 10), [12, 18, 33, 38, 52, 57], strict=True)
]


@pytest.mark.parametrize("multiples", [None, {"columns": "region"}])
def test_a_resolved_scatter_annotation_draws_in_the_engine(
    multiples: dict[str, str] | None,
) -> None:
    rows = [{**p, "region": g} for g in ("EMEA", "APAC") for p in _POINTS]
    chart_def: dict[str, Any] = {
        "type": "scatter",
        "x": "spend",
        "y": "signups",
        "annotations": [
            {"type": "band", "x": {"from": 20, "to": 40}},
            {"type": "rule", "y": "avg()", "text": "Average"},
            {"type": "rule", "x": 75, "text": "Budget"},
            {"type": "trend", "fit": "linear()", "interval": "confidence(95)"},
        ],
    }
    if multiples is not None:
        chart_def["multiples"] = multiples
        # A zero-anchored panel bakes no lower y bound, which small multiples need.
        chart_def["style"] = {"axis_y": {"scale": {"continuous": {"zero": False}}}}
    svg = render_chart_svg(chart_def, rows, width=480)
    panels = 1 if multiples is None else 2
    assert svg.count("annotations-background") == panels
    assert svg.count("annotations-foreground") == panels
    assert svg.count(">Average</text>") == panels
    assert svg.count(">Budget</text>") == panels


@pytest.mark.parametrize(
    ("chart", "rule_y"),
    [
        ({"style": {"axis_y": {"scale": {"continuous": {"type": "log"}}}}}, 200),
        (
            {
                "multiples": {"columns": "region", "scale": "independent"},
                "style": {"axis_y": {"scale": {"continuous": {"zero": False}}}},
            },
            1000,
        ),
    ],
    ids=["log-y", "independent-panels"],
)
def test_a_scatter_y_annotation_past_the_data_widens_an_engine_computed_domain(
    chart: dict[str, Any], rule_y: int
) -> None:
    rows = [{**p, "region": g} for g in ("EMEA", "APAC") for p in _POINTS]
    chart_def: dict[str, Any] = {
        "type": "scatter",
        "x": "spend",
        "y": "signups",
        "annotations": [{"type": "rule", "y": rule_y}],
        **chart,
    }
    svg = render_chart_svg(chart_def, rows, width=480)
    assert 'aria-roledescription="annotation"' in svg


@pytest.mark.parametrize(
    "continuous",
    [
        {"type": "sqrt"},
        {"type": "pow", "pow": {"exponent": 2}},
        {"type": "symlog"},
    ],
    ids=["sqrt", "pow", "symlog"],
)
def test_a_scatter_on_bent_axes_draws_annotations(continuous: dict[str, Any]) -> None:
    scale = {"scale": {"continuous": continuous}}
    chart_def: dict[str, Any] = {
        "type": "scatter",
        "x": "spend",
        "y": "signups",
        "style": {"axis_x": scale, "axis_y": scale},
        "annotations": [
            {"type": "band", "x": {"from": 20, "to": 40}},
            {"type": "rule", "y": 80, "text": "Target"},
            {"type": "trend", "fit": "linear()", "interval": "confidence(95)"},
        ],
    }
    svg = render_chart_svg(chart_def, _POINTS, width=480)
    assert ">Target</text>" in svg


@pytest.mark.parametrize("multiples", [None, {"columns": "region"}])
@pytest.mark.parametrize(
    ("x", "y", "annotations"),
    [
        (
            "spend",
            "team",
            [
                {"type": "band", "y": "B", "text": "Focus"},
                {"type": "rule", "x": "avg()", "text": "Average"},
            ],
        ),
        (
            "team",
            "signups",
            [
                {"type": "band", "x": "B", "text": "Focus"},
                {"type": "rule", "y": "avg()", "text": "Average"},
            ],
        ),
    ],
    ids=["category-y", "category-x"],
)
def test_a_dot_plot_draws_category_annotations(
    x: str,
    y: str,
    annotations: list[dict[str, Any]],
    multiples: dict[str, str] | None,
) -> None:
    rows = [
        {**p, "team": t, "region": g}
        for g in ("EMEA", "APAC")
        for p, t in zip(_POINTS, "AABBCC", strict=True)
    ]
    chart_def: dict[str, Any] = {
        "type": "scatter",
        "x": x,
        "y": y,
        "annotations": annotations,
    }
    if multiples is not None:
        chart_def["multiples"] = multiples
        measure_axis = "axis_x" if y == "team" else "axis_y"
        chart_def["style"] = {measure_axis: {"scale": {"continuous": {"zero": False}}}}
    svg = render_chart_svg(chart_def, rows, width=480)
    panels = 1 if multiples is None else 2
    assert svg.count(">Focus</text>") == panels
    assert svg.count(">Average</text>") == panels


def test_a_shared_log_y_scale_stays_shared_when_one_panel_has_a_trend() -> None:
    rows = [
        {"spend": float(x), "signups": float(y), "region": g}
        for g, ys in (
            ("EMEA", [20, 25, 30, 35, 40, 45]),
            ("APAC", [900, 925, 940, 965, 980, 999]),
        )
        for x, y in zip(range(10, 70, 10), ys, strict=True)
    ]
    chart_def: dict[str, Any] = {
        "type": "scatter",
        "x": "spend",
        "y": "signups",
        "multiples": {"columns": "region"},
        "style": {"axis_y": {"scale": {"continuous": {"type": "log"}}}},
        "annotations": [
            {"type": "trend", "fit": "linear()", "interval": "confidence(95)"}
        ],
    }
    svg = render_chart_svg(chart_def, rows, width=480)
    labels = re.findall(r'text-anchor="end"[^>]*>([^<]+)</text>', svg)
    ladder = labels[: labels.index(labels[0], 1)]
    assert labels[len(ladder) : 2 * len(ladder)] == ladder


def test_a_scatter_on_a_date_x_draws_date_annotations() -> None:
    rows = [{**r, "signups": r["revenue"] * 3} for r in _MONTHLY]
    chart_def = {
        "type": "scatter",
        "x": "month",
        "y": "signups",
        "annotations": [
            {"type": "band", "x": {"from": "2024-03-01", "to": "2024-05-01"}},
            {"type": "rule", "x": "2024-06-01", "text": "Launch"},
        ],
    }
    svg = render_chart_svg(chart_def, rows, width=480)
    assert svg.index("annotations-background") < svg.index("annotations-foreground")
    assert ">Launch</text>" in svg


_REGIONS: list[dict[str, Any]] = [
    {"region": r, "revenue": float(v)}
    for r, v in (("East", 10), ("West", 14), ("North", 8))
]

_SIZES: list[dict[str, Any]] = [
    {"size": float(s), "revenue": float(v)}
    for s, v in ((10, 5), (20, 9), (30, 7), (40, 12), (50, 8))
]


@pytest.mark.parametrize(
    ("rows", "x", "style", "annotations"),
    [
        (
            _MONTHLY,
            "month",
            {},
            [{"type": "band", "x": {"from": "2024-06-01", "to": "2024-07-01"}}],
        ),
        (
            _REGIONS,
            "region",
            {"orientation": "horizontal"},
            [{"type": "band", "x": "West"}],
        ),
        (_SIZES, "size", {}, [{"type": "band", "x": {"from": 15, "to": 35}}]),
    ],
    ids=["date", "horizontal", "numeric"],
)
def test_a_resolved_annotation_draws_on_a_bar(
    rows: list[dict[str, Any]],
    x: str,
    style: dict[str, Any],
    annotations: list[dict[str, Any]],
) -> None:
    chart_def = {
        "type": "bar",
        "x": x,
        "y": "revenue",
        "style": style,
        "annotations": [*annotations, {"type": "rule", "y": 12, "text": "Quota"}],
    }
    svg = render_chart_svg(chart_def, rows, width=480)
    assert svg.index("annotations-background") < svg.index("annotations-foreground")
    assert ">Quota</text>" in svg


def test_a_chart_the_engine_failed_has_no_warnings_relayed() -> None:
    def finished(code: str, chart: str) -> _engine.FinishedDiagnostic:
        return {
            "code": code,
            "params": {},
            "chart": chart,
            "path": f"charts.{chart}",
            "related": [],
            "field": None,
            "message": "m",
            "fix": "f",
        }

    with collect_engine_warnings() as sink:
        record_engine_warnings(
            [
                finished("WARN-REDUNDANT-ENCODING", "c1"),
                finished("WARN-REDUNDANT-ENCODING", "c2"),
                finished("ERR-INTERNAL", "c1"),
            ],
            {"c2"},
        )
    assert sink.found is not None
    assert [(w.code, w.chart) for w in sink.found] == [
        ("WARN-REDUNDANT-ENCODING", "c1")
    ]
