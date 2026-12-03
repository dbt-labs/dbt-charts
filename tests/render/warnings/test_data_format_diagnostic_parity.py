"""Regression: `--format data|json|text|yaml` must report the same diagnostics
as `--format svg` — every format renders the same board once, then chooses
what to emit, so the measurement-warning family and chart-error detection
must not diverge by format.
"""

from __future__ import annotations

from collections import Counter
from collections.abc import Callable
from pathlib import Path

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.compile.models.board.normalized import Board
from dbt_charts.core.compile.models.query.normalized import AnyQuery
from dbt_charts.core.diagnostics import ERR_CHART_PAINTED_NO_MARKS
from dbt_charts.core.diagnostics.codes_render import WARN_TABLE_HEADER_EXTRA_WRAP
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render
from dbt_charts.core.render.render_result import RenderResult

from ..._run import Run

_DATA_FORMATS = ("json", "text", "yaml", "data")

# A header pinned into a column too narrow for it needs three lines —
# reliably fires WARN-TABLE-HEADER-EXTRA-WRAP on svg.
_WIDE_COLUMNS: list[tuple[str, str]] = [
    ("region", "EMEA"),
    ("product_line", "Ingestion Cloud"),
    ("customer_segment", "Mid-Market"),
    ("order_channel", "Partner Reseller"),
    ("fulfillment_status", "Partially Shipped"),
    ("net_revenue", "2,013,880"),
    ("gross_margin", "51.2%"),
    ("units_shipped", "24,553"),
    ("return_rate", "2.1%"),
    ("last_order_date", "2025-11-04"),
]


def _header_wrap_table_board() -> str:
    rows = [dict(_WIDE_COLUMNS) for _ in range(4)]
    body = "\n".join(
        "      - {" + ", ".join(f"{k}: '{v}'" for k, v in row.items()) + "}"
        for row in rows
    )
    return (
        "title: T\n"
        "queries:\n  q:\n    type: values\n    rows:\n" + body + "\n"
        "charts:\n  t:\n    query: q\n    type: table\n    style:\n"
        "      preferred_width: 800\n"
        "      columns:\n"
        "        fulfillment_status:\n"
        "          width: 50\n"
        "rows:\n  - t\n"
    )


def _no_marks_board() -> str:
    # One coordinate field and no size: the engine draws no mark.
    return (
        "title: T\n"
        "queries:\n"
        "  q:\n"
        "    type: values\n"
        "    rows:\n"
        "      - {la: 40.0, val: 10}\n"
        "      - {la: 41.0, val: 20}\n"
        "charts:\n"
        "  b: {query: q, type: point_map, latitude: la, projection: mercator}\n"
        "rows:\n"
        "  - b\n"
    )


def _build_executor(
    board: Board,
    query_registry: dict[str, AnyQuery],
    project: FilesystemProject,
) -> Run:
    return Run(
        board,
        env=build_exec_env(project),
    )


def test_measurement_warnings_have_parity_across_formats(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    """svg and every data format must agree on the *count* of each warning
    code — not just the set of codes present (WARN-CHART-TITLE-TRUNCATED was
    partially suppressed: present on both sides, but fewer instances on data).
    """
    result = compile_board(_header_wrap_table_board())
    assert result.success, result.errors
    board = result.board
    assert board is not None
    project = local_project(tmp_path)

    def _codes(format: str) -> Counter[str]:
        executor = _build_executor(board, result.query_registry, project)
        output = render(board, executor.ctx, executor.ledger, format=format)
        return Counter(w.code for w in output.warnings)

    svg_codes = _codes("svg")
    # `assert svg_codes` alone only proves *some* warning fired — data-family
    # warnings (zero rows, query truncation) already reached data formats
    # before render() drew every format, so that guard would pass even if the
    # svg-only measurement family this test targets stayed suppressed.
    assert WARN_TABLE_HEADER_EXTRA_WRAP.code in svg_codes, (
        f"fixture must fire WARN-TABLE-HEADER-EXTRA-WRAP on svg, got {svg_codes}"
    )

    for format in _DATA_FORMATS:
        data_codes = _codes(format)
        assert data_codes == svg_codes, (
            f"format={format!r} diagnostic counts diverge from svg: "
            f"{data_codes} != {svg_codes}"
        )


def test_painted_no_marks_error_reported_on_data_format_same_as_svg(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    """A chart that paints no marks despite nonzero data must error identically
    regardless of output format — the data path must not report success on a
    chart the svg path treats as a genuine rendering failure.
    """
    result = compile_board(_no_marks_board())
    assert result.success, result.errors
    board = result.board
    assert board is not None
    project = local_project(tmp_path)

    def _render(format: str) -> RenderResult:
        executor = _build_executor(board, result.query_registry, project)
        return render(board, executor.ctx, executor.ledger, format=format)

    svg_result = _render("svg")
    svg_errors = {e.code for e in svg_result.chart_errors}
    assert ERR_CHART_PAINTED_NO_MARKS.code in svg_errors
    # svg's payload IS the drawing: the no-marks error is exactly what
    # invalidates it, so payload_errors must equal chart_errors here.
    assert svg_result.payload_errors == svg_result.chart_errors

    for format in _DATA_FORMATS:
        data_result = _render(format)
        data_errors = {e.code for e in data_result.chart_errors}
        assert ERR_CHART_PAINTED_NO_MARKS.code in data_errors, (
            f"format={format!r} did not report ERR-CHART-PAINTED-NO-MARKS"
        )
        # The bar chart's data-format walk succeeds (it never draws) — a
        # chart that painted no marks but walked fine does not invalidate a
        # data-bearing payload, so payload_errors must stay empty even though
        # the draw-only error is still reported in chart_errors above.
        assert data_result.payload_errors == [], (
            f"format={format!r} payload_errors should be empty for a "
            f"draw-only failure, got {data_result.payload_errors}"
        )
