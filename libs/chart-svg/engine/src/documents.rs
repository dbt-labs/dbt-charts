//! The documents a render hands a host beside its picture: the board as data, built from the compiled board's
//! document and the run's rows, with no layout and no drawing. A board the engine cannot draw still has them.
//!
//! `data` is the flat, name-keyed one: each query once with its rows, each chart by its public id with the
//! fields its author wrote, a failed chart as its error, and the variable values the rows were produced with.
//! A host writes the string out; only the `text` document's per-chart words (`ChartText`) are read back, through a wire schema.

use bind::context::Context;
use board_model::board::layout::{Layout, LayoutItem};
use board_model::board::{Board, BoardBody, Visible};
use board_model::style::bar::StackMode;
use diagnostic::{diag, Diagnostic};
use indexmap::IndexMap;
use std::collections::BTreeMap;
use model_core::Spell;
use normalize::document::{Document, DocumentItem, DocumentLayout};
use normalize::CompiledBoard;
use serde_json::{json, Map, Value};

use crate::facts::EngineFacts;
use crate::host::{self, RunFacts};

/// The wire version of every document; a reader refuses another.
pub const VERSION: u32 = 1;

/// The authored chart fields a document carries, in reading order (the accepted chart surface of `core/AGENTS.md`).
const CHART_FIELDS: [&str; 41] = [
    "type", "title", "subtitle", "label", "notes", "message", "link", "x", "y", "y_start", "color", "size", "shape", "theta", "format",
    "height", "x_label", "y_label", "field_labels", "tooltip", "geo", "geo_source", "lookup", "value", "support", "good", "glyph", "rows",
    "values", "row_role", "row_level", "total", "projection", "latitude", "longitude", "collapse", "sort", "connect", "multiples",
    "support_table", "spanners",
];

/// A chart's fields as its author wrote them: an empty text, an empty map or list and an unset field are absent.
fn authored(chart: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for field in CHART_FIELDS {
        let Some(value) = chart.get(field) else { continue };
        let empty = match value {
            Value::Null => true,
            Value::Bool(false) => field == "collapse",
            Value::String(text) => text.is_empty(),
            Value::Array(items) => items.is_empty(),
            Value::Object(fields) => fields.is_empty(),
            _ => false,
        };
        if !empty {
            out.insert(field.to_string(), value.clone());
        }
    }
    out
}

/// A chart's fields as its author spelled them, each layer that reads a query of its own naming it as the document's `queries` do. A
/// layer's `style` is left out, as no document carries a chart's.
fn spelled_chart(document: &Document, board: &Board, chart: &board_model::chart::ChartPatch) -> Result<Map<String, Value>, Diagnostic> {
    let mut fields = spell_of(chart);
    if let Some(layers) = fields.get_mut("layers").and_then(Value::as_array_mut) {
        let authored = chart.layers().zip(chart.query_slots().1);
        for (layer, (patch, query)) in layers.iter_mut().filter_map(Value::as_object_mut).zip(authored) {
            layer.shift_remove("style");
            layer.insert("type".to_string(), json!(patch.family()));
            if let Some(id) = query {
                let key = crate::plan::key_of(board, &id);
                let query = document.queries.iter().find(|q| q.key == key).ok_or_else(|| diag::err_internal(format!("the board holds no query {key}")))?;
                layer.insert("query".to_string(), Value::String(query.name.clone()));
            }
        }
    }
    Ok(fields)
}

/// What kind of cell each column holds, which a summary of the rows reads where the wire's JSON no longer says (a date is text there).
fn kinds_of(dataset: &column_types::Dataset) -> BTreeMap<String, String> {
    let kinds = dataset.schema.0.iter().map(|(name, kind)| {
        let kind = match kind {
            column_types::ColumnType::Integer | column_types::ColumnType::Float | column_types::ColumnType::Decimal => "number",
            column_types::ColumnType::String => "text",
            _ => "other",
        };
        (name.to_string(), kind.to_string())
    });
    kinds.collect()
}

/// The rows of a query under a cap: its first and last rows when it holds more, and the record of what was dropped.
fn capped(rows: &[Map<String, Value>], cap: usize) -> (Vec<Value>, Option<Value>) {
    if rows.len() <= cap {
        return (rows.iter().cloned().map(Value::Object).collect(), None);
    }
    let tail = cap / 2;
    let head = cap - tail;
    let kept = rows[..head].iter().chain(&rows[rows.len() - tail..]).cloned().map(Value::Object).collect();
    (kept, Some(json!({"head": head, "tail": tail, "total": rows.len()})))
}

/// What every document reads of one run: the board with its words filled, the compiled board's document, each chart's
/// authored fields, the rows each query holds and the charts that failed.
struct Built<'a> {
    compiled: &'a CompiledBoard,
    document: Document,
    board: Board,
    spelled: IndexMap<&'a str, Map<String, Value>>,
    public: BTreeMap<&'a str, &'a str>,
    datasets: IndexMap<String, column_types::Dataset>,
    failed: BTreeMap<String, Value>,
    /// What each placed chart prints beyond its authored fields (its filled title, a KPI's headline and support), by public id.
    derived: BTreeMap<String, ChartText>,
    values: IndexMap<String, board_model::variable_value::VariableValue>,
    cap: usize,
    /// The chart items carry what they print beyond their authored fields, and each board how it arranges them.
    texts: bool,
    /// What a `visible:` condition is read over.
    styles: bind::board::ChartStyles,
    run: bind::run::RunResult,
}

/// The rows and format settings a `y` column's range reads.
struct YColumn<'a> {
    y: &'a str,
    rows: &'a [Map<String, Value>],
    normalized: bool,
    rungs: Option<&'a [f64]>,
    declared: Option<&'a str>,
    aliases: &'a IndexMap<String, bind::formats::Alias>,
}

/// A cartesian chart's `y` column as a range, `lo–hi`, in the axis's own format: none where the column is not all numbers; a value the
/// format refuses is its error. A normalized stack's range is the shares its segments draw, the values its percent axis reads.
fn y_range(context: &Context, chart: &bind::bound::Chart, column: YColumn<'_>) -> Result<Option<String>, Diagnostic> {
    let YColumn { y, rows, normalized, rungs, declared, aliases } = column;
    let plane = match &chart.family {
        Ok(bind::bound::Family::Cartesian(bind::bound::Cartesian::Plane(plane))) => plane,
        // A chart the engine does not draw yet (a query that declares its axis column's format) words its range in that format.
        Err(_) => return declared_range(context, y, rows, declared, aliases),
        _ => return Ok(None),
    };
    // A horizontal bar's value axis runs along x.
    let axis = match (&plane.y().first().map(|scale| &scale.kind), &plane.x().kind) {
        (Some(bind::bound::ScaleKind::Linear(axis)), _) | (_, bind::bound::ScaleKind::Linear(axis)) => axis,
        _ => return Ok(None),
    };
    let values = if normalized {
        // A segment spans its share (an area's pile, a bar's `y0..y1`); a sign whose pile sums to zero has none (NaN).
        let datums = plane.layers().first().into_iter().flat_map(|layer| layer.panels.iter().flatten());
        datums.filter(|datum| datum.defined).map(|datum| datum.pile.map_or(datum.y1 - datum.y0, |(below, end)| end - below).abs()).filter(|share| share.is_finite()).collect()
    } else {
        let Some(values) = rows.iter().filter_map(|row| row.get(y)).filter(|v| !v.is_null()).map(Value::as_f64).collect::<Option<Vec<f64>>>() else { return Ok(None) };
        values
    };
    if values.is_empty() {
        return Ok(None);
    }
    let lo = values.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let locale = &context.number_locale;
    let formats = bind::formats::Formats::new(&context.number_locale, Some(aliases));
    // A percent axis words its ticks at the precision the ladder's step needs, and the range follows it.
    let ticked = match rungs.filter(|_| axis.format.spec.ends_with('%')) {
        Some(rungs) => bind::families::cartesian::tick_label_spec(&axis.format, &axis.labeling, rungs)?.map(|(prefix, spec)| bind::formats::ResolvedFormat { prefix: format!("{prefix}{}", axis.format.prefix), raw: Some(spec.clone()), spec, ..axis.format.clone() }),
        None => None,
    };
    let format = &ticked.as_ref().unwrap_or(&axis.format).with_register(bind::formats::Notation::Analytic);
    let paint = |value| bind::formats::paint_parts(value, format, formats, locale);
    Ok(Some(format!("{}–{}", paint(lo)?, paint(hi)?)))
}

/// `rows`' `y` column as a range in the format the chart or its query declares for it, else the house one (the axis the engine does
/// not draw yet is worded by what its author wrote); none where the column is not all numbers.
fn declared_range(context: &Context, y: &str, rows: &[Map<String, Value>], declared: Option<&str>, aliases: &IndexMap<String, bind::formats::Alias>) -> Result<Option<String>, Diagnostic> {
    let Some(values) = rows.iter().filter_map(|row| row.get(y)).filter(|v| !v.is_null()).map(Value::as_f64).collect::<Option<Vec<f64>>>() else { return Ok(None) };
    let (Some(lo), Some(hi)) = (values.iter().copied().reduce(f64::min), values.iter().copied().reduce(f64::max)) else { return Ok(None) };
    let format = declared.map(bind::formats::AuthoredFormat::named).unwrap_or_default();
    let (locale, formats) = (&context.number_locale, bind::formats::Formats::new(&context.number_locale, Some(aliases)));
    Ok(Some(format!("{}–{}", bind::formats::format_value(lo, &format, formats, locale)?, bind::formats::format_value(hi, &format, formats, locale)?)))
}

/// How much of a table the text document previews.
const TABLE_PREVIEW_ROWS: usize = 3;
const TABLE_PREVIEW_COLUMNS: usize = 20;

/// The words the `text` document carries for a placed chart, under its item's `text`: the wire `tests/fixtures/wire/chart_text.schema.json`
/// pins and the host's `ChartText` reads.
#[derive(Default, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ChartText {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kpi: Option<KpiText>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<TableText>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y_range: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorText>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channels: Option<ChannelsText>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layers: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kinds: Option<BTreeMap<String, String>>,
    /// `kinds` of each query a layer reads in place of the chart's, by query name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layer_kinds: Option<BTreeMap<String, BTreeMap<String, String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chart_type: Option<String>,
    /// What the chart's picture shows, worded ([`crate::drawn_words::line`]): absent for a chart that was not drawn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drawn: Option<String>,
    /// The cell a focused chart had on its board before `chart_focus` narrowed it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placed: Option<String>,
}

#[derive(serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct KpiText {
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub support: Option<String>,
}

#[derive(serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TableText {
    pub columns: Vec<TableColumnText>,
    pub rows: Vec<IndexMap<String, String>>,
    /// The table's last row as its columns paint it, when it holds more rows than the preview shows (a totals row sits there).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<IndexMap<String, String>>,
}

#[derive(serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TableColumnText {
    pub key: String,
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "crate::plan::nullable_text"))]
    pub format: Option<String>,
}

#[derive(serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ErrorText {
    pub code: String,
    pub message: String,
    pub fields: Value,
}

#[derive(Default, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChannelsText {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Value>,
}

/// How a board arranges its items in the `text` document, under the board's `layout`: the wire
/// `tests/fixtures/wire/board_layout.schema.json` pins and the host's `LayoutText` reads. `hidden` lists the positions
/// in the board's `items` whose `visible:` condition came out false; the document still carries those items.
#[derive(serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LayoutText {
    pub kind: LayoutKind,
    /// A grid's column count.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<Vec<usize>>,
}

#[derive(serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum LayoutKind {
    Rows,
    Cols,
    Grid,
    Tabs,
}

/// What a bound chart prints beyond its authored fields: its title as filled and, for a KPI, the headline and support line as the card draws them.
fn derived_of(chart: &bind::bound::Chart) -> ChartText {
    let mut out = ChartText::default();
    // A pie, a map, a KPI and a spark bar hold their title beside their own bound data, not on the chart.
    let own_title = match &chart.family {
        Ok(bind::bound::Family::Pie(pie)) => pie.title.as_ref(),
        Ok(bind::bound::Family::Geoshape(map)) => map.title.as_ref(),
        Ok(bind::bound::Family::PointMap(map)) => map.title.as_ref(),
        Ok(bind::bound::Family::Kpi(kpi)) => kpi.title.as_ref(),
        Ok(bind::bound::Family::SparkBar(spark)) => spark.title.as_ref(),
        _ => None,
    };
    if let Some(title) = chart.title.as_ref().or(own_title) {
        out.title = Some(title.clone());
    }
    if let Ok(bind::bound::Family::Kpi(kpi)) = &chart.family {
        // A glyph a `good` sign draws is the card's, not the author's.
        let value = if kpi.glyph.is_empty() || kpi.arrow { kpi.text.clone() } else { format!("{} {}", kpi.glyph, kpi.text) };
        let mut text = KpiText { value, support: None };
        if let Some(support) = &kpi.support {
            let glyph = if support.arrow { "" } else { support.glyph.as_str() };
            let line = [glyph, support.value.as_str(), support.explainer.as_str()].iter().filter(|part| !part.is_empty()).copied().collect::<Vec<_>>().join(" ");
            if !line.is_empty() {
                text.support = Some(line);
            }
        }
        out.kpi = Some(text);
    }
    if let Ok(bind::bound::Family::Callout(callout)) = &chart.family {
        if let Some(title) = &callout.title {
            out.title = Some(title.clone());
        }
        out.message = Some(callout.message.clone());
    }
    if let Ok(bind::bound::Family::Table(table)) = &chart.family {
        let columns = table.columns.iter().map(|column| TableColumnText { key: spelled_key(&column.key), format: column.format.clone() }).collect();
        let (rows, last) = table_preview(table);
        out.table = Some(TableText { columns, rows, last });
    }
    out
}

/// A pivot leaf's key reads its levels in turn (`East revenue`).
fn spelled_key(key: &str) -> String {
    key.replace(bind::table_pivot::PIVOT_LEAF_SEP, " ")
}

/// The first rows of a table as its columns paint them, one `{column: text}` object per row.
/// The first rows of a table as its columns paint them, one `{column: text}` object per row, and its last row when the preview
/// stops short of it. A cell a spark draws in place of its text reads as the mark it draws.
/// One table row as its columns paint it, by column.
type TableRow = IndexMap<String, String>;

fn table_preview(table: &bind::bound::Table) -> (Vec<TableRow>, Option<TableRow>) {
    use bind::bound::{SparkMark, TableCell};
    let columns = table.columns.iter().take(TABLE_PREVIEW_COLUMNS);
    let total = table.columns.first().map_or(0, |column| column.cells.len());
    let painted = |cell: &TableCell| match cell {
        TableCell::Text(text) | TableCell::Date(text) | TableCell::Tabular(text) => text.clone(),
        TableCell::Null | TableCell::TabularNull => d3rs::native::NULL_DISPLAY.to_string(),
        TableCell::Number(number) => format!("{}{}{}", number.measured_prefix, number.number, number.measured_suffix),
        TableCell::List(items) => items.join(", "),
    };
    let row_of = |row: usize| -> TableRow {
        columns
            .clone()
            .filter_map(|column| {
                let mark = column.spark.as_ref().and_then(|spark| spark.marks.get(row)?.as_ref());
                let text = match mark {
                    Some(SparkMark::Bar { .. } | SparkMark::Column { .. } | SparkMark::Columns { .. }) => "▇ (bar)".to_string(),
                    Some(SparkMark::Empty) | None => painted(column.cells.get(row)?),
                    Some(SparkMark::Line { .. }) => "∿ (line)".to_string(),
                    Some(SparkMark::Area { .. }) => "◢ (area)".to_string(),
                    Some(SparkMark::Single { .. }) => "• (one value)".to_string(),
                };
                Some((spelled_key(&column.key), text))
            })
            .collect()
    };
    let rows = (0..total.min(TABLE_PREVIEW_ROWS)).map(row_of).collect();
    (rows, (total > TABLE_PREVIEW_ROWS).then(|| row_of(total - 1)))
}

/// A chart as a document shows it: its authored fields and the stored names of the queries it reads, its own and its layers'.
struct Shown {
    fields: Map<String, Value>,
    query: Option<String>,
    layer_queries: Vec<String>,
}

/// The queries `chart`'s layers read in place of `own`, by stored name, each once in layer order.
fn layer_queries(chart: &Map<String, Value>, own: Option<&str>) -> Vec<String> {
    let layers = chart.get("layers").and_then(Value::as_array).into_iter().flatten();
    let names: indexmap::IndexSet<&str> = layers.filter_map(|layer| layer.get("query")?.as_str()).filter(|name| Some(*name) != own).collect();
    names.into_iter().map(str::to_string).collect()
}

impl<'a> Built<'a> {
    fn new(compiled: &'a CompiledBoard, mut facts: RunFacts, cap: usize, texts: bool, y_rungs: &BTreeMap<String, Vec<f64>>, drawn: &BTreeMap<String, crate::drawn::Record>) -> Result<Self, Diagnostic> {
        if cap < 1 {
            return Err(diag::err_internal(format!("max_rows_per_query must be a positive int, got {cap}")));
        }
        let document = compiled.document()?;
        let (board, styles, resolved, nested) = host::prepare(compiled)?;
        let board = host::widened(&board, &facts.derived_formats).map_err(diag::err_internal)?.unwrap_or(board);
        let datasets = facts.datasets.clone();
        let chart_errors = facts.chart_errors.clone();
        // The run decodes each execute error strictly, and a host's own words need not fill its code's template (a warehouse's
        // message rides in its own field): such an error stands in for itself in the run, and the document carries the host's.
        facts.chart_errors = chart_errors
            .iter()
            .map(|(chart, error)| {
                let usable = host::failure(error, Some(chart)).is_ok();
                let stand_in = || json!({"code": "ERR-INTERNAL", "fields": {"message": error["message"].as_str().unwrap_or("the chart's query failed")}});
                (chart.clone(), if usable { error.clone() } else { stand_in() })
            })
            .collect();
        let values = facts.variables.clone();
        let run = host::run_result(compiled, &board, facts).map_err(diag::err_internal)?;
        let scope = crate::scope::of(board.regional.as_ref())?;
        let bound = scope.within(|| bind::bind(&board, &styles, &run))?;
        // A chart whose query failed carries the host's own error, message included; one the bind failed is worded from its code.
        let mut failed: BTreeMap<String, Value> = chart_errors.iter().map(|(chart, error)| (chart.clone(), error.clone())).collect();
        for chart in bound.charts().values() {
            let Err(failure) = &chart.family else { continue };
            // A chart the engine does not draw yet is not a failed chart: its data is as good as any.
            if failure.diagnostic.code == diagnostic::codes::ERR_ENGINE_REFUSED.id {
                continue;
            }
            let public = compiled.structure.index.public_ids.get(&failure.chart).map_or(failure.chart.as_str(), String::as_str);
            if failed.contains_key(public) {
                continue;
            }
            let diagnostic = &failure.diagnostic;
            let message = diagnostic.message().map_err(|e| diag::err_internal(format!("{e:?}")))?;
            failed.insert(public.to_string(), json!({"code": diagnostic.code, "message": message, "fields": diagnostic.params}));
        }
        let mut host_facts = host::Facts::of(&board, styles, &resolved, nested, String::new());
        let styles = std::mem::take(&mut host_facts.styles);
        let context = &styles.context;
        // A chart that names none of its channels reads them off its result's shape; the text names them as the bind bound them.
        let named = bind::positional::rewrite(&board, &styles, &run)?;
        let slotted = bind::positional::reslot(&named, &styles)?;
        // Only the text words read the planned colors; the data documents leave them.
        let scales = if texts { scope.within(|| bind::plan_colors_ranked(&named, &styles.focus_siblings, |query| run.datasets.get(query), |query| run.default_datasets.get(query), &bind::category_colors::linked_options(&named, &slotted, &run)?))? } else { Default::default() };
        let aliases = bind::formats::aliases_patch(&host_facts.style(&board.body)?.formats);
        let spelled = compiled
            .structure
            .patch()
            .body
            .charts
            .iter()
            .filter_map(|(name, chart)| Some((name.as_str(), chart.as_ref()?)))
            .map(|(name, chart)| Ok((name, spelled_chart(&document, &board, chart)?)))
            .collect::<Result<IndexMap<_, _>, Diagnostic>>()?;
        let mut derived = BTreeMap::new();
        // Every placed chart is worded, a hidden tab's included: one the draw did not bind is bound alone, as a host's cell binds it.
        for (id, at, _) in bind::placed_charts(&named)?.into_iter().filter(|_| texts) {
            let public = compiled.structure.index.public_ids.get(id).map_or(id.as_str(), String::as_str);
            if derived.contains_key(public) {
                continue;
            }
            let alone;
            let chart = match bound.charts().get(&at) {
                Some(chart) => Some(chart),
                None => match scope.within(|| bind::board::bind_chart(&named, &slotted, &at, id, &run, &scales)) {
                    Ok(chart) => {
                        alone = chart;
                        Some(&alone)
                    }
                    // A chart the engine refuses, or whose bind fails it alone, has no bound words; any other error is the board's.
                    Err(refusal) if bind::board::fails_its_bind(&refusal) => None,
                    Err(other) => return Err(other),
                },
            };
            let authored = spelled.get(id.as_str());
            let mut shown = chart.map(derived_of).unwrap_or_default();
            // A chart the engine does not draw yet has no bound words, but its title is filled as any chart's is; a fill that fails is this chart's error.
            if shown.title.is_none() && !failed.contains_key(public) && chart.is_none_or(|chart| chart.family.is_err()) {
                let title = authored.and_then(|fields| fields.get("title")?.as_str());
                match scope.within(|| bind::display_text::filled_chart_text(context, id, title, &styles, &run, &aliases)) {
                    Ok(filled) => shown.title = filled,
                    Err(error) => {
                        let message = error.message().map_err(|e| diag::err_internal(format!("{e:?}")))?;
                        shown.error = Some(ErrorText { code: error.code.to_string(), message, fields: serde_json::to_value(&error.params).map_err(|e| diag::err_internal(e.to_string()))? });
                    }
                }
            }
            let own_query = document.charts.iter().find(|c| c.id == public).and_then(|c| c.query.as_deref());
            let dataset = |name: &str| document.queries.iter().find(|q| q.name == name).and_then(|q| datasets.get(&q.key));
            let rows = own_query.and_then(dataset);
            if let Some(rows) = rows {
                shown.kinds = Some(kinds_of(rows));
            }
            let layer_kinds: BTreeMap<_, _> = authored.map(|fields| layer_queries(fields, own_query)).unwrap_or_default().into_iter().filter_map(|name| Some((kinds_of(dataset(&name)?), name))).map(|(kinds, name)| (name, kinds)).collect();
            if !layer_kinds.is_empty() {
                shown.layer_kinds = Some(layer_kinds);
            }
            if let Some(fields) = named.body.charts.get(id.as_str()).and_then(bind::positional::cartesian) {
                shown.channels = Some(ChannelsText { x: fields.x.as_ref().map(Spell::spell), y: fields.y.as_ref().map(Spell::spell), color: fields.color.as_ref().map(Spell::spell) });
            }
            let rungs = y_rungs.get(id.as_str()).or_else(|| y_rungs.get(public));
            let y = shown.channels.as_ref().and_then(|channels| channels.y.as_ref()).and_then(Value::as_str).or_else(|| authored.and_then(|fields| fields.get("y")).and_then(Value::as_str)).map(str::to_string);
            let declared = named.body.charts.get(id.as_str()).and_then(bind::positional::cartesian).and_then(|fields| bind::hoisted(fields.shared.base.query.as_ref()).ok().flatten()).and_then(|query| bind::board::declared_query(&board, query)).and_then(|query| {
                let formats = match query {
                    board_model::query::Query::Sql(q) => &q.base.formats,
                    board_model::query::Query::Values(q) => &q.base.formats,
                    board_model::query::Query::Schema(q) => &q.base.formats,
                };
                y.as_deref().and_then(|y| formats.get(y)).map(|name| name.as_str().to_string())
            });
            let declared = declared.or_else(|| authored.and_then(|fields| fields.get("style")?.get("axis_y")?.get("labels")?.get("format")?.as_str()).map(str::to_string));
            // A scatter the engine does not draw yet (a range frame) words its range only in a format somebody wrote.
            let family = document.charts.iter().find(|c| c.id == public).map(|c| c.family.as_str());
            let wordless = family == Some("scatter") && declared.is_none() && chart.is_some_and(|chart| chart.family.is_err());
            if let (Some(chart), Some(rows), Some(y), false) = (chart, rows, y.as_deref(), wordless) {
                // A value the axis's format refuses (a percent past its range) is this chart's error in the text, not the board's.
                let normalized = match named.body.charts.get(id.as_str()) {
                    Some(board_model::chart::Chart::Bar(_)) => styles.at(&at)?.charts.bar.stack == StackMode::Normalize,
                    Some(board_model::chart::Chart::Area(_)) => styles.at(&at)?.charts.area.stack == StackMode::Normalize,
                    _ => false,
                };
                match scope.within(|| y_range(context, chart, YColumn { y, rows: &rows.rows, normalized, rungs: rungs.map(Vec::as_slice), declared: declared.as_deref(), aliases: &aliases })) {
                    Ok(Some(range)) => {
                        shown.y_range = Some(range);
                    }
                    Ok(None) => {}
                    Err(error) => {
                        let message = error.message().map_err(|e| diag::err_internal(format!("{e:?}")))?;
                        shown.error = Some(ErrorText { code: error.code.to_string(), message, fields: serde_json::to_value(&error.params).map_err(|e| diag::err_internal(e.to_string()))? });
                    }
                }
            }
            // What the text formats name beyond the chart's channels: its overlay layers and its table columns' authored labels and formats.
            if let Some(fields) = authored {
                if let Some(layers) = fields.get("layers").filter(|layers| layers.as_array().is_some_and(|layers| !layers.is_empty())) {
                    shown.layers = Some(layers.clone());
                }
                if let Some(columns) = fields.get("style").and_then(|style| style.get("columns")).filter(|columns| columns.as_object().is_some_and(|columns| !columns.is_empty())) {
                    shown.columns = Some(columns.clone());
                }
            }
            if let Some(family) = document.charts.iter().find(|c| c.id == public).map(|c| c.family.as_str()) {
                shown.chart_type = Some(bind::board::resolved_family(family).to_string());
                // A table the engine does not draw yet is listed as its author styled it, its cells as the query stored them.
                if family == "table" && shown.table.is_none() {
                    if let Some(rows) = rows {
                        let styled = authored.and_then(|fields| fields.get("style")?.get("columns")?.as_object());
                        let columns: Vec<&String> = rows.rows.first().map(|first| first.keys()).into_iter().flatten().filter(|name| styled.and_then(|styled| styled.get(name.as_str())?.get("visible")?.as_bool()) != Some(false)).take(TABLE_PREVIEW_COLUMNS).collect();
                        let named = columns.iter().map(|name| {
                            let format = styled.and_then(|styled| styled.get(name.as_str())?.get("format")).and_then(|format| format.as_str().or_else(|| format.get("spec")?.as_str()));
                            TableColumnText { key: (*name).clone(), format: format.map(str::to_string) }
                        });
                        let stored = |value: Option<&Value>| match value {
                            None | Some(Value::Null) => d3rs::native::NULL_DISPLAY.to_string(),
                            Some(Value::String(text)) => text.clone(),
                            Some(other) => other.to_string(),
                        };
                        let preview = rows.rows.iter().take(TABLE_PREVIEW_ROWS).map(|row| columns.iter().map(|name| ((*name).clone(), stored(row.get(name.as_str())))).collect());
                        shown.table = Some(TableText { columns: named.collect(), rows: preview.collect(), last: None });
                    }
                }
            }
            if let Some(record) = drawn.get(public) {
                let annotations = named.body.charts.get(id.as_str()).map(annotation_phrases).unwrap_or_default();
                shown.drawn = drawn_line(record, &shown, authored, rows.map(|rows| rows.rows.as_slice()), &annotations).map_err(diag::err_internal)?;
            }
            if let Some((layout, focused)) = compiled.structure.focused_from.as_ref().filter(|(_, focused)| focused == id.as_str()) {
                let name = |key: &str| {
                    let fields = compiled.structure.patch().body.charts.get(key).and_then(|chart| Some(spell_of(chart.as_ref()?)));
                    let named = fields.as_ref().and_then(|fields| fields.get("title").or_else(|| fields.get("label"))?.as_str().filter(|t| !t.is_empty()).map(str::to_string));
                    named.unwrap_or_else(|| compiled.structure.index.public_ids.iter().find(|(id, _)| id.as_str() == key).map_or_else(|| key.to_string(), |(_, public)| public.clone()))
                };
                let width = |key: &str| compiled.structure.patch().body.charts.get(key).and_then(|chart| spell_of(chart.as_ref()?).get("width")?.as_f64());
                shown.placed = crate::placed::cell(layout, focused, &crate::placed::Charts { name: &name, width: &width });
            }
            derived.insert(public.to_string(), shown);
        }
        let board = scope.within(|| crate::texts::filled_everywhere(&board, &styles, &run, &host_facts))?;
        let public = compiled.structure.index.public_ids.iter().map(|(id, public)| (id.as_ref(), public.as_str())).collect();
        Ok(Self { compiled, document, board, spelled, public, datasets, failed, derived, values, cap, texts, styles, run })
    }

    /// The chart `id` as shown, or its error: the host's own words for a chart whose query failed.
    fn shown(&self, id: &str) -> Result<Result<Shown, &Value>, Diagnostic> {
        if let Some(error) = self.failed.get(id) {
            return Ok(Err(error));
        }
        let chart = self.document.charts.iter().find(|chart| chart.id == id).ok_or_else(|| diag::err_internal(format!("the board has no chart {id}")))?;
        let spelled = self
            .spelled
            .iter()
            .find(|(name, _)| self.public.get(*name).copied().unwrap_or(*name) == id)
            .map(|(_, fields)| fields)
            .ok_or_else(|| diag::err_internal(format!("the chart {id} has no authored fields")))?;
        let mut fields = authored(spelled);
        let layer_queries = layer_queries(spelled, chart.query.as_deref());
        // Layers that all draw the chart's own rows add none to the document, and are not listed.
        if let Some(layers) = spelled.get("layers").filter(|_| !layer_queries.is_empty()) {
            fields.insert("layers".to_string(), layers.clone());
        }
        fields.insert("type".to_string(), Value::String(chart.family.clone()));
        if let Some(name) = &chart.query {
            fields.insert("query".to_string(), Value::String(name.clone()));
        }
        Ok(Ok(Shown { fields, query: chart.query.clone(), layer_queries }))
    }

    /// Writes the query `name`'s rows under the cap into `out` as `key`, and what it dropped as `rows_truncated`.
    fn insert_rows(&self, name: &str, key: &str, out: &mut Map<String, Value>) -> Result<(), Diagnostic> {
        let (rows, dropped) = self.rows(name)?;
        out.insert(key.to_string(), Value::Array(rows));
        if let Some(dropped) = dropped {
            out.insert("rows_truncated".to_string(), dropped);
        }
        Ok(())
    }

    /// The query `name`'s rows under the cap, and what it dropped.
    fn rows(&self, name: &str) -> Result<(Vec<Value>, Option<Value>), Diagnostic> {
        let key = self.document.queries.iter().find(|q| q.name == name).map(|q| q.key.as_str()).ok_or_else(|| diag::err_internal(format!("the board holds no query {name}")))?;
        let dataset = self.datasets.get(key).ok_or_else(|| diag::err_internal(format!("the run holds no rows for the query {name}")))?;
        // A text prints a cell the way the host's own language does: a cell the wire tagged (a Decimal, a NaN) as the text it carried, since JSON
        // has no number for either, and a timestamp with a space between its date and time.
        if self.texts {
            let moments: Vec<&str> = dataset.schema.0.iter().filter(|(_, kind)| matches!(kind, column_types::ColumnType::Datetime | column_types::ColumnType::DatetimeTz)).map(|(name, _)| name.as_str()).collect();
            if !moments.is_empty() || dataset.cell_text.iter().any(|row| !row.is_empty()) {
                let spelled: Vec<Map<String, Value>> = dataset
                    .rows
                    .iter()
                    .enumerate()
                    .map(|(at, row)| {
                        row.iter()
                            .map(|(column, cell)| {
                                let cell = match (bind::rows::tag_at(&dataset.cell_text, at, column), cell) {
                                    (Some(tag), _) => Value::String(tag.text.clone()),
                                    (None, Value::String(text)) if moments.contains(&column.as_str()) => Value::String(text.replacen('T', " ", 1)),
                                    (None, other) => other.clone(),
                                };
                                (column.clone(), cell)
                            })
                            .collect()
                    })
                    .collect();
                return Ok(capped(&spelled, self.cap));
            }
        }
        Ok(capped(&dataset.rows, self.cap))
    }

    fn title(&self) -> Value {
        self.board.body.title.as_ref().map_or(Value::Null, |title| Value::String(title.as_str().to_string()))
    }

    /// The variables the board declares with the values the rows were produced under.
    fn variables(&self) -> Result<Map<String, Value>, Diagnostic> {
        // The tab and details variables normalize generates are the layout's, not the board's.
        let layout = &self.compiled.structure.layout;
        let generated: Vec<&str> = layout.tabs.values().map(|t| t.variable.as_str()).chain(layout.details.values().map(|d| d.variable.as_str())).collect();
        self.document
            .variables
            .iter()
            .filter(|v| !generated.contains(&v.name.as_str()))
            .filter_map(|v| Some((v, self.values.get(&v.name)?)))
            .map(|(v, value)| {
                let mut shown = Map::new();
                shown.insert("input".to_string(), json!(v.input));
                if let Some(default) = &v.default {
                    shown.insert("default".to_string(), default.clone());
                }
                // The options as the author declared them: a static list, or the query (or column) they come from, whose rows ride along.
                let options = self.compiled.structure.patch().body.variables.declared.get(&v.name).map(|var| var.spell()).and_then(|var| var.get("options").cloned()).filter(|o| o.as_object().is_some_and(|o| !o.is_empty()));
                if let Some(options) = options {
                    if let Some(query) = options.get("query").and_then(Value::as_str) {
                        let name = query.strip_prefix("queries.").unwrap_or(query);
                        // Whole, never capped: an option cut by the row cap would be an option the board lost.
                        let dataset = self.document.queries.iter().find(|q| q.name == name).and_then(|q| self.datasets.get(&q.key));
                        if let Some(dataset) = dataset {
                            shown.insert("options_rows".to_string(), Value::Array(dataset.rows.iter().cloned().map(Value::Object).collect()));
                        }
                    }
                    shown.insert("options".to_string(), options);
                }
                shown.insert("value".to_string(), value.plain().map_err(diag::err_internal)?);
                Ok((v.name.clone(), Value::Object(shown)))
            })
            .collect()
    }

    fn write(&self, mut out: Map<String, Value>) -> Result<String, Diagnostic> {
        out.insert("version".to_string(), json!(VERSION));
        serde_json::to_string_pretty(&Value::Object(out)).map_err(|e| diag::err_internal(e.to_string()))
    }
}

/// The `data` document of `compiled` over `facts`: `{version, id, title, queries, charts, variables}`, flat. `cap` bounds the rows
/// each query carries (a query cut by it names what it dropped in `rows_truncated`).
pub fn data(compiled: &CompiledBoard, facts: RunFacts, cap: usize) -> Result<String, Diagnostic> {
    let built = Built::new(compiled, facts, cap, false, &BTreeMap::new(), &BTreeMap::new())?;
    let mut queries = Map::new();
    let mut charts = Map::new();
    let mut placed = Vec::new();
    placed_charts(&built.document.layout, &mut placed);
    for chart in built.document.charts.iter().filter(|chart| placed.contains(&chart.id.as_str())) {
        match built.shown(&chart.id)? {
            Err(error) => {
                charts.insert(chart.id.clone(), json!({"error": error}));
            }
            Ok(shown) => {
                for name in shown.query.iter().chain(&shown.layer_queries) {
                    if !queries.contains_key(name) {
                        let query = built.document.queries.iter().find(|q| &q.name == name).ok_or_else(|| diag::err_internal(format!("no query {name}")))?;
                        let mut body = Map::new();
                        body.insert("type".to_string(), json!(query.kind));
                        if let Some(sql) = &query.sql {
                            body.insert("sql".to_string(), Value::String(sql.clone()));
                        }
                        built.insert_rows(name, "rows", &mut body)?;
                        queries.insert(name.clone(), Value::Object(body));
                    }
                }
                charts.insert(chart.id.clone(), Value::Object(shown.fields));
            }
        }
    }
    let variables = built.variables()?.into_iter().map(|(name, shown)| (name, shown["value"].clone())).collect::<Map<_, _>>();
    let mut out = Map::new();
    out.insert("id".to_string(), json!(built.board.body.id.as_str()));
    out.insert("title".to_string(), built.title());
    out.insert("queries".to_string(), Value::Object(queries));
    out.insert("charts".to_string(), Value::Object(charts));
    if !variables.is_empty() {
        out.insert("variables".to_string(), Value::Object(variables));
    }
    built.write(out)
}

/// The `json` document of `compiled` over `facts`: the board as its layout nests it, `{version, id, title, items, variables}`. A chart
/// item carries its authored fields and the rows it reads (or its error), each query a layer reads in place of the chart's under
/// `layer_data` by name; a nested board its own `id`, `title` and `items`.
pub fn board(compiled: &CompiledBoard, facts: RunFacts, cap: usize) -> Result<String, Diagnostic> {
    board_document(compiled, facts, cap, false, &BTreeMap::new(), &BTreeMap::new())
}

/// The `text` document: the `json` one with each placed chart's derived words under `text`. `y_rungs` are the ladders a render's layout
/// drew each chart's value axis with (`Rendered::y_rungs`), which word a percent range at the precision the ticks have; `drawn`
/// is what each drawn chart shows ([`crate::drawn::records`] of `Rendered::nodes`), worded as its `drawn` line. Both are empty for a board that was not drawn.
pub fn text(compiled: &CompiledBoard, facts: RunFacts, cap: usize, y_rungs: &BTreeMap<String, Vec<f64>>, drawn: &BTreeMap<String, crate::drawn::Record>) -> Result<String, Diagnostic> {
    board_document(compiled, facts, cap, true, y_rungs, drawn)
}

fn board_document(compiled: &CompiledBoard, facts: RunFacts, cap: usize, texts: bool, y_rungs: &BTreeMap<String, Vec<f64>>, drawn: &BTreeMap<String, crate::drawn::Record>) -> Result<String, Diagnostic> {
    let built = Built::new(compiled, facts, cap, texts, y_rungs, drawn)?;
    let mut out = board_value(&built, &built.board.body)?;
    let variables = built.variables()?;
    if !variables.is_empty() {
        out.insert("variables".to_string(), Value::Object(variables));
    }
    built.write(out)
}

fn board_value(built: &Built, body: &BoardBody) -> Result<Map<String, Value>, Diagnostic> {
    let mut items = Vec::new();
    let mut hidden = Vec::new();
    // A host that words the board (`texts`) also lays it out, so it needs each condition's answer.
    let mut place = |value: Value, visible: Option<&Visible>| -> Result<(), Diagnostic> {
        if built.texts && !bind::board::drawn(visible, &built.styles, &built.run)? {
            hidden.push(items.len());
        }
        items.push(value);
        Ok(())
    };
    let (kind, columns) = match &body.layout {
        Layout::Rows(entries) | Layout::Cols(entries) => {
            for item in entries {
                place(item_value(built, item)?, item_visible(item))?;
            }
            (if matches!(body.layout, Layout::Rows(_)) { LayoutKind::Rows } else { LayoutKind::Cols }, None)
        }
        Layout::Grid(grid) => {
            for cell in &grid.items {
                place(item_value(built, &cell.item)?, item_visible(&cell.item))?;
            }
            (LayoutKind::Grid, Some(grid.columns))
        }
        // A tab's pane is a nested board that names its tab.
        Layout::Tabs(tabs) => {
            for (label, tab) in tabs {
                place(json!({"type": "board", "tab": label, "board": Value::Object(board_value(built, &tab.body)?)}), tab.visible.as_ref())?;
            }
            (LayoutKind::Tabs, None)
        }
    };
    let mut out = Map::new();
    out.insert("id".to_string(), json!(body.id.as_str()));
    out.insert("title".to_string(), body.title.as_ref().map_or(Value::Null, |title| Value::String(title.as_str().to_string())));
    if built.texts {
        if let Some(text) = &body.text {
            out.insert("text".to_string(), Value::String(text.as_str().to_string()));
        }
        out.insert("layout".to_string(), serde_json::to_value(LayoutText { kind, columns, hidden: (!hidden.is_empty()).then_some(hidden) }).map_err(|e| diag::err_internal(e.to_string()))?);
    }
    out.insert("items".to_string(), Value::Array(items));
    Ok(out)
}

fn item_visible(item: &LayoutItem) -> Option<&Visible> {
    match item {
        LayoutItem::Board(nested) => nested.visible.as_ref(),
        LayoutItem::Chart { visible, .. } => visible.as_ref(),
    }
}

fn item_value(built: &Built, item: &LayoutItem) -> Result<Value, Diagnostic> {
    let nested = match item {
        LayoutItem::Board(nested) => return Ok(json!({"type": "board", "board": Value::Object(board_value(built, &nested.body)?)})),
        LayoutItem::Chart { id, .. } => id,
    };
    let public = built.compiled.structure.index.public_ids.get(nested).map_or(nested.as_str(), String::as_str);
    Ok(match built.shown(public)? {
        Err(error) => json!({"type": "chart", "id": public, "error": error}),
        Ok(shown) => {
            let mut item = Map::new();
            item.insert("type".to_string(), json!("chart"));
            item.insert("id".to_string(), json!(public));
            item.insert("chart".to_string(), Value::Object(shown.fields));
            if let Some(derived) = built.derived.get(public).filter(|_| built.texts) {
                item.insert("text".to_string(), serde_json::to_value(derived).map_err(|e| diag::err_internal(e.to_string()))?);
            }
            if let Some(name) = &shown.query {
                built.insert_rows(name, "data", &mut item)?;
            }
            if !shown.layer_queries.is_empty() {
                let mut layer_data = Map::new();
                for name in &shown.layer_queries {
                    let mut query = Map::new();
                    built.insert_rows(name, "rows", &mut query)?;
                    layer_data.insert(name.clone(), Value::Object(query));
                }
                item.insert("layer_data".to_string(), Value::Object(layer_data));
            }
            Value::Object(item)
        }
    })
}

/// The public ids of the charts a layout places, nested boards included.
fn placed_charts<'a>(layout: &'a DocumentLayout, out: &mut Vec<&'a str>) {
    for item in &layout.items {
        match item {
            DocumentItem::Chart { id } => out.push(id),
            DocumentItem::Board { layout, .. } => placed_charts(layout, out),
        }
    }
}

fn spell_of(chart: &board_model::chart::ChartPatch) -> Map<String, Value> {
    match chart.spell() {
        Value::Object(fields) => fields,
        _ => Map::new(),
    }
}

/// A drawn chart's `drawn` line: its record worded beside what only its words and authored fields hold (its family, whether a
/// `color` channel splits its marks, how many values its x column holds, its annotations, a table's columns and their `align`).
fn drawn_line(record: &crate::drawn::Record, shown: &ChartText, authored: Option<&Map<String, Value>>, rows: Option<&[Map<String, Value>]>, annotations: &[String]) -> Result<Option<String>, String> {
    let family = shown.chart_type.as_deref().unwrap_or_default();
    let channels = shown.channels.as_ref();
    let x = channels.and_then(|c| c.x.as_ref()).and_then(Value::as_str);
    let x_values = x.zip(rows).map(|(x, rows)| rows.iter().map(|row| row.get(x).map(Value::to_string)).collect::<std::collections::BTreeSet<_>>().len());
    let colored = channels.is_some_and(|c| c.color.is_some()) || authored.is_some_and(|fields| fields.contains_key("color"));
    let styled = shown.columns.as_ref().and_then(Value::as_object);
    let columns: Vec<(String, Option<String>)> = shown
        .table
        .iter()
        .flat_map(|table| &table.columns)
        .map(|column| {
            let style = styled.and_then(|styled| styled.get(&column.key));
            let label = style.and_then(|style| style.get("label")?.as_str()).unwrap_or(&column.key).to_string();
            (label, style.and_then(|style| style.get("align")?.as_str()).map(str::to_string))
        })
        .collect();
    crate::drawn_words::line(record, &crate::drawn_words::About { family, colored, x_values, annotations, columns: &columns })
}

/// Each annotation a chart authors, worded by [`annotation_phrase`].
fn annotation_phrases(chart: &board_model::chart::Chart) -> Vec<String> {
    use board_model::chart::{annotation::Annotation, Chart};
    let annotations = match chart {
        Chart::Bar(bar) | Chart::Histogram(bar) | Chart::Funnel(bar) => &bar.annotations,
        Chart::Line(line) => &line.annotations,
        Chart::Area(area) => &area.annotations,
        Chart::Scatter(scatter) => &scatter.annotations,
        _ => return Vec::new(),
    };
    annotations
        .iter()
        .map(|annotation| {
            let fields = |x: Option<Value>, y: Option<Value>, base: &board_model::chart::annotation::AnnotationBase| {
                let mut out = Map::new();
                out.extend(x.map(|x| ("x".to_string(), x)));
                out.extend(y.map(|y| ("y".to_string(), y)));
                out.extend(base.text.as_ref().map(|text| ("text".to_string(), Value::String(text.as_str().to_string()))));
                Value::Object(out)
            };
            let (kind, spelled) = match annotation {
                Annotation::Rule(a) => ("rule", fields(a.x.as_ref().map(Spell::spell), a.y.as_ref().map(Spell::spell), &a.base)),
                Annotation::Band(a) => ("band", fields(a.x.as_ref().map(Spell::spell), a.y.as_ref().map(Spell::spell), &a.base)),
                Annotation::Note(a) => ("note", fields(a.x.as_ref().map(Spell::spell), a.y.as_ref().map(Spell::spell), &a.base)),
                Annotation::Trend(a) => ("trend", fields(None, None, &a.base)),
            };
            annotation_phrase(kind, &spelled)
        })
        .collect()
}

/// `rule x=5 "Target CPI"`: an annotation's type, its anchors as authored (a range `from`–`to`), and its text.
fn annotation_phrase(kind: &str, annotation: &Value) -> String {
    let anchor = |axis: &str| -> Option<String> {
        let at = annotation.get(axis)?;
        let spelled = |v: &Value| match v {
            Value::String(text) => text.clone(),
            Value::Number(n) if n.as_f64().is_some_and(|f| f.fract() == 0.0 && f.abs() < 1e15) => format!("{}", n.as_f64().unwrap_or_default() as i64),
            other => other.to_string(),
        };
        Some(match at {
            Value::Array(ends) => format!("{axis}={}", ends.iter().map(spelled).collect::<Vec<_>>().join("–")),
            Value::Object(range) => format!("{axis}={}–{}", range.get("from").map(spelled).unwrap_or_default(), range.get("to").map(spelled).unwrap_or_default()),
            other => format!("{axis}={}", spelled(other)),
        })
    };
    let mut words = vec![kind.to_string()];
    words.extend(["x", "y"].iter().filter_map(|axis| anchor(axis)));
    if let Some(text) = annotation.get("text").and_then(Value::as_str) {
        words.push(format!("\"{text}\""));
    }
    words.join(" ")
}
