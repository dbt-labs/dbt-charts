"""A KPI, a callout or a spark_bar is drawn by the engine: each placement on the board,
a chart whose query failed as its error card, and a chart the engine refuses as that
chart's error."""

from __future__ import annotations

import re
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.diagnostics import codes
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render
from dbt_charts.core.render.board_links import LinkContext
from dbt_charts.core.render.engine_cell import (
    failed_query,
    failure_wire,
    unwired_fields,
)
from dbt_charts.core.render.render_result import RenderResult

from ..._run import Run

_QUERIES = """\
queries:
  q:
    type: values
    rows:
      - {revenue: 4820}
  broken:
    source: wh
    sql: select * from no_such_table
"""


_SCALED = (
    _QUERIES
    + """\
charts:
  revenue:
    type: kpi
    query: q
    value: revenue
    style:
      background:
        column: revenue
        scale:
@SCALE@
rows:
  - revenue
"""
)


def test_a_chart_failed_with_its_first_failed_query_its_own_then_its_layers() -> None:
    queries: Any = {
        "query": "a",
        "layers": [None, "b", "c"],
    }  # type-state: explicit_any — a ChartQueries literal
    assert failed_query(queries, {"c", "b"}) == "b"
    assert failed_query(queries, {"a", "c"}) == "a"
    assert failed_query(queries, set()) is None
    assert failed_query({"query": None, "layers": []}, {"a"}) is None


_CALLOUT = """\
charts:
  note:
    type: callout
    title: Heads up
    message: The numbers are in.
"""


def test_a_callout_cut_in_its_cell_warns_with_its_text_as_authored() -> None:
    """The engine cuts the text after its project image resolves to a `data:` URI;
    the warning names the text as the author wrote it."""
    from dbt_charts.core.board import render_dashboard

    from ...conftest import InMemoryProject

    message = "![m](shot.svg) " + "word " * 400
    project = InMemoryProject(
        Path("/proj"),
        {
            "sales.yml": f"charts:\n  c:\n    type: callout\n    message: '{message}'\n"
            "rows:\n  - c\n",
            "shot.svg": '<svg xmlns="http://www.w3.org/2000/svg" width="10" '
            'height="40"></svg>',
        },
    )
    result = render_dashboard(
        board=project.path("sales.yml").read_board(),
        project=project,
        env=build_exec_env(project, read_only=False),
        result_cache=None,
        format="svg",
    )
    assert result.status == "ok", result.chart_errors
    [warning] = [w for w in result.warnings if w.code == "WARN-CALLOUT-TEXT-TRUNCATED"]
    assert "shot.svg" in warning.message
    assert "data:" not in warning.message


def _spark_bar_board(chart: str) -> str:
    """A one-spark_bar board."""
    return f"""\
queries:
  q:
    type: values
    columns: [label, count]
    values:
      - [alpha, 30]
      - [beta, 12]
      - [gamma, 5]
charts:
  s:
    query: q
    type: spark_bar
{chart}rows:
  - s
width: 400
theme: clarity
style:
  footer:
    visible: false
  timestamp:
    visible: false
"""


def test_a_spark_bar_labels_a_datetime_as_python_prints_it(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    """A datetime labels as its `isoformat(" ")`, not the ISO text the engine's rows carry."""
    from datetime import datetime

    from dbt_charts.core.board import render_dashboard
    from dbt_charts.core.project import InMemoryBoard
    from dbt_charts.core.sources.models import DuckDBSourceConfig

    from ..._scripted_env import ScriptedBackend, scripted_env

    board = """\
source: wh
queries:
  q: SELECT at, n FROM t
charts:
  s:
    query: q
    type: spark_bar
    x: n
    y: at
    style:
      label:
        width: 300
rows:
  - s
"""
    project = local_project(tmp_path)
    result = render_dashboard(
        board=InMemoryBoard(board, path=project.path("charts/_t.yml")),
        env=scripted_env(
            ScriptedBackend([{"at": datetime(2024, 1, 5, 10), "n": 3}]),
            named_sources={"wh": DuckDBSourceConfig(type="duckdb", path=":memory:")},
        ),
        format="svg",
        project=project,
        result_cache=None,
    )
    assert result.status == "ok", result.chart_errors
    assert isinstance(result.data, str)
    assert ">2024-01-05 10:00:00<" in result.data


def _warehouse_error(code: Any, **fields: Any) -> Any:
    from dbt_charts.core.execute.query_result import QueryError

    return QueryError.from_code(code, **fields)


@pytest.mark.parametrize(
    "build",
    [
        lambda: _warehouse_error(
            codes.ERR_BINDER_UNKNOWN_RELATION,
            detail="Catalog Error: Table with name missing does not exist!",
        ),
        lambda: _warehouse_error(
            codes.ERR_BINDER_UNKNOWN_COLUMN, detail="Binder Error: no column x"
        ),
        lambda: _warehouse_error(
            codes.ERR_WAREHOUSE_RUNTIME, detail="Conversion Error: bad cast"
        ),
        lambda: _warehouse_error(
            codes.ERR_UNPARSEABLE_SQL,
            cause="`AS` is a reserved word here",
            sql_line=1,
            sql_start_col=1,
            sql_end_col=3,
            sql_line_text="AS x",
        ),
    ],
    ids=["relation", "column", "runtime", "unparseable-sql"],
)
def test_a_warehouse_error_goes_to_the_engine_with_its_text_in_the_templates_fields(
    build: Callable[[], Any],
) -> None:
    error = build()
    assert unwired_fields(error) is None
    wire = failure_wire("q", error)
    assert error.code.message_template.format(**wire["fields"]) == str(error)


def test_a_note_the_host_appended_to_an_errors_text_goes_to_the_engine_as_its_hint() -> (
    None
):
    from dbt_charts.core.execute.query_result import classify_warehouse_error

    error = classify_warehouse_error(
        "postgres SQL execution",
        Exception('relation "t" does not exist'),
        "postgres",
        source="wh",
    ).error
    assert error is not None
    assert unwired_fields(error) is None
    wire = failure_wire("q", error)
    assert (
        wire["hint"]
        == "To list a table's real names, run `dct query wh --table <table>`."
    )
    worded = error.code.message_template.format(**wire["fields"])
    assert str(error) == f"{worded} {wire['hint']}"


def test_text_the_host_extended_without_a_note_is_not_the_engines_to_word() -> None:
    from dbt_charts.core.execute.query_result import QueryError

    for extend in (lambda text: f"Note: {text}", lambda text: f"{text} (query: q)"):
        extended = QueryError.from_code(
            codes.ERR_BINDER_UNKNOWN_RELATION, detail="Table 'T' does not exist"
        )
        extended.args = (extend(str(extended)),)
        assert unwired_fields(extended) == "carries text its template does not word"
        assert "hint" not in failure_wire("q", extended)


def test_a_file_source_error_goes_to_the_engine_with_its_operation_over_the_classified_code() -> (
    None
):
    from dbt_charts.core.diagnostics.base import Operation
    from dbt_charts.core.diagnostics.execution import QueryError
    from dbt_charts.core.execute.query_result import handle_adapter_error

    raw = QueryError(
        'Binder Error: Referenced column "x" not found',
        code=codes.ERR_BINDER_UNKNOWN_COLUMN,
    )
    error = handle_adapter_error(Operation.FILE_SOURCE, raw).error
    assert error is not None
    assert str(error).startswith("File-source execution failed: Binder Error")
    assert unwired_fields(error) is None
    wire = failure_wire("q", error)
    assert wire["code"] == "ERR-BINDER-UNKNOWN-COLUMN"
    assert wire["operation"] == "file_source"
    assert wire["fields"] == {"detail": str(raw)}


def test_a_file_source_failure_with_no_code_is_the_internal_codes_own_text() -> None:
    from dbt_charts.core.diagnostics.base import Operation
    from dbt_charts.core.execute.query_result import handle_adapter_error

    error = handle_adapter_error(Operation.FILE_SOURCE, FileNotFoundError("gone")).error
    assert error is not None and error.operation is None
    assert unwired_fields(error) is None
    assert "operation" not in failure_wire("q", error)


def test_a_list_field_is_worded_as_the_engine_joins_it() -> None:
    from dbt_charts.core.diagnostics.base import DbtChartsError

    error = DbtChartsError.from_code(
        codes.ERR_DBT_MANIFEST_MISSING,
        kind="ref()",
        paths=["target/manifest.json"],
    )
    assert unwired_fields(error) is None
    assert failure_wire("q", error)["fields"]["paths"] == ["target/manifest.json"]


def _render(
    yaml_text: str, local_project: Callable[..., FilesystemProject]
) -> RenderResult:
    text = yaml_text
    run = Run(text, env=build_exec_env(local_project(Path.cwd())))
    return render(run.ctx, run.ledger, format="svg")


def test_each_placement_of_a_kpi_is_drawn_under_its_own_key(
    local_project: Callable[..., FilesystemProject],
) -> None:
    rendered = _render(
        _QUERIES
        + """\
charts:
  revenue:
    type: kpi
    query: q
    value: revenue
    label: Revenue
rows:
  - cols: [revenue, revenue]
  - revenue
""",
        local_project,
    )
    assert rendered.chart_errors == []
    assert isinstance(rendered.output, str)
    assert rendered.output.count("4.8") >= 3


def test_a_kpi_whose_query_failed_is_its_error_card_not_an_engine_cell(
    local_project: Callable[..., FilesystemProject],
) -> None:
    rendered = _render(
        _QUERIES
        + """\
charts:
  revenue:
    type: kpi
    query: q
    value: revenue
  lost:
    type: kpi
    query: broken
    value: revenue
rows:
  - cols: [lost, revenue]
""",
        local_project,
    )
    # The engine draws the whole board, the failed chart as its error card, so no chart is drawn as a cell.
    assert [e.code for e in rendered.chart_errors] != []
    assert all(e.code != "ERR-ENGINE-REFUSED" for e in rendered.chart_errors), (
        rendered.chart_errors
    )


def test_a_kpi_painted_by_a_color_scale_is_drawn_in_the_engines_cell(
    local_project: Callable[..., FilesystemProject],
) -> None:
    rendered = _render(
        _QUERIES
        + """\
charts:
  revenue:
    type: kpi
    query: q
    value: revenue
    style:
      background:
        column: revenue
        scale:
          palette: ["#ffffff", "#3366cc"]
          min: 0
          max: 10000
rows:
  - revenue
""",
        local_project,
    )
    assert rendered.chart_errors == []
    assert isinstance(rendered.output, str)
    assert "4.8" in rendered.output


@pytest.mark.parametrize(
    ("scale", "code"),
    [
        pytest.param(
            "          palette: category10\n          min: 0\n          max: 10000",
            "ERR-SCALE-PALETTE-UNRESOLVED",
            id="categorical-vega-scheme-name",
        ),
        pytest.param(
            '          palette: ["#000000", "#808080", "#ffffff", "#ff0000"]\n'
            "          min: 0\n          max: 10000\n          hinge: 50",
            "ERR-SCALE-PALETTE-UNRESOLVED",
            id="even-diverging-list",
        ),
        pytest.param(
            "          palette: editorial-10\n          min: 0\n          max: 10000\n          hinge: 50",
            "ERR-SCALE-PALETTE-UNRESOLVED",
            id="even-named-palette-with-a-hinge",
        ),
    ],
)
def test_a_kpi_whose_scale_palette_the_engine_errors_on_is_that_charts_error_card(
    local_project: Callable[..., FilesystemProject],
    scale: str,
    code: str,
) -> None:
    """The engine refuses these palettes, and the refusal is the chart's error card."""
    rendered = _render(_SCALED.replace("@SCALE@", scale), local_project)
    assert rendered.board_error is None
    assert [e.code for e in rendered.chart_errors] == [code]


def test_a_kpi_scale_palette_may_name_a_continuous_vega_scheme(
    local_project: Callable[..., FilesystemProject],
) -> None:
    rendered = _render(
        _SCALED.replace(
            "@SCALE@",
            "          palette: blues\n          min: 0\n          max: 10000",
        ),
        local_project,
    )
    assert rendered.chart_errors == []


def test_a_kpi_with_notes_is_drawn_and_its_wrapper_carries_them(
    local_project: Callable[..., FilesystemProject],
) -> None:
    rendered = _render(
        _QUERIES
        + """\
charts:
  revenue:
    type: kpi
    query: q
    value: revenue
    notes: Booked revenue only
rows:
  - revenue
""",
        local_project,
    )
    assert rendered.chart_errors == []
    assert isinstance(rendered.output, str)
    assert 'data-chart-notes="Booked revenue only"' in rendered.output


def test_a_bordered_kpi_cards_fill_is_rounded_to_its_border_radius(
    local_project: Callable[..., FilesystemProject],
) -> None:
    rendered = _render(
        _QUERIES
        + """\
charts:
  revenue:
    type: kpi
    query: q
    value: revenue
    style:
      background: "#F6F0E6"
      border:
        width: 3
        color: "#7a3fa0"
        radius: 6
rows:
  - revenue
""",
        local_project,
    )
    assert isinstance(rendered.output, str)
    assert re.search(r'<rect [^>]*rx="6"[^>]*fill="#F6F0E6"', rendered.output)


def test_a_kpi_whose_rows_it_cannot_take_is_that_charts_own_error(
    local_project: Callable[..., FilesystemProject],
) -> None:
    rendered = _render(
        """\
queries:
  q:
    type: values
    rows:
      - {revenue: 1}
      - {revenue: 2}
charts:
  revenue:
    type: kpi
    query: q
    value: revenue
rows:
  - revenue
""",
        local_project,
    )
    assert [e.code for e in rendered.chart_errors] == ["ERR-KPI-MULTIROW"]


def test_a_kpi_written_inline_in_the_layout_is_drawn_under_its_public_id(
    local_project: Callable[..., FilesystemProject],
) -> None:
    rendered = _render(
        _QUERIES
        + """\
rows:
  - type: kpi
    query: q
    value: revenue
    label: Revenue
""",
        local_project,
    )
    assert rendered.chart_errors == []
    assert isinstance(rendered.output, str)
    assert "4.8" in rendered.output


def test_a_kpi_after_a_hidden_placement_of_itself_keys_the_drawn_one_first(
    local_project: Callable[..., FilesystemProject],
) -> None:
    """The engine counts only the placements a board draws, as the layout walk does."""
    rendered = _render(
        _QUERIES
        + """\
charts:
  revenue:
    type: kpi
    query: q
    value: revenue
rows:
  - rows: [revenue]
    visible: false
  - revenue
""",
        local_project,
    )
    assert rendered.chart_errors == []


def test_a_kpi_links_through_the_hosts_link_context(
    local_project: Callable[..., FilesystemProject],
) -> None:
    text = (
        _QUERIES
        + """\
charts:
  revenue:
    type: kpi
    query: q
    value: revenue
    link: reports/revenue
rows:
  - revenue
"""
    )
    run = Run(text, env=build_exec_env(local_project(Path.cwd())))
    rendered = render(
        run.ctx,
        run.ledger,
        format="svg",
        link_context=LinkContext(
            root="/boards", current_board_slug="home", origin="https://charts.example"
        ),
    )
    assert rendered.chart_errors == []
    assert isinstance(rendered.output, str)
    assert 'href="https://charts.example/boards/reports/revenue"' in rendered.output


def test_a_board_card_loads_its_thumbnail_from_the_hosts_link_context(
    local_project: Callable[..., FilesystemProject],
) -> None:
    run = Run(
        "text: '![Spend](/finance/spend)'\n",
        env=build_exec_env(local_project(Path.cwd())),
    )
    rendered = render(
        run.ctx,
        run.ledger,
        format="svg",
        link_context=LinkContext(
            root="/boards",
            current_board_slug="home",
            thumbnail_origin="https://charts.example",
        ),
    )
    assert isinstance(rendered.output, str)
    assert 'href="/boards/finance/spend/t/latest.svg"' in rendered.output


def test_a_kpi_shown_by_a_query_probe_is_drawn_in_its_cell(
    local_project: Callable[..., FilesystemProject],
) -> None:
    rendered = _render(
        _QUERIES
        + """\
  flags:
    type: values
    rows:
      - {show: true}
charts:
  revenue:
    type: kpi
    query: q
    value: revenue
rows:
  - visible:
      query: flags
      column: show
    rows:
      - revenue
""",
        local_project,
    )
    assert rendered.chart_errors == []
    assert isinstance(rendered.output, str)
    assert "4.8" in rendered.output


def test_a_callout_is_measured_and_drawn_in_the_engines_cell(
    local_project: Callable[..., FilesystemProject],
) -> None:
    rendered = _render(
        _CALLOUT + "rows:\n  - cols: [note, note]\n  - note\n", local_project
    )
    assert rendered.chart_errors == []
    assert isinstance(rendered.output, str)
    assert rendered.output.count("Heads up") >= 3


def test_a_callout_placed_in_a_restyling_scope_is_drawn_in_each_scope(
    local_project: Callable[..., FilesystemProject],
) -> None:
    red = "#ff0000"
    rendered = _render(
        _CALLOUT
        + f"""\
rows:
  - note
  - style:
      charts:
        callout:
          background: '{red}'
    rows:
      - note
""",
        local_project,
    )
    assert rendered.board_error is None
    assert isinstance(rendered.output, str)
    cards = re.findall(
        r'<g[^>]*data-chart-id="note"[^>]*>.*?</g>', rendered.output, re.S
    )
    assert len(cards) == 2
    assert red not in cards[0].lower()
    assert red in cards[1].lower()


def test_a_callout_whose_project_image_is_missing_is_its_own_error_card(
    local_project: Callable[..., FilesystemProject],
) -> None:
    rendered = _render(
        _QUERIES
        + """\
charts:
  revenue:
    type: kpi
    query: q
    value: revenue
  note:
    type: callout
    message: "![Logo](images/missing.png)"
rows:
  - cols: [note, revenue]
""",
        local_project,
    )
    assert [e.code for e in rendered.chart_errors] == ["ERR-IMAGE-REF-UNRESOLVED"]


@pytest.mark.parametrize(
    ("chart", "height"),
    [("", 94.0), ("    title: Words\n", 118.0)],
    ids=["untitled", "titled"],
)
def test_a_spark_bar_is_measured_and_drawn_in_the_engines_cell_at_productions_height(
    local_project: Callable[..., FilesystemProject],
    chart: str,
    height: float,
) -> None:
    """The engine sizes the card to these heights."""
    rendered = _render(_spark_bar_board(chart), local_project)
    assert rendered.chart_errors == []
    assert isinstance(rendered.output, str)
    assert 'data-chart-id="s" data-chart-type="spark_bar"' in rendered.output
    assert f'data-chart-height="{height}"' in rendered.output


def test_two_inline_kpis_in_sibling_boards_share_a_public_id_and_each_is_drawn(
    local_project: Callable[..., FilesystemProject],
) -> None:
    rendered = _render(
        _QUERIES
        + """\
rows:
  - rows:
      - query: q
        type: kpi
        value: revenue
  - rows:
      - query: q
        type: kpi
        value: revenue
""",
        local_project,
    )
    assert rendered.chart_errors == []
    assert isinstance(rendered.output, str)
    assert rendered.output.count("4.8") >= 2
