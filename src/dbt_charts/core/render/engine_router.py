"""Routes a board's drawing between the whole-board engine and the current renderer.

The engine draws the board first. A refusal (`ERR-ENGINE-REFUSED`, for any chart, or
for an input the engine cannot take) sends the whole board down the current path: the
engine lays a board out as a whole, so a board is never split between the two. Every
such fallback is logged with its code, reason and chart and counted
(`routing_counts`). Any other engine error is not a gap: `ERR-INTERNAL` and a crash
raise, and a chart's data error is that chart's error card in the engine's own board,
published to the render's error collector as the current path publishes it. A
board-level user error is logged and counted, then drawn by the current path as the
same error.

The host picks the mode once, at its entry point (`set_engine_mode`, as
`set_surface` is): `auto` (the default) is the routing above, `legacy` never calls the
engine, `engine` raises a refusal as `ERR-ENGINE-REFUSED`. Core reads no environment.
"""

from __future__ import annotations

import json
import logging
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
from dbt_charts.core.diagnostics import ERR_INTERNAL, Diagnostic
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.codes_render import (
    ERR_ENGINE_REFUSED,
    ERR_IMAGE_REF_UNRESOLVED,
)
from dbt_charts.core.execute.cache_backend import ResultRows
from dbt_charts.core.execute.rows_wire import JsonDict, dumps_rows, json_default
from dbt_charts.core.fonts import served_font_files
from dbt_charts.core.render.board_variables import LEGEND_VIEW_PREFIX
from dbt_charts.core.render.chart_diagnostics import stamp_chart_diagnostic
from dbt_charts.core.render.conditions import item_is_drawn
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
    geo_wire,
    has_warning_sink,
    is_board_warning,
    query_cuts,
    record_board_warning,
    record_engine_warnings,
)
from dbt_charts.core.render.engine_cell import (
    EngineBoard,
    board_text_images,
    chart_images,
    current_board,
    engine_link_context,
    failure_wire,
    shaped_fonts,
    unwired_fields,
)
from dbt_charts.core.render.errors import RenderError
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
    error_collector: list[Diagnostic] | None,
) -> str | None:
    """The board's SVG as the engine draws it, or None when the current path draws it
    (the `legacy` mode, an engine refusal in `auto`, or a board-level user error, which
    that path draws as the same error). A chart's data error is that chart's card in
    the SVG, and its diagnostic goes to `error_collector`."""
    mode = _mode
    if mode is EngineMode.LEGACY:
        return None
    engine = current_board()
    _require_plan_under(engine, board, values)
    unsupported = (
        _partial(engine) or _unwired_error(engine) or _unresolved(engine, board)
    )
    if unsupported is not None:
        return _refused(mode, board, None, "ERR-ENGINE-REFUSED", unsupported)
    try:
        rendered = _render(
            engine, board, values, data_as_of, background, grid, margins, embed_fonts
        )
    except _engine.RenderDiagnosticError as exc:
        return _route_error(mode, board, exc)
    # A chart whose data is wrong is its error card, already in the SVG;
    # the rest of the board draws.
    failures: list[Diagnostic] = []
    host_failed = _host_internal(board)
    engine_failed: set[str | None] = set()
    for failure in rendered.diagnostics:
        if failure["code"].startswith("WARN-"):
            continue
        error = engine_error(failure["code"], failure["params"])
        chart = failure["chart"]
        # The engine mirrors a production exception a chart's resolution raised as
        # ERR-INTERNAL: the same text on a chart the host failed the same way is the
        # chart's error card, not the engine's bug.
        mirrored = (
            error.code == ERR_INTERNAL.code
            and chart in host_failed
            and failure["params"].get("message") == host_failed[chart]
        )
        if error.code in (ERR_ENGINE_REFUSED.code, ERR_INTERNAL.code) and not mirrored:
            return _route_error(mode, board, error)
        if mirrored and chart in engine_failed:
            continue
        engine_failed.add(chart)
        if (diagnostic := failure_diagnostic(board, chart, error)) is None:
            return _refused(
                mode,
                board,
                chart,
                ERR_ENGINE_REFUSED.code,
                f"the engine failed the chart {chart!r}, which the board does not hold under that id",
            )
        failures.append(diagnostic)
    if unfailed := host_failed.keys() - engine_failed:
        return _refused(
            mode,
            board,
            None,
            ERR_ENGINE_REFUSED.code,
            f"the chart {sorted(unfailed)[0]!r} failed to resolve and the engine drew it",
        )
    if (unrecordable := _unrecordable(board, rendered)) is not None:
        return _refused(mode, board, None, ERR_ENGINE_REFUSED.code, unrecordable)
    _record_warnings(board, rendered)
    if error_collector is not None:
        error_collector.extend(failures)
    _count("engine", "")
    return rendered.svg


def engine_error(code: str, params: JsonDict) -> _engine.RenderDiagnosticError:
    """The engine's finding `code` with `params`, as the error a host raises for it."""
    error = _engine.RenderDiagnosticError(f"{code}: {params}")
    error.code = code
    error.params = params
    error.cause_params = None
    return error


def failure_diagnostic(
    board: ResolvedBoard, chart: str | None, error: _engine.RenderDiagnosticError
) -> Diagnostic | None:
    """The diagnostic the current renderer publishes for the chart the engine failed (a finding
    of the board's own text, for no chart), or None when the board holds no chart under that id: a chart the host resolved publishes its own
    error, and one it failed to resolve keeps the failure it recorded."""
    if chart is None and error.code == ERR_IMAGE_REF_UNRESOLVED.code:
        # The board's own text (a title or prose image the host could not read) names no chart.
        return chart_data_error(error).to_diagnostic()
    if chart in board.charts:
        return stamp_chart_diagnostic(
            chart_data_error(error), chart, board.charts[chart].source_path
        )
    for nested in _boards(board):
        for item in nested.layout.items:
            failed = item.chart_error
            if failed is not None and failed.identity.id == chart:
                return failed.diagnostic
    return None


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
    draws its error card. A chart whose query failed is the engine's own error, and a
    chart that raised an unexpected exception is one the engine mirrors ([`_host_internal`])."""
    for nested in _boards(board):
        for item in nested.layout.items:
            error = item.chart_error
            if (
                error is not None
                and error.diagnostic.code != ERR_INTERNAL.code
                and error.identity.id not in engine.chart_errors
            ):
                return f"the chart {error.identity.id!r} failed to resolve"
    return None


def _host_internal(board: ResolvedBoard) -> dict[str, str]:
    """The charts the host failed to resolve with an unexpected exception (`ERR-INTERNAL`
    over its text): the engine mirrors those exceptions, and must fail each of them as
    the host did, one it draws being the current renderer's error card."""
    return {
        error.identity.id: error.diagnostic.message.removesuffix(
            f" (element: {error.identity.id})"
        )
        for nested in _boards(board)
        for item in nested.layout.items
        if (error := item.chart_error) is not None
        and error.diagnostic.code == ERR_INTERNAL.code
    }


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


def _default_view(engine: EngineBoard) -> _engine.DefaultView:
    """The default view's rows of every query the plan names in `default_view` (a chart that
    takes category colors, or reads a variable), as `datasets` carries them, or `SameAsRun`
    where the render runs under the defaults. The colors rank from these rows (`plan_board_category_colors`), so a filter changes which rows a
    chart draws and never which color a value owns. A query whose default read fails is
    left out: its chart ranks from the rows it draws, as production does."""
    view = engine.default_view
    if view is None:
        return _engine.DefaultView.SameAsRun()
    found: dict[str, ResultRows] = {}
    for key in engine.plan["default_view"]:
        try:
            found[key] = view.results.execute_query_result(key, view.variables)
        except DbtChartsError:
            continue
    return _engine.DefaultView.Rows(_loaded(found, {}))


def _drawn_boards(
    board: ResolvedBoard, values: VariableValues
) -> Iterator[ResolvedBoard]:
    """The board and every nested one whose text is drawn: a hidden item and a collapsed
    `details:` section draw none (an inactive tab is already empty). A details section whose
    state the values do not name counts as collapsed, so a text it does draw is left for the
    engine to refuse by name."""
    pending = [board]
    for node in pending:
        yield node
        for item in node.layout.items:
            expanded = not item.details_variable or (
                str(values.get(item.details_variable)).lower() == "true"
            )
            if (
                item.board is not None
                and item_is_drawn(item.visible, values)
                and expanded
            ):
                pending.append(item.board)  # noqa: B909 — queue growth: BFS over the board tree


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


def _page_background(
    board: ResolvedBoard, background: str | None
) -> _engine.PageBackground:
    """What paints the page's rectangle: the board's own background when `background` is it
    (no rectangle for a transparent one), else none (`None`) or the fill the caller names."""
    own = None if board.style.background == "transparent" else board.style.background
    if background == own:
        return _engine.PageBackground.Own()
    if background is None:
        return _engine.PageBackground.Transparent()
    return _engine.PageBackground.Override(background)


def _render(
    engine: EngineBoard,
    board: ResolvedBoard,
    values: VariableValues,
    data_as_of: datetime | None,
    background: str | None,
    grid: bool,
    margins: bool,
    embed_fonts: bool,
) -> _engine.RenderedBoard:
    """`_engine.render_board` over this render's run. `data_as_of` is the stalest cache hit
    among the board's queries, which the root's timestamp prints (the render's own instant
    when none hit one). The images are the charts' own and the board text's (read or reported unreadable), and the engine writes the `<style>` from the
    board's emoji mode, its `@font-face` block naming the files a host serves, or carrying the
    bytes of the faces it paints when `embed_fonts` makes the render a standalone export."""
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
    text_images, image_failures = board_text_images(
        [
            (text, nested.base_dir)
            for nested in _drawn_boards(board, values)
            for text in (nested.title, nested.text)
        ]
    )
    images.update(text_images)
    cuts = _truncations(engine, board)
    geo_text, geo_failures = geo_wire(board.charts, engine.chart_errors)
    run = _engine.RunFacts(
        datasets=_loaded(engine.datasets, cuts),
        truncations=query_cuts(engine.plan["queries"]),
        focused_item=engine.item_focus,
        chart_errors={
            **engine.chart_errors,
            **{id: failure_wire(None, e) for id, e in geo_failures.items()},
        },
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
        image_failures=image_failures,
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
        geo=geo_text,
        default_view=_default_view(engine),
    )
    rendered = _engine.render_board(
        _engine.BoardRequest(
            engine.compiled,
            run=run,
            chrome=_engine.Chrome(
                emoji_mode=board.style.emoji_mode,
                background=_page_background(board, background),
                grid=grid,
                margins=margins,
                font_files=served_font_files() if embed_fonts else None,
            ),
            formats=engine.formats,
        ),
        shaped_fonts(),
    )
    if engine.formats:
        engine.drawn_documents = rendered.documents
    return rendered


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
    """The engine's warnings the host records: a chart's error is its card, published apart."""
    return [
        d
        for d in rendered.diagnostics
        if d["code"].startswith("WARN-") and d["code"] not in REPORTED_BY_DETECTORS
    ]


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
        if chart is None and is_board_warning(warning):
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
        if is_board_warning(diagnostic):
            record_board_warning(diagnostic)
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
