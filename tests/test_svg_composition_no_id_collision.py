"""Standing guard: two boards on different themes must not share a paint-server id
when their SVGs land in one HTML document (the docs themes page, stacked Cloud
boards).

``url(#id)`` resolves document-wide to the first element carrying that id, so two
boards that define the same id with different content paint the second board with
the first board's gradient, pattern, clip or mask. Identical duplicates are fine.
Sibling of ``test_svg_composition_no_scope_collision.py``, which guards CSS
selectors.
"""

from __future__ import annotations

import re
from collections.abc import Callable
from pathlib import Path

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.config import reset_config
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render

from ._run import Run

_URL_REF_RE = re.compile(r"url\(#([^)]+)\)")
_ELEMENT_RE = re.compile(
    r'<(?P<tag>\w+)(?P<attrs>[^<>]*?\bid="(?P<id>[^"]+)"[^<>]*?)(?:/>|>(?P<body>.*?)</(?P=tag)>)',
    re.DOTALL,
)

_BOARD_YAML = """\
theme: {theme}
title: Board Title
queries:
  q1:
    type: values
    rows:
      - {{x: a, y: p, v: 1}}
      - {{x: a, y: q, v: 5}}
      - {{x: b, y: p, v: 9}}
      - {{x: b, y: q, v: 3}}
charts:
  c1:
    type: heatmap
    query: q1
    x: x
    y: y
    color: v
rows:
  - c1
"""


def setup_function() -> None:
    reset_config()


def teardown_function() -> None:
    reset_config()


def _render_svg(theme: str, local_project: Callable[..., FilesystemProject]) -> str:
    executor = Run(
        _BOARD_YAML.format(theme=theme),
        env=build_exec_env(local_project(Path.cwd())),
    )
    output = render(executor.ctx, executor.ledger, format="svg").output
    assert isinstance(output, str)
    return output


def _referenced_definitions(document: str) -> dict[str, set[str]]:
    """Map each id a ``url(#id)`` points at to the distinct definitions
    (attributes and children) carrying that id across the document."""
    referenced = set(_URL_REF_RE.findall(document))
    definitions: dict[str, set[str]] = {}
    for match in _ELEMENT_RE.finditer(document):
        if match["id"] in referenced:
            definition = f"{match['tag']}{match['attrs']}{match['body'] or ''}"
            definitions.setdefault(match["id"], set()).add(definition)
    return definitions


def test_two_themed_boards_share_no_conflicting_url_target(
    local_project: Callable[..., FilesystemProject],
) -> None:
    clarity_svg = _render_svg("clarity", local_project)
    neon_svg = _render_svg("neon", local_project)
    combined = f"<html><body>{clarity_svg}{neon_svg}</body></html>"

    definitions = _referenced_definitions(combined)
    # Positive control: `assert not conflicting` is also true of an empty dict, so
    # a change to the id format would turn this guard green instead of red.
    gradients = [
        id_
        for id_, bodies in definitions.items()
        if any(body.startswith("linearGradient") for body in bodies)
    ]
    assert gradients, f"expected the heatmap legend's gradient: {sorted(definitions)}"

    conflicting = {
        id_: bodies for id_, bodies in definitions.items() if len(bodies) > 1
    }
    assert not conflicting, f"ids defined differently by the two boards: {conflicting}"
