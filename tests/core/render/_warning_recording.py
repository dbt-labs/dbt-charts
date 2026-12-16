"""Run one board through render() and return a warning code's findings, and hold them to the case's
answer in `<stem>_recording.json`. `UPDATE_RECORDINGS=1` rewrites each case's answer from the engine."""

from __future__ import annotations

import json
import os
import tempfile
from pathlib import Path
from typing import Any

import yaml
from filelock import FileLock

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.column_types import TypedRows
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.execute.trivial_local_cache import TrivialDuckDBCache
from dbt_charts.core.render import render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, rows_by_sql, scripted_env, typed_rows

Rows = list[dict[str, Any]]  # type-state: explicit_any — test rows
Case = tuple[dict[str, Any], Rows]  # type-state: explicit_any — authored YAML


def found(case: Case, code: str, width: int = 700) -> list[dict[str, Any]]:
    """The findings of *code* when `case` = (chart fields, rows) renders as chart `c`.

    A case whose fields carry `charts` is a whole board instead.
    """
    fields, rows = case
    if "yaml" in fields:
        return _found_run(fields, rows, code)
    return _findings(_rendered(case, width).warnings, code)


def _rendered(
    case: Case, width: int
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
    run = Run(yaml.safe_dump(board), env=scripted_env(ScriptedBackend(rows)))
    return render(run.ctx, run.ledger, format="svg")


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


def _found_run(spec: dict[str, Any], rows: Rows, code: str) -> list[dict[str, Any]]:
    """A case that shapes the run itself: `yaml` is the whole board text; `ceiling` lowers
    DCT_MAX_ROWS_CEILING; `stopped` makes the scripted fetch stop at that limit; `by_sql` answers each query by a fragment of its sql; `duckdb` runs a real
    source; `controls` renders for a host that can act on them (the filter grid is drawn only then); `cache` shares a persistent cache; `twice` reports the second render."""
    before = os.environ.get("DCT_MAX_ROWS_CEILING")
    if spec.get("ceiling"):
        os.environ["DCT_MAX_ROWS_CEILING"] = str(spec["ceiling"])
    try:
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
                    run = Run(spec["yaml"], env=env, result_cache=cache)
                    rendered = render(
                        run.ctx,
                        run.ledger,
                        format="svg",
                        controls=bool(spec.get("controls")),
                    )
            finally:
                if cache is not None:
                    cache.close()
    finally:
        if before is None:
            os.environ.pop("DCT_MAX_ROWS_CEILING", None)
        else:
            os.environ["DCT_MAX_ROWS_CEILING"] = before
    return _findings(rendered.warnings, code)


def assert_recorded(stem: str, case: str, actual: object) -> None:
    path = Path(__file__).parent / f"{stem}_recording.json"
    if os.environ.get("UPDATE_RECORDINGS") == "1":
        with FileLock(Path(tempfile.gettempdir()) / f"{stem}_recording.lock"):
            answers = json.loads(path.read_text())
            answers[case] = actual
            path.write_text(
                json.dumps(answers, indent=1, sort_keys=True, ensure_ascii=False) + "\n"
            )
        return
    assert actual == json.loads(path.read_text())[case]
