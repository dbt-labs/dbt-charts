"""Run one board through render() and return a warning code's findings, the shape an oracle table
records from main's Python detector and asserts on both routes."""

from __future__ import annotations

import json
import os
import tempfile
from pathlib import Path
from typing import Any

import yaml

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.column_types import TypedRows
from dbt_charts.core.compile import compile
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.execute.trivial_local_cache import TrivialDuckDBCache
from dbt_charts.core.render import engine_router, render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, rows_by_sql, scripted_env, typed_rows

MODES = [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]

Rows = list[dict[str, Any]]  # type-state: explicit_any — test rows
Case = tuple[dict[str, Any], Rows]  # type-state: explicit_any — authored YAML


def found(
    case: Case, code: str, mode: engine_router.EngineMode, width: int = 700
) -> list[dict[str, Any]]:
    """The findings of *code* when `case` = (chart fields, rows) renders as chart `c`.

    A case whose fields carry `charts` is a whole board instead.
    """
    fields, rows = case
    if "yaml" in fields:
        return _found_run(fields, rows, code, mode)
    return _findings(_rendered(case, mode, width).warnings, code)


def everything(case: Case, mode: engine_router.EngineMode) -> dict[str, Any]:
    """Every chart error code and every warning (code, path, field, message) a plain case renders with."""
    rendered = _rendered(case, mode, 700)
    return {
        "errors": sorted(e.code for e in rendered.chart_errors),
        "warnings": sorted(
            [w.code, w.path, w.field, w.message, dict(w.fields)]
            for w in rendered.warnings
        ),
    }


def _rendered(
    case: Case, mode: engine_router.EngineMode, width: int
) -> Any:  # type-state: explicit_any — a BoardRenderResult
    fields, rows = case
    board = (
        fields
        if "charts" in fields
        else {
            "queries": {"q": {"sql": "SELECT * FROM t", "source": "test_source"}},
            "charts": {"c": {"query": "q", **fields}},
            "rows": ["c"],
            "width": width,
        }
    )
    engine_router.set_engine_mode(mode)
    try:
        result = compile(yaml.safe_dump(board))
        assert result.success and result.board is not None, result.errors
        run = Run(result.board, env=scripted_env(ScriptedBackend(rows)))
        return render(result.board, run.ctx, run.ledger, format="svg")
    finally:
        engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


def _findings(
    warnings: Any, code: str
) -> list[dict[str, Any]]:  # type-state: explicit_any — render warnings
    return [
        {
            "chart": w.chart,
            "path": w.path,
            "field": w.field,
            "message": w.message,
            "fix": w.fix,
            "fields": dict(w.fields),
        }
        | ({"related": [[r.path, r.message] for r in w.related]} if w.related else {})
        for w in warnings
        if w.code == code
    ]


def _found_run(
    spec: dict[str, Any], rows: Rows, code: str, mode: engine_router.EngineMode
) -> list[dict[str, Any]]:
    """A case that shapes the run itself: `yaml` is the whole board text; `ceiling` lowers
    DCT_MAX_ROWS_CEILING; `stopped` makes the scripted fetch stop at that limit; `by_sql` answers each query by a fragment of its sql; `duckdb` runs a real
    source; `cache` shares a persistent cache; `twice` reports the second render."""
    engine_router.set_engine_mode(mode)
    before = os.environ.get("DCT_MAX_ROWS_CEILING")
    if spec.get("ceiling"):
        os.environ["DCT_MAX_ROWS_CEILING"] = str(spec["ceiling"])
    try:
        result = compile(spec["yaml"])
        assert result.success and result.board is not None, result.errors
        with tempfile.TemporaryDirectory() as tmp:
            cache = None
            if spec.get("duckdb"):
                (Path(tmp) / "dbt_charts.yml").write_text(
                    "sources:\n  db:\n    type: duckdb\n"
                )
                env = build_exec_env(FilesystemProject(Path(tmp)))
                if spec.get("cache"):
                    cache = TrivialDuckDBCache(db_path=Path(tmp) / "cache.duckdb")
            elif spec.get("by_sql"):
                env = scripted_env(
                    ScriptedBackend(side_effect=rows_by_sql(spec["by_sql"]))
                )
            elif spec.get("stopped"):
                scripted = typed_rows(rows)
                stopped = TypedRows(
                    scripted.columns,
                    scripted.rows,
                    scripted.types,
                    truncated_reason=spec["stopped"],
                )
                env = scripted_env(ScriptedBackend(side_effect=lambda *_: stopped))
            else:
                env = scripted_env(ScriptedBackend(rows))
            try:
                for _ in range(2 if spec.get("twice") else 1):
                    run = Run(result.board, env=env, result_cache=cache)
                    rendered = render(result.board, run.ctx, run.ledger, format="svg")
            finally:
                if cache is not None:
                    cache.close()
    finally:
        engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
        if before is None:
            os.environ.pop("DCT_MAX_ROWS_CEILING", None)
        else:
            os.environ["DCT_MAX_ROWS_CEILING"] = before
    return _findings(rendered.warnings, code)


def recorded_all(stem: str) -> dict[str, dict[str, Any]]:
    return json.loads((Path(__file__).parent / f"{stem}_main.json").read_text())


def recorded(stem: str) -> dict[str, list[dict[str, Any]]]:
    return json.loads((Path(__file__).parent / f"{stem}_main.json").read_text())
