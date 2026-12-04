"""Render one chart as a one-chart board through the public render entry, for tests that
assert on its SVG or its diagnostics."""

from collections.abc import Mapping
from typing import Any

import yaml

from dbt_charts.core.render.render_result import RenderResult

from ._svg_render import render_board_svg_result


def one_chart_board(
    chart: Mapping[str, Any],  # type-state: explicit_any — authored chart YAML
    rows: list[dict[str, Any]],  # type-state: explicit_any — test rows
    *,
    width: float | None = None,
    style: Mapping[str, Any]
    | None = None,  # type-state: explicit_any — board style YAML
    board: Mapping[str, Any]
    | None = None,  # type-state: explicit_any — extra board keys
) -> str:
    """The YAML of a board that places `chart` (authored chart keys, no `query`) over a
    `values` query of `rows`. `width` is the board's own width, `style` its `style:`
    block and `board` any further board keys (`title`, `variables`, `queries`)."""
    document: dict[str, Any] = {  # type-state: explicit_any — authored board YAML
        "queries": {"q": {"type": "values", "rows": rows}},
        "charts": {"c": {**chart, "query": "q"}},
        "rows": ["c"],
    }
    if width is not None:
        document["width"] = width
    if style is not None:
        document["style"] = dict(style)
    document.update(board or {})
    return yaml.safe_dump(document, sort_keys=False)


def render_chart_result(
    chart: Mapping[str, Any],  # type-state: explicit_any — authored chart YAML
    rows: list[dict[str, Any]],  # type-state: explicit_any — test rows
    *,
    width: float | None = None,
    style: Mapping[str, Any]
    | None = None,  # type-state: explicit_any — board style YAML
    board: Mapping[str, Any]
    | None = None,  # type-state: explicit_any — extra board keys
    variables: dict[str, Any] | None = None,  # type-state: explicit_any — run values
    controls: bool = False,
) -> RenderResult:
    """`one_chart_board` rendered to SVG: the output, `chart_errors` and `warnings`."""
    return render_board_svg_result(
        one_chart_board(chart, rows, width=width, style=style, board=board),
        controls=controls,
        variables=variables,
    )


def render_chart_svg(
    chart: Mapping[str, Any],  # type-state: explicit_any — authored chart YAML
    rows: list[dict[str, Any]],  # type-state: explicit_any — test rows
    *,
    width: float | None = None,
    style: Mapping[str, Any]
    | None = None,  # type-state: explicit_any — board style YAML
    board: Mapping[str, Any]
    | None = None,  # type-state: explicit_any — extra board keys
    variables: dict[str, Any] | None = None,  # type-state: explicit_any — run values
    controls: bool = False,
) -> str:
    """The SVG of `one_chart_board`."""
    output = render_chart_result(
        chart,
        rows,
        width=width,
        style=style,
        board=board,
        variables=variables,
        controls=controls,
    ).output
    assert isinstance(output, str)
    return output
