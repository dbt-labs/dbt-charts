"""Snapshots of the human text `print_diagnostics` renders.

Text only: the structured diagnostics (JSON, LSP, MCP) keep every instance with
its own code, path, range, fix and docs link.
"""

from __future__ import annotations

import re
import tempfile
from pathlib import Path

import duckdb
import pytest

from dbt_charts import _engine
from dbt_charts._docs_site import docs_site_url
from dbt_charts.cli._error_format import render_diagnostics
from dbt_charts.core.diagnostics import (
    Diagnostic,
)
from dbt_charts.core.diagnostics.diagnostic import SourceRange
from dbt_charts.core.engine.compile import (
    engine_compile_standalone,
    refusal_diagnostics,
    wire_diagnostic,
)
from dbt_charts.core.query.normalized import SqlQuery
from dbt_charts.core.sources.models import DuckDBSourceConfig

from .._backend_runner import DuckDBRunner
from .test_engine_restated_text import HOST, TABLE, Files

_DOCS = docs_site_url()


def _refused(text: str) -> list[Diagnostic]:
    try:
        engine_compile_standalone(text)
    except _engine.CompileError as refusal:
        return refusal_diagnostics(refusal)
    raise AssertionError("the engine accepted the board")


def _restated(board: str) -> list[Diagnostic]:
    found = _engine.compile(Files(board), "a.yml", **HOST).diagnostics()
    return [wire_diagnostic(d) for d in found if d["code"].startswith("WARN-RESTATED")]


def _union_order_by_error() -> Diagnostic:
    db = Path(tempfile.mkdtemp()) / "t.duckdb"
    with duckdb.connect(str(db)) as con:
        con.execute("CREATE TABLE t AS SELECT 'a' AS sector, 1 AS n")
    adapter = DuckDBRunner(
        source_config=DuckDBSourceConfig(type="duckdb", path=str(db))
    )
    result = adapter.execute(
        SqlQuery(
            sql="SELECT sector, n FROM t UNION SELECT sector, 2 FROM t "
            "ORDER BY CASE WHEN sector = 'x' THEN 1 ELSE 2 END",
            source="s",
        )
    )
    adapter.close()
    assert result.error is not None
    return result.error.to_diagnostic().model_copy(
        update={"query": "directional_extremes"}
    )


def test_sql_error_names_the_query_and_gives_the_union_advice() -> None:
    text = render_diagnostics([_union_order_by_error()])

    head, fix, _, docs = text.split("\n")
    assert head.startswith(
        "error[ERR-BINDER-QUERY-SHAPE]: Warehouse rejected the shape"
    )
    assert head.endswith("(query: directional_extremes)")
    assert ".." not in head
    assert "columns exist" not in text
    assert fix.startswith("  Fix: ") and "wrap the UNION in a subquery" in fix
    assert docs == (
        f"Docs: ERR-BINDER-QUERY-SHAPE {_DOCS}/reference/errors/queries/#err-binder-query-shape"
    )


def test_validation_error_snapshot() -> None:
    errors = _refused(
        "queries:\n  q: SELECT 1 AS x\ncharts:\n  k:\n    type: kpi\n    query: q\n"
        "    value: x\n    title: Hello\nrows:\n  - k\n"
    )

    text = render_diagnostics(errors)

    head, hint, _, docs = text.split("\n")
    assert head == (
        "error[ERR-EXTRA-FIELD]: Unknown field 'charts.k.title' in board YAML. "
        "Remove it or check the schema for supported keys."
    )
    assert hint.startswith("  Hint: `title:` is not supported on `type: kpi`.")
    assert hint.endswith(
        "Fields accepted on `type: kpi`: alt, glyph, good, id, label, link, notes, "
        "query, style, support, type, value, visible, warnings_ignore."
    )
    assert docs == (
        f"Docs: ERR-EXTRA-FIELD {_DOCS}/reference/errors/board/#err-extra-field"
    )


def test_yaml_syntax_error_snapshot() -> None:
    text = render_diagnostics(_refused("queries:\n  q: [unclosed\ncharts: {\n"))

    assert text.startswith("error[ERR-YAML-SYNTAX]: Invalid YAML syntax")
    assert "\n      charts: {\n  Fix: Fix the line quoted above." in text
    assert text.endswith(
        f"Docs: ERR-YAML-SYNTAX {_DOCS}/reference/errors/errors/#err-yaml-syntax"
    )


def test_restated_keys_collapse_into_one_block_without_fix_or_docs_noise() -> None:
    assert render_diagnostics(_restated(TABLE)) == (
        "3 keys restate a default; delete them:\n"
        "  a.yml:15  `charts.c.style.pagination.page_rows: 7` is already the board's style for this chart type; remove it.\n"
        "  a.yml:18  `charts.c.style.columns.order_id.label: Order ID` is already the header derived from the column name; remove it.\n"
        "  a.yml:19  `charts.c.style.columns.order_id.format: percent` is already the query's `formats:` entry for `order_id`; remove it.\n\n"
        f"Docs: WARN-RESTATED-STYLE {_DOCS}/reference/warnings/board/#warn-restated-style  "
        f"WARN-RESTATED-INFERRED {_DOCS}/reference/warnings/board/#warn-restated-inferred  "
        f"WARN-RESTATED-FORMAT {_DOCS}/reference/warnings/board/#warn-restated-format"
    )


def test_one_warning_per_authored_path_across_restated_codes() -> None:
    style = next(d for d in _restated(TABLE) if d.code == "WARN-RESTATED-STYLE")
    inferred = style.model_copy(
        update={
            "code": "WARN-RESTATED-INFERRED",
            "message": "`charts.c.style.pagination.page_rows: 7` is already the renderer's pick; remove it.",
        }
    )

    text = render_diagnostics([inferred, style])

    assert text.count(style.path or "") == 1
    assert "the board's style for this chart type" in text
    assert text.startswith("1 key restates a default; delete it:")


def test_mixed_errors_and_warnings_print_errors_first() -> None:
    text = render_diagnostics([*_restated(TABLE), _union_order_by_error()])

    assert text.index("error[") < text.index("3 keys restate")
    assert text.count("\nDocs: ") == 1
    assert re.search(
        r"Docs: ERR-BINDER-QUERY-SHAPE \S+  WARN-RESTATED-STYLE \S+  "
        r"WARN-RESTATED-INFERRED \S+  WARN-RESTATED-FORMAT \S+$",
        text,
    )
    assert "Field:" not in text


def test_a_detail_that_repeats_the_message_is_not_printed_again() -> None:
    error = _union_order_by_error()
    assert error.detail is not None and error.detail.rstrip(".") in error.message

    assert "Detail:" not in render_diagnostics([error])


def test_repeated_identical_errors_print_once_with_every_chart() -> None:
    base = _union_order_by_error()
    errors = [base.model_copy(update={"chart": name}) for name in ("a", "b")]

    text = render_diagnostics(errors)

    assert text.count("error[ERR-BINDER-QUERY-SHAPE] x2:") == 1
    assert "  Applies to: a, b" in text


def _restated_style() -> Diagnostic:
    return next(d for d in _restated(TABLE) if d.code == "WARN-RESTATED-STYLE")


def test_two_files_restating_one_path_each_keep_their_warning() -> None:
    def at(file: str) -> Diagnostic:
        return _restated_style().model_copy(
            update={"range": SourceRange(file=file, start_line=2, end_line=2)}
        )

    text = render_diagnostics([at("/p/a.yml"), at("/p/b.yml"), at("/p/a.yml")])

    assert text.startswith("2 keys restate a default; delete them:")


def test_the_render_warning_header_counts_deduped_keys(
    capsys: pytest.CaptureFixture[str],
) -> None:
    from dbt_charts.cli.commands.render import _print_warnings

    warning = _restated_style()

    _print_warnings([warning, warning])

    assert capsys.readouterr().err.startswith("⚠ 1 warning:")
