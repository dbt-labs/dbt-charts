"""Guard: the board infrastructure must never import ``render``, ``execute`` or ``inspect``.

The infrastructure (config, templates, parsing, queries, sources, models) is the
lower layer; render and execute depend on it, not the reverse. Tach does not
police these files (they sit inside the ``dbt_charts.core`` blanket module), so
this fast, dependency-free guard is the enforcement: an AST walk over those
files asserting no import resolves to ``dbt_charts.core.render``, and none to
``execute`` or ``inspect`` beyond the two accepted debt edges in ``_ACCEPTED_LOWER_LAYER_DEBT``.
"""

from __future__ import annotations

import ast
from pathlib import Path

from .._paths import DBT_CHARTS_PKG_DIR

_CORE_DIR = DBT_CHARTS_PKG_DIR / "core"
_INFRASTRUCTURE_DIRS = (
    "authoring",
    "engine",
    "migrations",
    "models",
    "parse",
    "query",
    "sources",
    "template",
)
_INFRASTRUCTURE_FILES = (
    "config.py",
    "errors.py",
    "file_refs.py",
    "format.py",
    "format_value.py",
    "image_assets.py",
    "import_refs.py",
    "merge.py",
)
_INFRASTRUCTURE = sorted(
    [
        *(f for d in _INFRASTRUCTURE_DIRS for f in (_CORE_DIR / d).rglob("*.py")),
        *(_CORE_DIR / f for f in _INFRASTRUCTURE_FILES),
    ]
)
_FORBIDDEN_PREFIX = "dbt_charts.core.render"
_LOWER_LAYER_FORBIDDEN = ("dbt_charts.core.execute", "dbt_charts.core.inspect")
# Debt, not a precedent: each is real use of a higher layer that has not been relocated.
_ACCEPTED_LOWER_LAYER_DEBT = {
    "core/query/sql_analysis.py": "dbt_charts.core.inspect.query_validator",
    "core/sources/detection.py": "dbt_charts.core.execute.env",
}


def _render_imports(path: Path) -> list[str]:
    tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
    found: list[str] = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            found.extend(
                alias.name
                for alias in node.names
                if alias.name.startswith(_FORBIDDEN_PREFIX)
            )
        elif isinstance(node, ast.ImportFrom) and node.module and node.level == 0:
            if node.module.startswith(_FORBIDDEN_PREFIX):
                found.append(node.module)
    return found


def test_compile_does_not_import_render() -> None:
    violations = {
        str(py_file.relative_to(DBT_CHARTS_PKG_DIR)): imports
        for py_file in _INFRASTRUCTURE
        if (imports := _render_imports(py_file))
    }
    assert not violations, (
        "the board infrastructure must not import dbt_charts.core.render "
        f"(inverts the compile -> render layering): {violations}"
    )


def test_infrastructure_does_not_import_execute_or_inspect_beyond_the_known_debt() -> (
    None
):
    violations = {}
    for py_file in _INFRASTRUCTURE:
        key = str(py_file.relative_to(DBT_CHARTS_PKG_DIR))
        found = [
            module
            for prefix in _LOWER_LAYER_FORBIDDEN
            for module in _imports_with_prefix(py_file, prefix)
            if _ACCEPTED_LOWER_LAYER_DEBT.get(key) != module
        ]
        if found:
            violations[key] = found
    assert not violations, (
        "the board infrastructure must not import execute/ or inspect/ "
        f"(inverts the layering): {violations}"
    )


def _imports_with_prefix(path: Path, prefix: str) -> list[str]:
    tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
    found: list[str] = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            found.extend(
                alias.name for alias in node.names if alias.name.startswith(prefix)
            )
        elif isinstance(node, ast.ImportFrom) and node.module and node.level == 0:
            if node.module.startswith(prefix):
                found.append(node.module)
    return found


def test_compile_dialect_and_sql_guard_edges_are_relocated() -> None:
    """Fast-follow to C1: the dialect/sql_guard/execution-error compile->execute
    edges (parameterized.py's get_dialect/VALID_OPERATORS,
    sql_authoring_lint.py's sql_guard +
    MutatingSqlError/UnparseableSqlError) were relocated below compile
    (dbt_charts.core.dialects, dbt_charts.core.query.sql_guard,
    dbt_charts.core.diagnostics.execution). No compile file should import the old
    dbt_charts.core.execute.{dialects,sql_guard,errors} module paths anymore.

    The remaining compile->execute edges (DbtBackend/
    _read_target_dict in sources.py) are real adapter-class usage, not
    relocatable leaf behavior — still accepted debt, each carrying its own
    `# tach-ignore(...)`. normalize/queries.py's edge left with the
    MetricFlow lowering removal.
    """
    relocated_prefixes = (
        "dbt_charts.core.execute.dialects",
        "dbt_charts.core.execute.sql_guard",
        "dbt_charts.core.execute.errors",
    )
    violations = {
        str(py_file.relative_to(DBT_CHARTS_PKG_DIR)): imports
        for py_file in _INFRASTRUCTURE
        if (
            imports := [
                imp
                for prefix in relocated_prefixes
                for imp in _imports_with_prefix(py_file, prefix)
            ]
        )
    }
    assert not violations, (
        "the board infrastructure must not import the relocated dialects/sql_guard/errors "
        f"modules from dbt_charts.core.execute: {violations}"
    )
