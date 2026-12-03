"""Type stub for the PyO3 extension `dbt_charts._engine` (crate at libs/chart-svg/python)."""

from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any, NotRequired, Protocol, TypedDict

class RenderDiagnostic(TypedDict):
    code: str
    params: dict[str, Any]

class AnchoredDiagnostic(RenderDiagnostic):
    # Where a draw anchored it in the board file, and the column it names.
    path: NotRequired[str | list[str] | None]
    field: NotRequired[str | None]

class DiagnosticRelated(TypedDict):
    path: str | None
    message: str

class CompileDiagnostic(TypedDict):
    """A compile finding or refusal: where it sits (`path`, `range` as
    `{file, start_line, end_line, columns?}`, `related` as `[{path?, range?, message}]`) in
    Python's wire shape; `message` and `fix` are rendered from `code` and `params`, and a
    `source_needle` rides in `params`."""

    code: str
    params: dict[str, Any]
    level: str
    related: list[dict[str, Any]]
    path: NotRequired[str]
    range: NotRequired[dict[str, Any]]
    hint: NotRequired[str]
    field: NotRequired[str]

class RenderDiagnosticError(ValueError):
    code: str
    params: dict[str, Any]
    cause_params: dict[str, Any] | None

class Rows:
    """One query result parsed by the engine, shared by every call that draws from it."""

class ProjectFiles(Protocol):
    def read(self, path: str, /) -> str | None: ...
    def list(self, dir: str, /) -> list[str]: ...
    def exists(self, path: str, /) -> bool: ...

class CompileError(ValueError):
    """A refusal: its `diagnostics` are coded and located as a compile finding is."""

    diagnostics: list[CompileDiagnostic]
    # The non-fatal findings gathered before the refusal, such as a migration notice.
    warnings: list[CompileDiagnostic]

class CompiledBoard:
    """A board compiled in Rust. Opaque: no board model crosses to Python.

    `validate_findings` are the errors only `dct validate` reports; compile accepts the board."""

    def diagnostics(self) -> list[CompileDiagnostic]: ...
    def suppressed_diagnostics(self) -> list[CompileDiagnostic]: ...
    def index_json(self) -> str: ...
    def chart_facts_json(self) -> str:
        """`{public chart id: {fact: value}}`: what the board's cascade decides about each chart,
        with no data (`ChartFacts` in `bind::board`)."""
        ...
    def host_facts_json(self) -> str: ...
    def document_json(self) -> str: ...
    def validate_findings(self) -> list[CompileDiagnostic]: ...
    def locate(
        self, path: str, query: str | None, fields: dict[str, Any]
    ) -> dict[str, Any] | None:
        """Where a finding raised after compile sits in the board file: the wire range
        (`file`, `start_line`, `end_line`, `columns?`), or None when `path` (Python's grammar,
        the chart type tag dropped) resolves nowhere. `query` is the query a failure names;
        `fields` may carry `source_needle` and `sql_line`, `sql_start_col`, `sql_end_col`,
        `sql_line_text`, which narrow a literal block scalar. A malformed path is a ValueError."""

class SqlAnalyzer(Protocol):
    """The host's SQL analysis: one call per compile, one outcome per request, in request order.
    It resolves each request's `source` to a dialect itself, so it holds the source registry."""

    def analyze_all(
        self, requests: list[dict[str, str | None]]
    ) -> list[dict[str, Any]]: ...

# A `cache:` layer as the host sends it: (enabled, ttl, prefetch), each None where the scope
# authors nothing. `cache_root` is the project's, `source_caches` each declared source's.
CacheLayer = tuple[bool | None, str | None, bool | None]

def compile(
    files: ProjectFiles,
    path: str | None,
    *,
    boards_root: str,
    today: str,
    default_theme: str,
    html_policy_ceiling: str | None,
    sources: dict[str, str],
    cache_root: CacheLayer,
    source_caches: dict[str, CacheLayer],
    implicit_source: str | None,
    zones: dict[str, tuple[str, str | None]],
    sql: SqlAnalyzer | None = None,
    named: bool = False,
    markdown_metadata_table: bool = False,
    focus: Focus | None = None,
    text: str | None = None,
    anchor: str | None = None,
) -> CompiledBoard: ...
def index(
    files: ProjectFiles,
    path: str,
    *,
    boards_root: str,
    today: str,
    sources: list[str],
    implicit_source: str | None,
) -> str: ...
def plan(
    board: CompiledBoard,
    given: str,
    builtins: str,
    now_epoch: int,
    all_queries: bool,
    active_tab_only: bool,
    strict: bool,
    only_charts: list[str] | None,
) -> str:
    """The QueryPlan JSON (`core/execute/query_plan.py`). `chart_queries` and `variable_queries` name
    the plan key of each shown chart's and variable's queries; they cover only what is planned."""
    ...

class RenderedBoard:
    svg: str
    charts: dict[str, str]
    diagnostics: list[CellDiagnostic]
    boxes: dict[str, dict[str, float]]
    # What each cartesian chart's bind decided, by public chart id: `y_axis`,
    # `line_mark_connect`, `stacks_series`, `horizontal`, `panel_axes` (`field`, `values`: the canonical strings of the rows' values, in panel order).
    chart_facts: dict[str, dict[str, Any]]
    # Finished lines the plain-text rendering adds under a chart, by public chart id; placed verbatim.
    text_lines: dict[str, list[str]]
    width: float
    height: float
    documents: list[str]

class CellDiagnostic(RenderDiagnostic):
    chart: str | None
    # Where the finding sits in the board (`charts.c.y`), the other places it names and the data column it is about; as the
    # engine raised them.
    path: str | None
    related: list[DiagnosticRelated]
    field: str | None

class RenderedCell:
    svg: str
    height: float
    diagnostics: list[CellDiagnostic]

class ShapedFonts: ...

def load_shaped_fonts(fonts_dir: str) -> ShapedFonts: ...

class Datasets:
    """The query results of a run by plan key, from the `Rows` `load_rows` parsed (shared, not copied)."""

    def __init__(self, rows: dict[str, Rows]) -> None: ...

class DataAsOf:
    """The oldest cache hit among the board's queries, which the root's timestamp prints."""

    class NoCacheHit(DataAsOf):
        def __init__(self) -> None: ...

    class At(DataAsOf):
        def __init__(self, instant: str) -> None: ...  # RFC 3339

class Format:
    """A document the host asks for beside the picture, with the cap on the rows it embeds per query."""

    class Json(Format):
        def __init__(self, max_rows_per_query: int) -> None: ...

    class Yaml(Format):
        def __init__(self, max_rows_per_query: int) -> None: ...

    class Data(Format):
        def __init__(self, max_rows_per_query: int) -> None: ...

    class Text(Format):
        def __init__(self, max_rows_per_query: int) -> None: ...

class LinkContext:
    """The host's link context: `Served` when it serves boards."""

    class Unserved(LinkContext):
        def __init__(self) -> None: ...

    class Served(LinkContext):
        def __init__(self, root: str, current_board_slug: str, origin: str) -> None: ...

class Focus:
    """What the host renders alone, if not the whole board: one chart or one top-level layout
    item (a markdown fence). The compile narrows to it."""

    class Chart(Focus):
        name: str
        def __init__(self, name: str) -> None: ...

    class Item(Focus):
        index: int
        def __init__(self, index: int) -> None: ...

class DefaultView:
    """The rows of the queries a colored chart reads under the board's variable defaults, which rank
    the category colors: `SameAsRun` when the render runs under them."""

    class SameAsRun(DefaultView):
        def __init__(self) -> None: ...

    class Rows(DefaultView):
        def __init__(self, datasets: Datasets) -> None: ...

class Clock:
    def __init__(
        self, *, rendered_at: str, data_as_of: DataAsOf
    ) -> None: ...  # RFC 3339

class Host:
    """Whether the host ships the page runtime, acts on the controls it draws,
    the board's template output ceiling and what the host already drew from it."""

    def __init__(
        self,
        *,
        page_runtime: bool,
        interactive_controls: bool,
        template_output_bytes: int,
        template_output_consumed: int,
    ) -> None: ...

class RunVariables:
    """The values `plan` returned (`{name: tagged value}`, in declaration order), its
    `variables.presets`, the names the caller set and the names whose value the host
    dropped as outside their options."""

    values: dict[str, Any]

    def __init__(
        self,
        *,
        values: Mapping[str, Any],
        presets: Mapping[str, str],
        overridden: list[str],
        dropped: list[str],
    ) -> None: ...

class QueryCut:
    """A query a row or byte limit cut short: `reason` is `max_rows` or `max_result_bytes`, `kept_row_count`
    the rows that survived, `upstreams` the `{{ queries.X.cache }}` queries a composed result was built from."""

    def __init__(
        self,
        *,
        query_name: str,
        reason: str,
        kept_row_count: int,
        upstreams: list[str],
    ) -> None: ...

class RunFacts:
    """What the host measured about one render. `truncations` is `{plan key: QueryCut}`; `chart_errors` is `{chart id: execute error}`;
    `empty_filters` `{chart id: [(label, text)]}`; `automatic_links` `{chart id: link}`; `x_date_ranges` `{chart id: (start, end)}` ISO dates of the range a bar's x is proven filtered to;
    `images` / `image_failures` the project images the board's text writes and why the others failed;
    `truncations` the queries the host cut, `{query name: {kept_row_count, reason, upstreams}}` in its order;
    `builtins` the host's directory variables; `derived_formats` `{plan key: {column: format}}`;
    `query_errors` `{plan key: why the query failed}`, which a variable's options query reads; `listings` `{board id: TextListings}` what each board's `glob_boards` / `glob_folders` calls return, resolved against the directory its text was written in; `builtins` the host's directory variables; `derived_formats` `{plan key: {column: format}}`;
    `preset_windows` each daterange preset's `(start, end)` today; `geo` the geo sources the board's maps draw,
    `{source a chart names: GeoInput}` as JSON text; `focused_item` the top-level layout item the board was narrowed to (a markdown fence). A `PreparedBoard` draws each
    chart with its own `empty_filters` and `automatic_link`."""

    variables: RunVariables

    def __init__(
        self,
        *,
        datasets: Datasets,
        truncations: Mapping[str, QueryCut],
        chart_errors: Mapping[str, Mapping[str, Any]],
        empty_filters: Mapping[str, list[tuple[str, str]]],
        automatic_links: Mapping[str, str],
        x_date_ranges: Mapping[str, tuple[str, str]],
        fk_column_links: Mapping[str, Mapping[str, str]],
        variables: RunVariables,
        clock: Clock,
        link_context: LinkContext,
        host: Host,
        images: Mapping[str, str],
        image_failures: Mapping[str, str],
        builtins: Mapping[str, Any],
        derived_formats: Mapping[str, Mapping[str, str]],
        preset_windows: Mapping[str, Sequence[str]],
        geo: str,
        default_view: DefaultView,
        focused_item: int | None = None,
        query_errors: Mapping[str, str] | None = None,
        listings: Mapping[str, Mapping[str, Any]] | None = None,
    ) -> None: ...

class PageBackground:
    """What paints the page's background rectangle: the board's own, none, or a fill the host
    names (a color, or a paint server such as `url(#id)`)."""

    class Own(PageBackground):
        def __init__(self) -> None: ...

    class Transparent(PageBackground):
        def __init__(self) -> None: ...

    class Override(PageBackground):
        def __init__(self, fill: str) -> None: ...

class Chrome:
    """How one render is painted: `emoji_mode` is the board's, from which the engine writes
    the body of its `<style>`; `grid` draws the 100-pixel grid pattern as the page's
    background, `margins` the vertical guides at the page padding and `spacing` a see-through box over every
    margin, padding and gap, titled with its setting. `font_files` (served file
    name to bytes) makes the render standalone, its `@font-face` block carrying the faces it paints."""

    def __init__(
        self,
        *,
        emoji_mode: str,
        background: PageBackground,
        grid: bool,
        margins: bool,
        spacing: bool,
        font_files: dict[str, bytes] | None,
    ) -> None: ...

class BoardRequest:
    """One board render: the compiled board, the run's facts and how it is painted."""

    run: RunFacts

    def __init__(
        self,
        board: CompiledBoard,
        *,
        run: RunFacts,
        chrome: Chrome,
        formats: list[Format] = ...,
    ) -> None: ...

def board_stylesheet(emoji_mode: str) -> str: ...
def render_board(request: BoardRequest, fonts: ShapedFonts) -> RenderedBoard: ...
def bind_diagnostics(request: BoardRequest, fonts: ShapedFonts) -> list[CellDiagnostic]:
    """The finished diagnostics the bind of `render_board`'s run raises, for a board the host does not draw with the engine."""
    ...

def render_documents(board: CompiledBoard, run: RunFacts, format: Format) -> str: ...

class PreparedBoard:
    """One render's board and run, prepared once for every chart the host draws in a cell.
    `run` is the whole-board render's `RunFacts`."""

    def __init__(
        self, board: CompiledBoard, run: RunFacts, fonts: ShapedFonts
    ) -> None: ...
    def draw(
        self,
        placement: str,
        empty_filters: list[tuple[str, str]],
        automatic_link: str | None,
        width: float,
        height: float | None,
        inset: tuple[float, float, float, float],
        title_shift: tuple[float, float],
        images: dict[str, str],
    ) -> RenderedCell:
        """The chart placed as `placement` (`RenderedBoard.boxes`' keys) drawn in the host's
        cell: `width` and `height` (`None`: the chart's own) inside the padding `inset`
        (left, right, top, bottom) the slot was shrunk by, under the cols-row
        `title_shift` (`title_dy`, `body_dy`), as `render_native` takes them, naming
        `empty_filters` when it has nothing to show, and `automatic_link` the link production
        resolved for it (read only for a chart that authors none). `images` holds the `data:` URI of each
        project image the chart's text writes, by that reference: the engine reads no
        files. The chart draws at the larger of the cell's height and its natural one, and
        `RenderedCell.height` is that height.
        No other part of the board is laid out."""
        ...

def load_rows(rows_json: str) -> Rows: ...
def render_chart(
    rows: Rows, datasets: dict[str, Rows], layout_json: str
) -> tuple[str, list[AnchoredDiagnostic], float | None, list[str]]: ...
def pie_layout(
    rows: Rows, datasets: dict[str, Rows], layout_json: str
) -> tuple[str, float, float, float | None]: ...
def measure_table_natural_width(rows: Rows, layout_json: str) -> float | None: ...
def table_title_geometry(payload_json: str) -> tuple[float, float]: ...
def svg_to_png(svg: str, scale: float, fonts_dir: Path) -> bytes: ...
def svg_to_pdf(svg: str, fonts_dir: Path) -> bytes: ...
def font_loads() -> int: ...
def geometry_decodes() -> int: ...
def check_template(source: str) -> None: ...
def fit_dash(dashes: list[float], length: float, closed: bool) -> list[float]: ...
def fit_dash_pattern(pattern: str, length: float, closed: bool) -> str: ...
def rect_perimeter(w: float, h: float, rx: float) -> float: ...
def languages() -> list[str]: ...
def language_for_time_locale(name: str | None) -> str: ...
def number_locales() -> list[str]: ...
def time_locales() -> list[str]: ...
def number_locale(tag: str) -> str: ...
def time_locale(tag: str) -> str: ...
def magnitude_words(tag: str) -> tuple[list[str], list[str]]: ...
def week_start(tag: str) -> int: ...
def message(
    lang: str,
    id: str,
    n: int | None = None,
    args: dict[str, str] | None = None,
) -> str: ...
def plural_expr(lang: str, x: str) -> str: ...
def message_forms(lang: str, id: str) -> dict[str, str]: ...
def apply_case(lang: str, text: str, case: str) -> str: ...
def operation_lead(name: str) -> str: ...
def migrate_mapping(
    document: Any, today: str, caller: str
) -> tuple[Any, list[str], str]: ...  # type-state: explicit_any — a raw board mapping
def plan_text_migration(
    document: Any, stop_target: str | None, caller: str
) -> tuple[
    Any, ...
]: ...  # type-state: explicit_any — a raw board mapping; ("current",) | ("planned", staged, edits, notices) | (error_kind, message)
def retired_keys(
    document: Any, caller: str
) -> list[
    tuple[list[str], str, list[str] | None, str | None]
]: ...  # type-state: explicit_any — a raw board mapping
def retired_theme_renames() -> list[tuple[str, str]]: ...
def theme_chrome_json(name: str) -> str: ...
