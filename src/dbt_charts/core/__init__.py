"""dbt charts Core Engine.

This module provides the core compilation, execution, and rendering
functionality for dbt charts dashboards.

Submodules:
    - compile/: Transform YAML → Board
    - execute/: Execute queries and fetch data
    - render/: Transform Board + data → output
    - serve/: HTTP server for dashboard serving
    - inspect/: Database inspection and profiling
    - validate: Validation utilities

High-Level API:
    >>> from pathlib import Path
    >>> from dbt_charts.cli.filesystem_project import FilesystemProject
    >>> from dbt_charts.core.board import render_dashboard
    >>> from dbt_charts.core.execute.env import make_exec_env
    >>> from dbt_charts.core.project import InMemoryBoard
    >>> project = FilesystemProject(Path.cwd())
    >>> result = render_dashboard(
    ...     board=InMemoryBoard(yaml_content, path=None),
    ...     project=project,
    ...     env=make_exec_env(project=project),
    ...     result_cache=None,
    ...     format="html",
    ... )
"""

from __future__ import annotations

import importlib
from typing import TYPE_CHECKING, Any

if TYPE_CHECKING:
    # Import-time-only: PEP 562 __getattr__ below resolves these lazily at
    # runtime, so `import dbt_charts.core.<anything>` (this file runs first,
    # always) doesn't eagerly pull in the whole compile/execute/render stack
    # just for this convenience re-export.
    from dbt_charts.core import validate as validate
    from dbt_charts.core.execute import ExecutionError as ExecutionError
    from dbt_charts.core.render import RenderError as RenderError

# `render` is deliberately NOT re-exported here: it collides with the
# `dbt_charts.core.render` submodule, which Python's import machinery binds onto
# this package, so a lazy alias would flip from function to module depending on
# import order. Import it from `dbt_charts.core.render`.
__all__ = [
    # Execute
    "ExecutionError",
    # Render
    "RenderError",
    # Validate
    "validate",
]

_LAZY_ATTRS: dict[str, tuple[str, str]] = {
    "validate": ("dbt_charts.core", "validate"),
    "ExecutionError": ("dbt_charts.core.execute", "ExecutionError"),
    "RenderError": ("dbt_charts.core.render", "RenderError"),
}


def __getattr__(name: str) -> Any:
    try:
        module_path, attr_name = _LAZY_ATTRS[name]
    except KeyError:
        raise AttributeError(f"module {__name__!r} has no attribute {name!r}") from None
    if module_path == __name__ and attr_name == name:
        # "validate" is a submodule of this very package, not another
        # module's attribute — import it directly to avoid recursing back
        # into this __getattr__.
        module = importlib.import_module(f"{__name__}.{attr_name}")
    else:
        module = getattr(importlib.import_module(module_path), attr_name)
    globals()[name] = module  # cache: repeated access is O(1) and `is` identity holds
    return module


def __dir__() -> list[str]:
    return sorted(set(globals()) | set(_LAZY_ATTRS))
