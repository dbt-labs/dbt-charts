"""A chart that Python's resolve rejects is rejected with the same error where the engine draws the
board: each board below renders in AUTO (the engine) and LEGACY (the current renderer), and the two
report the same chart errors."""

from __future__ import annotations

import re
from collections.abc import Iterator

import pytest

from dbt_charts.core.compile import compile
from dbt_charts.core.render import engine_router, render

from ..._run import Run
from .test_area_unstacked_reads_as_stacked_warning_e2e import (
    ScriptedBackend,
    scripted_env,
)

_ROWS = [
    {
        "category": "a",
        "g": "s",
        "value": 10.0,
        "other": 3.0,
        "neg": -1.0,
        "text": "p",
        "when": "2025-01-01",
    },
    {
        "category": "b",
        "g": "t",
        "value": 20.0,
        "other": None,
        "neg": -2.0,
        "text": "q",
        "when": "2025-02-01",
    },
    {
        "category": "c",
        "g": "s",
        "value": 15.0,
        "other": 5.0,
        "neg": -3.0,
        "text": "r",
        "when": "2025-03-01",
    },
]


def _board(chart: str, extra: str = "") -> str:
    body = "".join(f"    {line}\n" for line in chart.strip().splitlines())
    return (
        "queries:\n  q:\n    sql: SELECT * FROM t\n    source: test_source\n"
        f"charts:\n  c:\n    query: q\n{body}rows:\n  - c\n{extra}width: 400\n"
    )


def _errors(yaml: str, mode: engine_router.EngineMode) -> list[str]:
    engine_router.set_engine_mode(mode)
    result = compile(yaml)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(_ROWS)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    return [e.code for e in rendered.chart_errors]


@pytest.fixture(autouse=True)
def _auto_mode() -> Iterator[None]:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


_BOARD_STYLE = {
    "pie-slice-affix-brace": (
        "style:\n  formats:\n    x:\n      spec: ',.0f'\n      prefix: '{'\n"
        "  charts:\n    tooltip:\n      format: x\n"
    )
}

_BOARDS = {
    "ticks-step-on-the-measure-axis": (
        "type: bar\nx: category\ny: value\nstyle:\n  axis_y:\n    ticks:\n      step: 5",
        "ERR-TICKS-INTERVAL-MEASURE-AXIS",
    ),
    "bar-y-start-null": (
        "type: bar\nx: category\ny: value\ny_start: other",
        "ERR-BAR-Y-START-NULL",
    ),
    "bar-y-text": ("type: bar\nx: category\ny: text", "ERR-BAR-Y-NOT-NUMERIC"),
    "pie-negative-theta": (
        "type: pie\ntheta: neg\ncolor: category",
        "ERR-PIE-NEGATIVE-THETA",
    ),
    "bar-y-start-kind": (
        "type: bar\nx: category\ny: value\ny_start: when",
        "ERR-BAR-Y-START-KIND",
    ),
    "currency-format-on-a-nominal-axis": (
        "type: bar\nx: category\ny: value\nstyle:\n  axis_x:\n    labels:\n      format: currency",
        "ERR-LABEL-FORMAT-AXIS-MISMATCH",
    ),
    "mirror-on-independent-multiples": (
        "type: bar\nx: category\ny: value\nmultiples:\n  rows: g\n  scale: independent\nstyle:\n  axis_y:\n    mirror: true",
        "ERR-MULTIPLES-INDEPENDENT-SCALE-MIRROR",
    ),
    "log-size-scale-on-a-non-positive-size": (
        "type: scatter\nx: value\ny: other\nsize: neg\nstyle:\n  size:\n    type: log\n    range:\n      - 9\n      - 400",
        "ERR-LOG-SIZE-SCALE-REQUIRES-POSITIVE-DATA",
    ),
    "scatter-annotation-on-a-log-axis-needs-positive-values": (
        "type: scatter\nx: value\ny: value\nstyle:\n  axis_y:\n    scale:\n      continuous:\n        type: log\nannotations:\n  - type: rule\n    y: -1\n    text: Goal",
        "ERR-ANNOTATION-INVALID",
    ),
    "annotation-on-a-bar-over-a-date-span": (
        "type: bar\nx: category\ny: when\ny_start: when\nannotations:\n  - type: rule\n    y: 5\n    text: Goal",
        "ERR-ANNOTATION-INVALID",
    ),
    "layer-mixed-axes-on-a-date-measure": (
        "type: bar\nx: category\ny: when\ny_start: when\nlayers:\n  - type: line\n    query: q\n    x: category\n    y: value\n  - type: line\n    query: q\n    x: category\n    y: other\n    axis_y:\n      position: right",
        "ERR-LAYER-MIXED-AXES-ON-DATE-MEASURE",
    ),
    "pie-slice-affix-brace": (
        "type: pie\ntheta: value\ncolor: category",
        "ERR-PIE-SLICE-AFFIX-BRACE",
    ),
    "pie-conditional-unknown-column": (
        "type: pie\ntheta: value\ncolor: category\nstyle:\n  conditional:\n    nope:\n      - eq: 1\n        marks:\n          slice:\n            color: '#1f4e99'",
        "ERR-INTERNAL",
    ),
    "bar-conditional-unknown-column": (
        "type: bar\nx: category\ny: value\nstyle:\n  conditional:\n    nope:\n      - eq: 1\n        marks:\n          bar:\n            color: '#1f4e99'",
        "ERR-INTERNAL",
    ),
    "kpi-conditional-unknown-column": (
        "type: kpi\nvalue: value\nstyle:\n  conditional:\n    nope:\n      - eq: 1\n        background: '#1f4e99'",
        "ERR-INTERNAL",
    ),
    "scatter-tooltip-beside-a-date-y": (
        "type: scatter\nx: value\ny: when\ntooltip:\n  - other",
        "ERR-INTERNAL",
    ),
    "tooltip-label-holding-a-colon": (
        "type: bar\nx: category\ny: value\ntooltip:\n  - column: other\n    label: 'a:b'",
        "ERR-INTERNAL",
    ),
    "tooltip-format-on-a-text-column": (
        "type: bar\nx: category\ny: value\ntooltip:\n  - column: text\n    format: ',.0f'",
        "ERR-INTERNAL",
    ),
    "axis-tick-values-text": (
        "type: bar\nx: category\ny: value\nstyle:\n  axis_y:\n    scale:\n      values:\n        - abc",
        "ERR-INTERNAL",
    ),
    "axis-tick-values-null": (
        "type: bar\nx: category\ny: value\nstyle:\n  axis_y:\n    scale:\n      values:\n        - 1\n        - null",
        "ERR-INTERNAL",
    ),
    "axis-tick-values-list": (
        "type: bar\nx: category\ny: value\nstyle:\n  axis_y:\n    scale:\n      values:\n        - [1]",
        "ERR-INTERNAL",
    ),
    "table-scale-palette-without-a-table-surface": (
        "type: table\nstyle:\n  columns:\n    value:\n      scale:\n        background:\n          palette: category-6-tonal-blue",
        "ERR-INTERNAL",
    ),
    "pie-conditional-aggregate-of-a-text-column": (
        "type: pie\ntheta: value\ncolor: category\nstyle:\n  conditional:\n    text:\n      - gt: avg()\n        marks:\n          slice:\n            color: '#1f4e99'",
        "ERR-INTERNAL",
    ),
    "pie-conditional-two-columns-one-property": (
        "type: pie\ntheta: value\ncolor: category\nstyle:\n  conditional:\n    category:\n      - eq: a\n        marks:\n          slice:\n            color: '#1f4e99'\n    value:\n      - gt: 1\n        marks:\n          slice:\n            color: '#c62828'",
        "ERR-INTERNAL",
    ),
}


@pytest.mark.parametrize("name", sorted(_BOARDS))
def test_the_engine_route_reports_the_chart_error_the_current_renderer_does(
    name: str,
) -> None:
    chart, code = _BOARDS[name]
    extra = _BOARD_STYLE.get(name, "")
    yaml = _board(chart, extra)
    legacy = _errors(yaml, engine_router.EngineMode.LEGACY)
    assert legacy == [code], name
    assert _errors(yaml, engine_router.EngineMode.AUTO) == legacy, name


_HEATMAP_TEXT_RULE = (
    "type: heatmap\nx: category\ny: g\ncolor: value\nstyle:\n  conditional:\n    value:\n"
    "      - gte: 9\n        marks:\n          text:\n            font:\n"
    "              color: '#c62828'"
)


def _cell_fills(yaml: str, mode: engine_router.EngineMode) -> list[str]:
    engine_router.set_engine_mode(mode)
    result = compile(yaml)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(_ROWS)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    assert rendered.chart_errors == [] and isinstance(rendered.output, str)
    return sorted(
        re.findall(
            r'<rect[^>]* fill="([^"]*)"[^>]* data-dct-role="rect"', rendered.output
        )
    )


def test_a_heatmap_text_rule_draws_the_cells_the_current_renderer_does() -> None:
    """A rule on the cell labels' ink resolves, and with no label shown it paints the plain cells."""
    yaml = _board(_HEATMAP_TEXT_RULE)
    legacy = _cell_fills(yaml, engine_router.EngineMode.LEGACY)
    assert legacy
    assert _cell_fills(yaml, engine_router.EngineMode.AUTO) == legacy
