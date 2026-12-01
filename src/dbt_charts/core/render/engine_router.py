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
from collections.abc import Callable, Iterable, Iterator, Mapping
from datetime import datetime
from enum import StrEnum

from dbt_charts import _engine
from dbt_charts.core.compile.models.board.normalized import Board, VariableValues
from dbt_charts.core.compile.models.chart.normalized import (
    AreaChart,
    BarChart,
    CalloutChart,
    Chart,
    LineChart,
    ScatterChart,
)
from dbt_charts.core.compile.models.variable.authored import Variable
from dbt_charts.core.compile.template.daterange import (
    current_board_clock,
    parse_daterange_preset,
)
from dbt_charts.core.compile.template.listings import (
    extract_listing_calls,
    listing_pattern_error,
)
from dbt_charts.core.compile.template.output_budget import (
    remaining_template_output_bytes,
)
from dbt_charts.core.diagnostics import (
    ERR_CHART_COLUMN_NOT_IN_RESULT,
    ERR_INTERNAL,
    Diagnostic,
)
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.codes_render import (
    ERR_ENGINE_REFUSED,
    ERR_IMAGE_REF_UNRESOLVED,
)
from dbt_charts.core.execute.cache_backend import ResultRows
from dbt_charts.core.execute.chart_columns import raise_missing_chart_column
from dbt_charts.core.execute.chart_data_provider import ResolveDataProvider
from dbt_charts.core.execute.chart_resolution import chart_x_date_range
from dbt_charts.core.execute.rows_wire import JsonDict, dumps_rows, json_default
from dbt_charts.core.fonts import served_font_files
from dbt_charts.core.render.board_variables import LEGEND_VIEW_PREFIX
from dbt_charts.core.render.chart.automatic_link import automatic_link_candidate
from dbt_charts.core.render.chart.bind_diagnostics import (
    BOUND_CODES,
    bound_diagnostics_wanted,
    record_bound_diagnostics,
)
from dbt_charts.core.render.chart.table_text_lines import record_table_text_lines
from dbt_charts.core.render.chart_diagnostics import stamp_chart_diagnostic
from dbt_charts.core.render.conditions import item_is_drawn
from dbt_charts.core.render.controls import (
    controls_are_interactive,
    ships_page_runtime,
)
from dbt_charts.core.render.engine import (
    REPORTED_BY_DETECTORS,
    chart_data_error,
    chart_truncation,
    geo_wire_of_placed,
    has_chart_sink,
    has_warning_sink,
    query_cuts,
    record_engine_warnings,
)
from dbt_charts.core.render.engine_cell import (
    EngineBoard,
    bind_failure_wire,
    board_text_images,
    chart_images,
    current_board,
    engine_link_context,
    failure_wire,
    shaped_fonts,
    unwired_fields,
)
from dbt_charts.core.render.engine_relay import RelayedWarning, record_relayed_warning
from dbt_charts.core.render.errors import RenderError
from dbt_charts.core.render.variables_resolve import (
    board_variable_defs,
    empty_filters,
)
from dbt_charts.core.render.warnings.chart_facts import record_drawn_charts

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
    compiled: Board,
    results: ResolveDataProvider,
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
    the SVG, and its diagnostic goes to `error_collector`. The bind's diagnostics are
    recorded on every route: from the engine's draw, or, where it did not draw, from
    its bind alone."""
    svg = _engine_svg(
        compiled,
        results,
        values,
        background,
        grid,
        margins,
        embed_fonts,
        data_as_of,
        error_collector,
    )
    if svg is None and bound_diagnostics_wanted():
        record_bound_diagnostics(
            _bind_diagnostics(compiled, results, values, data_as_of)
        )
    return svg


def _bind_diagnostics(
    compiled: Board,
    results: ResolveDataProvider,
    values: VariableValues,
    data_as_of: datetime | None,
) -> list[_engine.CellDiagnostic]:
    """The engine's finished diagnostics for a board it does not draw. Empty where the engine
    cannot bind the board at all: a board-level error from the bind itself is the one the
    engine's draw raised, and the current renderer draws it as its own error. No chart was
    bound, so none is relayed."""
    engine = current_board()
    run = _run_facts(engine, compiled, results, values, data_as_of, bind_only=True)
    try:
        found = _engine.bind_diagnostics(
            _request(engine, compiled, run, None, False, False, False), shaped_fonts()
        )
    except _engine.RenderDiagnosticError:
        return []
    # Production's missing-column error stops that chart's warnings.
    columnless = _missing_columns(compiled, results, values).keys()
    return [d for d in found if d["chart"] not in columnless]


def _engine_svg(
    compiled: Board,
    results: ResolveDataProvider,
    values: VariableValues,
    background: str | None,
    grid: bool,
    margins: bool,
    embed_fonts: bool,
    data_as_of: datetime | None,
    error_collector: list[Diagnostic] | None,
) -> str | None:
    mode = _mode
    if mode is EngineMode.LEGACY:
        return None
    engine = current_board()
    _require_plan_under(engine, compiled, values)
    unsupported = _partial(engine) or _unwired_error(engine)
    if unsupported is not None:
        return _refused(mode, compiled, None, "ERR-ENGINE-REFUSED", unsupported)
    try:
        rendered = _render(
            engine,
            compiled,
            results,
            values,
            data_as_of,
            background,
            grid,
            margins,
            embed_fonts,
        )
    except _engine.RenderDiagnosticError as exc:
        return _route_error(mode, compiled, exc)
    # A chart whose data is wrong is its error card, already in the SVG;
    # the rest of the board draws.
    failures: list[Diagnostic] = []
    handed = _handed_internal(engine)
    engine_failed: set[str | None] = set()
    columnless: set[str | None] = set()
    for failure in rendered.diagnostics:
        if failure["code"].startswith("WARN-"):
            continue
        error = engine_error(failure["code"], failure["params"])
        chart = failure["chart"]
        params = failure["params"]
        # An exception production's resolve raises for one chart (the engine's copy, flagged
        # `raised_by_resolve`), the engine's refusal of a scale palette production's renderer
        # raises on one chart (`raised`), and the unexpected failure the host handed it for a
        # chart (the same text) are that chart's error card, the rest of the board drawn; any
        # other refusal or `ERR-INTERNAL` hands the board back.
        carded = chart is not None and (
            (error.code == ERR_ENGINE_REFUSED.code and params.get("raised") is True)
            or (
                error.code == ERR_INTERNAL.code
                and (
                    params.get("raised_by_resolve") is True
                    or (chart in handed and params.get("message") == handed[chart])
                )
            )
        )
        if error.code in (ERR_ENGINE_REFUSED.code, ERR_INTERNAL.code) and not carded:
            return _route_error(mode, compiled, error)
        if chart is not None and chart in engine_failed:
            continue
        engine_failed.add(chart)
        if error.code == ERR_CHART_COLUMN_NOT_IN_RESULT.code:
            columnless.add(chart)
        if (diagnostic := failure_diagnostic(compiled, engine, chart, error)) is None:
            return _refused(
                mode,
                compiled,
                chart,
                ERR_ENGINE_REFUSED.code,
                f"the engine failed the chart {chart!r}, which the board does not hold under that id",
            )
        logger.warning(
            "engine failed chart %s of board %r, drawing its error card: %s: %s",
            chart,
            compiled.id,
            error.code,
            error,
        )
        failures.append(diagnostic)
    if unfailed := handed.keys() - engine_failed:
        return _refused(
            mode,
            compiled,
            None,
            ERR_ENGINE_REFUSED.code,
            f"the chart {sorted(unfailed)[0]!r} failed unexpectedly and the engine drew it",
        )
    if (unrecordable := _unrecordable(compiled, rendered)) is not None:
        return _refused(mode, compiled, None, ERR_ENGINE_REFUSED.code, unrecordable)
    _record_warnings(rendered)
    # Production's missing-column error stops that chart's warnings.
    record_bound_diagnostics(
        [d for d in rendered.diagnostics if d["chart"] not in columnless]
    )
    for chart_id, lines in rendered.text_lines.items():
        record_table_text_lines(chart_id, lines)
    record_drawn_charts(rendered.chart_facts)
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
    compiled: Board,
    engine: EngineBoard,
    chart: str | None,
    error: _engine.RenderDiagnosticError,
) -> Diagnostic | None:
    """The diagnostic the current renderer publishes for the chart the engine failed, or None
    when the board holds no chart under that id. A finding of the board's own text (a title or
    prose image the host could not read) names no chart."""
    if chart is None and error.code == ERR_IMAGE_REF_UNRESOLVED.code:
        return chart_data_error(error).to_diagnostic()
    placed = _placed(compiled)
    if chart not in placed:
        return None
    failure = chart_data_error(error)
    # The fields the code's template does not use (a SQL position) stay with the host, which
    # holds the error the chart's query raised: they place the diagnostic in its source.
    if chart in engine.chart_failures:
        raised = engine.chart_failures[chart][1]
        if isinstance(raised, DbtChartsError):
            for name, value in raised.fields.items():
                failure.fields.setdefault(name, value)
    return stamp_chart_diagnostic(failure, chart, placed[chart].source_path)


_PLAN_COMPARABLE = frozenset({"bool", "int", "float", "text", "multiselect"})


def _require_plan_under(
    engine: EngineBoard, compiled: Board, values: VariableValues
) -> None:
    """Raise when the plan was made under other values than the caller passed this
    render: the engine draws the plan's values, so it would silently draw the wrong
    view. A default the render moved itself (a hidden first tab) is not the caller's."""
    render_values = engine.plan["variables"]["render"]
    defs = board_variable_defs(compiled)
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
    to the engine, or None: its error does not carry exactly the fields its code
    registers, which the engine's error wire needs. The current renderer draws the
    chart's error card. An unexpected failure (a timeout, a crash) is the chart's
    `ERR-INTERNAL` card the engine draws with its text ([`_handed_internal`])."""
    for _, error in engine.chart_failures.values():
        if isinstance(error, DbtChartsError) and (why := unwired_fields(error)):
            return f"the query error {error.code and error.code.code} {why}"
    return None


def _handed_internal(engine: EngineBoard) -> dict[str, str]:
    """The charts the host handed the engine an unexpected failure for, with the
    `ERR-INTERNAL` text the engine reports them under: the card each draws, not the
    engine's bug."""
    return {
        chart: error.fields["message"]
        if isinstance(error, DbtChartsError) and "message" in error.fields
        else str(error)
        if isinstance(error, DbtChartsError)
        else f"{type(error).__name__}: {error}"
        for chart, (_, error) in engine.chart_failures.items()
        if not isinstance(error, DbtChartsError) or error.code == ERR_INTERNAL
    }


def _partial(engine: EngineBoard) -> str | None:
    """Why a render planned for only some of the board's charts cannot go to the
    engine, or None: it draws every chart its compile holds, not the part the host's
    board is."""
    if engine.only_charts is not None:
        return f"the plan covers only part of the board: {engine.only_charts}"
    return None


def _drawn_boards(board: Board, values: VariableValues) -> Iterator[Board]:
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


def _placed(compiled: Board) -> dict[str, Chart]:
    """Each chart as the layout places it, with its channels bound (`prepare_board` binds
    them on the placed charts, not on `Board.charts`), by id, first placement winning."""
    placed: dict[str, Chart] = {}
    for chart in compiled.placed_charts():
        placed.setdefault(chart.id, chart)
    return placed


def _route_error(
    mode: EngineMode, compiled: Board, exc: _engine.RenderDiagnosticError
) -> None:
    """What an engine error means for the route: a refusal falls back (or raises in
    `engine` mode), `ERR-INTERNAL` always raises, and any other is a user error the
    current renderer draws as it does today (`engine` mode raises it). An `ERR-INTERNAL` flagged
    `raised_by_resolve` is the engine's copy of an exception the current resolve raises
    for one chart, which fails that chart alone; unflagged, it is an engine bug."""
    if exc.code == ERR_ENGINE_REFUSED.code:
        return _refused(
            mode, compiled, exc.params.get("chart_id"), exc.code, str(exc), exc
        )
    raised_by_resolve = exc.params.get("raised_by_resolve") is True
    if (
        exc.code == ERR_INTERNAL.code and not raised_by_resolve
    ) or mode is EngineMode.ENGINE:
        raise chart_data_error(exc) from exc
    _count("user_error", exc.code)
    logger.warning(
        "engine reported %s for board %r (chart %s), drawing it with the current "
        "renderer: %s (%d user errors, %d engine boards so far)",
        exc.code,
        compiled.id,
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


def _listings(
    boards: Iterable[Board], provider: ResolveDataProvider
) -> dict[str, JsonDict]:
    """What each board's `glob_boards` / `glob_folders` calls return, by board id: the
    provider answers each text as the directory of the file it was written in reads it, so
    one text in two directories is two lists."""
    listings: dict[str, JsonDict] = {}
    for board in boards:
        calls = extract_listing_calls(board.text)
        if not calls:
            continue
        if board.base_dir is None:
            raise listing_pattern_error(min(calls), "the text has no file location")
        listings[board.id] = provider.text_listings(
            board.base_dir, frozenset(calls)
        ).model_dump()
    return listings


def _boards(board: Board) -> Iterator[Board]:
    """The board and every board nested below it."""
    yield board
    for item in board.layout.items:
        if item.board is not None:
            yield from _boards(item.board)


def _refused(
    mode: EngineMode,
    compiled: Board,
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
        compiled.id,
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


def _chart_failure(error: DbtChartsError) -> JsonDict:
    """A chart-local failure as the engine's bind takes it: the error's code and text, naming no query."""
    return bind_failure_wire(None, error)


def _page_background(compiled: Board, background: str | None) -> _engine.PageBackground:
    """What paints the page's rectangle: the board's own background when `background` is it
    (no rectangle for a transparent one), else none (`None`) or the fill the caller names."""
    own = (
        None
        if compiled.resolved_style.background == "transparent"
        else compiled.resolved_style.background
    )
    if background == own:
        return _engine.PageBackground.Own()
    if background is None:
        return _engine.PageBackground.Transparent()
    return _engine.PageBackground.Override(background)


def _request(
    engine: EngineBoard,
    compiled: Board,
    run: _engine.RunFacts,
    background: str | None,
    grid: bool,
    margins: bool,
    embed_fonts: bool,
) -> _engine.BoardRequest:
    """`run` drawn as the board's own page: the engine writes the `<style>` from the board's emoji
    mode, its `@font-face` block naming the files a host serves, or carrying the bytes of the faces
    it paints when `embed_fonts` makes the render a standalone export."""
    return _engine.BoardRequest(
        engine.compiled,
        run=run,
        chrome=_engine.Chrome(
            emoji_mode=compiled.resolved_style.emoji_mode,
            background=_page_background(compiled, background),
            grid=grid,
            margins=margins,
            font_files=served_font_files() if embed_fonts else None,
        ),
        formats=engine.formats,
    )


def _render(
    engine: EngineBoard,
    compiled: Board,
    results: ResolveDataProvider,
    values: VariableValues,
    data_as_of: datetime | None,
    background: str | None,
    grid: bool,
    margins: bool,
    embed_fonts: bool,
) -> _engine.RenderedBoard:
    """`_engine.render_board` over this render's run."""
    run = _run_facts(engine, compiled, results, values, data_as_of)
    rendered = _engine.render_board(
        _request(engine, compiled, run, background, grid, margins, embed_fonts),
        shaped_fonts(),
    )
    if engine.formats:
        engine.drawn_documents = rendered.documents
    return rendered


def _run_facts(
    engine: EngineBoard,
    compiled: Board,
    results: ResolveDataProvider,
    values: VariableValues,
    data_as_of: datetime | None,
    *,
    bind_only: bool = False,
) -> _engine.RunFacts:
    """This render's run as the engine reads it. `data_as_of` is the stalest cache hit
    among the board's queries, which the root's timestamp prints (the render's own instant
    when none hit one). The images are the charts' own and the board text's (read, or reported
    unreadable in `image_failures`), and the engine writes the `<style>` from the
    board's emoji mode, its `@font-face` block naming the files a host serves, or carrying the
    bytes of the faces it paints when `embed_fonts` makes the render a standalone export.
    A `bind_only` run draws nothing, so a chart whose image or link cannot be built is failed
    alone instead of raising."""
    render_values = engine.plan["variables"]["render"]
    defs = board_variable_defs(compiled)
    filters = {
        chart_id: found
        for chart_id, chart in _placed(compiled).items()
        if (
            found := empty_filters(
                chart,
                defs,
                values,
                compiled.resolved_style.variables,
            )
        )
    }
    images: dict[str, str] = {}
    chart_errors = engine.bind_chart_errors if bind_only else engine.chart_errors
    for chart_id, chart in _placed(compiled).items():
        try:
            images.update(chart_images(chart))
        except DbtChartsError as error:
            # Production fails that chart alone, as an error card.
            chart_errors = {**chart_errors, chart_id: _chart_failure(error)}
    text_images, image_failures = board_text_images(
        [
            (text, nested.base_dir)
            for nested in _drawn_boards(compiled, values)
            for text in (nested.title, nested.text)
        ]
    )
    images.update(text_images)
    chart_errors = {**_missing_columns(compiled, results, values), **chart_errors}
    link_failures: dict[str, JsonDict] = {}
    links = _links(compiled, results, values, link_failures)
    chart_errors = {**chart_errors, **link_failures}
    geo, geo_failures = (
        ("{}", {}) if bind_only else geo_wire_of_placed(_placed(compiled), chart_errors)
    )
    chart_errors = {
        **chart_errors,
        **{id: failure_wire(None, error) for id, error in geo_failures.items()},
    }
    return _engine.RunFacts(
        datasets=_loaded(engine.datasets, _truncations(engine, compiled)),
        truncations=query_cuts(engine.plan["queries"]),
        focused_item=engine.item_focus,
        chart_errors=chart_errors,
        query_errors={key: str(error) for key, error in engine.errors.items()},
        listings=_listings(
            _boards(compiled) if engine.formats else _drawn_boards(compiled, values),
            results,
        ),
        empty_filters=filters,
        automatic_links=links,
        x_date_ranges={
            chart_id: (start.isoformat(), end.isoformat())
            for chart_id, chart in _placed(compiled).items()
            if isinstance(chart, BarChart)
            and (found := chart_x_date_range(chart, results, values)) is not None
            for start, end in [found]
        },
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
        preset_windows=_preset_windows(compiled, defs, engine),
        geo=geo,
        default_view=_default_view(engine),
    )


def _truncations(engine: EngineBoard, compiled: Board) -> dict[str, str]:
    """The limit that cut each query a table reads, by plan key: its pager says so."""
    cuts: dict[str, str] = {}
    for chart_id, chart in _placed(compiled).items():
        key = engine.plan["chart_queries"][chart_id]["query"]
        cut = chart_truncation(chart.query_name) if chart.type == "table" else None
        if cut is not None and key is not None:
            cuts[key] = str(cut["reason"])
    return cuts


def _missing_columns(
    compiled: Board, results: ResolveDataProvider, values: VariableValues
) -> dict[str, JsonDict]:
    """The wire of each chart whose channel names a column its query's rows lack, by chart id:
    production fails that chart alone, as an error card."""
    failed: dict[str, JsonDict] = {}
    for chart_id, chart in _placed(compiled).items():
        if chart.query_name is None:
            continue
        try:
            rows = results.execute_query(chart.query_name, values)
            cartesian = isinstance(
                chart, (BarChart, LineChart, AreaChart, ScatterChart)
            )
            layers = {
                layer.query: results.execute_query(layer.query, values)
                for layer in (chart.layers if cartesian else ())
                if layer.query
            }
            raise_missing_chart_column(chart, rows, layers)
        except DbtChartsError as error:
            # A chart whose query failed resolved to its error card, which this check does not own.
            if error.code is ERR_CHART_COLUMN_NOT_IN_RESULT:
                failed[chart_id] = _chart_failure(error)
    return failed


def _links(
    compiled: Board,
    results: ResolveDataProvider,
    values: VariableValues,
    failed: dict[str, JsonDict],
) -> dict[str, str]:
    """Each drawn chart's link as resolve gives it: its own `link:` (`false` opts out),
    else the auto-link the board's `links.auto` synthesizes from its data. A link that cannot
    be built fails that chart alone, into `failed`."""
    links: dict[str, str] = {}
    for chart_id, chart in _placed(compiled).items():
        if isinstance(chart, CalloutChart) or chart.link is False:
            continue
        link = chart.link
        if link is None:
            try:
                rows = (
                    results.execute_query(chart.query_name, values)
                    if chart.query_name
                    else []
                )
            except DbtChartsError:
                # A chart whose query failed resolved to its error card, which carries no link.
                continue
            try:
                link = automatic_link_candidate(chart, rows, results)
            except DbtChartsError as error:
                failed[chart_id] = _chart_failure(error)
                continue
        if link:
            links[chart_id] = link
    return links


def _preset_windows(
    compiled: Board, defs: Mapping[str, Variable], engine: EngineBoard
) -> dict[str, list[str]]:
    """Each daterange preset a live menu lists, or a range holds, with the window it
    resolves to today: the date math a runtime does not do."""
    if not controls_are_interactive():
        return {}
    clock = current_board_clock()
    names: set[str] = set(engine.plan["variables"]["presets"].values())
    for var_def in defs.values():
        names.update(
            compiled.resolved_style.variables.presets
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
        if d["code"].startswith("WARN-")
        and d["code"] not in REPORTED_BY_DETECTORS
        and d["code"] not in BOUND_CODES
    ]


def _unrecordable(compiled: Board, rendered: _engine.RenderedBoard) -> str | None:
    """Why the host cannot record the engine's warnings, or None: a warning with no
    sink and no detector, or for no chart where its sink is a chart's, or for a chart the board and the engine's
    boxes do not both hold under that id (an inline chart's box is keyed by its
    position, its warning by its public id), is the current renderer's to report,
    not an error."""
    for warning in _recorded(rendered):
        chart = warning["chart"]
        if not has_warning_sink(warning["code"]):
            return f"the engine warning {warning['code']} has no host sink"
        if chart is None and has_chart_sink(warning["code"]):
            return f"the engine warned {warning['code']} for no chart"
        if chart is not None and (
            chart not in _placed(compiled) or chart not in rendered.boxes
        ):
            return (
                f"the engine warned {warning['code']} for chart {chart!r}, "
                "which the board does not hold under that id"
            )
    return None


def _record_warnings(rendered: _engine.RenderedBoard) -> None:
    """Each chart's warnings into the sinks the current renderer writes them to, after
    `_unrecordable` found every one has a sink and a chart."""
    by_chart: dict[str, list[_engine.CellDiagnostic]] = {}
    for diagnostic in _recorded(rendered):
        if (chart := diagnostic["chart"]) is None:
            record_relayed_warning(
                RelayedWarning(
                    code=diagnostic["code"],
                    chart=None,
                    params=diagnostic["params"],
                    path=diagnostic["path"],
                    field=diagnostic["field"],
                )
            )
        else:
            by_chart.setdefault(chart, []).append(diagnostic)
    for chart_id, diagnostics in by_chart.items():
        record_engine_warnings(
            chart_id,
            rendered.boxes[chart_id]["width"],
            diagnostics,
            None,
            record_warnings=True,
            measuring=False,
            fallback=False,
        )
