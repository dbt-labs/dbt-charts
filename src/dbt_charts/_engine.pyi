"""Type stub for the PyO3 extension `dbt_charts._engine` (crate at libs/chart-svg/python)."""

from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any, NotRequired, Protocol, TypedDict

class RenderDiagnostic(TypedDict):
    code: str
    params: dict[str, Any]

class DiagnosticRelated(TypedDict):
    path: str | None
    message: str

class CompileDiagnostic(TypedDict):
    """A compile finding or refusal: where it sits (`path`, `range` as
    `{file, start_line, end_line, columns?}`, `related` as `[{path?, range?, message}]`) in
    Python's wire shape, with its finished `message` and `fix`; a `source_needle` rides in
    `params`."""

    code: str
    params: dict[str, Any]
    message: str
    fix: NotRequired[str]
    level: str
    related: list[dict[str, Any]]
    path: NotRequired[str]
    range: NotRequired[dict[str, Any]]
    hint: NotRequired[str]
    field: NotRequired[str]

class DiagnosticCodeRow(TypedDict):
    """One row of the diagnostic code table, as `diagnostic/codes/*.yaml` authors it."""

    code: str
    level: str
    domain: str
    title: str
    message_template: str
    fix_template: str | None
    doc: str
    summary: str | None
    docs_topic: str
    hint: str | None
    redundant: bool

class PredefinedNumberSpec(TypedDict):
    """A predefined number format member that resolves to a d3 spec: the spec, the unit glued
    after the digits, and whether the name is a kind of value (an id, a rating) rather than a look."""

    name: str
    d3: str
    suffix: str
    kind: bool

class PredefinedFormats(TypedDict):
    number: list[PredefinedNumberSpec]
    native: list[str]
    python_only_native: list[str]
    time: dict[str, str]
    grain: list[str]
    text: list[str]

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
    def style_json(self) -> str:
        """The root board's resolved style as JSON: the `style` a custom template reads."""
        ...
    def registry_fonts_json(self) -> str:
        """`{name: {field: value}}`: each named font's fields as the layers write them, before any
        `extends` expands (no `extends`, no size ramp, no field no layer sets)."""
        ...
    def style_autos(self) -> list[str]:
        """The dotted paths of the leaves `style_json` decides that the cascade leaves on `auto`
        (a legend title's `visible`, which the dump reads as `false`)."""
        ...
    def swatches_json(self) -> str:
        """The root board's colors for the design panel's popover (`engine::style_facts::Swatches`)."""
        ...
    def inherited_font(self, family: str | None, path: str) -> tuple[str, bool]:
        """The named font the slot at style `path` reads where the board writes nothing (`family`: the
        chart family whose text it is, `None` for the board's), and whether a layer on the way sets
        fields of the slot's own. `("", False)` when none names a font."""
        ...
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
def check_fragment(
    files: ProjectFiles,
    path: str,
    text: str,
    meta: bool,
    *,
    boards_root: str,
    today: str,
    default_theme: str,
) -> list[CompileDiagnostic]:
    """The findings of a `meta.yml` (`meta`) or partial read on its own as a board patch: what a
    board built over it would refuse, its `extends:` chain resolved through `files` and its
    `style:` folded over the chain's theme (`default_theme` when it names none), and
    `WARN-SCHEMA-MIGRATED` for each migration applied in memory. `text` is the fragment as the
    host holds it, and `files` serves the same text at `path`. `[]` when it reads."""
    ...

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

def routing_key(board: CompiledBoard, plan_json: str) -> str:
    """The digest a host keys the facts it recorded for a run by: it changes when the plan
    (*plan_json*, exactly the text `plan` returned) or the board's document and host facts do, and
    keeps through an edit of a palette, font or legend."""
    ...

class RenderedBoard:
    svg: str
    charts: dict[str, str]
    diagnostics: list[FinishedDiagnostic]
    boxes: dict[str, dict[str, float]]
    # Whether each cartesian chart the engine bound and drew is horizontal, by public chart id.
    horizontal: dict[str, bool]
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

class FinishedDiagnostic(CellDiagnostic):
    """A diagnostic of a whole-board render as the host publishes it: a warning carries its finished `message` and `fix` (an error's are `None`; the host words a chart's error itself)."""

    message: str | None
    fix: str | None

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

class LinkedRows:
    """The distinct values of a linked legend's color field, from the `Rows` `load_rows` parsed."""

    def __init__(self, rows: Rows) -> None: ...

class LinkedLegend:
    """What the host read for a bar's linked legend: the distinct values of its color field, more
    than `cap` of them, or why it has none."""

    class Rows(LinkedLegend):
        def __init__(self, rows: LinkedRows) -> None: ...

    class OverCap(LinkedLegend):
        def __init__(self, cap: int) -> None: ...

    class Refused(LinkedLegend):
        def __init__(self, refusal: str, detail: str | None) -> None: ...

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
    `link_facts` `{chart id: LinkFacts}` what the engine decides each chart's automatic link from; `x_date_ranges` `{plan key: {column: (start, end)}}` ISO dates of the range each query column is proven filtered to;
    `images` / `image_failures` the project images the board's text writes and why the others failed;
    `truncations` the queries the host cut, `{query name: {kept_row_count, reason, upstreams}}` in its order;
    `builtins` the host's directory variables; `derived_formats` `{plan key: {column: format}}`;
    `query_errors` `{plan key: execute error}`, which a variable's options query and a text that reads the query read; `listings` `{board id: TextListings}` what each board's `glob_boards` / `glob_folders` calls return, resolved against the directory its text was written in; `builtins` the host's directory variables; `derived_formats` `{plan key: {column: format}}`;
    `geo` the geo sources the board's maps draw,
    `{source a chart names: GeoInput}` as JSON text; `focused_item` the top-level layout item the board was narrowed to (a markdown fence). A `PreparedBoard` draws each
    chart over it."""

    variables: RunVariables

    def __init__(
        self,
        *,
        datasets: Datasets,
        truncations: Mapping[str, QueryCut],
        chart_errors: Mapping[str, Mapping[str, Any]],
        link_facts: Mapping[str, Mapping[str, Any]],
        x_date_ranges: Mapping[str, Mapping[str, tuple[str, str]]],
        variables: RunVariables,
        clock: Clock,
        link_context: LinkContext,
        host: Host,
        images: Mapping[str, str],
        image_failures: Mapping[str, str],
        builtins: Mapping[str, Any],
        derived_formats: Mapping[str, Mapping[str, str]],
        geo: str,
        default_view: DefaultView,
        linked_legends: Mapping[str, LinkedLegend],
        focused_item: int | None = None,
        query_errors: Mapping[str, Mapping[str, Any]] | None = None,
        listings: Mapping[str, Mapping[str, Any]] | None = None,
    ) -> None: ...

class Chrome:
    """How one render is painted. `background` is `"own"` or the board's own background color
    for the board's page rectangle, `None` for none, else a fill the host names (a color, or a
    paint server such as `url(#id)`). The engine reads the board's emoji mode and background off
    *board* and writes the body of its `<style>` from them; `grid` draws the 100-pixel grid pattern
    as the page's background, `margins` the vertical guides at the page padding and `spacing` a
    see-through box over every margin, padding and gap, titled with its setting. `font_files`
    (served file name to bytes) makes the render standalone, its `@font-face` block carrying the
    faces it paints."""

    def __init__(
        self,
        board: CompiledBoard,
        *,
        background: str | None,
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
        width: float,
        height: float | None,
        inset: tuple[float, float, float, float],
        title_shift: tuple[float, float],
        images: dict[str, str],
    ) -> RenderedCell:
        """The chart placed as `placement` (`RenderedBoard.boxes`' keys) drawn in the host's
        cell: `width` and `height` (`None`: the chart's own) inside the padding `inset`
        (left, right, top, bottom) the slot was shrunk by, under the cols-row
        `title_shift` (`title_dy`, `body_dy`), `images` holds the `data:` URI of each
        project image the chart's text writes, by that reference: the engine reads no
        files. The chart draws at the larger of the cell's height and its natural one, and
        `RenderedCell.height` is that height.
        No other part of the board is laid out."""
        ...

def load_rows(rows_json: str) -> Rows: ...
def svg_to_png(svg: str, scale: float, fonts_dir: Path) -> bytes: ...
def svg_to_pdf(svg: str, fonts_dir: Path) -> bytes: ...
def geometry_decodes() -> int: ...
def resolve_geo_source(registry: str, source: str) -> str: ...
def check_template(source: str) -> None: ...
def board_json_schema() -> str: ...
def board_design_schema() -> str: ...
def board_grammar() -> str: ...
def board_reference() -> str: ...
def fit_dash(dashes: list[float], length: float, closed: bool) -> list[float]: ...
def fit_dash_pattern(pattern: str, length: float, closed: bool) -> str: ...
def rect_perimeter(w: float, h: float, rx: float) -> float: ...
def languages() -> list[str]: ...
def language_for_time_locale(name: str | None) -> str: ...
def number_locales() -> list[str]: ...
def time_locales() -> list[str]: ...
def number_locale(tag: str) -> str:
    """The number locale `tag` names as its wire JSON: d3's locale definition plus the
    magnitude words it prints. An unknown tag raises `ValueError`."""
    ...

def time_locale(tag: str) -> str: ...
def format_number(locale: str, spec: str, value: float) -> str:
    """d3-format `spec` of `value` in `locale`, a number locale's wire JSON
    (`number_locale`'s, or the host facts' `format_locale`). A malformed locale or a spec
    d3 refuses raises `ValueError`."""
    ...

def predefined_formats() -> PredefinedFormats:
    """The predefined format names the engine owns (`d3rs/src/predefined_formats.rs`): `number` the
    members with a d3 spec, `native` those that bypass d3 (`python_only_native` the ones a
    chart-painted slot cannot carry), `time` each time member's strftime spec, `grain` the
    `date_<grain>` names that carry none, `text` the names that mark linkable text."""
    ...

def diagnostic_codes() -> list[DiagnosticCodeRow]:
    """Every diagnostic code, sorted by id. `hint` names a Python hint generator; `summary` is
    None where the first sentence of `doc` reads as one."""
    ...

def magnitude_words(tag: str) -> tuple[list[str], list[str]]: ...
def week_start(tag: str) -> int: ...
def has_chart_fence(text: str) -> bool:
    """Whether markdown `text` holds a chart fence, without reading what is in it."""
    ...

def render_markdown(text: str, width: float, padding: float, fonts: ShapedFonts) -> str:
    """Markdown `text` drawn as a standalone `<svg>` `width` wide in the default markdown
    style, with `padding` around it, in the faces of `fonts`."""
    ...

def markdown_image_urls(text: str) -> list[str]:
    """The image destinations markdown `text` writes, standalone or inline, in document order;
    text in a code span or fence is not an image."""
    ...

def image_size(url: str) -> tuple[float, float] | None:
    """The intrinsic `(width, height)` in pixels of the image a `data:` URI carries, or None for an
    intact payload with no measurable size (an unknown format, an SVG with no pixel size). A
    malformed payload, or a URL that is not a `data:` URI, raises `ValueError`."""
    ...

class FontMeasurer:
    """Text widths and vertical metrics of one font face, at a variable font's `weight` when given.

    A font file that is missing or does not parse raises `RuntimeError`; a `weight` on a font with
    no `wght` axis raises `ValueError`."""

    supports_weight: bool
    ascent_em: float
    descent_em: float
    def __init__(
        self, font_path: str, font_number: int = 0, weight: float | None = None
    ) -> None: ...
    def measure(
        self, text: str, font_size: float, features: Sequence[str] = ()
    ) -> float:
        """The width in pixels of `text` at `font_size` with the OpenType `features` on. A feature
        that is not a four-letter tag raises `ValueError`."""
        ...

    def has_glyph(self, ch: str) -> bool:
        """Whether the one character `ch` maps to a real glyph; the empty string has none."""
        ...

def is_markdown_board_content(text: str, in_boards: bool, named: bool) -> bool: ...
def read_markdown_board(
    text: str,
) -> tuple[
    dict[str, Any], dict[str, Any], list[tuple[int, int, int]]
]:  # type-state: explicit_any — authored board YAML and free-form frontmatter
    """A markdown board as `(board, metadata, fences)`: the board mapping, the frontmatter's other
    keys, and each chart fence as `(first_line, last_line, row)` (0-based inclusive lines, index in
    `rows:`). A frontmatter or fence the engine cannot read is a `ValueError`."""
    ...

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
def set_board_values(
    text: str,
    updates: list[
        tuple[
            list[str], str | int | float | bool | list[str] | list[int | float] | None
        ]
    ],
) -> str: ...
def migrate_yaml_text(
    text: str, stop_target: str | None, file: str | None, meta: bool
) -> tuple[
    Any, ...
]: ...  # type-state: explicit_any — ("current",) | ("written", text, changes, notices) | (error_kind, message)
def retired_keys(
    document: Any, caller: str
) -> list[
    tuple[list[str], str, list[str] | None, str | None]
]: ...  # type-state: explicit_any — a raw board mapping
def retired_theme_renames() -> list[tuple[str, str]]: ...
def theme_chrome_json(name: str) -> str: ...
def theme_style_json(name: str) -> str: ...
def theme_swatches_json(name: str) -> str: ...
def palette_library_json() -> str: ...
