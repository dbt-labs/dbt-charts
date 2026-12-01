//! chart-renderer — spike library: dbt charts `Resolved*Chart` payloads → SVG,
//! no Vega-Lite, no JS runtime. One module per chart family; families own
//! their payload structs and deserialize the raw `resolved` JSON themselves.

mod axis_unit;
pub mod label_site;
pub mod board;
pub mod common;
pub mod conditional;
pub mod conditions;
pub mod constants;
pub mod contract;
pub(crate) mod dash;
pub mod embed_fonts;
pub mod families;
pub mod layout;
pub mod font_normalize;
pub mod frame;
pub mod href;
pub mod knockout;
pub mod labels_expr;
pub(crate) mod legend_view;
pub mod loaded_rows;
pub use column_types::SharedRows;
pub mod payload_schema;
pub(crate) mod point_conditional;
pub mod pattern;
pub mod prose;
pub(crate) mod selected;
pub mod sizing;
pub mod step_band;
pub mod svg;
pub(crate) use ::layout::text;
#[cfg(test)]
mod time_axis_laws;
pub mod torn;
pub mod title;
pub mod title_shift;
pub mod variables;
pub mod vega_fit;
pub mod tree;

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use diagnostic::{Diagnostic, RenderOutput};
use scene::Node;
use serde::Deserialize;
use serde_json::Value;

pub use title_shift::TitleShift;

/// Four-sided outer margin. A VL family reads it as an inward inset into
/// the canvas before any chart chrome; kpi/table read it the other way —
/// how far their own card-fill rect reaches back OUT over the padding
/// their render box was shrunk by (`common::card_box`). spark_bar is also
/// a padding-shrunk SVG family but has no card-fill rect and reads this
/// field for neither purpose.
pub use ::layout::geom::Insets as Padding;

/// Semantic tone palette (`Style.tones` — board level, KpiTonesStyle):
/// theme-provided hexes for the KPI support row (and, in production, table
/// conditional glyphs). Mirrors production's `resolve_tone_color`
/// (render/utils.py): a direct name → field lookup.
#[derive(Deserialize, Clone)]
pub struct TonesStyle {
    pub positive: String,
    pub negative: String,
    pub warning: String,
    pub info: String,
}

impl TonesStyle {
    pub fn resolve(&self, tone: &str) -> Option<&str> {
        match tone {
            "positive" => Some(&self.positive),
            "negative" => Some(&self.negative),
            "warning" => Some(&self.warning),
            "info" => Some(&self.info),
            _ => None,
        }
    }
}

#[derive(Deserialize, Clone)]
pub struct TextMarkFont {
    pub family: String,
    pub size: f64,
}

/// The theme's hover emphasis: whether it draws, and how far a receded mark mixes toward
/// its canvas (`chart_defaults.hover_emphasis`).
#[derive(Deserialize, Clone)]
pub struct HoverEmphasisStyle {
    pub visible: bool,
    /// The WCAG contrast ratio against its canvas a receded mark is mixed down to.
    pub recede_contrast: f64,
}

/// Board-level `ResolvedStyle` tokens shared across families — the secondary
/// ink and the tone palette. Production hands the whole `ResolvedStyle` to
/// every renderer alongside the chart; this envelope carries only the
/// slices a family actually reads. Optional on the wire because pre-slice
/// fixtures omit it, but a family whose production renderer asserts a
/// token (spark_bar: the title geometry, the title case) refuses its absence by name
/// rather than painting a stand-in.
#[derive(Deserialize, Clone)]
pub struct BoardStyle {
    /// The theme's hover emphasis (`chart_defaults.hover_emphasis`): how far a receded
    /// mark mixes toward the canvas, which a selected variable value also reads.
    /// Absent where no theme was resolved; selection then emphasizes nothing.
    #[serde(default)]
    pub hover_emphasis: Option<HoverEmphasisStyle>,
    /// `fonts.secondary.color`: the KPI support row's no-tone ink. Every other
    /// secondary-text surface reads its own font slot.
    pub secondary_color: Option<String>,
    pub tones: Option<TonesStyle>,
    /// Board-level `style.title.font.case` — the title case transform the
    /// chart/table/spark renderers all share (spark_bar.py:434-448).
    #[serde(default)]
    pub title_case: Option<String>,
    /// `chart_defaults.view.continuous_height` — the VL default view height
    /// (`config.view.continuousHeight`), the effective height of any child
    /// spec production renders with `height=None` (the attached-table pie's
    /// wheel). Optional in the envelope; the paths that need it error when
    /// it is absent rather than assuming a theme value.
    #[serde(default)]
    pub continuous_height: Option<f64>,
    /// `chart_defaults.view.continuous_width` / `discrete_width`: the width a
    /// card with no room leaves Vega-Lite to choose (`view_width`).
    /// Optional in the envelope; that card errors when the one it needs is absent.
    #[serde(default)]
    pub continuous_width: Option<f64>,
    #[serde(default)]
    pub discrete_width: Option<f64>,
    /// The theme's categorical range (`config.range.category`), which a chart
    /// with no palette of its own colors its series from. Empty when the theme sets none.
    #[serde(default)]
    pub palette: Vec<String>,
    /// The theme's VL `config.font` — the family Vega-Lite compiles into the
    /// `guide-title` and `guide-label` styles (`config.ts:505-512`), which a
    /// legend with no legend config (a shape channel's own) draws in. Optional
    /// in the envelope; a chart that needs it errors when it is absent rather
    /// than borrowing another slot's family.
    #[serde(default)]
    pub font: Option<String>,
    /// The board's own text color (`ResolvedStyle.font.color`): a linked table
    /// cell and every value label take it. Optional in the envelope; a linked
    /// table or a value label errors when it is absent.
    #[serde(default)]
    pub font_color: Option<String>,
    /// The board's hex `style.roles.ink` as set: the one color no label derivation moves
    /// (`dbt_charts_color::is_board_ink`). Absent where the board sets none.
    #[serde(default)]
    pub ink: Option<String>,
    /// `style.fonts.numeral`: the family a table sets its digits in. Optional in
    /// the envelope; a table errors when it is absent.
    #[serde(default)]
    pub numeral_family: Option<String>,
    /// The theme's text-mark font (`chart_defaults.marks.text.font`): the face a
    /// value label measures in when it authors none.
    pub text_mark_font: TextMarkFont,
    /// `chart_defaults.dark_companion_palette`: the board's label ink per palette
    /// stop, which a grouped per_series column ranks its series into. Optional in
    /// the envelope; that column errors when it is absent.
    #[serde(default)]
    pub dark_companion_palette: Option<Vec<String>>,
    /// The board's `style.formats` alias table: a format name the board
    /// redefined (`date_short: "%Y-%m-%d"`) resolves through it. Null: no table.
    #[serde(default)]
    pub formats: Option<serde_json::Map<String, Value>>,
    /// The plain-digit spec each adaptive member (`currency`, `number`) swaps to
    /// below 1, resolved against the board's `style.formats` and currency
    /// (`sub_unit_spec`). Optional in the envelope; a KPI errors when it is absent.
    #[serde(default)]
    pub sub_unit_specs: Option<std::collections::BTreeMap<String, String>>,
    /// Height (px) of a paginated table's control bar, owned by the sizer
    /// (`TABLE_PAGINATION_CONTROL_HEIGHT`) so both sides reserve the same band.
    /// Optional in the envelope; a table errors when it is absent.
    #[serde(default)]
    pub pagination_control_height: Option<f64>,
    /// `chart_rendering.support_table.column_block_share_warn_ratio`: the share
    /// of its card a support_table column block may claim before it warns.
    #[serde(default)]
    pub column_block_share_warn_ratio: Option<f64>,
    /// `SPARK_BAR_TITLE_HEIGHT_PX` / `SPARK_BAR_TITLE_BASELINE_Y_PX`.
    /// Optional in the envelope; a titled spark_bar errors when it is absent.
    #[serde(default)]
    pub spark_bar_title: Option<SparkBarTitle>,
    /// `ResolvedStyle.placeholder`; a placeholder chart errors when it is absent.
    #[serde(default)]
    pub placeholder: Option<PlaceholderStyle>,
    /// The board's resolved `regional.format_locale` (`HouseLocale`): the
    /// vocabulary every number on the board prints in. Required — a payload
    /// without it names the field rather than printing en-US.
    pub format_locale: ::bind::formats::locale::NumberLocale,
    /// The board's resolved `regional.locale.time`: the month, day and period
    /// names (and the `%c %x %X` patterns) a date prints in. Required, like
    /// `format_locale`.
    pub time_locale: d3rs::time_format::Locale,
    /// The board's `regional.time_zone`: the zone an instant prints its wall
    /// clock in. Absent is UTC, the authored default.
    #[serde(default = "::bind::time_zone::utc", deserialize_with = "::bind::time_zone::deserialize")]
    pub time_zone: jiff::tz::TimeZone,
    /// The board's `regional.week_start`, 0 = Sunday: the day a week tick in
    /// the board zone falls on. Absent is Sunday, d3's `timeWeek`.
    #[serde(default)]
    pub week_start: u8,
    /// The first weekday the board's `regional.locale.time` states, 0 = Sunday; absent when the board states no time
    /// locale, which lets weekly rows on a Sunday or a Monday choose their own week start.
    #[serde(default)]
    pub week_start_stated: Option<u8>,
    /// The board's resolved `regional.language`: the catalog every generated
    /// word prints from. Absent is `en`.
    #[serde(default)]
    pub language: display_text::language::Language,
}

impl BoardStyle {
    /// Run `render` in this board's number and time locales, time zone and
    /// language.
    pub fn scoped<T>(&self, render: impl FnOnce() -> T) -> T {
        ::bind::formats::locale::with_number_locale(&self.format_locale, || {
            ::bind::time_locale::with_time_locale(&self.time_locale, || {
                ::bind::time_zone::with_time_zone(&self.time_zone, || {
                    ::bind::time_locale::with_stated_week_start(self.week_start_stated, || {
                        ::bind::time_locale::with_week_start(self.week_start, || {
                            display_text::language::with_language(self.language, render)
                        })
                    })
                })
            })
        })
    }
}

/// A spark_bar's title block: its height, and the first baseline within it.
#[derive(Deserialize, Clone, Copy)]
pub struct SparkBarTitle {
    pub height: f64,
    pub baseline_y: f64,
}

/// How a placeholder chart is faded and what its overlay says.
#[derive(Deserialize, Clone)]
pub struct PlaceholderStyle {
    pub opacity: f64,
    pub overlay: PlaceholderOverlay,
}

#[derive(Deserialize, Clone)]
pub struct PlaceholderOverlay {
    pub text: String,
    pub background: String,
    pub font: PlaceholderFont,
}

#[derive(Deserialize, Clone)]
pub struct PlaceholderFont {
    pub size: f64,
    /// `FontStyle.weight`: a CSS keyword or a number, printed as authored.
    pub weight: Value,
    pub color: String,
    /// The board's `ResolvedStyle.font.family`, the family production's
    /// Vega-family overlay paints in. Optional in the envelope; a pie
    /// placeholder errors when it is absent.
    #[serde(default)]
    pub family: Option<String>,
}

impl PlaceholderStyle {
    /// `placeholder.py::add_placeholder_overlay`'s text cased by `case` and its font weight as
    /// printed: the same laws as `layout::placeholder::overlay`, read off the wire.
    pub fn overlay_label(&self, case: Option<&str>) -> Result<(String, String), Diagnostic> {
        use ::board_model::facet::FontWeightValue;
        let weight = match &self.overlay.font.weight {
            Value::String(s) => FontWeightValue::Name(s.clone()),
            Value::Number(n) => FontWeightValue::Number(n.as_f64().ok_or("placeholder font weight is not a number")?),
            other => return Err(format!("placeholder font weight {other} is neither a keyword nor a number").into()),
        };
        let text = ::layout::placeholder::cased(&self.overlay.text, case)?;
        Ok((text, ::layout::placeholder::weight_attr(&weight)))
    }

    /// `drawing` faded and the overlay laid over a `width` x `height` canvas, in `family`.
    pub fn faded(&self, drawing: Vec<Node>, size: (f64, f64), family: &str, text: String, weight: String) -> Vec<Node> {
        let overlay = &self.overlay;
        let overlay = ::layout::placeholder::Overlay {
            opacity: self.opacity,
            background: &overlay.background,
            color: &overlay.font.color,
            size: overlay.font.size,
            family,
            weight,
            text,
        };
        ::layout::placeholder::faded(drawing, size, &overlay)
    }
}

/// The fields every table render requires of `board_style`, filled in for a
/// unit test unless it names them.
#[cfg(test)]
fn with_required_board_fields(mut style: Value) -> Value {
    let fields = style.as_object_mut().expect("board_style is an object");
    fields.entry("format_locale").or_insert_with(::bind::formats::locale::en_us_wire);
    fields.entry("time_locale").or_insert_with(::bind::time_locale::en_us_wire);
    fields.entry("pagination_control_height").or_insert(serde_json::json!(28.0));
    fields.entry("text_mark_font").or_insert_with(|| {
        serde_json::json!({"family": "'Inter Variable', 'Noto Emoji', Inter, system-ui, sans-serif", "size": 11.0})
    });
    fields.entry("font_color").or_insert(serde_json::json!("#313233"));
    fields.entry("secondary_color").or_insert(serde_json::json!("#626366"));
    fields.entry("numeral_family").or_insert(serde_json::json!(common::TAB_FONT));
    fields.entry("column_block_share_warn_ratio").or_insert(serde_json::json!(0.4));
    fields
        .entry("sub_unit_specs")
        .or_insert_with(|| serde_json::json!({"currency": "$,.2f", "number": ",.2f"}));
    style
}

/// A unit-test board style as the Python seam would send it.
#[cfg(test)]
pub(crate) fn test_board_style(style: Value) -> Option<BoardStyle> {
    Some(serde_json::from_value(with_required_board_fields(style)).expect("board style parses"))
}

/// `payload` with the schema the Python seam would send beside its inline
/// rows, unless the test declares one.
#[cfg(test)]
pub(crate) fn with_test_schema(mut payload: Value) -> Value {
    let fields = payload.as_object_mut().expect("a payload is an object");
    if !fields.contains_key("schema") {
        let rows_of = |v: &Value| serde_json::from_value::<Vec<serde_json::Map<String, Value>>>(v.clone()).expect("rows are objects");
        let rows = fields.get("rows").map(rows_of).unwrap_or_default();
        let datasets: Option<HashMap<String, Vec<serde_json::Map<String, Value>>>> =
            fields.get("datasets").filter(|d| !d.is_null()).map(|d| serde_json::from_value(d.clone()).expect("datasets are rows"));
        fields.insert("schema".into(), payload_schema::test_payload_schema_json(&rows, datasets.as_ref()));
    }
    payload
}

/// A unit-test payload as the Python seam would send it: every resolved table
/// column carries the link modes `ResolvedTableColumnConfig` always emits.
#[cfg(test)]
pub(crate) fn test_payload(mut payload: Value) -> Payload {
    let fields = payload.as_object_mut().expect("a payload is an object");
    let style = fields.remove("board_style").unwrap_or_else(|| serde_json::json!({}));
    fields.insert("board_style".into(), with_required_board_fields(style));
    if let Some(resolved) = fields.get_mut("resolved").and_then(Value::as_object_mut) {
        resolved.entry("link_open").or_insert(serde_json::json!("page"));
        let columns = resolved.get_mut("columns").and_then(Value::as_object_mut);
        for column in columns.into_iter().flat_map(|c| c.values_mut()) {
            if let Some(column) = column.as_object_mut() {
                column.entry("link_open").or_insert(serde_json::json!("page"));
                column.entry("header_link_open").or_insert(serde_json::json!("page"));
            }
        }
    }
    serde_json::from_value(payload).expect("payload deserializes")
}
/// The envelope the Python harness dumps: the family's Resolved*Chart
/// model_dump plus the raw query rows and the render box.
///
/// Canvas is always exactly `width × height`. All chrome (title, axes, rail)
/// is inset within `padding` on all four sides; treat missing padding as zeros.
///
/// `Clone` exists for the wide-measures fold (`bind::wide::unfold_wide_rows`'s
/// two callers, `line.rs`/`bar.rs`): each rebinds its local `payload` to a
/// clone whose `rows` are the unfolded long rows. That deep-clones
/// `resolved` too, which is wasted work (both callers deserialize `r` from
/// `payload.resolved.clone()` before the fold and never read `.resolved`
/// again), but threading `rows` through as a bare extra parameter instead
/// would mean adding it to every remaining `payload.rows`/`&payload`
/// reference in `render_with_layout`/`render_horizontal`/`render_vertical` (each
/// thousands of lines, and `payload.width`/`.height`/`.background`/
/// `.padding` stay read off the shared `Payload` throughout) — a much
/// larger diff than the fold itself. Revisit if a third family joins it.
/// A declared variable's choices, and whether it holds several of them at once.
#[derive(Deserialize, Clone, Debug)]
pub struct VariableOptions {
    /// As the board lists them; the legend prints each the way a row's cell prints.
    pub options: Vec<Value>,
    pub multiple: bool,
}

/// What cut a query result short: the limit that stopped it.
#[derive(Deserialize, Clone, Debug)]
pub struct Truncation {
    pub reason: TruncationReason,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TruncationReason {
    MaxRows,
    MaxResultBytes,
}

#[derive(Deserialize, Clone)]
#[serde(remote = "Self")]
pub struct Payload {
    pub resolved: Value,
    pub rows: SharedRows,
    pub width: f64,
    pub height: f64,
    pub background: Option<String>,
    /// Directory of the shipped dbt charts TTFs, for real text measurement.
    pub fonts_dir: Option<String>,
    pub padding: Option<Padding>,
    pub board_style: Option<BoardStyle>,
    /// The language of a card drawn with no board behind it (an error tile):
    /// the card's own words print from this catalog. A chart drawn in a board
    /// takes its language from `board_style`.
    #[serde(default)]
    pub language: Option<display_text::language::Language>,
    /// The board's variable values for this render: what a table reads its
    /// `{chart_id}_page` from (`board_variables.current_board_variables()`).
    #[serde(default)]
    pub variables: serde_json::Map<String, Value>,
    /// The options of each declared select, radio or multiselect variable a chart's link names:
    /// a legend that sets such a variable lists every option, whatever its rows hold.
    #[serde(default)]
    pub variable_options: std::collections::BTreeMap<String, VariableOptions>,
    /// The board's declared variable names: a table cell in a column of the
    /// same name links to `?col=value` (`automatic_link.get_filter_variables_context`).
    #[serde(default)]
    pub filter_variables: Vec<String>,
    /// The board filters that reach this chart and hold a non-default value, as `(label, value
    /// text)` in the variable bar's own words. A chart with nothing to show names them under
    /// its "No results"; empty means no filter is active.
    #[serde(default)]
    pub empty_filters: Vec<(String, String)>,
    /// The host acts on `data-dbt-page-var` (`dct serve`, Cloud): a paginated
    /// table draws only the page its variable names, and its controls commit
    /// that variable. Off, an export pre-renders every page
    /// (`controls.controls_are_interactive`).
    #[serde(default)]
    pub interactive_controls: bool,
    /// Where the host serves boards: a table's cell and row links are rewritten
    /// through it (`board_links.resolve_href`). Absent outside a board render.
    #[serde(default)]
    pub link_context: Option<::bind::links::LinkContext>,
    /// Every dataset production's own `build_chart_datasets` produced,
    /// keyed by query name — verbatim, no reshaping. `rows` is always
    /// `datasets[chart.query_name]`; a `chart.layers` entry whose own
    /// `query_name` differs from the chart's reads its rows from here (see
    /// `_overlay.py::_resolve_layer_rows`). Absent on any payload predating
    /// this field (every hand-built test fixture, `harness.py`'s minimal
    /// specs) — only a family's own layers arm reads it, and only when a
    /// layer authors a differing `query_name`.
    #[serde(default)]
    pub datasets: Option<HashMap<String, SharedRows>>,
    /// The declared type of each column of `rows` and of each dataset; read
    /// through `PayloadSchema::get`, which errors on an undeclared column.
    pub schema: payload_schema::PayloadSchema,
    /// Every geo source a map chart draws, as the TopoJSON or GeoJSON document's
    /// JSON text keyed by the chart's `geo_url`. The engine does no I/O: the host
    /// loads the documents and the engine parses each distinct text once
    /// (`bind::geo_source`). Absent on a payload with no map.
    #[serde(default)]
    pub geometries: Option<::bind::geo_source::Geometries>,
    /// Set by `sizing::render_first_vega_height`'s own probe render —
    /// production's ONE "static estimate, before any layout decision"
    /// measurement call (`layout_sizing.py`'s `item.height == 0` branch) —
    /// AND by `board.rs::render_chart_item` for a cols-row chart `sizing::
    /// calculate_cols_boxes` realigned away from its slot natural: production
    /// gives that a FRESH render too (`render_cache`
    /// misses on the new height, `layout_sizing.py::_align_cols_heights`),
    /// not a reuse of the first probe's cached SVG. Every OTHER board
    /// paint renders at its own already-decided slot height (a real cache
    /// hit in production) and leaves this at its `false` default. Gates
    /// line/area's rail-concat pane-shrink law (`docs/laws-line-area.md`'s
    /// rail-concat height section): that correction reads the WIDE,
    /// pre-shrink title/subtitle wrap to decide how far the pane may
    /// shrink, which can disagree with the narrow, real wrap that actually
    /// paints — a real, one-line residual production's own single-pass
    /// correction leaves uncorrected. Re-deriving that residual on a
    /// render that's already at the grown height would double it; this
    /// flag is the one signal this port has for "this render gets a fresh
    /// probe-and-shrink pass" without threading production's own render
    /// cache. `#[serde(default)]` because every payload the Python harness
    /// sends (`board_sweep.py`, the retired per-chart sweep) predates this field and
    /// never sets it — `false` is the correct read of an absent key, not a
    /// silent guess.
    #[serde(default)]
    pub measuring: bool,
    /// The layout item's row title shift (`LayoutItem.title_shift`): zero on
    /// every render outside a `cols` row whose titles disagree — the model's own
    /// default (`NO_TITLE_SHIFT`, `compile/models/board/resolved.py:159`).
    #[serde(default)]
    pub title_shift: TitleShift,
    /// The chart draws placeholder data: spark_bar fades its content and lays
    /// the "add data" overlay over it.
    #[serde(default)]
    pub is_placeholder: bool,
    /// The slot height an ancestor's literal `height:` assigned this chart
    /// (`authored_chart_heights`); absent when no ancestor authored one. The
    /// horizontal bar's category floor is judged against it.
    #[serde(default)]
    pub authored_height: Option<f64>,
    /// Which placement of its chart in the board this render draws (0 for the first): a later
    /// one mints its ids in a namespace of its own (`contract::scoped_id`).
    #[serde(default)]
    pub placement: usize,
    /// Set on the width-corrected re-render of a support_table chart: the slot width the chart was
    /// placed at, before the correction shrank `width`. The plot box is the same either way, so a
    /// bar's label cadence is judged against the plot this slot leaves, not the shrunk `width`.
    #[serde(skip)]
    pub slot_width: Option<f64>,
    /// A pie's sized mode (`direct`, `hybrid`, `full_table`): what the size stage
    /// decided from the pie's box (`families::pie::pie_layout`). Absent, the pie
    /// decides from the box it is rendered in.
    #[serde(default)]
    pub pie_mode: Option<String>,
    /// Set by the board composer on every payload it builds: a pie it draws or
    /// measures carries the mode the size stage decided, and a payload without
    /// one is an internal error, never a reason to solve again in another box.
    #[serde(skip)]
    pub board_composed: bool,
    /// `execution.max_template_output_bytes`: the most SVG a custom chart's
    /// template may emit for one render. Only the custom family reads it.
    #[serde(default)]
    pub max_template_output_bytes: Option<u64>,
    /// The chart's own query result was cut by `execution.max_rows` or
    /// `execution.max_result_bytes`; only the table's pager reads it.
    #[serde(default)]
    pub truncation: Option<Truncation>,
    /// The `str()` text of each cell the wire tagged (a Decimal, a non-finite
    /// value) in `rows`, by row and column; filled when the payload is parsed.
    #[serde(skip)]
    pub cell_text: Arc<::column_types::CellText>,
}

impl Payload {
    /// The query returned no rows, in the chart's own dataset and every other.
    pub(crate) fn is_empty_result(&self) -> bool {
        self.rows.is_empty() && self.datasets.as_ref().is_none_or(|sets| sets.values().all(|rows| rows.is_empty()))
    }

    /// This payload with its rows declared as `row_types`.
    pub(crate) fn with_row_types(mut self, row_types: column_types::ColumnTypes) -> Payload {
        self.schema.rows = row_types;
        self
    }

    /// This payload over `resolved` and `rows`, without copying the ones it replaces.
    pub(crate) fn with_inputs(&self, resolved: Value, rows: impl Into<SharedRows>) -> Payload {
        let rows = rows.into();
        let Payload { resolved: _, rows: _, width, height, background, fonts_dir, padding, board_style, language, variables, variable_options, filter_variables, empty_filters, interactive_controls, link_context, datasets, schema, geometries, measuring, title_shift, is_placeholder, pie_mode, board_composed, authored_height, placement, slot_width, max_template_output_bytes, truncation, cell_text } = self;
        Payload {
            resolved,
            rows,
            width: *width,
            height: *height,
            background: background.clone(),
            fonts_dir: fonts_dir.clone(),
            padding: padding.clone(),
            board_style: board_style.clone(),
            language: language.clone(),
            variables: variables.clone(),
            variable_options: variable_options.clone(),
            filter_variables: filter_variables.clone(),
            empty_filters: empty_filters.clone(),
            interactive_controls: *interactive_controls,
            link_context: link_context.clone(),
            datasets: datasets.clone(),
            schema: schema.clone(),
            geometries: geometries.clone(),
            measuring: *measuring,
            title_shift: title_shift.clone(),
            is_placeholder: *is_placeholder,
            pie_mode: pie_mode.clone(),
            board_composed: *board_composed,
            authored_height: *authored_height,
            placement: *placement,
            slot_width: *slot_width,
            max_template_output_bytes: *max_template_output_bytes,
            truncation: truncation.clone(),
            cell_text: cell_text.clone(),
        }
    }

    /// The id of the chart this payload renders, for the diagnostics it raises.
    pub(crate) fn chart_id(&self) -> Result<&str, String> {
        self.resolved
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "payload.resolved.id missing".to_string())
    }

    /// [`view_width`] over this payload's card.
    pub fn view_width(&self, x_scale: ViewScale) -> Result<f64, String> {
        view_width(self.width, self.board_style.as_ref(), x_scale)
    }

    /// The palette a series color reads: the chart's own, else the board's
    /// `config.range.category`, else Vega's default `tableau10` scheme. Never empty.
    pub fn series_palette(&self, chart_palette: &[String]) -> Vec<String> {
        let board = self.board_style.as_ref().map_or(&[][..], |s| s.palette.as_slice());
        [chart_palette, board]
            .into_iter()
            .find(|palette| !palette.is_empty())
            .map_or_else(|| VEGA_TABLEAU10.iter().map(|c| (*c).to_string()).collect(), <[String]>::to_vec)
    }

    /// `ERR-CHART-PAINTED-NO-MARKS` for this payload's chart.
    pub(crate) fn painted_no_marks(&self) -> Diagnostic {
        painted_no_marks(self.width, self.resolved["id"].clone(), self.rows.len())
    }
}

/// The width Vega-Lite fits the view to. A card with no room (`card_w <= 0`)
/// leaves `width` out of the spec (`vega_lite.py`), so the view takes the
/// theme's `view.continuousWidth` (a linear or time x scale) or
/// `discreteWidth` (a band or point one) instead. Everything the Python
/// emitters decide off the card keeps reading the card's width.
pub fn view_width(card_w: f64, board_style: Option<&BoardStyle>, x_scale: ViewScale) -> Result<f64, String> {
    if card_w > 0.0 {
        return Ok(card_w);
    }
    let (width, name) = match x_scale {
        ViewScale::Continuous => (board_style.and_then(|s| s.continuous_width), "continuous_width"),
        ViewScale::Discrete => (board_style.and_then(|s| s.discrete_width), "discrete_width"),
    };
    width.ok_or_else(|| format!("a card with no width needs board_style.{name}"))
}

/// Vega's default categorical range (`tableau10`, `vega-scale`'s `scheme`).
const VEGA_TABLEAU10: [&str; 10] =
    ["#4c78a8", "#f58518", "#e45756", "#72b7b2", "#54a24b", "#eeca3b", "#b279a2", "#ff9da6", "#9d755d", "#bab0ac"];

/// Which of the theme's default view widths a chart's x scale takes.
#[derive(Clone, Copy)]
pub enum ViewScale {
    Continuous,
    Discrete,
}

pub(crate) use ::layout::labels_expr::painted_no_marks;

/// The one place the wire's cell markers are decoded (`bind::rows::decode_cells`):
/// every family reads plain numbers from `rows` and `datasets`.
impl<'de> Deserialize<'de> for Payload {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // A unit test writes inline rows and leaves their declared types to
        // `with_test_schema`.
        #[cfg(test)]
        let mut payload = Payload::deserialize(with_test_schema(Value::deserialize(deserializer)?))
            .map_err(serde::de::Error::custom)?;
        #[cfg(not(test))]
        let mut payload = Payload::deserialize(deserializer)?;
        payload.cell_text = Arc::new(::bind::rows::decode_cells(&mut payload.rows, &payload.schema.rows).map_err(serde::de::Error::custom)?.text);
        for (name, rows) in payload.datasets.iter_mut().flat_map(HashMap::iter_mut) {
            let schema = payload.schema.datasets.get(name).ok_or_else(|| serde::de::Error::missing_field("schema"))?;
            ::bind::rows::decode_cells(rows, schema).map_err(serde::de::Error::custom)?;
        }
        Ok(payload)
    }
}

pub fn render(payload: &Payload, fonts: &measure::FontBook) -> Result<String, Diagnostic> {
    render_sized(payload, fonts).map(|(svg, _)| svg)
}

/// How much of a pie its box lets it draw (`families::pie::pie_layout`), decided
/// in the scope `render` opens for the payload.
/// [`pie_layout`] with the failure's class (`WheelError`) kept, for a caller that
/// treats a refusal differently from a verdict on the box.
pub fn pie_layout_classified(
    payload: &Payload,
    fonts: &measure::FontBook,
) -> Result<families::pie::PieLayout, families::pie::WheelError> {
    in_payload_scope(payload, || families::pie::pie_layout_classified(payload, fonts))
}

pub fn pie_layout(
    payload: &Payload,
    fonts: &measure::FontBook,
) -> Result<families::pie::PieLayout, Diagnostic> {
    in_payload_scope(payload, || families::pie::pie_layout(payload, fonts)).map_err(Diagnostic::from)
}

/// `render`, plus the natural height (see `RenderOutput`).
///
/// A payload that carries a `board_style` prints in that board's number
/// locale; one without it renders inside whatever scope the caller opened
/// (a chart drawn by the board composer) or, with none, en-US (production's
/// `DEFAULT_REGIONAL`: a style resolved without a board). The time locale has
/// no such default: a date name formatted outside any scope refuses.
pub fn render_sized(
    payload: &Payload,
    fonts: &measure::FontBook,
) -> Result<(String, Option<f64>), Diagnostic> {
    payload.schema.check(&payload.rows, payload.datasets.as_ref())?;
    in_payload_scope(payload, || render_in_scope(payload, fonts))
}

/// Run `draw` in the scope the payload names: its board style's locales and
/// language, else its bare `language`, else the caller's own.
fn in_payload_scope<T>(payload: &Payload, draw: impl FnOnce() -> T) -> T {
    match (&payload.board_style, payload.language) {
        (Some(style), _) => style.scoped(draw),
        (None, Some(language)) => display_text::language::with_language(language, draw),
        (None, None) => draw(),
    }
}

fn render_in_scope(
    payload: &Payload,
    fonts: &measure::FontBook,
) -> Result<(String, Option<f64>), Diagnostic> {
    let draw = || {
        contract::with_placement(payload.placement, || render_family(payload, fonts))
            .map_err(|d| labels_expr::recode(d, payload))
    };
    labels_expr::fresh_env();
    let needs = labels_expr::needs(&payload.resolved);
    if needs.scales {
        labels_expr::render_passes(&payload.rows, draw)
    } else if needs.data {
        let _open = labels_expr::enter();
        ::layout::labels_expr::view::set_rows(&payload.rows)?;
        draw()
    } else {
        draw()
    }
}

/// A cartesian chart with a position channel unset (a chart authored with no `x`
/// or no `y`) has nothing to plot: it draws its empty frame, as a chart over no
/// rows does.
fn unplotted(resolved: &Value, chart_type: &str) -> bool {
    let unset = |field: &str| resolved.get(field).is_none_or(Value::is_null);
    let wide = resolved.get("wide_measures").and_then(Value::as_array).is_some_and(|m| !m.is_empty());
    match chart_type {
        "bar" | "line" | "area" | "scatter" => unset("x") || (unset("y") && !wide),
        "heatmap" => unset("x") || unset("y"),
        "histogram" => unset("x"),
        _ => false,
    }
}

fn render_family(
    payload: &Payload,
    fonts: &measure::FontBook,
) -> Result<(String, Option<f64>), Diagnostic> {
    let draw = || selected::settled(|| draw_family(payload, fonts));
    match rows_week_start(payload) {
        Some(day) => ::bind::time_locale::with_week_start(day, draw),
        None => draw(),
    }
}

/// The day a chart over weekly rows draws its weeks on, as the engine binds it (`bind::weekly`). `None` for any other chart and
/// for rows that are not one date a week, which keep the board's.
fn rows_week_start(payload: &Payload) -> Option<u8> {
    let resolved = &payload.resolved;
    if !matches!(resolved.get("chart_type")?.as_str()?, "line" | "area" | "bar" | "scatter") {
        return None;
    }
    let x = resolved.get("x")?.as_str()?;
    let texts: Vec<String> = payload
        .rows
        .iter()
        .filter_map(|row| row.get(x))
        .filter(|cell| !cell.is_null())
        .map(|cell| match cell {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        })
        .collect();
    ::bind::weekly::rows_week_start(&texts)
}

/// `WARN-LAYERED-CHART-SHARED-Y-AXIS-SCALE-MISMATCH` for a board the engine refused: the rule the engine states
/// (`bind::layer_axis::crushed_series`) over what the payload resolved. A chart with a layer on a scale of its own, a log or
/// non-quantitative y compares nothing; a wide `y:` leaves out only the base, as the engine does.
fn warn_crushed_layer_series(payload: &Payload, chart_type: &str) {
    let resolved = &payload.resolved;
    let Some(layers) = resolved.get("layers").and_then(Value::as_array).filter(|layers| !layers.is_empty() && matches!(chart_type, "bar" | "line" | "area" | "scatter")) else { return };
    let text = |value: &Value, key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
    let wide = resolved.get("wide_measures").and_then(Value::as_array).is_some_and(|measures| !measures.is_empty());
    let axis = &resolved["style"]["axis_y"];
    let scale = &axis["scale"]["continuous"];
    if layers.iter().any(|layer| !layer["axis_y"]["position"].is_null()) || axis["is_quantitative"] != true || scale["type"] == "log" {
        return;
    }
    let (Some(chart_id), Some(chart_query)) = (text(resolved, "id"), text(resolved, "query_name")) else { return };
    let rows_of = |query: &str| if query == chart_query { Some(&payload.rows) } else { payload.datasets.as_ref()?.get(query) };
    // A wide `y:` is a fold the base has no one column for: only its layers are compared.
    let candidates = text(resolved, "y").filter(|_| !wide).map(|y| (chart_query.clone(), y, vec!["charts".to_string(), chart_id.clone(), "y".to_string()])).into_iter().chain(layers.iter().enumerate().filter_map(|(at, layer)| {
        let path = ["charts", &chart_id, "layers", &at.to_string(), "y"].map(String::from).to_vec();
        Some((text(layer, "query_name")?, text(layer, "y")?, path))
    }));
    let mut seen: Vec<(String, String)> = Vec::new();
    let mut series = Vec::new();
    for (query, col, path) in candidates {
        if seen.contains(&(query.clone(), col.clone())) {
            continue;
        }
        seen.push((query.clone(), col.clone()));
        let Some(rows) = rows_of(&query) else { continue };
        let values: Vec<f64> = rows.iter().filter_map(|row| ::bind::layer_axis::numeric_cell(row.get(&col)?)).collect();
        if let (Some(lo), Some(hi)) = (values.iter().copied().reduce(f64::min), values.iter().copied().reduce(f64::max)) {
            series.push(::bind::layer_axis::YSeries { path, col, lo, hi });
        }
    }
    let domain = scale["domain"].as_array().and_then(|pair| Some((pair.first()?.as_f64()?, pair.get(1)?.as_f64()?))).map(|(a, b)| (a.min(b), a.max(b)));
    let (pins, zero_baked) = ((axis["domain_min"].as_f64(), axis["domain_max"].as_f64()), scale["zero"] == true);
    if let Some(warning) = ::bind::layer_axis::crushed_series(&chart_id, &series, |extent| ::bind::plot::domain::effective_domain(domain, pins, zero_baked, None, Some(extent))) {
        diagnostic::warn(warning);
    }
}

fn draw_family(
    payload: &Payload,
    fonts: &measure::FontBook,
) -> Result<(String, Option<f64>), Diagnostic> {
    let chart_type = payload
        .resolved
        .get("chart_type")
        .and_then(Value::as_str)
        .ok_or("payload.resolved.chart_type missing")?;
    labels_expr::validate(&payload.resolved)?;
    families::legend::refuse_unmodeled_slide(chart_type, &payload.resolved)?;
    let shifted = title_shift::for_family(payload, chart_type)?;
    let payload: &Payload = &shifted;
    warn_crushed_layer_series(payload, chart_type);
    // A query that returned no rows resolves with every field that samples the
    // data unset (`orientation`, `stacked_domain_max`, `columns`, ...), so the
    // family models below cannot deserialize it: the empty result is decided
    // here, ahead of any of them. A callout has no query (`query_name` is
    // `None`), so no rows is its normal shape.
    // A custom template decides its own empty drawing: it gets `rows` as is.
    if chart_type == "custom" {
        return families::custom::render(payload).map(|svg| (svg, None));
    }
    // A chart authored with no `x` or no `y` is an authoring state: it draws its empty frame.
    let authored_empty = unplotted(&payload.resolved, chart_type);
    // Nothing to plot (no rows, or no value in the plotted column) is one quiet card in every
    // chart family; a map with no rows is a base map, which `geoshape` decides itself.
    if !authored_empty
        && matches!(chart_type, "bar" | "line" | "area" | "scatter" | "heatmap" | "histogram" | "pie" | "point_map")
        && families::no_results::nothing_to_plot(payload, chart_type)?
    {
        families::cartesian_errors::check(payload, chart_type)?;
        return families::no_results::render(chart_type, payload, fonts).map(|svg| (svg, None));
    }
    // A callout has no query, so no rows is its normal shape.
    if (payload.is_empty_result() || authored_empty) && !matches!(chart_type, "callout" | "geoshape") {
        // The empty chart still raises what production raises of its resolved model.
        if matches!(chart_type, "bar" | "line" | "area" | "scatter" | "heatmap" | "histogram") {
            families::cartesian_errors::check(payload, chart_type)?;
        }
        return families::empty::render(chart_type, payload, fonts).map(|svg| (svg, None));
    }
    families::cartesian_errors::check(payload, chart_type)?;
    payload_schema::refuse_text_measures(payload, chart_type)?;
    // A Vega-family root is `class="marks"`, the host of the hover markers.
    if chart_type == "callout" {
        let (svg, natural_height) = families::callout_card::render_sized(payload)?;
        return Ok((svg, Some(natural_height)));
    }
    let svg = match chart_type {
        "pie" => families::pie::render(payload, fonts).and_then(|svg| Ok(contract::stamp_view_root(svg)?))?,
        "bar" => {
            families::bar::production_errors(payload)?;
            families::bar::render(payload, fonts).and_then(|svg| Ok(contract::stamp_view_root(svg)?))?
        }
        "line" => families::line::render(payload, fonts).and_then(|svg| Ok(contract::stamp_view_root(svg)?))?,
        "area" => families::area::render(payload, fonts).and_then(|svg| Ok(contract::stamp_view_root(svg)?))?,
        "scatter" => families::scatter::render(payload, fonts).and_then(|svg| Ok(contract::stamp_view_root(svg)?))?,
        "heatmap" => families::heatmap::render(payload, fonts).and_then(|svg| Ok(contract::stamp_view_root(svg)?))?,
        "geoshape" => families::geo::geoshape::render(payload, fonts).and_then(|svg| Ok(contract::stamp_view_root(svg)?))?,
        "point_map" => families::geo::point_map::render(payload, fonts).and_then(|svg| Ok(contract::stamp_view_root(svg)?))?,
        "histogram" => families::histogram::render(payload, fonts).and_then(|svg| Ok(contract::stamp_view_root(svg)?))?,
        "kpi" => families::kpi::render(payload, fonts)?,
        "table" => families::table::render(payload, fonts)?,
        "spark_bar" => families::spark_bar::render(payload, fonts)?,
        "sankey" => families::sankey::render(payload, fonts).and_then(contract::stamp_view_root)?,
        other => return Err(format!("chart family not implemented: {other}").into()),
    };
    if matches!(chart_type, "bar" | "line" | "area" | "scatter" | "histogram") {
        axis_unit::check(&payload.resolved, &svg)?;
    }
    Ok((svg, None))
}

fn is_table(payload: &Payload) -> bool {
    payload.resolved.get("chart_type").and_then(Value::as_str) == Some("table")
}

/// A table's height with nothing bounding it: the one measure core sizes a
/// table slot from (`measure_table_height`). Warnings of the probe render are
/// dropped.
pub fn table_natural_height(payload: &Payload, fonts: &measure::FontBook) -> Result<f64, Diagnostic> {
    let mut probe = payload.clone();
    probe.height = 0.0;
    let svg = diagnostic::collect(|| render(&probe, fonts)).0?;
    Ok(board::extract_svg_height(&svg)?)
}

/// `render_fitted`, plus a table's natural height for the callers that read
/// it (the binding and the CLI); the board composer renders without it.
pub fn render_measured(payload: &Payload, fonts: &measure::FontBook) -> Result<RenderOutput, Diagnostic> {
    if payload.measuring && !is_table(payload) {
        return render_probe(payload, fonts);
    }
    let mut output = render_fitted(payload, fonts)?;
    if is_table(payload) {
        output.natural_height = Some(if payload.height > 0.0 {
            table_natural_height(payload, fonts)?
        } else {
            board::extract_svg_height(&output.svg)?
        });
    }
    Ok(output)
}

/// A sizing probe's render: the box a layout sizes a slot from. Width-corrected
/// like the render at the settled slot, but not height-corrected: that
/// correction belongs to the render at the slot the box decides, and applying it
/// here would size the slot off the shrunk height. `natural_height` is the box.
fn render_probe(payload: &Payload, fonts: &measure::FontBook) -> Result<RenderOutput, Diagnostic> {
    let ((fitted, warnings), text_lines) = diagnostic::collect_text_lines(|| diagnostic::collect(|| render_width_fitted(payload, fonts)));
    let (svg, _) = fitted?;
    let natural_height = Some(board::extract_svg_height(&svg)?);
    Ok(RenderOutput { svg, warnings, text_lines, natural_height })
}

pub fn render_output(payload: &Payload, fonts: &measure::FontBook) -> Result<RenderOutput, Diagnostic> {
    let ((sized, warnings), text_lines) = diagnostic::collect_text_lines(|| diagnostic::collect(|| render_sized(payload, fonts)));
    let (svg, natural_height) = sized?;
    Ok(RenderOutput { svg, warnings, text_lines, natural_height })
}

/// `render`, corrected for a support_table attachment's own width overhead
/// (`layout_sizing.py::_make_data_aware_height_provider`'s `provider()`,
/// `render_ctx.support_table_corrected_widths`).
/// A support_table chart switches its spec to `autosize: pad`
/// (`support_table_attachment.py:2050`) — spec.width becomes the INNER plot
/// rect, and Vega adds axis-label/legend chrome beyond it, so a naive
/// `render()` call's outer canvas can overshoot `payload.width`. Production
/// compensates by measuring the first render's overshoot and re-rendering at
/// a pre-shrunk spec.width so the corrected outer SVG fits the caller's slot.
/// Returns the corrected SVG and, when a correction actually fired, the
/// width-corrected `Payload` (so a caller chaining a further correction on
/// top — `render_fitted`'s own height half — starts from the right width).
/// Whether `payload` can carry either correction at all: support_table's
/// modeled port arms are bar/line/area only (docs/laws-support-table.md —
/// scatter/heatmap/pie never attach one on the authored surface's own
/// family-scoped fields either, and every OTHER family — table, kpi,
/// spark_bar — has no `support_table` field to attach one to). Shared by
/// both corrections below: a chart outside this gate must never re-render
/// at a corrected width OR height, or a family with its OWN unrelated
/// height-fitting law (`table.rs`'s own pagination re-flow chief among
/// them) sees its slot height silently shrunk by this gate's math.
pub(crate) fn is_support_table_arm(payload: &Payload) -> Result<bool, String> {
    let chart_type = payload
        .resolved
        .get("chart_type")
        .and_then(Value::as_str)
        .ok_or("payload.resolved.chart_type missing")?;
    if !matches!(chart_type, "bar" | "line" | "area" | "histogram") {
        return Ok(false);
    }
    Ok(payload.resolved.get("support_table").is_some_and(|v| !v.is_null()))
}

fn render_width_fitted(
    payload: &Payload,
    fonts: &measure::FontBook,
) -> Result<(String, Option<Payload>), Diagnostic> {
    // The first render wears the resolve production measured its overhead from;
    // the payload's own is the shrunk width's, which the second render wears.
    let slot_resolved = payload.resolved.get("slot_resolved").filter(|v| !v.is_null());
    let first_pass = slot_resolved.map(|resolved| payload.with_inputs(resolved.clone(), payload.rows.clone()));
    let svg = render(first_pass.as_ref().unwrap_or(payload), fonts)?;
    if !is_support_table_arm(payload)? {
        return Ok((svg, None));
    }
    let chart_type = payload
        .resolved
        .get("chart_type")
        .and_then(Value::as_str)
        .expect("is_support_table_arm already required chart_type");
    let chart_id = payload.resolved.get("id").and_then(Value::as_str).unwrap_or("<unknown>");
    let actual_width = board::extract_svg_width(&svg)?;
    let orientation = payload.resolved.get("orientation").and_then(Value::as_str);
    let corrected = ::layout::plot::pad::support_table_width_correction(
        chart_id,
        chart_type == "bar" && orientation == Some("horizontal"),
        payload.width,
        actual_width,
    )?;
    match corrected {
        None => Ok((svg, None)),
        Some(shrunk_width) => {
            let mut corrected_payload = payload.clone();
            corrected_payload.slot_width = Some(payload.width);
            corrected_payload.width = shrunk_width;
            if let Some(resolved) = corrected_payload.resolved.as_object_mut() {
                resolved.remove("slot_resolved");
            }
            let svg = render(&corrected_payload, fonts)
                .map_err(|e| e.in_context(&format!("chart {chart_id} refused during width-correction re-render")))?;
            Ok((svg, Some(corrected_payload)))
        }
    }
}

/// Every caller that hands a chart-family `Payload` to a REAL layout slot —
/// the per-chart sweep's own binary entry point (`main.rs`) and the board
/// composer's per-item render (`board::render_chart_item`) — must call this
/// instead of bare `render`, or a support_table chart's canvas silently
/// grows past the box the sizing/oracle math already agreed on. `render`
/// itself stays a plain one-shot dispatcher: this wrapper's own corrected
/// re-renders call it directly.
///
/// The sizing pass's render-first height measurement
/// (`sizing::render_first_vega_height`) does NOT call this — it calls
/// `render_width_fitted` directly. Production's own render-first sizing
/// pass (`layout_sizing.py::_make_data_aware_height_provider`) applies the SAME width correction
/// inline (its box height is measured off that corrected render), but its
/// height correction (`_correct_support_table_height`, called only from
/// `_align_cols_heights` and `_fix_slot_heights_in_tree`) runs strictly later, on the FINAL render
/// at the already-decided slot height — never during the box-sizing pass
/// itself. Applying it here too would size the box off the CORRECTED
/// (shrunk) height where production sizes it off the uncorrected one.
pub fn render_fitted(payload: &Payload, fonts: &measure::FontBook) -> Result<RenderOutput, Diagnostic> {
    render_fitted_natural(payload, payload, fonts)
}

/// `render_fitted` for a slot rendered first from `natural`, the payload at
/// the chart's sizing-time height. Production keeps that cached render while
/// the box still holds its height (`abs(natural_h - item.height) < 1`) and
/// corrects it against the box only if the canvas overshoots
/// (`_correct_support_table_height`); a box moved away from it re-renders
/// at the box height (`_fix_slot_heights_in_tree`), which is `slot` itself.
pub fn render_fitted_natural(
    natural: &Payload,
    slot: &Payload,
    fonts: &measure::FontBook,
) -> Result<RenderOutput, Diagnostic> {
    if !is_support_table_arm(slot)? {
        // A chart keeps the sizing render only once its canvas overshot the estimate, which a
        // re-render at the overshot box would not reproduce, and only while the box holds that
        // height. A small-multiples composite solves its canvas onto its box
        // (`compose_facet_full`), so it always renders at the box, as production's
        // slot-height pass does.
        if natural.measuring && natural.height != slot.height && slot.resolved["multiples"].is_null() {
            let chart_type = natural
                .resolved
                .get("chart_type")
                .and_then(Value::as_str)
                .ok_or("payload.resolved.chart_type missing")?;
            // A shape the composer refuses only at the estimate's height is the
            // box's to render (or refuse) on its own.
            if let Ok(cached) = render_output(natural, fonts) {
                let natural_box = sizing::clamp_render_first_height(
                    chart_type,
                    board::extract_svg_height(&cached.svg)?,
                    natural.height,
                );
                if natural_box != natural.height && !sizing::height_moved(natural_box, slot.height) {
                    return Ok(cached);
                }
            }
        }
        return render_output(slot, fonts);
    }
    let (svg, _, rendered) = render_fitted_with_payload(natural, slot, fonts)?;
    // Production's warning pass renders the spec at the layout width, before any
    // support_table correction, so the warnings are that first render's; its
    // own refusal, if any, is the corrected render's to raise.
    let ((_, warnings), text_lines) = diagnostic::collect_text_lines(|| diagnostic::collect(|| render_sized(rendered, fonts)));
    Ok(RenderOutput { svg, warnings, text_lines, natural_height: None })
}

/// `render_fitted`, also handing back the payload of the render that produced
/// the SVG — the width/height-corrected one on a support_table chart, the
/// caller's own otherwise — so `render_layout` describes that render, and the
/// payload (`natural` or `slot`) the first render was made from.
fn render_fitted_with_payload<'a>(
    natural: &'a Payload,
    slot: &'a Payload,
    fonts: &measure::FontBook,
) -> Result<(String, Cow<'a, Payload>, &'a Payload), Diagnostic> {
    let (svg, width_corrected_payload) = render_width_fitted(natural, fonts)?;
    if !is_support_table_arm(natural)? {
        return Ok((svg, Cow::Borrowed(natural), natural));
    }
    let chart_id = natural.resolved.get("id").and_then(Value::as_str).unwrap_or("<unknown>");
    // layout_sizing.py's `_correct_support_table_height` (the title
    // offset is a closed-form `plot_top` term, not part of this correction —
    // `support_table::support_table_title_offset_correction`): the
    // SAME autosize:pad overshoot the width correction above measures on
    // the horizontal axis also overshoots vertically, so measure the
    // (possibly width-corrected) render's actual height and shrink again if
    // it overshoots the slot.
    let actual_height = board::extract_svg_height(&svg)?;
    if natural.height != slot.height {
        let chart_type = natural
            .resolved
            .get("chart_type")
            .and_then(Value::as_str)
            .expect("is_support_table_arm already required chart_type");
        let natural_box = sizing::clamp_render_first_height(chart_type, actual_height, natural.height);
        if sizing::height_moved(natural_box, slot.height) {
            return render_fitted_with_payload(slot, slot, fonts);
        }
    }
    match ::layout::plot::pad::overshoot_correction(slot.height, actual_height) {
        None => Ok((svg, width_corrected_payload.map_or(Cow::Borrowed(natural), Cow::Owned), natural)),
        Some(shrunk_height) => {
            let mut corrected_payload = width_corrected_payload.unwrap_or_else(|| natural.clone());
            corrected_payload.height = shrunk_height;
            let svg = render(&corrected_payload, fonts)
                .map_err(|e| e.in_context(&format!("chart {chart_id} refused during height-correction re-render")))?;
            Ok((svg, Cow::Owned(corrected_payload), natural))
        }
    }
}

/// The plot rect the render `render_fitted` writes settled on, as JSON —
/// line and area, the families that hand their `PlotRect` out of the render.
/// Re-runs `render_fitted`'s chain to learn its final payload, then renders
/// that payload once more for the rect; the SVG itself is not returned.
/// A support_table chart on line's legacy splice refuses: the splice
/// composes its strip after the negotiation, so no rect is known to
/// describe the written SVG.
pub fn render_layout(payload: &Payload, fonts: &measure::FontBook) -> Result<Value, Diagnostic> {
    in_payload_scope(payload, || layout_in_scope(payload, fonts))
}

fn layout_in_scope(payload: &Payload, fonts: &measure::FontBook) -> Result<Value, Diagnostic> {
    let (_, fitted, _) = render_fitted_with_payload(payload, payload, fonts)?;
    let chart_type = fitted
        .resolved
        .get("chart_type")
        .and_then(Value::as_str)
        .ok_or("payload.resolved.chart_type missing")?;
    let draw_areas = match chart_type {
        "line" => false,
        "area" => true,
        other => {
            return Err(format!(
                "layout dump: {other} does not hand its plot rect out of its render — only \
                 line and area do"
            ).into())
        }
    };
    if !fitted.resolved["multiples"].is_null() {
        return Err("layout dump: multiples has no single plot rect, a facet composite has many".into());
    }
    let (_, plot) = families::line::render_with_layout(&fitted, fonts, draw_areas)?;
    if is_support_table_arm(&fitted)? && plot.composed_rows.is_none() {
        return Err("layout dump: this support_table chart took line's legacy splice, which \
                    composes its strip after the negotiation — not modeled"
            .into());
    }
    Ok(serde_json::to_value(plot).map_err(|e| format!("layout dump: {e}"))?)
}
