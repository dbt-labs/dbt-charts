"""The package parses YAML with a bounded loader.

``yaml.safe_load`` and ``yaml.SafeLoader`` expand aliases without limit, so a few
hundred bytes a user wrote can cost gigabytes. Parse with
``dbt_charts.core.utils.YAML_LOADER``.
"""

from __future__ import annotations

import ast
from pathlib import Path

import dbt_charts

_UNBOUNDED = frozenset(
    {
        "safe_load",
        "safe_load_all",
        "full_load",
        "unsafe_load",
        "SafeLoader",
        "CSafeLoader",
        "FullLoader",
        "CFullLoader",
        "UnsafeLoader",
        "CUnsafeLoader",
    }
)

# Only files whose YAML is the package's or the local user's own.
_ALLOWED = {
    "agent_api/skill_render.py": "a file in the package",
    "core/registered_views/loader.py": "a file in the package",
    "cloud_client/config.py": "the CLI's own credentials file",
    "telemetry/emitter.py": "telemetry's own state file",
    "telemetry/dbt_project.py": (
        "the local user's own file; telemetry may not import core"
    ),
}


def _names_an_unbounded_loader(node: ast.AST) -> bool:
    return isinstance(node, ast.Call) and any(
        isinstance(part, ast.Attribute)
        and part.attr in _UNBOUNDED
        and isinstance(part.value, ast.Name)
        and part.value.id == "yaml"
        for part in [node.func, *node.args, *(k.value for k in node.keywords)]
    )


def test_no_unbounded_yaml_parse() -> None:
    root = Path(dbt_charts.__file__ or "").parent
    found = {
        path.relative_to(root).as_posix()
        for path in root.rglob("*.py")
        if "tests" not in path.relative_to(root).parts
        and any(
            _names_an_unbounded_loader(node)
            for node in ast.walk(ast.parse(path.read_text(encoding="utf-8")))
        )
    }

    assert found == set(_ALLOWED)
