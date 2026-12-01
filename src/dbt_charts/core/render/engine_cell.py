"""A chart the engine draws in the cell the host sized (`_engine.PreparedBoard.draw`).

The entry binds only the placed chart, but it finds that placement by the layout's own
rules (a `visible:` probe reads its query's result) and fills the card's text from the
board's variables, so a draw needs the render's engine compile and its run as wire texts:
every query result, the error of each chart whose query failed, the variable values and
the clock. `engine_board` holds them for one render, which the engine prepares once, on
its first cell (`EngineBoard.prepared`). `placements`
numbers each drawn chart's placements (`id`, `id#2`, as the engine keys them) in the order
the layout walk reaches them, which is the engine's own document order of drawn charts.
"""

from __future__ import annotations

import dataclasses
import string
from collections import Counter
from collections.abc import Callable, Collection, Generator, Iterable, Mapping
from contextlib import contextmanager
from contextvars import ContextVar
from dataclasses import dataclass
from datetime import datetime
from functools import cache, cached_property
from typing import NamedTuple

from dbt_charts import _engine
from dbt_charts.core.compile.errors import CompilationError
from dbt_charts.core.compile.file_refs import is_local_image
from dbt_charts.core.compile.image_assets import project_images, resolve_image_ref
from dbt_charts.core.compile.markdown_blocks import image_urls
from dbt_charts.core.compile.models.board.normalized import (
    NO_TITLE_SHIFT,
    TitleShift,
    VariableValues,
)
from dbt_charts.core.compile.models.chart.normalized import CalloutChart, Chart
from dbt_charts.core.compile.models.chart.resolved import (
    ResolvedCalloutChart,
    ResolvedChart,
    ResolvedKpiChart,
    ResolvedSparkBarChart,
)
from dbt_charts.core.compile.models.style.resolved import ResolvedStyle
from dbt_charts.core.diagnostics import ERR_INTERNAL
from dbt_charts.core.diagnostics.base import DbtChartsError, displayed_fields
from dbt_charts.core.execute.cache_backend import ResultRows
from dbt_charts.core.execute.category_colors import DefaultView
from dbt_charts.core.execute.link_schema import UnplannedLinkSchemaError
from dbt_charts.core.execute.plan_names import document_keys
from dbt_charts.core.execute.query_plan import ChartQueries, QueryPlan
from dbt_charts.core.execute.query_results import QueryResults
from dbt_charts.core.execute.rows_wire import JsonDict
from dbt_charts.core.fonts import get_fonts_dir
from dbt_charts.core.render.board_links import LinkContext
from dbt_charts.core.render.board_variables import (
    current_board_variables,
    current_variable_defs,
)
from dbt_charts.core.render.controls import ships_page_runtime
from dbt_charts.core.render.engine import (
    authored_texts,
    chart_data_error,
    record_engine_warnings,
)
from dbt_charts.core.render.errors import RenderError
from dbt_charts.core.render.variables_resolve import empty_filters
from mdsvg import parse as parse_markdown


def failed_query(queries: ChartQueries, failed: Collection[str]) -> str | None:
    """The plan key of the first of a chart's queries (its own, then each layer's) that
    failed to run, or None: a chart with one is drawn as its error card, never by the
    engine in a cell."""
    for key in (queries["query"], *queries["layers"]):
        if key is not None and key in failed:
            return key
    return None


# The families the engine draws in the cell production sized; every other family draws
# through `render_native`.
CELL_CHARTS = (ResolvedKpiChart, ResolvedCalloutChart, ResolvedSparkBarChart)


def drawn_in_cell(
    chart: ResolvedChart, queries: ChartQueries, failed: Collection[str]
) -> bool:
    """Whether ``chart`` draws through the engine's cell: a chart of `CELL_CHARTS` none
    of whose queries failed (that chart is its error card)."""
    return isinstance(chart, CELL_CHARTS) and not failed_query(queries, failed)


def _template_params(error: DbtChartsError) -> set[str]:
    if error.code is None:
        raise TypeError(f"{type(error).__name__} carries no code")
    return {
        name
        for _, name, _, _ in string.Formatter().parse(error.code.message_template)
        if name is not None
    }


def _detail(error: DbtChartsError) -> str | None:
    """The warehouse's text: `detail`, or what follows the operation's lead in the message."""
    if error.operation is None:
        return error.detail
    return str(error).removeprefix(_engine.operation_lead(error.operation.value))


def _wire_fields(error: DbtChartsError) -> JsonDict:
    """The values of the template's params an error carries: its `fields`, and the warehouse's
    own text, which `from_code` keeps out of `fields` (it is foreign text a host that persists
    `fields` must not carry) and holds as `detail`. Fields the template does not use
    (a SQL position) stay with the host."""
    wanted = _template_params(error)
    have = {**error.fields, "detail": _detail(error)}
    return {name: have[name] for name in wanted if have.get(name) is not None}


def unwired_fields(error: DbtChartsError) -> str | None:
    """Why the engine's error wire cannot take `error`, or None: the engine words the card
    from the code's template over the wire fields, so it needs every field the template
    names (`query_name` and `chart_id` it stamps itself) and the template over them must be
    the error's own text. An error raised without its fields (`plain_error`), one whose text
    the host extended (a dialect's notes, a memoized error's query suffix), or one whose
    warehouse text a failure-cache replay could not recover, would print differently."""
    params = _template_params(error)
    if error.operation is not None and params != {"detail"}:
        return "carries an operation over a code with other fields"
    if params == {"message"}:
        wired = error.fields["message"] if "message" in error.fields else str(error)
        return _unworded(wired, error)
    fields = _wire_fields(error)
    if missing := params - fields.keys():
        return f"carries no {', '.join(sorted(missing))} field"
    assert error.code is not None
    if error.operation is not None:
        return _unworded(
            _engine.operation_lead(error.operation.value) + str(fields["detail"]), error
        )
    return _unworded(
        error.code.message_template.format(**displayed_fields(fields)), error
    )


def _unworded(text: str, error: DbtChartsError) -> str | None:
    return None if text == str(error) else "carries text its template does not word"


def failure_wire(query_name: str | None, error: DbtChartsError) -> JsonDict:
    """A chart's error as the engine takes it (`engine::host::failure`): its code,
    its template's fields and its message, and the query it ran when that failed. An
    error raised without its template's fields (`plain_error`) can only be a
    `{message}` code, whose one field is the text."""
    if error.code is None:
        raise TypeError(f"{query_name}: {type(error).__name__} carries no code")
    params = _template_params(error)
    fields = (
        {"message": str(error)}
        if params == {"message"} and not params <= error.fields.keys()
        else _wire_fields(error)
    )
    wire: JsonDict = {
        "code": error.code.code,
        "fields": fields,
        "message": str(error),
    }
    if error.operation is not None:
        wire["operation"] = error.operation.value
    if query_name is not None:
        wire["query_name"] = query_name
    return wire


def bind_failure_wire(query_name: str | None, error: DbtChartsError) -> JsonDict:
    """`failure_wire` with exactly the fields the error's code registers, a missing one carrying the error's text."""
    wire = failure_wire(query_name, error)
    registered = _template_params(error)
    given = wire["fields"]
    wire["fields"] = {
        name: given[name] if name in given else str(error) for name in registered
    }
    return wire


@cache
def shaped_fonts() -> _engine.ShapedFonts:
    return _engine.load_shaped_fonts(str(get_fonts_dir()))


@dataclass
class EngineBoard:
    """One render's engine compile and run, and the placements its walk has reached."""

    compiled: _engine.CompiledBoard
    plan: QueryPlan
    datasets: Mapping[str, ResultRows]
    errors: Mapping[str, Exception]
    overridden: frozenset[str]
    # The host's builtin values (directory navigation): the plan echoes them untagged
    # beside the board's variables, and the engine takes only the board's.
    builtins: Mapping[str, object]  # type-state: object_annotation — host values
    rendered_at: datetime
    link_context: LinkContext | None
    only_charts: list[str] | None
    item_focus: int | None = None
    # Each table's foreign-key drill link by column (`fk_table_links`); empty where the render plans none.
    fk_column_links: Mapping[str, Mapping[str, str]] = dataclasses.field(
        default_factory=dict
    )
    # What each table's foreign-key lookup raised, by chart id: the table's error card.
    fk_errors: Mapping[str, Exception] = dataclasses.field(default_factory=dict)
    # The board under its variables' defaults, which ranks the category colors (`DefaultView`); None where the
    # render runs under the defaults.
    default_view: DefaultView | None = None
    # The formats the host read off the dbt columns each query selects (`dbt_column_formats`), by
    # plan key: set where the render resolves, before the engine's first draw reads them.
    derived_formats: dict[str, dict[str, str]] = dataclasses.field(default_factory=dict)
    # The lineage failure of each dbt-reading query, by plan key: it fails the charts reading that query and no others.
    format_errors: dict[str, DbtChartsError] = dataclasses.field(default_factory=dict)
    # The documents the engine's draw also writes (its layout words a percent range at the ticks' precision), and
    # the ones it wrote: none where the draw was refused.
    formats: list[_engine.Format] = dataclasses.field(default_factory=list)
    drawn_documents: list[str] | None = None

    @cached_property
    def query_keys(self) -> dict[str, str]:
        return document_keys(self.compiled)

    @cached_property
    def chart_failures(self) -> dict[str, tuple[str | None, Exception]]:
        """Each failed chart's query name and error: its query's execute error, else
        its table's foreign-key lookup error, which names no query."""
        failures: dict[str, tuple[str | None, Exception]] = {}
        for chart, queries in self.plan["chart_queries"].items():
            key = failed_query(queries, self.errors.keys())
            if key is not None:
                failures[chart] = (key, self.errors[key])
            elif chart in self.fk_errors:
                failures[chart] = (None, self.fk_errors[chart])
            elif queries["query"] in self.format_errors:
                failures[chart] = (
                    queries["query"],
                    self.format_errors[queries["query"]],
                )
        return failures

    @cached_property
    def chart_errors(self) -> dict[str, JsonDict]:
        """The error of each failed chart, as the engine takes it."""
        return self._chart_errors(failure_wire)

    @cached_property
    def bind_chart_errors(self) -> dict[str, JsonDict]:
        """`chart_errors` for a bind that draws nothing: an error the engine's error wire cannot take as it is
        (`unwired_fields`) keeps its code and its text, and a field its code registers but it lacks carries
        that text. The chart is failed either way, and the bind reads no more of it."""
        return self._chart_errors(bind_failure_wire)

    def _chart_errors(
        self, wire: Callable[[str | None, DbtChartsError], JsonDict]
    ) -> dict[str, JsonDict]:
        return {
            chart: wire(
                key,
                error
                if isinstance(error, DbtChartsError)
                else RenderError.from_unexpected(error),
            )
            for chart, (key, error) in self.chart_failures.items()
        }

    def run_facts(self) -> _engine.RunFacts:
        """What this render measured about its run, as a cell or a document reads it."""
        return _engine.RunFacts(
            datasets=_engine.Datasets(
                {key: result.engine_rows for key, result in self.datasets.items()}
            ),
            truncations={},
            focused_item=self.item_focus,
            chart_errors=self.chart_errors,
            empty_filters={},
            automatic_links={},
            x_date_ranges={},
            fk_column_links={},
            variables=_engine.RunVariables(
                values={
                    name: value
                    for name, value in self.plan["variables"]["render"].items()
                    if name not in self.builtins
                },
                presets=self.plan["variables"]["presets"],
                overridden=sorted(self.overridden),
            ),
            clock=_engine.Clock(
                rendered_at=self.rendered_at.isoformat(),
                data_as_of=_engine.DataAsOf.NoCacheHit(),
            ),
            link_context=engine_link_context(self),
            host=_engine.Host(
                page_runtime=ships_page_runtime(),
                interactive_controls=False,
                template_output_bytes=UNLIMITED_TEMPLATE_OUTPUT,
            ),
            images={},
            image_failures={},
            builtins={},
            derived_formats=self.derived_formats,
            preset_windows={},
            geo="{}",
            default_view=_engine.DefaultView.SameAsRun(),
        )

    @cached_property
    def prepared(self) -> _engine.PreparedBoard:
        """The engine's board and run, prepared on the first cell the render draws and
        shared by every later one. A board the engine refuses raises
        `RenderDiagnosticError`, and is tried again on the next cell."""
        return _engine.PreparedBoard(self.compiled, self.run_facts(), shaped_fonts())

    def document(self, format: _engine.Format) -> str:
        """This render's board as the document `format` names, written by the engine: by the draw
        when it was asked for it, else without one."""
        if self.drawn_documents is not None:
            for asked, written in zip(self.formats, self.drawn_documents, strict=True):
                if asked is format:
                    return written
        return _engine.render_documents(self.compiled, self.run_facts(), format)


UNLIMITED_TEMPLATE_OUTPUT = 2**64 - 1
"""A host's cell has no template output budget to cross."""


def engine_link_context(engine: EngineBoard) -> _engine.LinkContext:
    """The host's link context as the engine takes it."""
    context = engine.link_context
    if context is None:
        return _engine.LinkContext.Unserved()
    return _engine.LinkContext.Served(
        context.root, context.current_board_slug, context.origin
    )


_current: ContextVar[EngineBoard | None] = ContextVar("_engine_board", default=None)


@contextmanager
def engine_board(board: EngineBoard) -> Generator[None]:
    """`board` is what the engine draws from for the rest of the render."""
    token = _current.set(board)
    try:
        yield
    finally:
        _current.reset(token)


def note_derived_formats(by_key: Mapping[str, dict[str, str]]) -> None:
    """The formats `by_key` (plan key -> column -> format) the render in progress gives the engine's
    queries; outside an engine render, nothing."""
    engine = _current.get()
    if engine is None:
        return
    if "prepared" in engine.__dict__:
        raise RenderError.from_code(
            ERR_INTERNAL,
            message="a cell was drawn before the render's derived formats were set",
        )
    engine.derived_formats.update(by_key)


def note_format_errors(by_key: Mapping[str, DbtChartsError]) -> None:
    """The lineage failures `by_key` (plan key -> error) of the render in progress; outside an engine render,
    nothing."""
    engine = _current.get()
    if engine is None:
        return
    engine.format_errors.update(by_key)


def current_board() -> EngineBoard:
    board = _current.get()
    if board is None:
        raise RenderError.from_code(
            ERR_INTERNAL, message="a chart is drawn by the engine outside a render"
        )
    return board


def in_cell(chart: ResolvedChart) -> bool:
    """`drawn_in_cell` for ``chart`` in the render in progress."""
    if not isinstance(chart, CELL_CHARTS):
        return False
    board = current_board()
    return drawn_in_cell(
        chart, board.plan["chart_queries"][chart.id], board.errors.keys()
    )


_placed: ContextVar[Counter[str] | None] = ContextVar("_placed", default=None)


@contextmanager
def placements() -> Generator[None]:
    """A layout walk: each chart it reaches takes the next key of its placements."""
    token = _placed.set(Counter())
    try:
        yield
    finally:
        _placed.reset(token)


def next_placement(chart_id: str) -> str:
    """The key of `chart_id`'s next placement in the layout walk: `id`, then `id#2`."""
    placed = _placed.get()
    if placed is None:
        raise RenderError.from_code(
            ERR_INTERNAL, message="a chart is placed outside a layout walk"
        )
    placed[chart_id] += 1
    n = placed[chart_id]
    return chart_id if n == 1 else f"{chart_id}#{n}"


def placement_ordinal(chart_id: str, placement: str) -> int:
    """The number of `chart_id`'s placement keyed `placement` (`id` 0, `id#2` 1), which
    the engine scopes the ids it mints by."""
    if placement == chart_id:
        return 0
    prefix = f"{chart_id}#"
    if not placement.startswith(prefix):
        raise RenderError.from_code(
            ERR_INTERNAL, message=f"{placement!r} is not a placement of {chart_id!r}"
        )
    return int(placement.removeprefix(prefix)) - 1


class CellArgs(NamedTuple):
    """What `PreparedBoard.draw` takes after the placement, for one chart's cell."""

    empty_filters: list[tuple[str, str]]
    automatic_link: str | None
    width: float
    height: float | None
    inset: tuple[float, float, float, float]
    title_shift: tuple[float, float]
    images: dict[str, str]


def cell_args(
    chart: ResolvedChart,
    board_style: ResolvedStyle,
    width: float,
    height: float | None,
    padding: Mapping[str, float] | None,
    title_shift: TitleShift,
) -> CellArgs:
    """The cell a placement's sizing gives ``chart``: `width` and `height` (none, or 0,
    is the chart's own) with the `padding` `render_native` draws it inside (a card the
    slot was shrunk by, which its background reaches back over), under the cols-row
    `title_shift`, naming the filters that reach the chart when it has nothing to show
    (`empty_filters`), with the link production resolved for it (`automatic_link`: the
    engine reads it only for a chart that authors none), with the `data:` URI of each project image its text writes
    (`images`): the engine reads no files."""
    values = current_board_variables()
    if values is None:
        raise RenderError.from_code(
            ERR_INTERNAL,
            message="a chart is drawn in its cell outside a board's variables",
        )
    return CellArgs(
        empty_filters(chart, current_variable_defs(), values, board_style.variables),
        chart.link,
        width,
        height if height else None,
        (0.0, 0.0, 0.0, 0.0)
        if padding is None
        else (padding["left"], padding["right"], padding["top"], padding["bottom"]),
        (title_shift.title_dy, title_shift.body_dy),
        chart_images(chart),
    )


def chart_images(chart: ResolvedChart | Chart) -> dict[str, str]:
    """Each project image ``chart``'s text writes, as `project_images` reads it from the
    project in scope: a callout's title and message are its only markdown. Images are
    written out in the authored text (`check_images_written_out`), so the compiled
    callout names the same ones its resolved text does."""
    if not isinstance(chart, (ResolvedCalloutChart, CalloutChart)):
        return {}
    texts = [chart.message] if chart.title is None else [chart.title, chart.message]
    return {
        ref: url
        for text in texts
        for ref, url in project_images(text, chart.base_dir).items()
    }


def board_text_images(
    texts: Iterable[tuple[str, str | None]],
) -> tuple[dict[str, str], dict[str, str]]:
    """The project images the boards' own titles and text write: each as the `data:` URI
    the host read, else why it could not (`reason` of `ERR-IMAGE-REF-UNRESOLVED`), which the
    engine words as the error marker standing where the image was. `texts` is each text with
    the directory of the file it was written in. An image a template builds is the engine's
    to refuse by name, so one that names a template is left out, and so is a reference two
    directories read differently: the engine keys an image by what the text wrote, so it
    cannot draw each its own, and refuses the board by name."""
    read: dict[str, set[tuple[str, str]]] = {}
    for markdown, base_dir in texts:
        for ref in image_urls(list(parse_markdown(markdown))):
            if not is_local_image(ref) or "{{" in ref or "{%" in ref:
                continue
            try:
                outcome = ("uri", resolve_image_ref(ref, base_dir))
            except CompilationError as exc:
                outcome = ("reason", str(exc.fields["reason"]))
            read.setdefault(ref, set()).add(outcome)
    settled = {ref: next(iter(found)) for ref, found in read.items() if len(found) == 1}
    return (
        {ref: value for ref, (kind, value) in settled.items() if kind == "uri"},
        {ref: value for ref, (kind, value) in settled.items() if kind == "reason"},
    )


def _draw(placement: str, args: CellArgs) -> _engine.RenderedCell:
    """The engine's draw of the chart placed as `placement` in the cell `args`; an
    engine error, a refusal included, raises `ChartDataError`."""
    try:
        return current_board().prepared.draw(placement, *args)
    except _engine.RenderDiagnosticError as exc:
        raise chart_data_error(exc) from exc


def draw_in_cell(chart: ResolvedChart, placement: str, args: CellArgs) -> str:
    """The `<svg>` of the chart placed as `placement`, drawn by the engine in the cell
    `args`. Its warnings are recorded; an engine error, a refusal included, raises
    `ChartDataError`."""
    cell = _draw(placement, args)
    record_engine_warnings(
        chart.id,
        args.width,
        cell.diagnostics,
        authored_texts(chart),
        record_warnings=True,
        measuring=False,
        fallback=False,
    )
    return cell.svg


def measure_in_cell(
    chart: ResolvedChart,
    board_style: ResolvedStyle,
    width: float,
    padding: Mapping[str, float] | None,
) -> float:
    """The height the engine draws ``chart`` at in a cell `width` wide with no height of
    its own, inside the `padding` the slot is shrunk by (`cell_args`): sizing's measure
    of a chart `in_cell`, drawn by its first placement. A sizing probe records no
    warning; an engine error raises `ChartDataError`."""
    args = cell_args(chart, board_style, width, None, padding, NO_TITLE_SHIFT)
    cell = _draw(chart.id, args)
    record_engine_warnings(
        chart.id,
        width,
        cell.diagnostics,
        authored_texts(chart),
        record_warnings=False,
        measuring=True,
        fallback=False,
    )
    return cell.height


def fk_table_links(
    plan: QueryPlan,
    compiled: _engine.CompiledBoard,
    results: QueryResults,
    variables: VariableValues,
) -> tuple[dict[str, dict[str, str]], dict[str, Exception]]:
    """Each drawn table's foreign-key drill links the way the resolve applies them
    (`_table.py`): none on the one column that identifies a row. The second is what
    each failed lookup raised, which fails its chart in the resolve. Only the
    charts the link pass plans are asked, as it asks them (`with_link_schema`)."""
    from dbt_charts.core.compile.resolve.chart.link_keys import (  # noqa: PLC0415
        plan_link_keys,
    )
    from dbt_charts.core.render.chart.automatic_link import (  # noqa: PLC0415
        fetch_column_rows_for_link,
        fk_column_links,
        table_fk_targets,
    )

    links: dict[str, dict[str, str]] = {}
    failed: dict[str, Exception] = {}
    for chart, name, query in table_fk_targets(plan, compiled):
        try:
            results.execute_query(name, variables)
        except Exception:  # noqa: BLE001 — a chart whose rows cannot be read fails in the resolve before any lookup
            continue
        try:
            found = fk_column_links(query, results.link_schema)
            if not found:
                continue
            identity = frozenset(
                str(key["name"])
                for key in plan_link_keys(
                    fetch_column_rows_for_link(results.link_schema, query)
                )
            )
        except (DbtChartsError, UnplannedLinkSchemaError) as exc:
            failed[chart] = exc
            continue
        protected = identity if len(identity) == 1 else frozenset()
        links[chart] = {k: v for k, v in found.items() if k not in protected}
    return links, failed
