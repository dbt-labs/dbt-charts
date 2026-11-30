"""The geometry detectors turn the engine's warning params into diagnostics.

The engine measures the band, panel and label-slot widths (Rust tests pin those
numbers); a detector only words what the engine reported and anchors it on the
authored field. The real pipeline, from `render()` to the diagnostic, is covered
by the `*_warning_e2e` tests in `tests/core/render`.
"""

from __future__ import annotations

from typing import Any

from dbt_charts.core.compile.authoring.paths import split_path
from dbt_charts.core.compile.models.chart.authored._layer import AreaLayer, LineLayer
from dbt_charts.core.compile.models.chart.normalized import BarChart
from dbt_charts.core.diagnostics import (
    WARN_ANNOTATION_NOTE_MOVED,
    WARN_ANNOTATION_RULE_LABELS_NUMBERED,
    WARN_BAR_BAND_WIDTH_TOO_NARROW,
    WARN_BAR_GROUPED_SERIES_COINCIDE,
    WARN_DIRECT_OVERLAY_COLLIDES,
    WARN_FACET_PANEL_WIDTH_BELOW_MINIMUM,
    WARN_LAYER_DATA_OUTSIDE_DOMAIN,
    WARN_LAYOUT_MIN_EXCEEDS_HEIGHT,
    WARN_LEGEND_OVERLAY_COVERS_MARKS,
    WARN_OUTLIERS_TORN_UNSUPPORTED,
    WARN_VALUE_LABELS_CROWD_WIDTH,
    WARN_VALUE_LABELS_NO_MARKERS,
    WARN_VALUE_LABELS_THINNED,
    Diagnostic,
)
from dbt_charts.core.diagnostics.registry import WarningCode
from dbt_charts.core.render.warnings import (
    WarningContext,
    annotation_note_moved,
    annotation_rule_labels_numbered,
    bar_band_width_too_narrow,
    bar_grouped_series_coincide,
    direct_overlay_collides,
    facet_panel_width_below_minimum,
    layer_data_outside_domain,
    layout_min_exceeds_height,
    legend_overlay_covers_marks,
    outliers_torn_unsupported,
    value_labels_crowd_width,
    value_labels_no_markers,
    value_labels_thinned,
)
from dbt_charts.core.render.warnings.base import engine_warnings

from ...core._board_utils import make_test_resolved_board, make_test_resolved_chart

_ROWS = [{"cat": "a", "val": 1}, {"cat": "b", "val": 2}]


def _ctx(code: WarningCode, params: dict[str, Any]) -> WarningContext:
    chart = make_test_resolved_chart(
        BarChart(id="c1", type="bar", query_name="q", x="cat", y="val"), _ROWS
    )
    return WarningContext(
        board_spec=make_test_resolved_board(charts={"c1": chart}),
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


def _crowd(**params: Any) -> dict[str, Any]:
    return {"label_width": 31.0, "slot_width": 18.0, "layer": None, **params}


def test_crowded_value_labels_name_the_bar_mark_labels() -> None:
    diagnostic = _only(
        value_labels_crowd_width.detect(_ctx(WARN_VALUE_LABELS_CROWD_WIDTH, _crowd()))
    )
    assert diagnostic.path == "charts.c1.style.marks.bar.labels"
    assert diagnostic.field == "val"
    assert "31px wide but has only 18px of room" in diagnostic.message


def _layered_ctx(*records: dict[str, Any]) -> WarningContext:
    labeled = {"labels": {"visible": True}}
    layers = [
        LineLayer.model_validate(
            {"type": "line", "y": "line_y", "style": {"marks": {"line": labeled}}}
        ),
        AreaLayer.model_validate(
            {"type": "area", "y": "area_y", "style": {"marks": {"line": labeled}}}
        ),
        LineLayer.model_validate(
            {"type": "line", "y": "dot_y", "style": {"marks": {"point": labeled}}}
        ),
    ]
    chart = make_test_resolved_chart(
        BarChart(id="c1", type="bar", query_name="q", x="cat", y="val", layers=layers),
        _ROWS,
    )
    return WarningContext(
        board_spec=make_test_resolved_board(charts={"c1": chart}),
        chart_results={"c1": _ROWS},
        geometry_warnings={
            "c1": {
                WARN_VALUE_LABELS_CROWD_WIDTH.code: [
                    {"chart_id": "c1", **record} for record in records
                ]
            }
        },
    )


def test_a_layers_crowded_labels_name_that_layers_mark_labels() -> None:
    diagnostics = value_labels_crowd_width.detect(
        _layered_ctx(_crowd(layer=0), _crowd(layer=1), _crowd(layer=2))
    )
    assert [(d.path, d.field) for d in diagnostics] == [
        ("charts.c1.layers.0.style.marks.line.labels", "line_y"),
        ("charts.c1.layers.1.style.marks.line.labels", "area_y"),
        ("charts.c1.layers.2.style.marks.point.labels", "dot_y"),
    ]


def test_one_label_set_raised_many_times_is_one_diagnostic_keeping_the_worst() -> None:
    diagnostics = value_labels_crowd_width.detect(
        _layered_ctx(
            _crowd(layer=0, label_width=30.0, slot_width=25.0),
            _crowd(layer=None, label_width=30.0, slot_width=25.0),
            _crowd(layer=0, label_width=30.0, slot_width=10.0),
            _crowd(layer=0, label_width=30.0, slot_width=20.0),
        )
    )
    assert [d.path for d in diagnostics] == [
        "charts.c1.layers.0.style.marks.line.labels",
        "charts.c1.style.marks.bar.labels",
    ]
    assert "30px wide but has only 10px of room" in diagnostics[0].message


def test_a_wide_charts_crowded_labels_name_no_synthetic_measure() -> None:
    rows = [{"cat": "a", "x": 1, "y": 2}, {"cat": "b", "x": 3, "y": 4}]
    chart = make_test_resolved_chart(
        BarChart(id="c1", type="bar", query_name="q", x="cat", y=["x", "y"]), rows
    )
    ctx = WarningContext(
        board_spec=make_test_resolved_board(charts={"c1": chart}),
        chart_results={"c1": rows},
        geometry_warnings={
            "c1": {WARN_VALUE_LABELS_CROWD_WIDTH.code: [{"chart_id": "c1", **_crowd()}]}
        },
    )
    assert _only(value_labels_crowd_width.detect(ctx)).field is None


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


def test_thinned_value_labels_say_how_many_were_dropped() -> None:
    diagnostic = _only(
        value_labels_thinned.detect(
            _ctx(WARN_VALUE_LABELS_THINNED, {"dropped": 12, "total": 40})
        )
    )
    assert diagnostic.path == "charts.c1.style.marks.bar.labels"
    assert "12 of 40 value labels" in diagnostic.message


def test_markerless_value_labels_anchor_on_the_label_style() -> None:
    diagnostic = _only(
        value_labels_no_markers.detect(_ctx(WARN_VALUE_LABELS_NO_MARKERS, {}))
    )
    assert diagnostic.path == "charts.c1.style.marks.bar.labels"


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


def test_a_mark_cut_by_a_shared_pinned_domain_anchors_on_that_domain() -> None:
    params = {
        "layer_col": "trend",
        "data_min": 2.0,
        "data_max": 9.5,
        "lo": 0.0,
        "hi": 8.0,
    }
    diagnostic = _only(
        layer_data_outside_domain.detect(_ctx(WARN_LAYER_DATA_OUTSIDE_DOMAIN, params))
    )
    assert diagnostic.path == "charts.c1.style.axis_y.scale.continuous.domain"
    assert "9.5" in diagnostic.message and "[0.0, 8.0]" in diagnostic.message


def test_a_chart_cut_in_several_groups_warns_once_over_the_whole_range() -> None:
    ctx = _ctx(
        WARN_LAYER_DATA_OUTSIDE_DOMAIN,
        {"layer_col": "trend", "data_min": 3.0, "data_max": 9.5, "lo": 0.0, "hi": 8.0},
    )
    ctx.geometry_warnings["c1"][WARN_LAYER_DATA_OUTSIDE_DOMAIN.code].append(
        {
            "chart_id": "c1",
            "layer_col": "trend",
            "data_min": 1.0,
            "data_max": 8.5,
            "lo": 0.0,
            "hi": 8.0,
        }
    )
    diagnostic = _only(layer_data_outside_domain.detect(ctx))
    assert "from 1.0 to 9.5" in diagnostic.message


def test_colliding_series_names_name_the_series_and_recommend_auto() -> None:
    diagnostic = _only(
        direct_overlay_collides.detect(
            _ctx(WARN_DIRECT_OVERLAY_COLLIDES, {"names": "EMEA, APAC"})
        )
    )
    assert diagnostic.path == "charts.c1.style.key.direct.position"
    assert "EMEA, APAC" in diagnostic.message
    assert diagnostic.fix is not None and "auto" in diagnostic.fix


def _domain_ctx(layers: list[dict[str, Any]], params: dict[str, Any]) -> WarningContext:
    chart = make_test_resolved_chart(
        BarChart.model_validate(
            {
                "id": "c1",
                "type": "bar",
                "query_name": "q",
                "x": "cat",
                "y": "val",
                "layers": layers,
            }
        ),
        _ROWS,
    )
    return WarningContext(
        board_spec=make_test_resolved_board(charts={"c1": chart}),
        chart_results={"c1": _ROWS},
        geometry_warnings={
            "c1": {WARN_LAYER_DATA_OUTSIDE_DOMAIN.code: [{"chart_id": "c1", **params}]}
        },
    )


def _domain_line(domain: list[float], position: str | None) -> dict[str, Any]:
    axis: dict[str, Any] = {"scale": {"domain": domain}}
    if position is not None:
        axis["position"] = position
    return {"type": "line", "y": "trend", "axis_y": axis}


_CUT = {"layer_col": "trend", "data_min": 2.0, "data_max": 9.0, "lo": 0.0, "hi": 8.0}


def test_a_cut_layer_on_its_own_scale_anchors_on_its_own_domain() -> None:
    ctx = _domain_ctx([_domain_line([0, 8], "right")], _CUT)
    diagnostic = _only(layer_data_outside_domain.detect(ctx))
    assert diagnostic.path == "charts.c1.layers.0.axis_y.scale.domain"


def test_a_layer_domain_on_the_shared_scale_is_never_the_anchor() -> None:
    ctx = _domain_ctx([_domain_line([0, 8], None)], _CUT)
    diagnostic = _only(layer_data_outside_domain.detect(ctx))
    assert diagnostic.path == "charts.c1.style.axis_y.scale.continuous.domain"


def test_two_layers_of_one_column_under_two_domains_are_two_findings() -> None:
    ctx = _domain_ctx(
        [_domain_line([0, 8], "right"), _domain_line([0, 9.5], "left")], _CUT
    )
    ctx.geometry_warnings["c1"][WARN_LAYER_DATA_OUTSIDE_DOMAIN.code].append(
        {**_CUT, "chart_id": "c1", "hi": 9.5, "data_max": 12.0}
    )
    paths = [d.path for d in layer_data_outside_domain.detect(ctx)]
    assert paths == [
        "charts.c1.layers.0.axis_y.scale.domain",
        "charts.c1.layers.1.axis_y.scale.domain",
    ]
