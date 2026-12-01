"""The engine router: a board draws in the whole-board engine, and falls back to the
current renderer only when the engine refuses it (`ERR-ENGINE-REFUSED`)."""

from __future__ import annotations

import logging
import re
import xml.etree.ElementTree as ET
from datetime import UTC, date, datetime
from decimal import Decimal
from pathlib import Path
from types import SimpleNamespace
from typing import Any, Literal

import pytest

from dbt_charts import _engine
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.column_types import ColumnType
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.diagnostics import ERR_INTERNAL
from dbt_charts.core.diagnostics.codes_execute import ERR_CONNECTION_NOT_PASSING
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.execute.link_schema import UnplannedLinkSchemaError
from dbt_charts.core.render import engine_router, render
from dbt_charts.core.render.chart import automatic_link
from dbt_charts.core.render.errors import RenderError
from dbt_charts.core.render.font_selection import (
    DECLARES_ITALIC,
    _declared_family as declared_family,
    board_font_face_css,
)

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env, typed_rows
from ..._svg_normalize import normalize_same_run_svg


def _clock() -> datetime:
    return datetime(2026, 11, 6, tzinfo=UTC)


_YAML = """
title: Router
queries:
  totals:
    columns: [revenue]
    values:
      - [4820]
charts:
  revenue:
    query: totals
    type: kpi
    value: revenue
rows:
  - revenue
"""


@pytest.fixture(autouse=True)
def auto_mode() -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


ENGINE_SVG = '<svg data-from="engine" xmlns="http://www.w3.org/2000/svg"/>'


def diagnostic_error(code: str, **params: object) -> _engine.RenderDiagnosticError:
    error = _engine.RenderDiagnosticError(f"{code}: {params}")
    error.code = code
    error.params = params
    error.cause_params = None
    return error


def draw(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    outcome: Exception | None,
    diagnostics: list[dict[str, Any]] | None = None,
    yaml: str = _YAML,
    boxes: dict[str, dict[str, float]] | None = None,
) -> tuple[Any, list[object]]:
    """Render the board with the engine stubbed to return its svg, or raise `outcome`."""
    calls: list[object] = []

    def render_board(*args: object, **options: object) -> SimpleNamespace:
        calls.append(args)
        if outcome is not None:
            raise outcome
        return SimpleNamespace(
            svg=ENGINE_SVG,
            diagnostics=diagnostics or [],
            boxes=boxes or {"revenue": {"width": 300.0}},
            charts={},
            chart_facts={},
            text_lines={},
            width=1,
            height=1,
        )

    monkeypatch.setattr(engine_router._engine, "render_board", render_board)
    result = compile_board(yaml)
    assert result.success and result.board is not None, result.errors
    run = Run(
        result.board,
        build_exec_env(FilesystemProject(tmp_path)),
        clock=_clock,
    )
    return render(result.board, run.ctx, run.ledger, format="svg"), calls


def test_a_board_the_engine_draws_uses_the_engine_output(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    rendered, calls = draw(tmp_path, monkeypatch, None)
    assert len(calls) == 1
    assert 'data-from="engine"' in rendered.output


def test_a_refused_board_falls_back_and_logs_the_refusal(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    caplog: pytest.LogCaptureFixture,
) -> None:
    refusal = diagnostic_error(
        "ERR-ENGINE-REFUSED", chart_id="revenue", message="no such mark"
    )
    before = engine_router.routing_counts()["fallback"]
    with caplog.at_level(logging.WARNING, logger=engine_router.__name__):
        rendered, _ = draw(tmp_path, monkeypatch, refusal)
    assert 'data-from="engine"' not in rendered.output
    assert 'data-chart-id="revenue"' in rendered.output
    (record,) = caplog.records
    assert "ERR-ENGINE-REFUSED" in record.getMessage()
    assert "revenue" in record.getMessage()
    assert "no such mark" in record.getMessage()
    assert engine_router.routing_counts()["fallback"] == before + 1


@pytest.fixture
def routes_heard(monkeypatch: pytest.MonkeyPatch) -> list[tuple[str, str]]:
    """Every (route, code) the router reports, with the observer restored after."""
    monkeypatch.setattr(engine_router, "_observer", engine_router._observer)
    heard: list[tuple[str, str]] = []
    engine_router.set_route_observer(lambda route, code: heard.append((route, code)))
    return heard


def test_the_route_observer_hears_each_outcome_with_its_code(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    routes_heard: list[tuple[str, str]],
) -> None:
    draw(tmp_path, monkeypatch, None)
    draw(
        tmp_path,
        monkeypatch,
        diagnostic_error("ERR-ENGINE-REFUSED", chart_id="revenue", message="no mark"),
    )
    draw(
        tmp_path,
        monkeypatch,
        diagnostic_error("ERR-NO-LAYOUT", chart_id="revenue", charts="x"),
    )
    assert routes_heard == [
        ("engine", ""),
        ("fallback", "ERR-ENGINE-REFUSED"),
        ("user_error", "ERR-NO-LAYOUT"),
    ]


def test_a_user_error_is_the_error_the_legacy_path_draws(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.LEGACY)
    legacy, _ = draw(tmp_path, monkeypatch, None)
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    user_error = diagnostic_error("ERR-NO-LAYOUT", chart_id="revenue", charts="x")
    routed, _ = draw(tmp_path, monkeypatch, user_error)
    assert normalize_same_run_svg(routed.output) == normalize_same_run_svg(
        legacy.output
    )
    assert routed.board_error == legacy.board_error


def test_an_engine_internal_error_is_raised_not_masked(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    internal = diagnostic_error("ERR-INTERNAL", chart_id="revenue", message="bug")
    rendered, _ = draw(tmp_path, monkeypatch, internal)
    assert rendered.output is None
    assert rendered.board_error is not None
    assert rendered.board_error.code == "ERR-INTERNAL"


def test_a_value_error_looking_internal_error_without_the_flag_is_still_a_bug(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    internal = diagnostic_error(
        "ERR-INTERNAL", chart_id="revenue", message="ValueError: looks raised"
    )
    rendered, _ = draw(tmp_path, monkeypatch, internal)
    assert rendered.output is None
    assert rendered.board_error is not None
    assert rendered.board_error.code == "ERR-INTERNAL"


def test_an_internal_error_flagged_as_the_resolve_stages_is_the_charts_error(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.LEGACY)
    legacy, _ = draw(tmp_path, monkeypatch, None)
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    raised = diagnostic_error(
        "ERR-INTERNAL",
        chart_id="revenue",
        message="ValueError: resolve raised",
        raised_by_resolve=True,
    )
    routed, _ = draw(tmp_path, monkeypatch, raised)
    assert routed.board_error == legacy.board_error
    assert normalize_same_run_svg(routed.output) == normalize_same_run_svg(
        legacy.output
    )


def test_an_engine_crash_is_the_boards_internal_error_not_a_fallback(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    rendered, _ = draw(tmp_path, monkeypatch, RuntimeError("boom"))
    assert rendered.output is None
    assert rendered.board_error is not None
    assert rendered.board_error.code == "ERR-INTERNAL"


def test_the_legacy_mode_never_calls_the_engine(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.LEGACY)
    rendered, calls = draw(tmp_path, monkeypatch, None)
    assert calls == []
    assert 'data-chart-id="revenue"' in rendered.output


def test_the_engine_mode_fails_on_a_refusal(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.ENGINE)
    refusal = diagnostic_error(
        "ERR-ENGINE-REFUSED", chart_id="revenue", message="no such mark"
    )
    rendered, _ = draw(tmp_path, monkeypatch, refusal)
    assert rendered.output is None
    assert rendered.board_error is not None
    assert rendered.board_error.code == "ERR-ENGINE-REFUSED"


def test_a_chart_the_engine_reports_refused_sends_the_whole_board_back(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    caplog: pytest.LogCaptureFixture,
) -> None:
    reported = {
        "code": "ERR-ENGINE-REFUSED",
        "params": {"chart_id": "revenue", "message": "no such mark"},
        "chart": "revenue",
    }
    with caplog.at_level(logging.WARNING, logger=engine_router.__name__):
        rendered, _ = draw(tmp_path, monkeypatch, None, [reported])
    assert 'data-from="engine"' not in rendered.output
    assert "ERR-ENGINE-REFUSED" in caplog.text


def test_an_error_production_raises_on_a_chart_is_its_error_card_and_the_board_draws(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    raised = {
        "code": "ERR-ENGINE-REFUSED",
        "params": {
            "chart_id": "revenue",
            "message": "table: bad palette",
            "raised": True,
        },
        "chart": "revenue",
    }
    rendered, _ = draw(tmp_path, monkeypatch, None, [raised])
    assert rendered.board_error is None
    assert [e.code for e in rendered.chart_errors] == ["ERR-ENGINE-REFUSED"]
    assert 'data-from="engine"' in rendered.output


_TABLE = """
links:
  auto: true
queries:
  q:
    columns: [a]
    values:
      - [1]
charts:
  t:
    query: q
    type: table
rows:
  - t
"""


def test_a_table_whose_foreign_key_lookup_fails_is_that_charts_error_card_in_the_engine(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    def lookup(query: object, schema: object) -> dict[str, str]:
        raise RenderError.from_code(
            ERR_CONNECTION_NOT_PASSING, reasons="warehouse unreachable"
        )

    monkeypatch.setattr(automatic_link, "fk_column_links", lookup)
    engine_router.set_engine_mode(engine_router.EngineMode.LEGACY)
    legacy = real_render(tmp_path, _TABLE)
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    before = engine_router.routing_counts()
    rendered = real_render(tmp_path, _TABLE)
    after = engine_router.routing_counts()
    assert "warehouse unreachable" in rendered.output
    assert after["engine"] == before["engine"] + 1
    assert after["user_error"] == before["user_error"]
    assert after["fallback"] == before["fallback"]
    assert [d.code for d in rendered.chart_errors] == [
        d.code for d in legacy.chart_errors
    ]
    assert _words(rendered.output) == _words(legacy.output)


def test_a_table_whose_foreign_keys_were_not_planned_is_that_charts_error_card_in_the_engine(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    def lookup(query: object, schema: object) -> dict[str, str]:
        raise UnplannedLinkSchemaError("Foreign keys of dw.t were not planned")

    monkeypatch.setattr(automatic_link, "fk_column_links", lookup)
    engine_router.set_engine_mode(engine_router.EngineMode.LEGACY)
    legacy = real_render(tmp_path, _TABLE)
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    before = engine_router.routing_counts()
    rendered = real_render(tmp_path, _TABLE)
    after = engine_router.routing_counts()
    assert "Foreign keys of dw.t were not planned" in rendered.output
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]
    assert [d.code for d in rendered.chart_errors] == [
        d.code for d in legacy.chart_errors
    ]


_DOMINANT_PIE = """
queries:
  q:
    columns: [region, n]
    values:
      - [North, 96]
      - [South, 4]
charts:
  split:
    query: q
    type: pie
    theta: n
    color: region
rows:
  - split
"""


def test_a_dominant_pie_warning_from_the_engine_keeps_the_board_on_the_engine(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    warning = {
        "code": "WARN-PIE-DOMINANT-SEGMENT",
        "chart": "split",
        "params": {"chart_id": "split", "dominant_field": "n", "dominant_share": 0.96},
        "path": "charts.split.type",
        "related": [],
        "field": "n",
    }
    rendered, calls = draw(
        tmp_path,
        monkeypatch,
        None,
        diagnostics=[warning],
        yaml=_DOMINANT_PIE,
        boxes={"split": {"width": 300.0}},
    )
    assert len(calls) == 1
    assert 'data-from="engine"' in rendered.output


def test_a_board_with_a_table_goes_to_the_engine(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    rendered, calls = draw(tmp_path, monkeypatch, None, yaml=_TABLE)
    assert len(calls) == 1
    assert 'data-from="engine"' in rendered.output


@pytest.mark.parametrize(
    ("held", "wire"),
    [
        (
            ["EMEA"],
            {"kind": "multiselect", "values": [{"kind": "text", "value": "EMEA"}]},
        ),
        ("EMEA", {"kind": "text", "value": "EMEA"}),
    ],
)
def test_a_chart_view_the_caller_holds_reaches_the_engine_as_a_variable(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    held: object,
    wire: dict[str, object],
) -> None:
    calls: list[tuple[object, ...]] = []

    def render_board(*args: object, **options: object) -> SimpleNamespace:
        calls.append(args)
        return SimpleNamespace(
            svg=ENGINE_SVG,
            diagnostics=[],
            boxes={},
            charts={},
            chart_facts={},
            text_lines={},
            width=1,
            height=1,
        )

    monkeypatch.setattr(engine_router._engine, "render_board", render_board)
    result = compile_board(_YAML)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, build_exec_env(FilesystemProject(tmp_path)), clock=_clock)
    render(
        result.board,
        run.ctx,
        run.ledger,
        format="svg",
        variables={"_dct_legend_revenue": held},
    )
    (args,) = calls
    assert args[0].run.variables.values == {"_dct_legend_revenue": wire}


def test_a_cleared_chart_view_is_not_sent_to_the_engine(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    calls: list[tuple[object, ...]] = []

    def render_board(*args: object, **options: object) -> SimpleNamespace:
        calls.append(args)
        return SimpleNamespace(
            svg=ENGINE_SVG,
            diagnostics=[],
            boxes={},
            charts={},
            chart_facts={},
            text_lines={},
            width=1,
            height=1,
        )

    monkeypatch.setattr(engine_router._engine, "render_board", render_board)
    result = compile_board(_YAML)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, build_exec_env(FilesystemProject(tmp_path)), clock=_clock)
    render(
        result.board,
        run.ctx,
        run.ledger,
        format="svg",
        variables={"_dct_legend_revenue": []},
    )
    (args,) = calls
    assert args[0].run.variables.values == {}


_PIVOT = """
title: T
queries:
  q:
{query}
charts:
  t:
    query: q
    type: table
    rows: [team]
    columns: {columns}
    values: {values}
{style}
rows:
  - t
"""

_PIVOT_ROWS = """    type: values
    rows:
      - {team: A, month: m1, minutes: 3, cost: 9}
      - {team: B, month: m2, minutes: 5, cost: 2}"""

_PIVOT_QUERY_FORMAT = (
    _PIVOT_ROWS
    + """
    formats:
      cost: currency"""
)

_PIVOT_TEXT_NAME = """    type: values
    rows:
      - {team: A, month: m1, mail: 'a@b.com'}
      - {team: B, month: m2, mail: 'c@d.org'}
    formats:
      mail: email"""

# A real `date` column: only a SQL result carries one, and its headers print through a date format.
_PIVOT_DATES = """    sql: "SELECT 'A' AS team, DATE '2026-01-01' AS month, 'x' AS region, 3 AS minutes, 9 AS cost UNION ALL SELECT 'A', DATE '2026-02-01', 'y', 4, 8 UNION ALL SELECT 'B', DATE '2026-01-01', 'x', 5, 7"
    source: duckdb_mem"""

_MONTH_FORMAT = """    style:
      columns:
        month:
          format: '%b %Y'"""

_MINUTES_FORMAT = """    style:
      columns:
        minutes:
          format: '$,.1f'"""


@pytest.mark.parametrize(
    ("query", "columns", "values", "style"),
    [
        (_PIVOT_ROWS, "[month]", "[minutes]", ""),
        (_PIVOT_ROWS, "[month]", "[minutes, cost]", ""),
        (_PIVOT_ROWS, "[month]", "[minutes]", _MINUTES_FORMAT),
        (_PIVOT_QUERY_FORMAT, "[month]", "[cost]", ""),
        (_PIVOT_TEXT_NAME, "[month]", "[mail]", ""),
        (_PIVOT_QUERY_FORMAT, "[month]", "[minutes, cost]", ""),
        (_PIVOT_DATES, "[month]", "[minutes]", ""),
        (_PIVOT_DATES, "[month]", "[minutes]", _MONTH_FORMAT),
        (_PIVOT_DATES, "[month]", "[minutes, cost]", ""),
        (_PIVOT_DATES, "[month, region]", "[minutes]", ""),
        (_PIVOT_DATES, "[month, region]", "[minutes, cost]", _MONTH_FORMAT),
    ],
    ids=[
        "text-dimension",
        "two-measures",
        "measure-format",
        "query-format",
        "text-name-query-format",
        "query-format-two-measures",
        "date-dimension",
        "date-dimension-own-format",
        "date-dimension-two-measures",
        "date-and-text-dimensions",
        "two-dimensions-two-measures-own-format",
    ],
)
def test_the_engine_draws_a_pivot_table_as_the_current_renderer_does(
    tmp_path: Path, query: str, columns: str, values: str, style: str
) -> None:
    yaml = _PIVOT.format(query=query, columns=columns, values=values, style=style)
    engine_router.set_engine_mode(engine_router.EngineMode.LEGACY)
    legacy = real_render(tmp_path, yaml)
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    before = engine_router.routing_counts()
    rendered = real_render(tmp_path, yaml)
    after = engine_router.routing_counts()
    assert rendered.board_error is None, rendered.board_error
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]
    assert after["user_error"] == before["user_error"]
    assert _words(rendered.output) == _words(legacy.output)
    assert sorted(_text_faces(rendered.output)) == sorted(_text_faces(legacy.output))


def _text_faces(svg: str) -> list[tuple[str, str]]:
    """Each drawn text with the font family it paints in, which its words alone do not say."""
    return [
        (re.sub(r"<[^>]*>", "", text).strip(), family)
        for family, text in re.findall(
            r'<text[^>]*font-family="([^"]*)"[^>]*>(.*?)</text>', svg
        )
    ]


def real_render(tmp_path: Path, yaml: str, **options: Any) -> Any:
    result = compile_board(yaml)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, build_exec_env(FilesystemProject(tmp_path)), clock=_clock)
    return render(result.board, run.ctx, run.ledger, format="svg", **options)


def test_the_real_engine_draws_a_kpi_board(tmp_path: Path) -> None:
    before = engine_router.routing_counts()
    rendered = real_render(tmp_path, _YAML)
    after = engine_router.routing_counts()
    assert rendered.board_error is None, rendered.board_error
    assert 'data-chart-id="revenue"' in rendered.output
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]


_ONE_CHART_FAILS = """
title: Router
queries:
  one_row:
    columns:
      - revenue
    values:
      - - 4820
  two_rows:
    columns:
      - revenue
    values:
      - - 1
      - - 2
charts:
  good:
    query: one_row
    type: kpi
    value: revenue
  bad:
    query: two_rows
    type: kpi
    value: revenue
rows:
  - good
  - bad
"""


def test_a_chart_whose_data_is_wrong_is_that_charts_error_card_and_the_rest_draw(
    tmp_path: Path,
) -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.LEGACY)
    legacy = real_render(tmp_path, _ONE_CHART_FAILS)
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    before = engine_router.routing_counts()
    rendered = real_render(tmp_path, _ONE_CHART_FAILS)
    after = engine_router.routing_counts()
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]
    assert after["user_error"] == before["user_error"]
    assert 'data-chart-id="good"' in rendered.output
    assert 'data-chart-id="bad"' in rendered.output
    assert [(d.code, d.fields["chart_id"]) for d in rendered.chart_errors] == [
        ("ERR-KPI-MULTIROW", "bad")
    ]
    assert [(d.code, d.fields["chart_id"], d.path) for d in rendered.chart_errors] == [
        (d.code, d.fields["chart_id"], d.path) for d in legacy.chart_errors
    ]
    assert rendered.board_error is None


def _words(svg: str) -> str:
    """The text an SVG draws, tags dropped and spaces collapsed."""
    return " ".join(re.sub(r"<[^>]*>", " ", svg).split())


def test_a_run_variable_the_board_does_not_declare_is_interpolated_by_the_engine(
    tmp_path: Path,
) -> None:
    yaml = "title: Router\ntext: |\n  seen {{ viewer_var }}\n"
    engine_router.set_engine_mode(engine_router.EngineMode.LEGACY)
    legacy = real_render(tmp_path, yaml, variables={"viewer_var": "<b>from & url</b>"})
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    before = engine_router.routing_counts()
    rendered = real_render(
        tmp_path, yaml, variables={"viewer_var": "<b>from & url</b>"}
    )
    after = engine_router.routing_counts()
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]
    assert _words(rendered.output) == _words(legacy.output)
    assert "from" in _words(rendered.output)


@pytest.mark.parametrize("value", [Decimal("1.5"), date(2026, 3, 4)])
def test_a_run_variable_of_no_engine_kind_is_interpolated_as_its_text(
    tmp_path: Path, value: object
) -> None:
    yaml = "title: Router\ntext: |\n  seen {{ viewer_var }}\n"
    engine_router.set_engine_mode(engine_router.EngineMode.LEGACY)
    legacy = real_render(tmp_path, yaml, variables={"viewer_var": value})
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    before = engine_router.routing_counts()
    rendered = real_render(tmp_path, yaml, variables={"viewer_var": value})
    after = engine_router.routing_counts()
    assert rendered.board_error is None, rendered.board_error
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]
    assert _words(rendered.output) == _words(legacy.output)
    assert str(value) in _words(rendered.output)


def test_a_control_a_runtime_opens_is_drawn_by_the_engine(tmp_path: Path) -> None:
    yaml = """
title: Router
variables:
  region:
    input: select
    options:
      static: [North, South]
text: hello
"""
    before = engine_router.routing_counts()
    rendered = real_render(tmp_path, yaml, controls=True)
    after = engine_router.routing_counts()
    assert (
        'data-dbt-options="[&quot;North&quot;, &quot;South&quot;]"' in rendered.output
    )
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]


def test_a_live_select_with_option_counts_goes_to_the_current_renderer(
    tmp_path: Path,
) -> None:
    yaml = """
title: Router
queries:
  regions:
    columns: [name, n]
    values:
      - [North, 3]
      - [South, 5]
variables:
  region:
    input: select
    options:
      query: regions
      column: name
      count_column: n
text: hello
"""
    before = engine_router.routing_counts()
    rendered = real_render(tmp_path, yaml, controls=True)
    after = engine_router.routing_counts()
    assert rendered.board_error is None, rendered.board_error
    assert after["engine"] == before["engine"]
    assert after["fallback"] == before["fallback"] + 1


@pytest.mark.parametrize(
    ("options", "painted"),
    [
        ({"grid": True}, 'fill="url(#grid-pattern)"'),
        ({"margins": True}, 'stroke="rgba(219, 112, 147, 0.45)"'),
        ({"background": "#123456"}, 'fill="#123456"'),
    ],
)
def test_a_render_option_is_drawn_by_the_engine(
    tmp_path: Path, options: dict[str, object], painted: str
) -> None:
    before = engine_router.routing_counts()
    rendered = real_render(tmp_path, _YAML, **options)
    after = engine_router.routing_counts()
    assert painted in rendered.output
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]


def test_a_user_error_the_engine_reports_is_logged_and_counted(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    caplog: pytest.LogCaptureFixture,
) -> None:
    before = engine_router.routing_counts()["user_error"]
    user_error = diagnostic_error("ERR-NO-LAYOUT", chart_id="revenue", charts="x")
    with caplog.at_level(logging.WARNING, logger=engine_router.__name__):
        draw(tmp_path, monkeypatch, user_error)
    assert "ERR-NO-LAYOUT" in caplog.text
    assert engine_router.routing_counts()["user_error"] == before + 1


def test_a_warning_the_engine_draws_a_chart_with_reaches_the_warning_sink(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    recorded: list[tuple[str, float]] = []
    monkeypatch.setattr(
        engine_router,
        "record_engine_warnings",
        lambda chart_id, width, diagnostics, *args, **kwargs: recorded.append(
            (chart_id, width)
        ),
    )
    warning = {
        "code": "WARN-AXIS-LABEL-COLLISION",
        "params": {"chart_id": "revenue"},
        "chart": "revenue",
    }

    def render_board(*args: object, **options: object) -> SimpleNamespace:
        return SimpleNamespace(
            svg=ENGINE_SVG,
            diagnostics=[warning],
            boxes={"revenue": {"width": 321.0}},
            charts={},
            chart_facts={},
            text_lines={},
            width=1,
            height=1,
        )

    monkeypatch.setattr(engine_router._engine, "render_board", render_board)
    result = compile_board(_YAML)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, build_exec_env(FilesystemProject(tmp_path)), clock=_clock)
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    assert 'data-from="engine"' in rendered.output
    assert recorded == [("revenue", 321.0)]


@pytest.mark.parametrize(
    ("code", "boxes", "reason"),
    [
        ("WARN-NOT-A-CODE-ANY-SINK-TAKES", None, "has no host sink"),
        # An inline chart's box is keyed by its position, its warning by its public id.
        ("WARN-AXIS-LABEL-COLLISION", {"@rows[0]": {"width": 300.0}}, "under that id"),
    ],
)
def test_a_warning_the_host_cannot_record_sends_the_board_to_the_current_renderer(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    caplog: pytest.LogCaptureFixture,
    code: str,
    boxes: dict[str, dict[str, float]] | None,
    reason: str,
) -> None:
    warning = {"code": code, "params": {"chart_id": "revenue"}, "chart": "revenue"}
    before = engine_router.routing_counts()["fallback"]
    with caplog.at_level(logging.WARNING, logger=engine_router.__name__):
        rendered, _ = draw(tmp_path, monkeypatch, None, [warning], boxes=boxes)
    assert rendered.board_error is None, rendered.board_error
    assert 'data-from="engine"' not in rendered.output
    assert 'data-chart-id="revenue"' in rendered.output
    assert code in caplog.text and reason in caplog.text
    assert engine_router.routing_counts()["fallback"] == before + 1


def test_the_dual_axis_warning_the_engine_raises_does_not_send_the_board_to_the_current_renderer(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """The engine's finished diagnostic is relayed to its detector, which partitions it
    against the chart's own `warnings_ignore`, so it has no sink to refuse for."""
    warning = {
        "code": "WARN-DUAL-AXIS-COMPETING-SCALES",
        "params": {"chart_id": "@rows[0]"},
        "chart": "@rows[0]",
        "path": None,
        "related": [],
        "field": None,
    }
    rendered, calls = draw(tmp_path, monkeypatch, None, [warning])
    assert len(calls) == 1
    assert 'data-from="engine"' in rendered.output


@pytest.mark.parametrize("code", sorted(engine_router.REPORTED_BY_DETECTORS))
def test_a_warning_the_detectors_report_is_dropped_and_the_engine_draws_the_board(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, code: str
) -> None:
    warning = {"code": code, "params": {"chart_id": "@rows[0]"}, "chart": "@rows[0]"}
    rendered, calls = draw(tmp_path, monkeypatch, None, [warning])
    assert len(calls) == 1
    assert 'data-from="engine"' in rendered.output


def test_a_warning_for_no_chart_sends_the_board_to_the_current_renderer(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    caplog: pytest.LogCaptureFixture,
) -> None:
    # A warning with a sink but no `chart_id` has no chart to record it for.
    warning = {"code": "WARN-AXIS-LABEL-COLLISION", "params": {}, "chart": None}
    with caplog.at_level(logging.WARNING, logger=engine_router.__name__):
        rendered, _ = draw(tmp_path, monkeypatch, None, [warning])
    assert rendered.board_error is None, rendered.board_error
    assert 'data-from="engine"' not in rendered.output
    assert "for no chart" in caplog.text


_ALL_NULL_BOARDS = {
    "scatter_y": (
        """
queries:
  q:
    source: test_source
    sql: SELECT sold, price FROM t
charts:
  c:
    query: q
    type: scatter
    x: sold
    y: price
    style:
      axis_y:
        labels:
          format: currency_compact
rows:
  - c
""",
        {"sold": "float", "price": "float"},
        [{"sold": 1.0, "price": None}, {"sold": 2.0, "price": None}],
    ),
    "scatter_x": (
        """
queries:
  q:
    source: test_source
    sql: SELECT sold, price FROM t
charts:
  c:
    query: q
    type: scatter
    x: sold
    y: price
rows:
  - c
""",
        {"sold": "float", "price": "float"},
        [{"sold": None, "price": 1.0}, {"sold": None, "price": 2.0}],
    ),
    "line_x": (
        """
queries:
  q:
    source: test_source
    sql: SELECT n, price FROM t
charts:
  c:
    query: q
    type: line
    x: n
    y: price
rows:
  - c
""",
        {"n": "float", "price": "float"},
        [{"n": None, "price": 1.0}],
    ),
}


_ALL_NULL_BAR = """
queries:
  q:
    source: test_source
    sql: SELECT k, price FROM t
charts:
  c:
    query: q
    type: bar
    x: k
    y: price
rows:
  - c
"""


def test_a_bar_with_an_all_null_value_column_is_the_engines_no_results_card() -> None:
    """The engine draws the quiet card production draws for a bar with nothing to plot, as main's
    Rust parity cases hold; this holds that the router keeps the board on the engine."""
    result = compile_board(_ALL_NULL_BAR)
    assert result.success and result.board is not None, result.errors
    typed = typed_rows(
        [{"k": "a", "price": None}, {"k": "b", "price": None}],
        {"k": ColumnType(kind="string"), "price": ColumnType(kind="float")},
    )
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    run = Run(
        result.board,
        env=scripted_env(ScriptedBackend(side_effect=lambda _s, _q: typed)),
        clock=_clock,
    )
    before = engine_router.routing_counts()
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    after = engine_router.routing_counts()
    assert rendered.board_error is None, rendered.board_error
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]
    assert isinstance(rendered.output, str)
    assert 'data-authored-kind="no_results">No results</text>' in rendered.output


@pytest.mark.parametrize("name", sorted(_ALL_NULL_BOARDS))
def test_a_board_with_an_all_null_axis_column_renders_as_legacy_does(
    name: str,
) -> None:
    yaml, kinds, rows = _ALL_NULL_BOARDS[name]
    result = compile_board(yaml)
    assert result.success and result.board is not None, result.errors
    typed = typed_rows(
        rows, {key: ColumnType(kind=kind) for key, kind in kinds.items()}
    )

    def draw_in(mode: engine_router.EngineMode) -> str:
        engine_router.set_engine_mode(mode)
        run = Run(
            result.board,
            env=scripted_env(ScriptedBackend(side_effect=lambda _s, _q: typed)),
            clock=_clock,
        )
        rendered = render(result.board, run.ctx, run.ledger, format="svg")
        assert rendered.board_error is None, rendered.board_error
        assert isinstance(rendered.output, str)
        return rendered.output

    legacy = draw_in(engine_router.EngineMode.LEGACY)
    auto = draw_in(engine_router.EngineMode.AUTO)
    if name in _ENGINE_DRAWN_ALL_NULL_BOARDS:
        # The engine draws this board itself, so its serialization (attribute order,
        # number spelling, axis wrapper offsets that net to zero) is its own; what
        # must match legacy is every drawn label and aria description.
        assert _drawn_words(auto) == _drawn_words(legacy)
    else:
        assert normalize_same_run_svg(auto) == normalize_same_run_svg(legacy)


# Boards the engine draws instead of refusing to legacy: compared by drawn words, not bytes.
_ENGINE_DRAWN_ALL_NULL_BOARDS = {"scatter_x", "bar_y"}


def _drawn_words(svg: str) -> tuple[list[str], list[str]]:
    texts = re.findall(r"<text\b[^>]*>([^<]*)</text>", svg)
    return texts, re.findall(r'aria-label="([^"]*)"', svg)


_NESTED_TITLE_BOARD = """title: Router
queries:
  q:
    type: values
    rows:
      - {x: a, v: 1}
      - {x: b, v: 2}
rows:
  - title: Nested board
    rows:
      - cols:
          - type: bar
            query: q
            x: x
            y: v
            width: 150
            title: A very long chart title that cannot fit a narrow card at all
          - type: bar
            query: q
            x: x
            y: v
            width: 150
            title: Another very long chart title that cannot fit a narrow card
"""


def test_title_warnings_from_a_nested_board_are_filed_under_public_chart_ids(
    tmp_path: Path,
) -> None:
    before = engine_router.routing_counts()
    rendered = real_render(tmp_path, _NESTED_TITLE_BOARD)
    after = engine_router.routing_counts()
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]
    paths = [
        w.path for w in rendered.warnings if w.code == "WARN-CHART-TITLE-TRUNCATED"
    ]
    assert len(paths) == 2
    assert all(re.fullmatch(r"charts\.[^@]+\.title", p) for p in paths), paths


def test_the_plan_guard_raises_on_a_plan_value_that_is_not_a_tagged_object(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(engine_router, "board_variable_defs", lambda _: {"v": object()})
    engine: Any = SimpleNamespace(
        plan={"variables": {"render": {"v": "bare"}}}, overridden=frozenset({"v"})
    )
    board: Any = SimpleNamespace()
    with pytest.raises(RenderError) as raised:
        engine_router._require_plan_under(engine, board, {"v": 1})  # noqa: SLF001
    assert raised.value.code == ERR_INTERNAL
    assert "'v'" in str(raised.value)


def test_a_transparent_background_draws_no_page_rectangle_in_the_engine(
    tmp_path: Path,
) -> None:
    before = engine_router.routing_counts()
    own = real_render(tmp_path, _YAML)
    transparent = real_render(tmp_path, _YAML, background="transparent")
    after = engine_router.routing_counts()
    assert after["engine"] == before["engine"] + 2
    assert after["fallback"] == before["fallback"]
    assert 'data-dbt-page-background="' in transparent.output
    page_rectangle = re.compile(
        r'<rect x="0" y="0" width="[\d.]+" height="[\d.]+" fill="'
    )
    assert page_rectangle.search(own.output)
    assert not page_rectangle.search(transparent.output)


_BUTTONS_OVERFLOW = """
width: 320
style:
  variables:
    overflow: menu
variables:
  first:
    input: radio
    options:
      static: [Alpha segment, Bravo segment, Charlie segment, Delta segment]
  second:
    input: radio
    options:
      static: [Alpha segment, Bravo segment, Charlie segment, Delta segment]
text: Buttons.
"""


def test_a_button_row_that_overflows_is_the_engines_warning_not_a_fallback(
    tmp_path: Path,
) -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.LEGACY)
    legacy = real_render(tmp_path, _BUTTONS_OVERFLOW)
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    before = engine_router.routing_counts()
    rendered = real_render(tmp_path, _BUTTONS_OVERFLOW)
    after = engine_router.routing_counts()
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]
    found = [w for w in rendered.warnings if w.code == "WARN-VARIABLE-BUTTONS-OVERFLOW"]
    assert {w.path for w in found} == {"variables.first", "variables.second"}
    assert sorted((w.code, w.path, w.message) for w in rendered.warnings) == sorted(
        (w.code, w.path, w.message) for w in legacy.warnings
    )


_NAVY_TEXT_ROW = """
rows:
  - text: |
      # Sales overview

      Body line here.
    style:
      background: "#0B1F3A"
"""


def test_a_text_blocks_contrast_warnings_are_the_engines_not_a_fallback(
    tmp_path: Path,
) -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.LEGACY)
    legacy = real_render(tmp_path, _NAVY_TEXT_ROW)
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    before = engine_router.routing_counts()
    rendered = real_render(tmp_path, _NAVY_TEXT_ROW)
    after = engine_router.routing_counts()
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]
    found = [w for w in rendered.warnings if w.code == "WARN-LOW-TEXT-CONTRAST"]
    assert len(found) == 2, rendered.warnings
    assert sorted((w.code, w.path, w.message) for w in rendered.warnings) == sorted(
        (w.code, w.path, w.message) for w in legacy.warnings
    )


def test_the_default_view_executes_exactly_the_queries_the_plan_names(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from dbt_charts.core.diagnostics.base import DbtChartsError

    asked: list[str] = []

    class _Results:
        def execute_query_result(self, key: str, variables: object) -> str:
            asked.append(key)
            if key == "broken":
                raise DbtChartsError("default read failed")
            return key

    loaded: dict[str, object] = {}

    def load(results: dict[str, object], cuts: dict[str, str]) -> _engine.Datasets:
        loaded.update(results)
        return _engine.Datasets({})

    monkeypatch.setattr(engine_router, "_loaded", load)
    engine: Any = SimpleNamespace(
        plan={"default_view": ["colored", "broken", "filtered"]},
        default_view=SimpleNamespace(results=_Results(), variables={}),
    )

    engine_router._default_view(engine)

    assert asked == ["colored", "broken", "filtered"]
    assert list(loaded) == ["colored", "filtered"]


@pytest.mark.parametrize("emoji_mode", ["monochrome", "system-default", "disabled"])
def test_the_engines_stylesheet_is_the_one_the_current_renderer_writes(
    emoji_mode: Literal["monochrome", "system-default", "disabled"],
) -> None:
    from dbt_charts.core.render.font_selection import board_font_face_css
    from dbt_charts.core.render.svg_utils import generate_svg_styles

    sheet = generate_svg_styles(
        emoji_mode=emoji_mode,
        font_face_css=board_font_face_css("", emoji_mode, set(), embed=False),
    )
    body = re.search(r"<style\b[^>]*>(.*?)</style>", sheet, re.DOTALL)
    assert body is not None
    assert _engine.board_stylesheet(emoji_mode) == body.group(1)


def test_the_engine_refuses_an_unknown_emoji_mode() -> None:
    with pytest.raises(ValueError, match="unknown emoji_mode"):
        _engine.board_stylesheet("sepia")


_EMPHASIS_BOARD = """
title: Italic *emphasis* in a title
text: Some *emphasized* words and `code`.
queries:
  totals:
    columns: [revenue]
    values:
      - [4820]
charts:
  revenue:
    query: totals
    type: kpi
    value: revenue
rows:
  - revenue
"""


_CLASS_RULE = re.compile(r"\.([\w-]+)\s*\{([^{}]*)\}")
_STYLE_ITALIC = re.compile(DECLARES_ITALIC)


def _painted_italic_families_in(svg: str) -> frozenset[str]:
    """The retired Python reading of the italics mdsvg painted, kept as the engine's oracle: families
    whose italic mdsvg painted into an XML document, read from its markup.

    The current renderer's mdsvg reports the faces it consumed
    (`record_painted_faces`); a document drawn elsewhere has only its markup. An mdsvg
    italic `<tspan>` wears the `md-<hash>-text` class of the `<text>` it sits in, whose
    rule names the family, unless its own style names one (inline code). Only mdsvg's
    classes count: an italic in a custom chart's own markup is `italic_families_in`'s
    to find, as it is for the current renderer.
    """
    root = ET.fromstring(svg)  # noqa: S314 — the board's own svg
    rules = "\n".join(
        el.text or ""  # type-state: silent_fallback — an empty <style> carries no rules
        for el in root.iter()
        if el.tag.endswith("}style")
    )
    class_family = {
        name: declared_family(body)
        for name, body in _CLASS_RULE.findall(rules)
        if name.startswith("md-") and "font-family" in body
    }
    found: set[str] = set()

    def walk(el: ET.Element, inherited: frozenset[str]) -> None:
        # The current renderer measures a callout's emphasis in roman and leaves the slant to
        # the browser, so no italic face is painted there.
        if el.get("data-chart-type") == "callout":
            return
        family = inherited
        classes = el.get(
            "class", ""
        )  # type-state: silent_fallback — an element may wear no class
        for name in classes.split():
            # mdsvg measures a heading's italic run against the body's italic face.
            family = class_family.get(
                re.sub(r"-heading$", "-text", name), family
            )  # type-state: silent_fallback — a class with no family rule leaves the inherited one
        style = el.get(
            "style", ""
        )  # type-state: silent_fallback — an element may carry no style
        family = (
            declared_family(style) or family
        )  # type-state: silent_fallback — no own family inherits the parent's
        if _STYLE_ITALIC.search(style):
            found.update(family)
        for child in el:
            walk(child, family)

    walk(root, frozenset())
    return frozenset(found)


def test_the_engine_embeds_the_faces_the_current_renderer_embeds(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:

    drawn: list[str] = []
    real = _engine.render_board

    def spy(*args: Any, **kwargs: Any) -> _engine.RenderedBoard:
        rendered = real(*args, **kwargs)
        drawn.append(rendered.svg)
        return rendered

    monkeypatch.setattr(_engine, "render_board", spy)
    real_render(tmp_path, _EMPHASIS_BOARD)
    real_render(tmp_path, _EMPHASIS_BOARD, standalone=True)
    plain, standalone = drawn
    served = board_font_face_css("", "monochrome", set(), embed=False)
    assert served in plain
    embedded = board_font_face_css(
        plain.replace(served, ""),
        "monochrome",
        _painted_italic_families_in(plain),
        embed=True,
    )
    assert "data:font/woff2;base64," in embedded
    expected = plain.replace(served, embedded)
    assert standalone == expected


def test_a_warning_no_detector_words_is_relayed_whole_and_the_engine_draws_the_board(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """The engine decides every warning: one with no sink of its own and no Python detector
    reaches the render's warnings with the registry's text over the params it was raised with."""
    warning = {
        "code": "WARN-RESTATED-INFERRED",
        "params": {
            "path": "title",
            "value": "Sales",
            "source": "the board's title",
            "why": "the board's title",
        },
        "chart": None,
        "path": None,
        "field": None,
    }
    rendered, calls = draw(tmp_path, monkeypatch, None, [warning, warning])
    assert len(calls) == 1
    assert 'data-from="engine"' in rendered.output
    (relayed,) = [w for w in rendered.warnings if w.code == warning["code"]]
    assert relayed.message == "`title: Sales` is already the board's title; remove it."
    assert relayed.path == "title"
    assert (
        relayed.fix
        == "Delete `title`. Keep a key only to override a different inherited or inferred value."
    )
    # The CLI prints a restated key from the fields the compile stage keeps for it.
    assert relayed.fields["value"] == "Sales"


_RANGED_BAR = """
variables:
  date_range:
    input: daterange
queries:
  q:
    type: sql
    source: mem
    sql: |
      SELECT date_trunc('week', created_at) AS week, SUM(n) AS total
      FROM orders
      WHERE {{ filter_date_range('created_at', date_range) }}
      GROUP BY 1
      ORDER BY 1
charts:
  c:
    query: q
    type: bar
    x: week
    y: total
    style:
      orientation: vertical
      axis_x:
        type: temporal
rows:
  - c
"""


def test_a_bar_whose_query_filters_its_x_hands_the_engine_the_proven_range(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    import duckdb

    from dbt_charts.core.compile.config import ProjectSourcesConfig

    warehouse = tmp_path / "warehouse.duckdb"
    with duckdb.connect(str(warehouse)) as con:
        con.execute(
            "CREATE TABLE orders AS SELECT * FROM (VALUES "
            "(DATE '2026-03-02', 1), (DATE '2026-03-09', 2)) AS t(created_at, n)"
        )
    (tmp_path / "dbt_charts.yml").write_text(
        f'sources:\n  mem:\n    type: duckdb\n    path: "{warehouse}"\n'
    )
    calls: list[Any] = []

    def render_board(*args: Any, **options: Any) -> SimpleNamespace:
        calls.append(args)
        return SimpleNamespace(
            svg=ENGINE_SVG,
            diagnostics=[],
            boxes={"c": {"width": 300.0}},
            charts={},
            width=1,
            height=1,
        )

    facts: list[dict[str, Any]] = []
    run_facts = engine_router._engine.RunFacts

    def spy_run_facts(**fields: Any) -> Any:
        facts.append(fields)
        return run_facts(**fields)

    monkeypatch.setattr(engine_router._engine, "render_board", render_board)
    monkeypatch.setattr(engine_router._engine, "RunFacts", spy_run_facts)
    result = compile_board(
        _RANGED_BAR,
        project_sources=ProjectSourcesConfig(
            sources={"mem": {"type": "duckdb", "path": str(warehouse)}}
        ),
    )
    assert result.success and result.board is not None, result.errors
    run = Run(
        result.board,
        build_exec_env(FilesystemProject(tmp_path)),
        variables={"date_range": [date(2026, 3, 1), date(2026, 3, 31)]},
        clock=_clock,
    )
    render(
        result.board,
        run.ctx,
        run.ledger,
        format="svg",
        variables={"date_range": [date(2026, 3, 1), date(2026, 3, 31)]},
    )
    assert len(calls) == 1
    assert facts[0]["x_date_ranges"] == {"c": ("2026-03-01", "2026-03-31")}
