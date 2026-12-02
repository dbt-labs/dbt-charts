"""The geometry detectors turn the engine's warning params into diagnostics.

The engine measures the band, panel and label-slot widths (Rust tests pin those
numbers); a detector only words what the engine reported and anchors it on the
authored field. The real pipeline, from `render()` to the diagnostic, is covered
by the `*_warning_e2e` tests in `tests/core/render`.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

import pytest

from dbt_charts.core.compile.authoring.paths import split_path
from dbt_charts.core.compile.models.chart.normalized import BarChart
from dbt_charts.core.diagnostics import (
    WARN_ANNOTATION_NOTE_MOVED,
    WARN_ANNOTATION_RULE_LABELS_NUMBERED,
    WARN_BAR_BAND_WIDTH_TOO_NARROW,
    WARN_BAR_GROUPED_SERIES_COINCIDE,
    WARN_DIRECT_OVERLAY_COLLIDES,
    WARN_FACET_PANEL_WIDTH_BELOW_MINIMUM,
    WARN_LAYOUT_MIN_EXCEEDS_HEIGHT,
    WARN_LEGEND_OVERLAY_COVERS_MARKS,
    WARN_OUTLIERS_TORN_UNSUPPORTED,
    WARN_VALUE_LABELS_CROWD_WIDTH,
    Diagnostic,
)
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.registry import WarningCode
from dbt_charts.core.render.warnings import (
    WarningContext,
    annotation_note_moved,
    annotation_rule_labels_numbered,
    bar_band_width_too_narrow,
    bar_grouped_series_coincide,
    direct_overlay_collides,
    facet_panel_width_below_minimum,
    layout_min_exceeds_height,
    legend_overlay_covers_marks,
    outliers_torn_unsupported,
    value_labels_crowd_width,
)
from dbt_charts.core.render.warnings.base import (
    engine_warnings,
    relay_bound,
    relay_geometry,
)
from dbt_charts.core.render.warnings.chart_facts import ChartFacts

from ...core._board_utils import make_test_resolved_board, make_test_resolved_chart

_ROWS = [{"cat": "a", "val": 1}, {"cat": "b", "val": 2}]


def _ctx(code: WarningCode, params: dict[str, Any]) -> WarningContext:
    authored = BarChart(id="c1", type="bar", query_name="q", x="cat", y="val")
    chart = make_test_resolved_chart(authored, _ROWS)
    return WarningContext(
        board_spec=make_test_resolved_board(charts={"c1": chart}),
        charts={
            "c1": ChartFacts(
                id="c1",
                chart_type="bar",
                chart=authored,
            )
        },
        chart_results={"c1": _ROWS},
        geometry_warnings={"c1": {code.code: [{"chart_id": "c1", **params}]}},
    )


def _only(diagnostics: list[Diagnostic]) -> Diagnostic:
    assert len(diagnostics) == 1
    return diagnostics[0]


def test_engine_warnings_yield_every_record_for_a_code() -> None:
    ctx = _ctx(
        WARN_VALUE_LABELS_CROWD_WIDTH,
        {"label_width": 31.0, "slot_width": 18.0, "layer": None},
    )
    assert ctx.geometry_warnings is not None
    ctx.geometry_warnings["c1"][WARN_VALUE_LABELS_CROWD_WIDTH.code].append(
        {"chart_id": "c1", "label_width": 40.0, "slot_width": 18.0, "layer": None}
    )
    found = list(engine_warnings(ctx, WARN_VALUE_LABELS_CROWD_WIDTH))
    assert [(cid, p["label_width"]) for cid, p in found] == [("c1", 31.0), ("c1", 40.0)]
    assert list(engine_warnings(ctx, WARN_BAR_BAND_WIDTH_TOO_NARROW)) == []


def test_a_chart_the_engine_raised_nothing_for_has_no_diagnostic() -> None:
    ctx = WarningContext(
        board_spec=make_test_resolved_board(), chart_results={}, geometry_warnings={}
    )
    for detector in (
        annotation_note_moved,
        annotation_rule_labels_numbered,
        bar_band_width_too_narrow,
        bar_grouped_series_coincide,
        direct_overlay_collides,
        facet_panel_width_below_minimum,
        layout_min_exceeds_height,
        value_labels_crowd_width,
    ):
        assert detector.detect(ctx) == []


def test_band_too_narrow_words_the_categorical_message_and_anchors_on_x() -> None:
    params = {
        "bar_width": 2.5,
        "distinct": 240,
        "min_band_width": 4.0,
        "render_width": 600.0,
        "series": 1,
        "wording": "has 240 bands x 1 series across 600px (~2.50px per bar); 4px is the threshold this configuration crosses.",
    }
    diagnostic = _only(
        bar_band_width_too_narrow.detect(_ctx(WARN_BAR_BAND_WIDTH_TOO_NARROW, params))
    )
    assert diagnostic.code == WARN_BAR_BAND_WIDTH_TOO_NARROW.code
    assert diagnostic.path == "charts.c1.x"
    assert diagnostic.field == "cat"
    assert "240 bands x 1 series" in diagnostic.message


def test_band_too_narrow_over_a_numeric_x_words_the_overlap_message() -> None:
    params = {
        "bar_width": 9.0,
        "distinct": 12,
        "min_band_width": 6.5,
        "render_width": 600.0,
        "series": 1,
        "continuous": True,
        "wording": "draws 12 bars ~9.00px wide across 600px, but the closest two x values are only ~6.50px apart \u2014 bars will overlap their neighbors.",
    }
    diagnostic = _only(
        bar_band_width_too_narrow.detect(_ctx(WARN_BAR_BAND_WIDTH_TOO_NARROW, params))
    )
    assert "bars will overlap their neighbors" in diagnostic.message
    assert "~6.50px apart" in diagnostic.message


def test_grouped_series_that_coincide_name_the_x_field() -> None:
    diagnostic = _only(
        bar_grouped_series_coincide.detect(
            _ctx(WARN_BAR_GROUPED_SERIES_COINCIDE, {"field": "cat"})
        )
    )
    assert diagnostic.path == "charts.c1.x"
    assert diagnostic.field == "cat"


def test_facet_panels_under_the_floor_anchor_on_multiples() -> None:
    params = {"min_panel_px": 120.0, "panel_cols": 12, "panel_width": 40.0}
    diagnostic = _only(
        facet_panel_width_below_minimum.detect(
            _ctx(WARN_FACET_PANEL_WIDTH_BELOW_MINIMUM, params)
        )
    )
    assert diagnostic.path == "charts.c1.multiples"
    assert "12 column panel(s) at 40px" in diagnostic.message


def test_a_category_floor_above_the_authored_height_prints_both() -> None:
    params = {"authored_height": 120.0, "min_height": 900.0, "n_categories": 40}
    diagnostic = _only(
        layout_min_exceeds_height.detect(_ctx(WARN_LAYOUT_MIN_EXCEEDS_HEIGHT, params))
    )
    assert "40 category bands" in diagnostic.message
    assert "900px" in diagnostic.message
    assert "120px" in diagnostic.message


def test_a_moved_note_anchors_on_its_annotation() -> None:
    diagnostic = _only(
        annotation_note_moved.detect(_ctx(WARN_ANNOTATION_NOTE_MOVED, {"index": 2}))
    )
    assert diagnostic.path == "charts.c1.annotations.2"
    assert split_path(diagnostic.path) == ["charts", "c1", "annotations", "2"]
    assert "annotation 2" in diagnostic.message


def test_numbered_rule_labels_anchor_on_the_chart_annotations() -> None:
    diagnostic = _only(
        annotation_rule_labels_numbered.detect(
            _ctx(WARN_ANNOTATION_RULE_LABELS_NUMBERED, {})
        )
    )
    assert diagnostic.path == "charts.c1.annotations"
    assert "circled number" in diagnostic.message


def test_an_overlay_legend_over_marks_anchors_on_the_legend_position() -> None:
    diagnostic = _only(
        legend_overlay_covers_marks.detect(_ctx(WARN_LEGEND_OVERLAY_COVERS_MARKS, {}))
    )
    assert diagnostic.path == "charts.c1.style.key.legend.position"


def test_outliers_torn_unsupported_names_the_cap_variant() -> None:
    diagnostic = _only(
        outliers_torn_unsupported.detect(_ctx(WARN_OUTLIERS_TORN_UNSUPPORTED, {}))
    )
    assert diagnostic.code == WARN_OUTLIERS_TORN_UNSUPPORTED.code
    assert diagnostic.fix is not None and "torn_with_cap" in diagnostic.fix


def test_colliding_series_names_name_the_series_and_recommend_auto() -> None:
    diagnostic = _only(
        direct_overlay_collides.detect(
            _ctx(WARN_DIRECT_OVERLAY_COLLIDES, {"names": "EMEA, APAC"})
        )
    )
    assert diagnostic.path == "charts.c1.style.key.direct.position"
    assert "EMEA, APAC" in diagnostic.message
    assert diagnostic.fix is not None and "auto" in diagnostic.fix


def _bare_ctx() -> WarningContext:
    return WarningContext.model_construct(
        board_spec=make_test_resolved_board(), chart_results={}
    )


_CODE = WARN_VALUE_LABELS_CROWD_WIDTH


def _engine_warnings_of(ctx: WarningContext) -> object:
    return list(engine_warnings(ctx, _CODE))


def _relay_geometry_of(ctx: WarningContext) -> object:
    return relay_geometry(ctx, _CODE)


def _relay_bound_of(ctx: WarningContext) -> object:
    return relay_bound(ctx, _CODE)


@pytest.mark.parametrize(
    ("relay", "missing"),
    [
        (_engine_warnings_of, "geometry_warnings"),
        (_relay_geometry_of, "geometry_warnings"),
        (_relay_bound_of, "bound_diagnostics"),
        (value_labels_crowd_width.detect, "geometry_warnings"),
    ],
)
def test_a_relay_over_a_context_built_without_its_input_raises(
    relay: Callable[[WarningContext], object], missing: str
) -> None:
    """A context never given the engine's diagnostics is not a render where the engine raised none."""
    with pytest.raises(DbtChartsError) as raised:
        relay(_bare_ctx())
    assert missing in str(raised.value)
    assert _CODE.code in str(raised.value)
