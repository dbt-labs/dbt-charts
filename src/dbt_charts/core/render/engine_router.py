"""Routes a board's drawing between the whole-board engine and the current renderer.

The engine draws the board first. A refusal (`ERR-ENGINE-REFUSED`, for any chart, or
for a render option the engine cannot honor) sends the whole board down the current
path: the engine lays a board out as a whole, so a board is never split between the
two. Every such fallback is logged with its code, reason and chart and counted
(`routing_counts`). Any other engine error is not a gap: `ERR-INTERNAL` and a crash
raise, and a user error is logged and counted, then drawn by the current path as the
same error.

The host picks the mode once, at its entry point (`set_engine_mode`, as
`set_surface` is): `auto` (the default) is the routing above, `legacy` never calls the
engine, `engine` raises a refusal as `ERR-ENGINE-REFUSED`. Core reads no environment.
"""

from __future__ import annotations

import json
import logging
import re
from collections import Counter
from collections.abc import Callable, Iterator, Mapping
from datetime import datetime
from enum import StrEnum

from dbt_charts import _engine
from dbt_charts.core.compile.models.board.normalized import VariableValues
from dbt_charts.core.compile.models.board.resolved import ResolvedBoard
from dbt_charts.core.compile.models.variable.authored import Variable
from dbt_charts.core.compile.template.daterange import (
    current_board_clock,
    parse_daterange_preset,
)
from dbt_charts.core.compile.template.output_budget import (
    remaining_template_output_bytes,
)
from dbt_charts.core.diagnostics import ERR_INTERNAL
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.codes_render import ERR_ENGINE_REFUSED
from dbt_charts.core.execute.cache_backend import ResultRows
from dbt_charts.core.execute.rows_wire import dumps_rows, json_default
from dbt_charts.core.render.board_variables import LEGEND_VIEW_PREFIX
from dbt_charts.core.render.contrast_warning import record_engine_ink_contrast
from dbt_charts.core.render.controls import (
    controls_are_interactive,
    is_flat_export,
    ships_page_runtime,
)
from dbt_charts.core.render.engine import (
    REPORTED_BY_DETECTORS,
    authored_texts,
    chart_data_error,
    chart_truncation,
    has_warning_sink,
    is_board_ink_warning,
    record_engine_warnings,
)
from dbt_charts.core.render.engine_cell import (
    EngineBoard,
    chart_images,
    current_board,
    engine_link_context,
    shaped_fonts,
    unwired_fields,
)
from dbt_charts.core.render.errors import RenderError
from dbt_charts.core.render.font_selection import (
    board_font_face_css,
    painted_italic_families_in,
)
from dbt_charts.core.render.svg_utils import generate_svg_styles
from dbt_charts.core.render.variables_resolve import (
    board_variable_defs,
    empty_filters,
)

logger = logging.getLogger(__name__)

_routed: Counter[str] = Counter()


def _no_observer(route: str, code: str) -> None:
    pass


_observer: Callable[[str, str], None] = _no_observer


def set_route_observer(observer: Callable[[str, str], None]) -> None:
    """Report each board's outcome to `observer(route, code)`: `route` is `engine`,
    `fallback` or `user_error`, and `code` the error code behind the last two
    (empty for `engine`); in `engine` mode refusals raise instead. Set once by the host's entry point, like `set_engine_mode`."""
    global _observer  # noqa: PLW0603 — process-wide deployment setting, like set_surface
    _observer = observer


def _count(route: str, code: str) -> None:
    _routed[route] += 1
    _observer(route, code)


class EngineMode(StrEnum):
    AUTO = "auto"
    ENGINE = "engine"
    LEGACY = "legacy"


# Deliberately process-wide: the mode is deployment configuration, the same for every
# caller of the process, never caller data.
_mode = EngineMode.AUTO


def set_engine_mode(mode: EngineMode) -> None:
    """Declare how this process routes boards; set once by the host's entry point."""
    global _mode  # noqa: PLW0603 — process-wide deployment setting, like set_surface
    _mode = mode


def routing_counts() -> Counter[str]:
    """Boards drawn since the process started, by outcome: `engine`, `fallback` (a refusal) and `user_error`."""
    return Counter(_routed)


def draw_board_svg(
    board: ResolvedBoard,
    values: VariableValues,
    background: str | None,
    grid: bool,
    margins: bool,
    embed_fonts: bool,
    data_as_of: datetime | None,
) -> str | None:
    """The board's SVG as the engine draws it, or None when the current path draws it
    (the `legacy` mode, an engine refusal in `auto`, or an engine user error, which
    that path draws as the same error)."""
    mode = _mode
    if mode is EngineMode.LEGACY:
        return None
    engine = current_board()
    _require_plan_under(engine, board, values)
    unsupported = (
        _unsupported(engine, board, background, grid, margins)
        or _partial(engine)
        or _unwired_error(engine)
        or _unresolved(engine, board)
    )
    if unsupported is not None:
        return _refused(mode, board, None, "ERR-ENGINE-REFUSED", unsupported)
    try:
        rendered = _render(engine, board, values, data_as_of)
    except _engine.RenderDiagnosticError as exc:
        return _route_error(mode, board, exc)
    # A chart the engine cannot draw is reported, not raised: its card is in the SVG.
    for failure in rendered.diagnostics:
        if not failure["code"].startswith("WARN-"):
            error = _engine.RenderDiagnosticError(
                f"{failure['code']}: {failure['params']}"
            )
            error.code = failure["code"]
            error.params = failure["params"]
            error.cause_params = None
            return _route_error(mode, board, error)
    if (unrecordable := _unrecordable(board, rendered)) is not None:
        return _refused(mode, board, None, ERR_ENGINE_REFUSED.code, unrecordable)
    _record_warnings(board, rendered)
    _count("engine", "")
    return _with_embedded_fonts(board, rendered.svg) if embed_fonts else rendered.svg


_PLAN_COMPARABLE = frozenset({"bool", "int", "float", "text", "multiselect"})


def _require_plan_under(
    engine: EngineBoard, board: ResolvedBoard, values: VariableValues
) -> None:
    """Raise when the plan was made under other values than the caller passed this
    render: the engine draws the plan's values, so it would silently draw the wrong
    view. A default the render moved itself (a hidden first tab) is not the caller's."""
    render_values = engine.plan["variables"]["render"]
    defs = board_variable_defs(board)
    for name in sorted(engine.overridden & defs.keys()):
        value = values.get(name)
        if value is None:
            continue
        planned = render_values[name]
        if not isinstance(planned, dict):
            raise RenderError.from_code(
                ERR_INTERNAL,
                message=f"variable {name!r}: the plan holds {planned!r}, not a tagged value",
            )
        # A range or other composite kind has its own plan shape; only the kinds a
        # run value maps onto one-to-one are compared.
        if planned["kind"] not in _PLAN_COMPARABLE:
            continue
        if (passed := _plan_wire(name, value)) != planned:
            raise RenderError.from_code(
                ERR_INTERNAL,
                message=(
                    f"variable {name!r}: the plan was made with {planned} "
                    f"but the render is given {passed}; plan the board under the "
                    "variables it is rendered with"
                ),
            )


def _plan_wire(
    name: str,
    value: object,  # type-state: object_annotation — any run value
) -> dict[str, object]:  # type-state: object_annotation — engine JSON wire shape
    """A passed value as the plan serializes it: also an unset member (`None`) and
    anything `_atom_wire` cannot spell (a date, a Decimal), which the plan holds as
    `str()` text, as `json.dumps(default=str)` writes it."""
    if isinstance(value, (list, tuple)):
        return {"kind": "multiselect", "values": [_plan_wire(name, m) for m in value]}
    if value is None:
        return {"kind": "unset"}
    if not isinstance(value, (bool, int, float, str)):
        return {"kind": "text", "value": str(value)}
    return _atom_wire(name, value)


def _unwired_error(engine: EngineBoard) -> str | None:
    """Why a chart's failure (its query, or its table's foreign-key lookup) cannot go
    to the engine, or None: it failed unexpectedly (a timeout, a crash: the engine would report the `ERR-INTERNAL` it is
    handed as its own bug), or its error does not carry exactly the fields its code
    registers, which the engine's error wire needs. The current renderer draws the
    chart's error card."""
    for _, error in engine.chart_failures.values():
        if not isinstance(error, DbtChartsError) or error.code == ERR_INTERNAL:
            return f"the query failed unexpectedly: {error}"
        if why := unwired_fields(error):
            return f"the query error {error.code and error.code.code} {why}"
    return None


def _partial(engine: EngineBoard) -> str | None:
    """Why a render planned for only some of the board's charts cannot go to the
    engine, or None: it draws every chart its compile holds, not the part the host's
    board is."""
    if engine.only_charts is not None:
        return f"the plan covers only part of the board: {engine.only_charts}"
    return None


def _unresolved(engine: EngineBoard, board: ResolvedBoard) -> str | None:
    """Why a chart the host failed to resolve cannot go to the engine, or None: the
    engine, resolving nothing, draws it as it would any chart, so the current renderer
    draws its error card. A chart whose query failed is the engine's own error."""
    for nested in _boards(board):
        for item in nested.layout.items:
            error = item.chart_error
            if error is not None and error.identity.id not in engine.chart_errors:
                return f"the chart {error.identity.id!r} failed to resolve"
    return None


def _route_error(
    mode: EngineMode, board: ResolvedBoard, exc: _engine.RenderDiagnosticError
) -> None:
    """What an engine error means for the route: a refusal falls back (or raises in
    `engine` mode), `ERR-INTERNAL` always raises, and any other is a user error the
    current renderer draws as it does today (`engine` mode raises it)."""
    if exc.code == ERR_ENGINE_REFUSED.code:
        return _refused(
            mode, board, exc.params.get("chart_id"), exc.code, str(exc), exc
        )
    if exc.code == ERR_INTERNAL.code or mode is EngineMode.ENGINE:
        raise chart_data_error(exc) from exc
    _count("user_error", exc.code)
    logger.warning(
        "engine reported %s for board %r (chart %s), drawing it with the current "
        "renderer: %s (%d user errors, %d engine boards so far)",
        exc.code,
        board.id,
        exc.params.get("chart_id"),
        exc,
        _routed["user_error"],
        _routed["engine"],
    )
    return None


def _unsupported(
    engine: EngineBoard,
    board: ResolvedBoard,
    background: str | None,
    grid: bool,
    margins: bool,
) -> str | None:
    """Why the engine cannot draw this render, or None: it draws the board's own
    background and no debug overlay."""
    own = None if board.style.background == "transparent" else board.style.background
    if grid or margins:
        return "the engine draws no grid or margin overlay"
    if background != own:
        return "the engine draws only the board's own background"
    return None


def _loaded(
    results: Mapping[str, ResultRows], cuts: Mapping[str, str]
) -> _engine.Datasets:
    """`results` as the query results a render draws over, loaded once per result; a query
    a limit cut carries that limit, which its table's pager names."""
    return _engine.Datasets(
        {
            key: _engine.load_rows(dumps_rows(result.rows, result.schema, cuts[key]))
            if key in cuts
            else result.engine_rows
            for key, result in results.items()
        }
    )


def _default_view(engine: EngineBoard, board: ResolvedBoard) -> _engine.DefaultView:
    """The default view's rows of every query a chart that takes category colors, or reads a variable
    (a chart whose own palette dropped the board's scale still moves the ranking), reads, as
    `datasets` carries them, or `SameAsRun` where the render runs under the defaults. The colors
    rank from these rows (`plan_board_category_colors`), so a filter changes which rows a
    chart draws and never which color a value owns. A query whose default read fails is
    left out: its chart ranks from the rows it draws, as production does."""
    view = engine.default_view
    if view is None:
        return _engine.DefaultView.SameAsRun()
    keys: dict[str, None] = {}
    for chart_id, chart in board.charts.items():
        if chart.category_colors or chart.variable_dependencies:
            queries = engine.plan["chart_queries"].get(chart_id)
            if queries is not None:
                keys.update((key, None) for key in (queries["query"],) if key)
    found: dict[str, ResultRows] = {}
    for key in keys:
        try:
            found[key] = view.results.execute_query_result(key, view.variables)
        except DbtChartsError:
            continue
    return _engine.DefaultView.Rows(_loaded(found, {}))


def _boards(board: ResolvedBoard) -> Iterator[ResolvedBoard]:
    """The board and every board nested below it."""
    yield board
    for item in board.layout.items:
        if item.board is not None:
            yield from _boards(item.board)


def _refused(
    mode: EngineMode,
    board: ResolvedBoard,
    chart_id: str | None,
    code: str,
    reason: str,
    exc: _engine.RenderDiagnosticError | None = None,
) -> None:
    if mode is EngineMode.ENGINE:
        if exc is not None:
            raise chart_data_error(exc) from exc
        raise RenderError.from_code(ERR_ENGINE_REFUSED, message=reason)
    _count("fallback", code)
    logger.warning(
        "engine refused board %r (chart %s), drawing it with the current renderer: "
        "%s: %s (%d fallbacks, %d engine boards so far)",
        board.id,
        chart_id,
        code,
        reason,
        _routed["fallback"],
        _routed["engine"],
    )


def _carried(
    engine: EngineBoard, defs: Mapping[str, Variable], values: VariableValues
) -> dict[str, object]:  # type-state: object_annotation — run values
    """The run variables the plan does not hold that the engine interpolates beside
    the board's own: a viewer's URL parameter, and a chart's legend view."""
    return {
        k: v
        for k in engine.overridden
        if (v := values.get(k)) is not None
        and k not in defs
        and k not in engine.builtins
        and v not in ("", [])
        and (not k.startswith("_dct_") or k.startswith(LEGEND_VIEW_PREFIX))
    }


def _atom_wire(
    name: str,
    value: object,  # type-state: object_annotation — any run value
) -> dict[str, object]:  # type-state: object_annotation — engine JSON wire shape
    for kind, python in (("bool", bool), ("int", int), ("float", float), ("text", str)):
        if isinstance(value, python):
            return {"kind": kind, "value": value}
    raise RenderError.from_code(
        ERR_INTERNAL, message=f"variable {name}: no variable value for {value!r}"
    )


_STYLE_BODY = re.compile(r"<style\b[^>]*>(.*?)</style>", re.DOTALL)


def _stylesheet(board: ResolvedBoard) -> str:
    """The body of the `<style>` the current renderer writes into a board's SVG."""
    emoji_mode = board.style.emoji_mode
    sheet = generate_svg_styles(
        emoji_mode=emoji_mode,
        font_face_css=board_font_face_css("", emoji_mode, set(), embed=False),
    )
    found = _STYLE_BODY.search(sheet)
    if found is None:
        raise RenderError.from_code(
            ERR_INTERNAL, message="svg/styles.css writes no <style> element"
        )
    return found.group(1)


def _with_embedded_fonts(board: ResolvedBoard, svg: str) -> str:
    """`svg` with the `@font-face` block `_stylesheet` names served files in swapped for the
    one carrying the bytes of the faces the board paints, as the current renderer writes it."""
    emoji_mode = board.style.emoji_mode
    served = board_font_face_css("", emoji_mode, set(), embed=False)
    if served not in svg:
        raise RenderError.from_code(
            ERR_INTERNAL, message="the engine's stylesheet lost its @font-face block"
        )
    painted = svg.replace(served, "")
    embedded = board_font_face_css(
        painted, emoji_mode, painted_italic_families_in(svg), embed=True
    )
    return svg.replace(served, embedded)


def _render(
    engine: EngineBoard,
    board: ResolvedBoard,
    values: VariableValues,
    data_as_of: datetime | None,
) -> _engine.RenderedBoard:
    """`_engine.render_board` over this render's run. `data_as_of` is the stalest cache hit
    among the board's queries, which the root's timestamp prints (the render's own instant
    when none hit one). The host map it cannot yet supply from the render (`image_failures`) is
    empty, the images are the charts' own, and the stylesheet is the body of the `<style>` the
    current renderer writes, its `@font-face` block naming the files a host serves
    (`_with_embedded_fonts` swaps it for the bytes of a standalone export)."""
    render_values = engine.plan["variables"]["render"]
    defs = board_variable_defs(board)
    filters = {
        chart_id: found
        for chart_id, chart in board.charts.items()
        if (found := empty_filters(chart, defs, values, board.style.variables))
    }
    images: dict[str, str] = {}
    for chart in board.charts.values():
        images.update(chart_images(chart))
    cuts = _truncations(engine, board)
    run = _engine.RunFacts(
        datasets=_loaded(engine.datasets, cuts),
        chart_errors=engine.chart_errors,
        empty_filters=filters,
        automatic_links={id: c.link for id, c in board.charts.items() if c.link},
        fk_column_links=engine.fk_column_links,
        variables=_engine.RunVariables(
            values={
                **{
                    k: v
                    for k, v in render_values.items()
                    if k not in engine.builtins or k in defs or k in engine.overridden
                },
                **{
                    k: _plan_wire(k, v)
                    for k, v in _carried(engine, defs, values).items()
                },
            },
            presets=engine.plan["variables"]["presets"],
            overridden=sorted(engine.overridden),
        ),
        clock=_engine.Clock(
            rendered_at=engine.rendered_at.isoformat(),
            data_as_of=_engine.DataAsOf.NoCacheHit()
            if data_as_of is None
            else _engine.DataAsOf.At(data_as_of.isoformat()),
        ),
        link_context=engine_link_context(engine),
        host=_engine.Host(
            page_runtime=ships_page_runtime(),
            interactive_controls=controls_are_interactive(),
            flat_export=is_flat_export(),
            template_output_bytes=remaining_template_output_bytes(),
        ),
        images=images,
        image_failures={},
        builtins=json.loads(
            json.dumps(
                {
                    k: values[k] if k in engine.overridden and k in values else v
                    for k, v in engine.builtins.items()
                },
                default=json_default,
            )
        ),
        derived_formats=engine.derived_formats,
        preset_windows=_preset_windows(board, defs, engine),
        default_view=_default_view(engine, board),
    )
    return _engine.render_board(
        _engine.BoardRequest(
            engine.compiled,
            run=run,
            chrome=_engine.Chrome(stylesheet=_stylesheet(board)),
        ),
        shaped_fonts(),
    )


def _truncations(engine: EngineBoard, board: ResolvedBoard) -> dict[str, str]:
    """The limit that cut each query a table reads, by plan key: its pager says so."""
    cuts: dict[str, str] = {}
    for chart_id, chart in board.charts.items():
        key = engine.plan["chart_queries"][chart_id]["query"]
        cut = chart_truncation(chart) if chart.chart_type == "table" else None
        if cut is not None and key is not None:
            cuts[key] = str(cut["reason"])
    return cuts


def _preset_windows(
    board: ResolvedBoard, defs: Mapping[str, Variable], engine: EngineBoard
) -> dict[str, list[str]]:
    """Each daterange preset a live menu lists, or a range holds, with the window it
    resolves to today: the date math a runtime does not do."""
    if not controls_are_interactive():
        return {}
    clock = current_board_clock()
    names: set[str] = set(engine.plan["variables"]["presets"].values())
    for var_def in defs.values():
        names.update(
            board.style.variables.presets
            if var_def.presets is None
            else var_def.presets
        )
    return {
        name: [
            "" if end is None else end.isoformat()
            for end in parse_daterange_preset(name).window(clock)
        ]
        for name in sorted(names)
    }


def _recorded(rendered: _engine.RenderedBoard) -> list[_engine.CellDiagnostic]:
    return [d for d in rendered.diagnostics if d["code"] not in REPORTED_BY_DETECTORS]


def _unrecordable(board: ResolvedBoard, rendered: _engine.RenderedBoard) -> str | None:
    """Why the host cannot record the engine's warnings, or None: a warning with no
    sink and no detector, for no chart, or for a chart the board and the engine's
    boxes do not both hold under that id (an inline chart's box is keyed by its
    position, its warning by its public id), is the current renderer's to report,
    not an error."""
    for warning in _recorded(rendered):
        if not has_warning_sink(warning["code"]):
            return f"the engine warning {warning['code']} has no host sink"
        chart = warning["chart"]
        if chart is None and is_board_ink_warning(warning):
            continue
        if chart is None:
            return f"the engine warned {warning['code']} for no chart"
        if chart not in board.charts or chart not in rendered.boxes:
            return (
                f"the engine warned {warning['code']} for chart {chart!r}, "
                "which the board does not hold under that id"
            )
    return None


def _record_warnings(board: ResolvedBoard, rendered: _engine.RenderedBoard) -> None:
    """Each chart's warnings into the sinks the current renderer writes them to, after
    `_unrecordable` found every one has a sink and a chart."""
    by_chart: dict[str, list[_engine.CellDiagnostic]] = {}
    for diagnostic in _recorded(rendered):
        if is_board_ink_warning(diagnostic):
            record_engine_ink_contrast(diagnostic["params"])
        elif (chart := diagnostic["chart"]) is not None:
            by_chart.setdefault(chart, []).append(diagnostic)
    for chart_id, diagnostics in by_chart.items():
        record_engine_warnings(
            chart_id,
            rendered.boxes[chart_id]["width"],
            diagnostics,
            authored_texts(board.charts[chart_id]),
            record_warnings=True,
            measuring=False,
        )
