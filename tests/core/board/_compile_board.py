"""A board compiled through the engine, as the compile-level authoring tests read it.

``compile_board`` runs ``_engine.compile`` over one board's text (and any files beside it) and
returns the diagnostics a person reads: the refusal's errors, or the compiled board's warnings
and the errors only `dct validate` reports.
"""

from __future__ import annotations

import re
from dataclasses import dataclass, field

from dbt_charts import _engine
from dbt_charts.core.diagnostics.diagnostic import Diagnostic
from dbt_charts.core.engine.compile import wire_diagnostic
from dbt_charts.core.query import sql_analysis


class _Files:
    def __init__(self, files: dict[str, str]) -> None:
        self.files = files

    def read(self, path: str, /) -> str | None:
        return self.files.get(path)

    def list(self, dir: str, /) -> list[str]:
        prefix = f"{dir}/" if dir else ""
        return [
            p
            for p in self.files
            if p.startswith(prefix) and "/" not in p[len(prefix) :]
        ]

    def exists(self, path: str, /) -> bool:
        return path in self.files or any(p.startswith(f"{path}/") for p in self.files)


class _Analyzer:
    def analyze_all(
        self, requests: list[dict[str, str | None]]
    ) -> list[dict[str, object]]:
        return sql_analysis.analyze_all(requests, {})


@dataclass
class CompileOutcome:
    errors: list[Diagnostic] = field(default_factory=list)
    warnings: list[Diagnostic] = field(default_factory=list)
    board: _engine.CompiledBoard | None = None

    @property
    def success(self) -> bool:
        return not self.errors


def compile_board(
    text: str,
    *,
    file: str = "b.yaml",
    extra_files: dict[str, str] | None = None,
) -> CompileOutcome:
    sources = dict.fromkeys(
        {"db", *re.findall(r"source:\s*([A-Za-z_]\w*)", text)}, "{}"
    )
    files = _Files({file: text, **(extra_files or {})})
    try:
        board = _engine.compile(
            files,
            file,
            boards_root=".",
            today="2026-11-06",
            default_theme="clarity",
            html_policy_ceiling=None,
            sources=sources,
            cache_root=(True, "24h", False),
            source_caches={},
            implicit_source=None,
            zones={},
            sql=_Analyzer(),
        )
    except _engine.CompileError as refused:
        return CompileOutcome(
            errors=[wire_diagnostic(d) for d in refused.diagnostics],
            warnings=[wire_diagnostic(d) for d in refused.warnings],
        )
    return CompileOutcome(
        errors=[wire_diagnostic(d) for d in board.validate_findings()],
        warnings=[wire_diagnostic(d) for d in board.diagnostics()],
        board=board,
    )
