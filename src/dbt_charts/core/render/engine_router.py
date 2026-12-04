"""Draws a board through the whole-board engine.

A refusal (`ERR-ENGINE-REFUSED`, for any chart, or for an input the engine cannot take)
raises: the engine lays a board out as a whole, so a board is never split. `ERR-INTERNAL`
and a crash raise too, and a chart's data error is that chart's error card in the
engine's own board, published to the render's error collector. Core reads no environment.
"""

from __future__ import annotations

import hashlib
import json
import logging
from collections.abc import Generator, Iterable, Mapping
from contextlib import contextmanager
from contextvars import ContextVar
from dataclasses import dataclass, field
from datetime import datetime
from typing import NoReturn, TypedDict

from dbt_charts import _engine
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
from dbt_charts.core.engine.document import DocumentLayout
from dbt_charts.core.engine.host_facts import HostBoard, HostChart, HostVariable
from dbt_charts.core.execute.cache_backend import ResultRows
from dbt_charts.core.execute.chart_data_provider import ResolveDataProvider
from dbt_charts.core.execute.date_range_axis import x_date_ranges
from dbt_charts.core.execute.result_refs import ResultRef
from dbt_charts.core.execute.rows_wire import JsonDict, dumps_rows, json_default
from dbt_charts.core.fonts import served_font_files
from dbt_charts.core.render.board_facts import BoardFacts
from dbt_charts.core.render.board_variables import (
    LEGEND_VIEW_PREFIX,
    current_dropped_variables,
)
from dbt_charts.core.render.chart.automatic_link import (
    automatic_link_candidate,
)
from dbt_charts.core.render.chart.table_text_lines import record_table_text_lines
from dbt_charts.core.render.chart_diagnostics import stamp_chart_diagnostic
from dbt_charts.core.render.controls import (
    controls_are_interactive,
    ships_page_runtime,
)
from dbt_charts.core.render.drawn_orientation import record_drawn_orientations
from dbt_charts.core.render.engine import (
    chart_data_error,
    chart_truncation,
    query_cuts,
)
from dbt_charts.core.render.engine_cell import (
    EngineBoard,
    bind_failure_wire,
    board_text_images,
    current_board,
    failure_wire,
    shaped_fonts,
    unwired_fields,
)
from dbt_charts.core.render.engine_warnings import record_engine_warnings
from dbt_charts.core.render.errors import RenderError
from dbt_charts.core.render.geo.sources import geo_wire
from dbt_charts.core.render.host_checks import callout_images, image_dir
from dbt_charts.core.render.variables_resolve import empty_filters
from dbt_charts.core.template.daterange import (
    current_board_clock,
    parse_daterange_preset,
)
from dbt_charts.core.template.listings import (
    extract_listing_calls,
    listing_pattern_error,
)
from dbt_charts.core.template.output_budget import template_output_state
from dbt_charts.core.template.variables import VariableValues, coerce_multiselect

logger = logging.getLogger(__name__)


class ClockFacts(TypedDict):
    rendered_at: str
    data_as_of: str | None


class LinkFacts(TypedDict):
    root: str
    current_board_slug: str
    origin: str


class HostSettings(TypedDict):
    page_runtime: bool
    interactive_controls: bool
    template_output_bytes: int
    template_output_consumed: int


class RunVariablesFacts(TypedDict):
    values: JsonDict
    presets: dict[str, str]
    overridden: list[str]
    dropped: list[str]


class HostFacts(TypedDict):
    """Every keyword of `_engine.RunFacts` but the rows (`datasets`, `default_view`), in
    JSON-native values: the one place a run's host measurements are built, whether the
    engine draws them here or a browser's engine takes them as JSON."""

    truncations: dict[str, JsonDict]
    focused_item: int | None
    chart_errors: dict[str, JsonDict]
    query_errors: dict[str, str]
    listings: dict[str, JsonDict]
    empty_filters: dict[str, list[tuple[str, str]]]
    automatic_links: dict[str, str]
    x_date_ranges: dict[str, dict[str, tuple[str, str]]]
    fk_column_links: Mapping[str, Mapping[str, str]]
    variables: RunVariablesFacts
    clock: ClockFacts
    link_context: LinkFacts | None
    host: HostSettings
    images: dict[str, str]
    image_failures: dict[str, str]
    builtins: JsonDict
    derived_formats: dict[str, dict[str, str]]
    preset_windows: dict[str, list[str]]
    geo: str


@dataclass(frozen=True)
class CapturedRows:
    """One query's rows as the run drew them: the limit that cut them for a table (else
    None) and the digest of their rows document, which a reader of the result cache checks
    the rows it finds against."""

    cut: str | None
    digest: str


@dataclass
class RunInputCapture:
    """What a render hands the caller of the engine's run as it draws it. The render fills
    `facts` and `routing_key`; `datasets` holds the rows the engine drew from by plan key,
    and `refs` where the result cache holds each (None: the query is not stored);
    `default_datasets` and `default_refs` are the same for the default view's rows (None:
    the run is under the defaults)."""

    facts: HostFacts | None = None
    routing_key: str | None = None
    datasets: dict[str, CapturedRows] = field(default_factory=dict)
    refs: dict[str, ResultRef | None] = field(default_factory=dict)
    default_datasets: dict[str, CapturedRows] | None = None
    default_refs: dict[str, ResultRef | None] = field(default_factory=dict)

    def record_default_view(
        self,
        rows: Mapping[str, ResultRows],
        refs: Mapping[str, ResultRef | None],
    ) -> None:
        """The rows of the default view the run was given, and where the cache holds each."""
        self.default_datasets = {
            key: _rows_digest(result, None) for key, result in rows.items()
        }
        self.default_refs = dict(refs)


_capture: ContextVar[RunInputCapture | None] = ContextVar("_run_input", default=None)


@contextmanager
def capturing_run_input() -> Generator[RunInputCapture]:
    """Renders inside the block record the engine's run into the capture as they draw."""
    capture = RunInputCapture()
    token = _capture.set(capture)
    try:
        yield capture
    finally:
        _capture.reset(token)


def current_run_input() -> RunInputCapture | None:
    return _capture.get()


def _rows_digest(rows: ResultRows, cut: str | None) -> CapturedRows:
    document = dumps_rows(rows.rows, rows.schema, cut)
    return CapturedRows(cut, hashlib.sha256(document.encode()).hexdigest())


def _capture_run_input(
    capture: RunInputCapture,
    engine: EngineBoard,
    facts: BoardFacts,
    results: ResolveDataProvider,
    values: VariableValues,
    data_as_of: datetime | None,
) -> None:
    """The run the engine is about to draw, held in `capture`."""
    if engine.routing_key is None:
        raise RenderError.from_code(
            ERR_INTERNAL, message="the plan the engine draws carries no routing key"
        )
    capture.facts = host_facts(engine, facts, results, values, data_as_of)
    cuts = _truncations(engine, facts)
    capture.datasets = {
        key: _rows_digest(rows, cuts.get(key)) for key, rows in engine.datasets.items()
    }
    capture.routing_key = engine.routing_key()


def _link_context(engine: EngineBoard) -> LinkFacts | None:
    context = engine.link_context
    if context is None:
        return None
    return LinkFacts(
        root=context.root,
        current_board_slug=context.current_board_slug,
        origin=context.origin,
    )


def draw_board_svg(
    facts: BoardFacts,
    results: ResolveDataProvider,
    values: VariableValues,
    background: str | None,
    grid: bool,
    margins: bool,
    spacing: bool,
    embed_fonts: bool,
    data_as_of: datetime | None,
    error_collector: list[Diagnostic] | None,
) -> str:
    """The board's SVG as the engine draws it. A chart's data error is that chart's
    card in the SVG, and its diagnostic goes to `error_collector`; a refusal or an
    engine error that is no one chart's raises."""
    return _engine_svg(
        facts,
        results,
        values,
        background,
        grid,
        margins,
        spacing,
        embed_fonts,
        data_as_of,
        error_collector,
    )


def _engine_svg(
    facts: BoardFacts,
    results: ResolveDataProvider,
    values: VariableValues,
    background: str | None,
    grid: bool,
    margins: bool,
    spacing: bool,
    embed_fonts: bool,
    data_as_of: datetime | None,
    error_collector: list[Diagnostic] | None,
) -> str:
    engine = current_board()
    unsupported = _partial(engine) or _unwired_error(engine)
    if unsupported is not None:
        _refused(unsupported)
    if (capture := current_run_input()) is not None:
        _capture_run_input(capture, engine, facts, results, values, data_as_of)
    try:
        rendered = _render(
            engine,
            facts,
            results,
            values,
            data_as_of,
            background,
            grid,
            margins,
            spacing,
            embed_fonts,
        )
    except _engine.RenderDiagnosticError as exc:
        _route_error(exc)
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
            _route_error(error)
        engine_failed.add(chart)
        if error.code == ERR_CHART_COLUMN_NOT_IN_RESULT.code:
            columnless.add(chart)
        if (diagnostic := failure_diagnostic(facts, engine, chart, error)) is None:
            _refused(
                f"the engine failed the chart {chart!r}, which the board does not hold under that id"
            )
        logger.warning(
            "engine failed chart %s of board %r, drawing its error card: %s: %s",
            chart,
            engine.plan["board_id"],
            error.code,
            error,
        )
        failures.append(diagnostic)
    # A handed failure of a chart the engine draws nowhere (an inactive tab's) has no card, but it is recorded.
    drawn = rendered.horizontal.keys()
    for chart in sorted(handed.keys() - engine_failed - drawn):
        undrawn = engine_error(ERR_INTERNAL.code, {"message": handed[chart]})
        failures.append(
            stamp_chart_diagnostic(chart_data_error(undrawn), chart, f"charts.{chart}")
        )
    if unfailed := (handed.keys() - engine_failed) & drawn:
        _refused(
            f"the chart {sorted(unfailed)[0]!r} failed unexpectedly and the engine drew it"
        )
    # Production's missing-column error stops that chart's warnings.
    record_engine_warnings(rendered.diagnostics, columnless)
    record_drawn_orientations(rendered.horizontal)
    for chart_id, lines in rendered.text_lines.items():
        record_table_text_lines(chart_id, lines)
    if error_collector is not None:
        error_collector.extend(failures)
    return rendered.svg


def engine_error(code: str, params: JsonDict) -> _engine.RenderDiagnosticError:
    """The engine's finding `code` with `params`, as the error a host raises for it."""
    error = _engine.RenderDiagnosticError(f"{code}: {params}")
    error.code = code
    error.params = params
    error.cause_params = None
    return error


def failure_diagnostic(
    facts: BoardFacts,
    engine: EngineBoard,
    chart: str | None,
    error: _engine.RenderDiagnosticError,
) -> Diagnostic | None:
    """The diagnostic published for the chart the engine failed, or None
    when the board holds no chart under that id. A finding of the board's own text (a title or
    prose image the host could not read) names no chart."""
    if chart is None and error.code == ERR_IMAGE_REF_UNRESOLVED.code:
        return chart_data_error(error).to_diagnostic()
    if chart is None or chart not in facts.charts:
        return None
    failure = chart_data_error(error)
    # The fields the code's template does not use (a SQL position) stay with the host, which
    # holds the error the chart's query raised: they place the diagnostic in its source.
    if chart in engine.chart_failures:
        raised = engine.chart_failures[chart][1]
        if isinstance(raised, DbtChartsError):
            for name, value in raised.fields.items():
                failure.fields.setdefault(name, value)
    return stamp_chart_diagnostic(failure, chart, facts.charts[chart]["source_path"])


_PLAN_COMPARABLE = frozenset({"bool", "int", "float", "text", "multiselect"})


def require_plan_under(
    engine: EngineBoard, facts: BoardFacts, values: VariableValues
) -> None:
    """Raise when the plan was made under other values than the caller passed this
    render: the engine draws the plan's values, so it would silently draw the wrong
    view. A default the render moved itself (a hidden first tab) is not the caller's."""
    render_values = engine.plan["variables"]["render"]
    defs = facts.variables
    for name in sorted(engine.overridden & defs.keys()):
        value = values.get(name)
        if value is None:
            continue
        if defs[name]["input"] == "multiselect":
            # The plan narrows a scalar a control wrote back to the one-member list.
            value = coerce_multiselect(value)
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
        if (
            planned["kind"] == "text"
            and isinstance(value, (int, float))
            and not isinstance(value, bool)
        ):
            # A text input holds the text of the number a caller passed for it.
            value = str(value)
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
    registers, which the engine's error wire needs, so the board is refused
    (`ERR-ENGINE-REFUSED`). An unexpected failure (a timeout, a crash) is the chart's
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


def _drawn_boards(
    facts: BoardFacts, values: VariableValues, every_tab: bool
) -> list[HostBoard]:
    """The boards whose text is drawn, root first: a tabs layout draws the pane its variable
    names (every pane when `every_tab`), a collapsed `details:` section draws neither itself
    nor what it nests, nor does a board authored `visible: false`. A section whose state the
    values do not name counts as collapsed, so a text it does draw is left for the engine to
    refuse by name. A condition (`visible: <expression>`) is the engine's to decide, so its
    text is read here."""
    by_id = {board["id"]: board for board in facts.boards}
    drawn = [facts.boards[0]]

    def walk(layout: DocumentLayout) -> None:
        tabs = layout["tabs"]
        shown = None if tabs is None or every_tab else values[tabs["variable"]]
        for index, item in enumerate(layout["items"]):
            if item["kind"] != "board":
                continue
            if tabs is not None and shown is not None and tabs["slugs"][index] != shown:
                continue
            board = by_id[item["id"]]
            if board["hidden"] or (
                board["details_variable"]
                and str(values.get(board["details_variable"])).lower() != "true"
            ):
                continue
            drawn.append(board)
            walk(item["layout"])

    walk(facts.document["layout"])
    return drawn


def _route_error(exc: _engine.RenderDiagnosticError) -> NoReturn:
    """What an engine error means for the board: it raises as the error of the chart it names."""
    raise chart_data_error(exc) from exc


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


def _listings(
    boards: Iterable[HostBoard], provider: ResolveDataProvider
) -> dict[str, JsonDict]:
    """What each board's `glob_boards` / `glob_folders` calls return, by board id: the
    provider answers each text as the directory of the file it was written in reads it, so
    one text in two directories is two lists."""
    listings: dict[str, JsonDict] = {}
    for board in boards:
        calls = extract_listing_calls(board["text"])
        if not calls:
            continue
        if board["base_dir"] is None:
            raise listing_pattern_error(min(calls), "the text has no file location")
        listings[board["id"]] = provider.text_listings(
            board["base_dir"], frozenset(calls)
        ).model_dump()
    return listings


def _refused(reason: str) -> NoReturn:
    raise RenderError.from_code(ERR_ENGINE_REFUSED, message=reason)


def _carried(
    engine: EngineBoard, defs: Mapping[str, HostVariable], values: VariableValues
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


def _request(
    engine: EngineBoard,
    run: _engine.RunFacts,
    background: str | None,
    grid: bool,
    margins: bool,
    spacing: bool,
    embed_fonts: bool,
) -> _engine.BoardRequest:
    """`run` drawn as the board's own page: the engine writes the `<style>` from the board's emoji
    mode, its `@font-face` block naming the files a host serves, or carrying the bytes of the faces
    it paints when `embed_fonts` makes the render a standalone export."""
    return _engine.BoardRequest(
        engine.compiled,
        run=run,
        chrome=_engine.Chrome(
            engine.compiled,
            background=background,
            grid=grid,
            margins=margins,
            spacing=spacing,
            font_files=served_font_files() if embed_fonts else None,
        ),
        formats=engine.formats,
    )


def _render(
    engine: EngineBoard,
    facts: BoardFacts,
    results: ResolveDataProvider,
    values: VariableValues,
    data_as_of: datetime | None,
    background: str | None,
    grid: bool,
    margins: bool,
    spacing: bool,
    embed_fonts: bool,
) -> _engine.RenderedBoard:
    """`_engine.render_board` over this render's run."""
    run = _run_facts(engine, facts, results, values, data_as_of)
    rendered = _engine.render_board(
        _request(engine, run, background, grid, margins, spacing, embed_fonts),
        shaped_fonts(),
    )
    if engine.formats:
        engine.drawn_documents = rendered.documents
    return rendered


def _run_facts(
    engine: EngineBoard,
    facts: BoardFacts,
    results: ResolveDataProvider,
    values: VariableValues,
    data_as_of: datetime | None,
    *,
    bind_only: bool = False,
) -> _engine.RunFacts:
    """This render's run as the engine reads it: `host_facts` over the engine's own
    rows, which `render_board` draws."""
    host = host_facts(engine, facts, results, values, data_as_of, bind_only=bind_only)
    clock = host["clock"]
    link = host["link_context"]
    return _engine.RunFacts(
        datasets=_loaded(engine.datasets, _truncations(engine, facts)),
        truncations={
            key: _engine.QueryCut(**cut) for key, cut in host["truncations"].items()
        },
        focused_item=host["focused_item"],
        chart_errors=host["chart_errors"],
        query_errors=host["query_errors"],
        listings=host["listings"],
        empty_filters=host["empty_filters"],
        automatic_links=host["automatic_links"],
        x_date_ranges=host["x_date_ranges"],
        fk_column_links=host["fk_column_links"],
        variables=_engine.RunVariables(**host["variables"]),
        clock=_engine.Clock(
            rendered_at=clock["rendered_at"],
            data_as_of=_engine.DataAsOf.NoCacheHit()
            if clock["data_as_of"] is None
            else _engine.DataAsOf.At(clock["data_as_of"]),
        ),
        link_context=_engine.LinkContext.Unserved()
        if link is None
        else _engine.LinkContext.Served(**link),
        host=_engine.Host(**host["host"]),
        images=host["images"],
        image_failures=host["image_failures"],
        builtins=host["builtins"],
        derived_formats=host["derived_formats"],
        preset_windows=host["preset_windows"],
        geo=host["geo"],
        default_view=engine.default_view,
    )


def host_facts(
    engine: EngineBoard,
    facts: BoardFacts,
    results: ResolveDataProvider,
    values: VariableValues,
    data_as_of: datetime | None,
    *,
    bind_only: bool = False,
) -> HostFacts:
    """What the host measured about this render's run: every keyword of
    `_engine.RunFacts` but the rows (`datasets`, `default_view`), in JSON-native values.
    `data_as_of` is the stalest cache hit
    among the board's queries, which the root's timestamp prints (the render's own instant
    when none hit one). The images are the charts' own and the board text's (read, or reported
    unreadable in `image_failures`).
    A `bind_only` run draws nothing, so a chart whose image or link cannot be built is failed
    alone instead of raising."""
    render_values = engine.plan["variables"]["render"]
    defs = facts.variables
    dependencies = {
        chart_id: chart["variable_dependencies"]
        for chart_id, chart in facts.document_charts.items()
    }
    drawn = facts.drawn(engine.plan)
    filters = {
        chart_id: found
        for chart_id in drawn
        if (found := empty_filters(dependencies[chart_id], defs, values))
    }
    images: dict[str, str] = {}
    chart_errors = engine.bind_chart_errors if bind_only else engine.chart_errors
    for chart_id, chart in drawn.items():
        try:
            images.update(callout_images(chart, facts.document_charts[chart_id]))
        except DbtChartsError as error:
            # Production fails that chart alone, as an error card.
            chart_errors = {**chart_errors, chart_id: _chart_failure(error)}
    text_images, image_failures = board_text_images(
        [
            (text, image_dir(nested["base_dir"]))
            for nested in _drawn_boards(facts, values, bool(engine.formats))
            for text in (nested["title"], nested["text"])
        ]
    )
    images.update(text_images)
    link_failures: dict[str, JsonDict] = {}
    links = _links(facts, drawn, results, values, link_failures)
    chart_errors = {**chart_errors, **link_failures}
    geo, geo_failures = (
        ("{}", {})
        if bind_only
        else geo_wire(
            {
                chart_id: source
                for chart_id, source in facts.host["geo_sources"].items()
                if chart_id in drawn
            },
            chart_errors,
        )
    )
    chart_errors = {
        **chart_errors,
        **{id: failure_wire(None, error) for id, error in geo_failures.items()},
    }
    template_output_ceiling, template_output_consumed = template_output_state()
    return HostFacts(
        truncations=query_cuts(engine.plan["queries"]),
        focused_item=engine.item_focus,
        chart_errors=chart_errors,
        query_errors={key: str(error) for key, error in engine.errors.items()},
        listings=_listings(
            facts.boards if engine.formats else _drawn_boards(facts, values, False),
            results,
        ),
        empty_filters=filters,
        automatic_links=links,
        x_date_ranges={
            key: {
                column: (start.isoformat(), end.isoformat())
                for column, (start, end) in columns.items()
            }
            for key, columns in x_date_ranges(results, values).items()
        },
        fk_column_links=engine.fk_column_links,
        variables=RunVariablesFacts(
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
            dropped=sorted(current_dropped_variables()),
        ),
        clock=ClockFacts(
            rendered_at=engine.rendered_at.isoformat(),
            data_as_of=None if data_as_of is None else data_as_of.isoformat(),
        ),
        link_context=_link_context(engine),
        host=HostSettings(
            page_runtime=ships_page_runtime(),
            interactive_controls=controls_are_interactive(),
            template_output_bytes=template_output_ceiling,
            template_output_consumed=template_output_consumed,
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
        preset_windows=_preset_windows(facts, defs, engine),
        geo=geo,
    )


def _truncations(engine: EngineBoard, facts: BoardFacts) -> dict[str, str]:
    """The limit that cut each query a table reads, by plan key: its pager says so."""
    cuts: dict[str, str] = {}
    for chart_id, chart in facts.drawn(engine.plan).items():
        key = engine.plan["chart_queries"][chart_id]["query"]
        cut = chart_truncation(key) if chart["type"] == "table" else None
        if cut is not None and key is not None:
            cuts[key] = str(cut["reason"])
    return cuts


def _links(
    facts: BoardFacts,
    drawn: Mapping[str, HostChart],
    results: ResolveDataProvider,
    values: VariableValues,
    failed: dict[str, JsonDict],
) -> dict[str, str]:
    """Each drawn chart's link as resolve gives it: its own `link:` (`false` opts out),
    else the auto-link the board's `links.auto` synthesizes from its data. A link that cannot
    be built fails that chart alone, into `failed`."""
    links: dict[str, str] = {}
    for chart_id, chart in drawn.items():
        link = chart["link"]
        if chart["type"] == "callout" or link is False:
            continue
        if link is None:
            try:
                rows = (
                    results.execute_query(chart["query"], values)
                    if chart["query"]
                    else []
                )
            except DbtChartsError:
                # A chart whose query failed resolved to its error card, which carries no link.
                continue
            try:
                link = automatic_link_candidate(chart_id, facts, rows, results)
            except DbtChartsError as error:
                failed[chart_id] = _chart_failure(error)
                continue
        if isinstance(link, str) and link:
            links[chart_id] = link
    return links


def _preset_windows(
    facts: BoardFacts, defs: Mapping[str, HostVariable], engine: EngineBoard
) -> dict[str, list[str]]:
    """Each daterange preset a live menu lists, or a range holds, with the window it
    resolves to today: the date math a runtime does not do."""
    if not controls_are_interactive():
        return {}
    clock = current_board_clock()
    names: set[str] = set(engine.plan["variables"]["presets"].values())
    for variable in defs.values():
        names.update(
            facts.document["variable_presets"]
            if variable["presets"] is None
            else variable["presets"]
        )
    return {
        name: [
            "" if end is None else end.isoformat()
            for end in parse_daterange_preset(name).window(clock)
        ]
        for name in sorted(names)
    }
