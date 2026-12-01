"""Tests for the WARN_SERIES_LABEL_TRUNCATED render-warning detector.

Detection rule: fires when the endpoint-label feature capped the rail on a
layout that honors that width, so Vega will ellipsize the recorded names. The
engine raises the warning where it commits the rail, carrying every input the
message needs; the detector reads it, never the spec.

The warning names the authored key the labels came from — `color` for a
series-color chart, `y` for a wide-form area, which has no color key at all.
"""

from __future__ import annotations

from typing import Any

from dbt_charts.core.compile.models.source import (
    DuckDBSourceConfig,
    ResolvedSourceConfig,
)
from dbt_charts.core.diagnostics import (
    WARN_RAIL_VALUE_DROPPED,
    WARN_SERIES_LABEL_TRUNCATED,
    WarningCode,
)
from dbt_charts.core.render.warnings import series_label_truncated as detector
from dbt_charts.core.render.warnings.base import WarningContext

from ..._scripted_env import ScriptedBackend, scripted_env

_EXAMPLES_DB: dict[str, ResolvedSourceConfig] = {
    "examples_db": DuckDBSourceConfig(type="duckdb", path=":memory:")
}
from ...core._board_utils import make_test_resolved_board, make_test_resolved_chart

_LONG = "Enterprise Cloud Data Integration Platform — North America Region West"


_LONG_QUOTED = repr(_LONG)


def _ctx(code: WarningCode | None = None, **params: Any) -> WarningContext:
    """A context holding the one warning the engine raised for `c1`, if any."""
    from dbt_charts.core.compile.models.chart.normalized import LineChart

    chart = LineChart(
        id="c1", type="line", query_name="q", x="month", y="revenue", color="segment"
    )
    rows: list[dict[str, Any]] = [
        {"month": "2024-01-01", "revenue": 10, "segment": _LONG}
    ]
    resolved = make_test_resolved_chart(chart, rows)
    geometry = (
        {} if code is None else {"c1": {code.code: [{"chart_id": "c1", **params}]}}
    )
    return WarningContext(
        board_spec=make_test_resolved_board(charts={resolved.id: resolved}),
        chart_results={resolved.id: rows},
        geometry_warnings=geometry,
    )


def _cut(authored_field: str = "color", **params: Any) -> WarningContext:
    return _ctx(
        WARN_SERIES_LABEL_TRUNCATED,
        authored_field=authored_field,
        count=params.get("count", 1),
        labels_noun=params.get("labels_noun", "label"),
        were=params.get("were", "was"),
        labels=params.get("labels", _LONG_QUOTED),
    )


def test_detector_anchors_on_the_color_key_and_quotes_the_full_value() -> None:
    """A cut color label → one warning on `color`, carrying the untruncated text."""
    warnings = detector.detect(_cut())

    assert len(warnings) == 1
    warning = warnings[0]
    assert warning.code == WARN_SERIES_LABEL_TRUNCATED.code
    assert warning.path == "charts.c1.color"
    # The full value must survive into the message — seeing what was cut is the
    # entire point of the warning.
    assert _LONG in warning.message
    assert warning.fix is not None
    assert "style.key.type: legend" in warning.fix


def test_detector_anchors_on_y_for_wide_form_measures() -> None:
    """A wide-form area has no color key, so the warning points at `y`."""
    warnings = detector.detect(_cut("y"))

    assert len(warnings) == 1
    assert warnings[0].path == "charts.c1.y"
    fix = warnings[0].fix
    assert fix is not None and "Shorten the y values" in fix


def test_detector_words_the_count_and_grammar_the_engine_carries() -> None:
    """Thirty long categories are one warning, worded from the engine's own count."""
    warnings = detector.detect(
        _cut(
            count=30,
            labels_noun="labels",
            were="were",
            labels="'A', 'B', 'C' and 27 more",
        )
    )

    assert len(warnings) == 1
    assert "30 series labels" in warnings[0].message
    assert "and 27 more" in warnings[0].message


def test_detector_names_a_label_whose_value_was_dropped_under_its_own_code() -> None:
    """A dropped value is a different fact from a cut name: its own code."""
    warnings = detector.detect(
        _ctx(
            WARN_RAIL_VALUE_DROPPED,
            authored_field="color",
            count=1,
            labels_noun="label",
            were="was",
            labels=_LONG_QUOTED,
        )
    )

    assert [w.code for w in warnings] == [WARN_RAIL_VALUE_DROPPED.code]
    assert warnings[0].path == "charts.c1.color"
    assert _LONG in warnings[0].message
    assert "without the final value" in warnings[0].message


def test_detector_silent_when_nothing_was_truncated() -> None:
    """No engine warning → no diagnostics."""
    assert detector.detect(_ctx()) == []


# ── end-to-end wiring ────────────────────────────────────────────────────────


def test_render_dashboard_fires_the_warning_for_a_long_color_column(
    tmp_path, local_project
) -> None:
    """render_dashboard wires series_label_truncations into the warning pipeline.

    This is the wiring test: dropping the pass-through in renderer.py or the
    DETECTORS entry in registry.py would leave this failing while every unit
    test above still passes.
    """

    from dbt_charts.core.board import render_dashboard
    from dbt_charts.core.project import InMemoryBoard

    def _render(segment: str) -> set[str]:
        registry = scripted_env(
            ScriptedBackend(
                [
                    {"month": month, "revenue": value, "segment": segment}
                    for month, value in (("2024-01-01", 10), ("2024-02-01", 20))
                ]
            ),
            named_sources=_EXAMPLES_DB,
        )
        project = local_project(tmp_path)
        board = InMemoryBoard(
            """
source: examples_db
queries:
  q: SELECT month, revenue, segment FROM t
charts:
  c:
    query: q
    type: line
    x: month
    y: revenue
    color: segment
    width: 400
rows:
  - c
""",
            path=project.path("charts/_t.yml"),
        )
        result = render_dashboard(
            board=board,
            env=registry,
            format="json",
            project=project,
            result_cache=None,
        )
        return {w.code for w in result.warnings}

    long_name = "Enterprise Cloud Data Integration Platform — North America West"
    assert WARN_SERIES_LABEL_TRUNCATED.code in _render(long_name)
    assert WARN_SERIES_LABEL_TRUNCATED.code not in _render("Retail")
