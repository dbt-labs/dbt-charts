//! A table's data: each cell of a flat table of text, boolean, numeric, date and datetime columns, and the header each
//! column heads with: a text column's humanized header, cased by the header font. What this slice
//! does not model is refused by name.

use crate::context::Context;
use board_model::board::Board;
use board_model::chart::ChartLink;
use board_model::chart::tooltip::TooltipField;
use board_model::chart::TableChart;
use board_model::ids::{ChartId, QueryId};
use board_model::facet::{Channel, ColorOrColumn, DisplayText, FontWeightValue};
use model_core::Tri;
use board_model::primitives::{ColumnPalette, LinkOpen, LinkSpec};
use board_model::variable_value::{Atom, VariableValue};
use column_types::{ColumnType, ColumnTypes, Dataset};
use diagnostic::{codes, diag, Diagnostic};
use pyrepr::py_str;
use serde_json::{json, Value};

use crate::board::declared_query;
use crate::derived::Placed;
use crate::links;
use crate::formats::locale::NumberLocale;
use crate::formats::{Notation, board_sub_unit_specs, column_format, format_kpi_parts, ColumnScale, PartsOptions, inferred_number_format, AuthoredFormat, Formats, Kind, Repeat, ResolvedFormat, Tiers};
use crate::kpi::{authored_format, declared_column_formats};
use indexmap::IndexMap;
use std::collections::BTreeMap;
use crate::run::RunResult;
use crate::table_column_type;
use crate::table_conditional;
use crate::table_pivot::{authored_spanner_level, is_pivot_error, pivot_for, PivotFields, PivotLevel, PivotResult, Spanner, PIVOT_LEAF_SEP};
use crate::table_spark::bind_spark;
use crate::table_numeral;
use crate::table_text_format;
use board_model::style::table::{
    CellAlign, ColumnFontStyle, PixelWidth, SparkSpec, SparkStyle, SymbolMode, TableChartStyle,
    TableColumnConfig, TableColumnDefaultsConfig, TableColumnType,
};
use crate::bound::{
    CellLink, CellPaint, ColumnLane, ColumnWidth, DecimalPad, Empty, FacePins, Failure, Family, HeaderSpan,
    Href, NumberCell, RowLink, RowRole, SortFacts, SortKind, Table, TableCell, TableColumn,
    TableLinks,
};

/// The format a column is listed under (a text host names it beside the column's label): its own style's, else its query's declared one,
/// else the table's column defaults', else the one its whole-number cells imply.
fn named_format(config: Option<&TableColumnConfig>, declared: Option<&AuthoredFormat>, defaults: Option<&AuthoredFormat>, rows: &[serde_json::Map<String, Value>], name: &str) -> Option<String> {
    let own = config.and_then(|c| c.format.as_ref()).map(authored_format).and_then(|format| format.spec);
    own.or_else(|| declared.and_then(|format| format.spec.clone())).or_else(|| defaults.and_then(|format| format.spec.clone())).or_else(|| {
        let numbers: Vec<Option<&serde_json::Number>> = rows.iter().map(|row| match row.get(name) { Some(Value::Number(number)) => Some(number), _ => None }).collect();
        crate::formats::inferred_number_format(name, &numbers).map(str::to_string)
    })
}

/// `UNCOMPACTED_COLUMN_SPEC`: what a default-format column prints when its vote declines to
/// compact: grouped digits to the most precision a cell can carry, trimmed so whole values stay whole.
const UNCOMPACTED_COLUMN_SPEC: &str = ",.6~f";

/// A numeric column awaiting the table's bake: `out` is its place among the drawn columns, none for a column that only
/// votes (a hidden one, a text one of numeric strings), whose cells paint nowhere.
struct PendingNumbers<'a> {
    out: Option<usize>,
    numbers: Vec<Option<serde_json::Number>>,
    text: bool,
    own: Option<AuthoredFormat>,
    declared: Option<&'a AuthoredFormat>,
    board: Option<&'a AuthoredFormat>,
    name: String,
    at: String,
}

/// The rows a table binds, and the query whose `formats:` declare its columns' formats; a table no query feeds (a pie's
/// attached one) declares none.
pub struct Source<'a> {
    pub dataset: &'a Dataset,
    pub query: Option<&'a QueryId>,
    /// The chart that authors the table: its pivot, spanners, row role and link. None for a table no chart authors.
    pub chart: Option<&'a TableChart>,
    /// Whether the numeric columns may share one magnitude (`allow_shared_scale`); a pie's wedge key reads each entry on its own.
    pub shared_scale: bool,
    /// The columns the chart authors when they are not its own `style:`'s (a transposed table's `Metric` and `Value`).
    pub authored: Option<&'a IndexMap<String, TableColumnConfig>>,
}

/// Binds `chart` to its query's rows, with the `style` of the placement it is bound at.
pub fn bind_table_chart(id: &ChartId, chart: &TableChart, placed: &Placed, board: &Board, run: &RunResult) -> Result<Result<Family, Failure>, Diagnostic> {
    let context = placed.context;
    let query = crate::hoisted(chart.shared.base.query.as_ref())?;
    let spec = crate::placeholder::Spec { chart_type: "table", x: None, y: None, multiples: None };
    let dataset = run.rows_or_placeholder(context, query, id, &spec)?;
    bind_table(id, placed, board, run, Source { dataset: &dataset, query, chart: Some(chart), shared_scale: true,
            authored: None, })
}

/// Binds a table to the rows `source` holds.
pub fn bind_table(id: &ChartId, placed: &Placed, board: &Board, run: &RunResult, source: Source<'_>) -> Result<Result<Family, Failure>, Diagnostic> {
    let context = placed.context;
    let (board_style, own, board_formats) = (&placed.style.charts.table, &placed.own.charts.table, &placed.scope.total.formats);
    let mut deferred: Option<Failure> = None;
    // A cell its column's declared type does not hold fails the width measure's `check_rows` before any bind.
    if let Err(mismatch) = source.dataset.schema.check_rows(&source.dataset.rows) {
        return Ok(Err(chart_failure(id, mismatch.into_diagnostic())));
    }
    // The table resolve reads `style.columns` from the chart's own `style:` alone, never a board or family tier's. A table no chart
    // authors (a pie's attached one) has columns of its own making.
    // A flattened table's columns are its own making, whatever authors it.
    let columns = match (source.authored, source.chart) {
        (Some(columns), _) => Some(columns.clone()),
        (None, Some(_)) => {
            // `match_column_refs`: a key spelled unlike the result's column takes the result's spelling.
            let available: Vec<&str> = source.dataset.rows.first().map(|row| row.keys().map(String::as_str).collect()).unwrap_or_default();
            let at = |path: &str| format!("chart {} {path}", pyrepr::py_str_repr(id.as_str()));
            let mut renamed: IndexMap<String, TableColumnConfig> = IndexMap::new();
            let mut authored: IndexMap<String, &String> = IndexMap::new();
            for (name, patch) in &own.columns {
                let config = TableColumnConfig::try_from(patch.clone()).map_err(|unset| diag::err_internal(unset.to_string()))?;
                let key = crate::column_refs::renamed(name, &available, &at(&format!("style.columns.{name}")))?;
                if let Some(first) = authored.get(&key) {
                    return Err(diag::err_column_ref_duplicate(at("style.columns"), first.as_str(), name.as_str(), key));
                }
                authored.insert(key.clone(), name);
                renamed.insert(key, config);
            }
            Some(renamed)
        }
        (None, None) => None,
    };
    let chart_style;
    let style = match columns {
        Some(columns) => {
            chart_style = TableChartStyle { columns, ..TableChartStyle::clone(board_style) };
            &chart_style
        }
        None => board_style,
    };
    let transposed = style.transpose;
    let (dataset, chart) = (source.dataset, source.chart);
    if style.columns.values().any(|column| !column.tooltip.is_empty()) {
        if transposed {
            return Err(Diagnostic::refused(format!("chart {id}: a column `tooltip` on a transposed table is not supported: its cells are the flattened text, not query rows")));
        }
        if chart_row_link(chart, placed.public_id, board, run)?.is_some() {
            return Err(Diagnostic::refused(format!("chart {id}: a column `tooltip` on a table with a row link is not supported: a linked row's cells yield the pointer to its band")));
        }
    }
    // `column_type::lower`: a typed column's cells are cast once, before any lane is chosen.
    let typed: Vec<(&str, TableColumnType)> = style.columns.iter().filter_map(|(name, column)| column.r#type.map(|column_type| (name.as_str(), column_type))).collect();
    let lowered_dataset;
    let dataset = match table_column_type::lower(&typed, &dataset.rows, &dataset.schema, &dataset.cell_text)? {
        Some((rows, schema)) => {
            lowered_dataset = Dataset { truncation: dataset.truncation, rows: rows.into(), schema, cell_text: dataset.cell_text.clone() };
            &lowered_dataset
        }
        None => dataset,
    };
    let declared_model = source.query.and_then(|query| declared_query(board, query).map(|model| (query.name().as_str(), model)));
    let row_role = chart.and_then(|chart| chart.row_role.as_deref());
    let row_level = chart.and_then(|chart| chart.row_level.as_deref());
    // The conditional resolve raises a column rule's errors first, then the row-conditional resolve reads `is_pivot` off the
    // authored `columns`: both at resolve, before any render error.
    let pivoted = !pivot_fields(chart).1.is_empty();
    check_named_fonts(id, &style.columns, &style.column_defaults, &style.row.conditional, &placed.style.fonts)?;
    match table_conditional::check_column_rules(&style.columns, dataset.rows.first(), pivoted) {
        Err(error) if error.code == codes::ERR_INTERNAL.id => return Ok(Err(raised(id, error))),
        checked => checked?,
    }
    if pivoted && !style.row.conditional.is_empty() {
        let error = Diagnostic::raised_by_resolve("ValueError: style.row.conditional is not supported on a pivot table: its columns are named after the pivoted values. Use style.columns.<col>.conditional.");
        return Ok(Err(raised(id, error)));
    }
    // Each rule's aggregate operands are computed over the query's rows, after the checks above and `check` below read the rules
    // as authored.
    let raw_style = style;
    let resolved_style;
    let style = if table_conditional::has_aggregates(&style.columns, &style.row.conditional) {
        let mut resolved = TableChartStyle::clone(style);
        match table_conditional::resolve_aggregates(&mut resolved.columns, &mut resolved.row.conditional, dataset, pivoted, transposed) {
            Err(error) if error.code == codes::ERR_INTERNAL.id => return Ok(Err(raised(id, error))),
            resolved => resolved?,
        }
        resolved_style = resolved;
        &resolved_style
    } else {
        style
    };
    // The scale-stops bake carves a named scale palette at resolve, before any render-time check, to the stops that hold the table's
    // cell text on the chart's canvas (`canvas_tone`: its own background, else the card fill, over the board).
    let named_scale = style.columns.values().filter_map(|column| column.scale.as_ref()).flat_map(|scale| [&scale.background, &scale.color]).flatten().any(|target| matches!(target.palette, ColumnPalette::Name(_)));
    let text_color = named_scale.then(|| table_ink(style, &placed.style.fonts)).transpose()?;
    let carve = match text_color.as_deref() {
        Some(text_color) => {
            let canvas = placed.canvas(&style.background.clone().map_or(Tri::Unset, Tri::Value), placed.scope())?;
            let dark_canvas = !color::is_light_canvas(&canvas).map_err(diag::err_internal)?;
            let ink_tints = match (style.scale_palettes_follow_ink == Some(true), placed.ink()) {
                (false, _) => None,
                (true, Some(ink)) => Some((canvas, ink)),
                (true, None) => return Err(diag::err_table_shape_invalid("`scale_palettes_follow_ink` shades named palettes in tints of the ink, and `style.roles.ink` is not a color")),
            };
            Some(table_conditional::Carve { text_color, dark_canvas, ink_tints })
        }
        None => None,
    };
    if let Some(carve) = &carve {
        if let Err(text) = table_conditional::check_carves(&style.columns, carve) {
            return Ok(Err(raised(
                id,
                Diagnostic::raised_by_resolve(text.to_string()),
            )));
        }
    }
    // table/bind.rs:`bind_table_chart` lowers the query's rows before `pivot_for` reshapes them, so a text-named row dimension's blank
    // and null cells are one key.
    let lowered_long;
    let long_rows = if transposed || pivot_fields(chart).1.is_empty() {
        dataset.rows.as_slice()
    } else {
        let aliases = crate::formats::aliases(board_formats);
        let formats = Formats::new(&placed.context.number_locale, Some(&aliases));
        let columns: Vec<&str> = dataset.rows.first().map_or_else(Vec::new, |row| row.keys().map(String::as_str).collect());
        let declared: IndexMap<&str, AuthoredFormat> = match declared_model {
            Some((name, model)) => declared_column_formats(name, model, &columns)?.into_iter().map(|(column, format)| (column, AuthoredFormat::named(format.as_str()))).collect(),
            None => IndexMap::new(),
        };
        let defaults = style.column_defaults.format.as_ref().map(authored_format);
        let named = text_named_columns(&dataset.rows, &dataset.schema, &style.columns, &declared, defaults.as_ref(), formats, row_role)?;
        if named.is_empty() {
            dataset.rows.as_slice()
        } else {
            lowered_long = table_text_format::lowered_rows(&dataset.rows, &named.keys().copied().collect::<Vec<_>>());
            lowered_long.as_slice()
        }
    };
    let pivot = match bind_pivot(id, chart, placed, board, run, dataset, long_rows, transposed)? {
        Ok(pivot) => pivot,
        Err(failure) => return Ok(Err(failure)),
    };
    let (rows, types) = match &pivot {
        Some(pivot) => (pivot.rows.as_slice(), &pivot.types),
        None => (dataset.rows.as_slice(), &dataset.schema),
    };
    // A column the author never mentioned is hidden when its name starts with `_` and
    // `hide_underscore_columns` is on; one with an entry shows unless the entry says `visible: false`.
    let authored = &style.columns;
    let first = rows.first();
    // A column a style key reads per row is paint, hidden unless an entry of its own shows it.
    let inputs = style_input_columns(authored.values(), &style.column_defaults, dataset.rows.first());
    // A pivot's drawn columns are its wide ones; each takes the entry its own key (or its measure) names.
    // The column materialization keys: the query's columns but the row role and a pivot's measures, which the leaves stand for.
    let materialized = |key: &str| pivot.as_ref().is_none_or(|wide| dataset.rows.first().is_some_and(|row| row.contains_key(key)) && Some(key) != row_role && !wide.values.iter().any(|value| value == key));
    let wide_columns = pivot.as_ref().map(|wide| leaf_columns(&style.columns, wide, &materialized, &|key: &str| dataset.rows.first().is_some_and(|row| row.contains_key(key))));
    let authored = wide_columns.as_ref().map_or(&style.columns, |(columns, _)| columns);
    let is_hidden = |name: &str| {
        let key = name.rsplit(PIVOT_LEAF_SEP).next().unwrap_or(name);
        authored.get(name).map_or(materialized(key) && ((style.hide_underscore_columns && key.starts_with('_')) || inputs.contains(key)), |c| c.visible == Some(false))
    };
    let shown: Vec<&str> = first.map_or_else(Vec::new, |first| first.keys().map(String::as_str).filter(|name| !is_hidden(name) && Some(*name) != row_role && Some(*name) != row_level).collect());
    // The chart's own `style.columns` styles the columns it names and never moves them: a table draws them in the query's order.
    let column_order = if source.authored.is_none() && chart.is_some() && pivot.is_none() && !transposed {
        let styled: Vec<String> = style.columns.keys().filter(|name| shown.contains(&name.as_str())).cloned().collect();
        let in_drawn_order: Vec<&str> = shown.iter().copied().filter(|name| style.columns.contains_key(*name)).collect();
        (styled != in_drawn_order).then(|| (styled, shown.iter().map(|name| name.to_string()).collect()))
    } else {
        None
    };
    // A row rule the engine rejects is its `ValueError`, reported on this chart, rows or none.
    match table_conditional::check(&raw_style.row.conditional, first, &shown, transposed) {
        Err(error) if error.code == codes::ERR_INTERNAL.id => return Ok(Err(raised(id, error))),
        checked => checked?,
    }
    // `bind_drawn`'s body ink reads the defaults' font color unless it names a query column.
    let column_ink = style_specs(None, style.column_defaults.font.as_ref())[1].is_some_and(|spec| inputs.contains(spec));
    let (body_family, header_family) = if source.chart.is_some() {
        own_families(own, &placed.scope.total.charts.table)
    } else {
        (None, None)
    };
    let pins = FacePins {
        column_ink,
        body_family,
        header_family,
    };
    // With no row to name its columns, only an authored `style.columns` entry gives the table
    // columns, and those draw their header band over the empty body.
    let no_rows = first.is_none();
    let no_columns = serde_json::Map::new();
    let first = match first {
        Some(first) => first,
        None if style.columns.is_empty() => {
            return Ok(Ok(Family::Table(Table { columns: Vec::new(), empty: Some(Empty { filters: run.empty_filters_line(placed.public_id) }), header_spans: Vec::new(), links: None, page: 1, page_runtime: run.env.page_runtime, row_levels: Vec::new(), row_roles: Vec::new(), pins: Default::default(), truncation: None, column_order: None })));
        }
        None => &no_columns,
    };
    // `check_visible_addressable` over the resolved columns: the query's (the ones the column materialization auto-hid too) and
    // the authored extras. A hidden one a pivot neither draws nor fans, and no style reads, must name something it does.
    if let Some((_, addressed)) = &wide_columns {
        let addressable: std::collections::BTreeSet<&str> = first.keys().map(String::as_str).chain(addressed.iter().copied()).filter(|name| Some(*name) != row_role).collect();
        let style_names: std::collections::BTreeSet<&str> = style.columns.values().map(|c| (c.background.as_ref(), c.font.as_ref())).chain([(style.column_defaults.background.as_ref(), style.column_defaults.font.as_ref())]).flat_map(|(background, font)| style_specs(background, font)).flatten().collect();
        let resolved = dataset.rows.first().into_iter().flat_map(|row| row.keys().map(String::as_str)).filter(|key| materialized(key)).chain(style.columns.keys().map(String::as_str));
        let unaddressed: std::collections::BTreeSet<&str> = resolved
            .filter(|key| style.columns.get(*key).map_or(style.hide_underscore_columns && key.starts_with('_') || inputs.contains(key), |c| c.visible == Some(false)))
            .filter(|key| !addressable.contains(key) && !style_names.contains(key) && Some(*key) != row_role)
            .collect();
        if !unaddressed.is_empty() {
            let shown: std::collections::BTreeSet<String> = addressable.iter().map(|name| name.replace(PIVOT_LEAF_SEP, " / ")).collect();
            return Ok(Err(chart_failure(id, diag::err_table_visible_unknown_column(id.as_str(), json!(unaddressed), json!(shown)))));
        }
    }
    // table/bind.rs:`check_row_role`: a `row_role` the query does not return would silently give no row its role.
    if let Some(failure) = row_role.filter(|_| !no_rows).and_then(|role| row_role_failure(id, role, first)) {
        return Ok(Err(failure));
    }
    // A transposed table with no row has nothing to flatten: it draws as any other over no rows.
    let transposed = transposed && !no_rows;
    let levels = match row_level.filter(|_| !no_rows).map(|level| row_levels(level, first, rows, transposed)).transpose() {
        Ok(levels) => levels.unwrap_or_default(),
        Err(diagnostic) => return Ok(Err(chart_failure(id, diagnostic))),
    };
    if transposed {
        let hidden = authored.iter().filter(|(_, config)| config.visible == Some(false)).map(|(name, _)| name.as_str());
        if let Err(diagnostic) = check_transpose_input(hidden, rows) {
            return Ok(Err(chart_failure(id, diagnostic)));
        }
    }
    // table/bind.rs:`resolve_row_roles`: the role is the column's text, trimmed and lowercased; any other cell is a value row.
    let roles = resolve_row_roles(rows, row_role);
    let case = style.header.font.case.as_str();
    // `visible_columns` reads each authored column's type: the schema's own error for one the query lacks.
    if let Some(unknown) = authored.keys().find(|name| !first.contains_key(name.as_str())) {
        types.get(unknown).map_err(Diagnostic::refused)?;
        if !no_rows {
            return Err(diag::err_internal(format!("the schema declares column {unknown:?}, which the first row lacks")));
        }
    }
    let aliases = crate::formats::aliases(board_formats);
    let formats = Formats::new(&placed.context.number_locale, Some(&aliases));
    // A pivot's wide rows name no measure, which the query's format is declared on: read the query's own columns.
    let result_columns: Vec<&str> = pivot.as_ref().and(dataset.rows.first()).unwrap_or(first).keys().map(String::as_str).collect();
    let declared: IndexMap<&str, AuthoredFormat> = match declared_model {
        Some((name, model)) => declared_column_formats(name, model, &result_columns)?.into_iter().map(|(column, format)| (column, AuthoredFormat::named(format.as_str()))).collect(),
        None => IndexMap::new(),
    };
    // `fill_table_column_defaults` and the resolved scale stops: the table's default format is the weakest tier every column takes.
    let defaults_format = style.column_defaults.format.as_ref().map(authored_format);
    let seed = crate::single_series_ink(placed.style)?;
    // `text_format::lower`: a text-named column's blank cells are null in the rows every later step reads.
    let text_formats = text_named_columns(rows, types, authored, &declared, defaults_format.as_ref(), formats, row_role)?;
    let lowered;
    let rows = if text_formats.is_empty() {
        rows
    } else {
        lowered = table_text_format::lowered_rows(rows, &text_formats.keys().copied().collect::<Vec<_>>());
        lowered.as_slice()
    };
    // `label_column_dimensions`: a pivot dimension's values head the columns as a flat column of that dimension would print
    // them, a date through the dimension's own format else the table's, any other value verbatim.
    let labeled = match &pivot {
        Some(wide) => {
            let (_, dimensions, _) = pivot_fields(chart);
            let label = |name: &str, text: &str| -> Result<Option<String>, Diagnostic> {
                let kind = dataset.schema.get(name).map_err(diag::err_internal)?;
                if !kind.is_temporal() {
                    return Ok(None);
                }
                // The dimension is a query column, so its entry is the chart's own: `authored` holds a pivot's leaves.
                let config = style.columns.get(name);
                let column_type = config.and_then(|c| c.r#type);
                let own = config.and_then(|c| c.format.as_ref()).map(authored_format);
                let tiers = Tiers { own: own.as_ref(), column: declared.get(name), board: defaults_format.as_ref().filter(|format| format_fits(column_type, format, formats)), inferred: None };
                Ok(match temporal_cell(context, name, Some(&Value::String(text.to_string())), kind, tiers, formats)? {
                    TableCell::Date(text) | TableCell::Text(text) => Some(text),
                    _ => None,
                })
            };
            Some(wide.labeled(&dimensions, &label)?)
        }
        None => None,
    };
    let mut columns = Vec::with_capacity(first.len());
    // Each drawn column's label before the header's case, which a transposed table prints as its metric.
    let mut labels: Vec<String> = Vec::with_capacity(first.len());
    // Each drawn column's link facts, in `columns`' order.
    let mut drawn: Vec<Drawn<'_>> = Vec::with_capacity(first.len());
    // The numeric columns, baked together once every column is read: a column's magnitude and precision
    // depend on its siblings' (`number_columns`). A hidden one is baked beside them and drawn nowhere.
    let mut pending: Vec<PendingNumbers<'_>> = Vec::new();
    // The column materialization keeps an authored entry beyond the query's columns, so one for the role column draws it last.
    let names: Vec<&String> = if no_rows {
        authored.keys().collect()
    } else {
        first.keys().filter(|name| Some(name.as_str()) != row_role && Some(name.as_str()) != row_level).chain(authored.keys().filter(|name| Some(name.as_str()) == row_role)).collect()
    };
    for (index, name) in names.into_iter().enumerate() {
        // A pivot leaf heads with the part of its key after the last separator: the innermost dimension value, or
        // the measure when there are several.
        let leaf = pivot.as_ref().filter(|pivot| index >= pivot.n_row_dims);
        let key = name.rsplit(PIVOT_LEAF_SEP).next().unwrap_or(name);
        let config = authored.get(name);
        let boxed = column_box(config, &style.column_defaults);
        let hidden = is_hidden(name);
        // `resolve_cell_conditional_styles`: under a scale the static fill is read unresolved, so a column ID there is no color; the
        // font's color and weight still read column-ID first (`column_font_lanes`).
        let mut read = StyleInputs::of(&boxed, &inputs);
        if config.is_some_and(|c| c.scale.is_some()) {
            read.background = None;
        }
        // The font's color as `expand_named_fonts` leaves it: its own, else the named font's it extends.
        let font_ink = boxed.font.map(|font| font_ink(font, &placed.style.fonts)).transpose()?.flatten();
        let kind = types.get(name).map_err(diag::err_internal)?;
        let column_type = config.and_then(|c| c.r#type);
        // `visible_columns`: a table default of another kind than the column's `type:` says nothing about it, so it does not apply.
        let column_defaults = defaults_format.as_ref().filter(|format| format_fits(column_type, format, formats));
        // A string column's text prints as stored, so a time format over ISO-dated text would change nothing: it is refused rather
        // than ignored, whether the column authored it or inherited it from `column_defaults`.
        if let (ColumnType::String, None, Some(format)) = (kind, column_type, config.and_then(|c| c.format.as_ref()).map(authored_format).or_else(|| column_defaults.cloned())) {
            let dated = rows.iter().any(|row| matches!(row.get(name), Some(Value::String(text)) if matches!(crate::table_dates::parse_iso(text.trim()), Ok(Some(_)))));
            if dated && format_fits(Some(TableColumnType::Date), &format, formats) {
                return Err(diag::err_table_format_kind_mismatch(
                    format.spec.clone().unwrap_or_default(),
                    format!("column '{name}' holds text, so the format would not apply: add `type: date` (or `datetime`) to the column, or cast it in SQL"),
                ));
            }
        }
        let spec = config.and_then(|c| c.spark.as_ref()).filter(|_| !hidden);
        // `transposed_inputs` flattens each column to its cell text, so a transposed spark draws no marks.
        // `check_spark_column_type` and `render_spark_cell` raise where the cell is painted: layout raises each cell's flaw.
        let (spark, mut flaws) = match spec.filter(|_| !transposed).map(|spec|
                bind_value_rows_spark(name, spec, kind, rows, &roles,
                    (&style.spark,placed.style.tones.negative.as_str(), &seed))).transpose()? {
            Some((spark, flaws)) => (Some(spark), flaws),
            None => (None, Vec::new()),
        };
        // A transposed swatch prints its color as text, as any flattened cell does.
        let swatch = config.is_some_and(|c| c.swatch == Some(true)) && !transposed;
        let list = config.is_some_and(|c| c.list == Some(true));
        // The swatch cell checks the cell as it paints it, whatever the column's type; a swatch cell never reaches a spark.
        if swatch {
            flaws = rows.iter().enumerate().map(|(row, cells)| {
                let value = cells.get(name).unwrap_or(&Value::Null);
                swatch_color(value).is_none().then(|| diag::err_table_swatch_not_color(placed.public_id, name.as_str(), row, value.clone()))
            }).collect();
        }
        let flawed = flaws.iter().any(Option::is_some);
        let own_format = config.and_then(|c| c.format.as_ref()).map(authored_format);
        // A leaf takes the query's format for its measure unless the query formats the leaf's own key, as an authored entry fans out.
        // A text name (`email`, `url`) is no format on a leaf: `text_format::lower` drops it, so its cells print as plain text.
        let measure_format = leaf.and_then(|wide| declared.get(wide.leaves[index - wide.n_row_dims].measure.as_str()));
        let measure_format = match measure_format {
            Some(format) if table_text_format::text_name(Tiers { column: Some(format), ..Tiers::default() }, false, formats)?.is_some() => None,
            other => other,
        };
        let declared_format = declared.get(name.as_str()).or(measure_format);
        let at = format!("charts.{id}.style.columns.{name}.format");
        // The host's foreign-key drill fills a link the column leaves unset (an authored empty one is
        // set), and a pivot's leaf columns take none.
        let own_link = match config.and_then(|c| c.link.as_ref()) {
            Some(spec) if is_blank(spec) => None,
            Some(spec) => Some(OwnLink::Authored(spec)),
            None => run.fk_column_links.get(placed.public_id).and_then(|links| links.get(name.as_str())).filter(|_| leaf.is_none()).map(|template| OwnLink::Drilled(template)),
        };
        // `automatic_link.resolve_filter_cell_link`: a cell in a column named for a board variable links to
        // `?column=value` unless the column authors its own `link:`.
        let filter = own_link.is_none() && run.variables.contains_key(name.as_str());
        let text_format = text_formats.get(name.as_str()).copied();
        // `is_numeric_cell`: a column that authors a format (any tier) paints its text and its null dash in the numeral face. A text
        // name is no format: `text_format::lower` drops it.
        let formatted = text_format.is_none() && !swatch && (own_format.is_some() || declared_format.is_some() || column_defaults.is_some());
        // The scale-stops bake bakes exact digits onto a text column whose numeric strings would print mixed units under the default
        // `number`: a format of its own, which paints the column's cells and null dash in the numeral face.
        // A column declared `type: text` prints its cells as stored, in the body face.
        let formatted = formatted
            || (matches!(kind, ColumnType::String)
                && config.is_none_or(|c| c.r#type != Some(TableColumnType::Text))
                && numeric_text_mixes_units(rows, name, formats)?);
        // A number under a text name is an error whichever link wins, and a `url` value must be
        // absolute only when it will link.
        if let Some((format, numeric)) = text_format {
            // Its cells cannot print under the text name, so no table is bound to hug.
            if numeric {
                return Ok(Err(chart_failure(id, table_text_format::numbers_under_text_name(format))));
            }
            if own_link.is_none() && !filter {
                for row in rows {
                    // `text_format_link`: `str(value)`, so a boolean reads as `True` and a list as its Python text.
                    let text = row.get(name).filter(|cell| !cell.is_null()).map(|cell| cell.as_str().map_or_else(|| pyrepr::py_str(cell), str::to_string));
                    if let Err(error) = text.map_or(Ok(None), |text| table_text_format::text_format_link(format, &text, &format!("column '{name}'"))) {
                        deferred.get_or_insert_with(|| chart_failure(id, error));
                        break;
                    }
                }
            }
        }
        // `check_table_link_colors`, a render-time check after this column's resolve-time ones, reads every column, hidden ones
        // too: a column whose resolved `link` is set (its own, or the one a text format implies, the text-link check) writes its font
        // color into a CSS declaration on the anchor, so that color must parse as one CSS color, which a column ID does not.
        if let (true, Some(ink)) = (own_link.is_some() || (text_format.is_some() && !filter), font_ink.as_deref()) {
            if let Err(error) = css_color(ink) {
                deferred.get_or_insert_with(|| chart_failure(id, error));
            }
        }
        if hidden {
            // The scale-stops bake bakes every materialized column through `coerce_numeric_cell`: a number (the
            // wire decodes a `Decimal` to one) or a numeric string votes. A boolean, temporal, bytes, list or struct cell coerces to
            // no number, so those columns vote nowhere.
            let numbers = match kind {
                ColumnType::Integer | ColumnType::Float | ColumnType::Decimal => rows.iter().map(|row| number_of(row.get(name)).map(|n| n.cloned())).collect::<Result<Vec<_>, _>>()?,
                ColumnType::String | ColumnType::Json => rows.iter().map(|row| coerced_number(row.get(name))).collect(),
                _ => continue,
            };
            if numbers.iter().any(Option::is_some) {
                pending.push(PendingNumbers { out: None, numbers, text: matches!(kind, ColumnType::String), own: own_format, declared: declared_format, board: column_defaults, name: name.clone(), at });
            }
            continue;
        }
        // The spec an `auto` hinge reads for a `%`.
        let scale_format = if config.is_some_and(|c| c.scale.is_some()) && matches!(kind, ColumnType::Integer | ColumnType::Float | ColumnType::Decimal) {
            let numbers: Vec<_> = rows.iter().map(|row| number_of(row.get(name)).ok().flatten()).collect();
            let tiers = Tiers { own: own_format.as_ref(), column: declared_format, board: None, inferred: inferred_number_format(name, &numbers) };
            (tiers.own.is_some() || tiers.column.is_some() || tiers.inferred.is_some()).then(|| column_format(Kind::Number, tiers, formats, None, None, &[])).transpose()?
        } else {
            None
        };
        let mut default_align = CellAlign::Left;
        let mut column_lane = ColumnLane::Text;
        // The time format a temporal cell prints through: a text-named column has none.
        let tiers = if text_format.is_some() {
            Tiers::default()
        } else {
            Tiers {
                own: own_format.as_ref(),
                column: declared_format,
                board: column_defaults,
                inferred: None,
            }
        };
        let cells = match kind {
            ColumnType::Integer | ColumnType::Float | ColumnType::Decimal => {
                let numbers = rows.iter().map(|row| number_of(row.get(name)).map(|n| n.cloned())).collect::<Result<Vec<_>, _>>()?;
                if numbers.iter().all(Option::is_none) {
                    // `is_numeric` reads the cells: a column with no number is a text column of nulls, whatever its declared type.
                    in_numeral_face(rows.iter().map(|_| TableCell::Null).collect(), rows, name, kind, formatted)
                } else {
                    // A number column sits in its lane unless it authors `align: left` (`TableColumn::is_left_run`).
                    default_align = CellAlign::Right;
                    column_lane = ColumnLane::Number;
                pending.push(PendingNumbers { out: Some(columns.len()), numbers, text: false, own: own_format, declared: declared_format, board: column_defaults, name: name.clone(), at });
                Vec::new()
                }
            }
            ColumnType::String | ColumnType::Boolean => {
                // only JSON numbers coerce, so a text column is never a number lane: its
                // cells print as written, in the numeral face under a format, whatever its alignment.
                let cells = rows
                    .iter()
                    // A swatch cell that is no color is a `flaw`: layout fails the chart when it paints it.
                    .map(|row| {
                        if swatch {
                            Ok(swatch_color(row.get(name).unwrap_or(&Value::Null)).map_or(TableCell::Null, TableCell::Text))
                        } else {
                            table_cell(row.get(name), kind)
                        }
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                // A boolean prints `str(value)` in the body face whatever the column's format.
                let cells = in_numeral_face(cells, rows, name, kind, formatted);
                // The scale-stops bake coerces its numeric strings (Python's `coerce_numeric_cell` reads text), so they vote in
                // the siblings' bake under the column's own format tiers, as a hidden text column's do.
                if matches!(kind, ColumnType::String) {
                    let numbers: Vec<_> = rows.iter().map(|row| coerced_number(row.get(name))).collect();
                    if numbers.iter().any(Option::is_some) {
                        pending.push(PendingNumbers { out: None, numbers, text: true, own: own_format, declared: declared_format, board: column_defaults, name: name.clone(), at });
                    }
                }
                cells
            }
            // A spark over a list or a `json` column draws its marks; a cell it has no mark for prints as the engine's
            // cell text does (`format_table_cell_value`: a list is `[N items]`, a bytes cell its `str()` text, any other value its
            // compact JSON). A `list: true` column's arrays are drawn as lists below, over these cells.
            ColumnType::List(_) | ColumnType::Json | ColumnType::Bytes | ColumnType::Struct(_) => {
                // The engine lays a column out as numeric from its cells alone (`is_numeric`, no declared-kind filter): it
                // centers its header and its `column` mark on the lane, and its values vote in the siblings' bake.
                let holds_a_number = matches!(kind, ColumnType::Json) && rows.iter().any(|row| crate::rows::coerce_numeric_cell(row.get(name)).is_some());
                let cells = rows.iter()
                .map(|row| match (row.get(name), kind) {
                    (None | Some(Value::Null), _) => Ok(TableCell::Null),
                    (Some(Value::Array(items)), _) => Ok(TableCell::Text(format!("[{} items]", items.len()))),
                    (Some(text @ Value::String(_)), ColumnType::Json | ColumnType::Bytes) => table_cell(Some(text), &ColumnType::String),
                    (Some(Value::Bool(flag)), ColumnType::Json) => Ok(TableCell::Text(if *flag { "True" } else { "False" }.to_string())),
                    (Some(other), ColumnType::Json | ColumnType::Struct(_)) => Ok(TableCell::Text(other.to_string())),
                    (Some(other), _) => Err(diag::err_internal(format!("a {kind} column holds the cell {other}"))),
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
                if holds_a_number {
                    // Its numbers print through the column's bake as a number column's do; any other cell keeps its text in the lane.
                    default_align = CellAlign::Right;
                    column_lane = ColumnLane::Number;
                    let numbers: Vec<Option<serde_json::Number>> = rows.iter().map(|row| match row.get(name) { Some(Value::Number(number)) => Some(number.clone()), _ => None }).collect();
                    let cells = cells.into_iter().zip(&numbers).map(|(cell, number)| match (number, cell) {
                        (Some(_), _) => TableCell::Null,
                        (None, TableCell::Text(text)) => TableCell::Tabular(text),
                        (None, other) => other,
                    }).collect();
                    pending.push(PendingNumbers { out: Some(columns.len()), numbers, text: false, own: own_format, declared: declared_format, board: column_defaults, name: name.clone(), at });
                    cells
                } else {
                    in_numeral_face(cells, rows, name, kind, formatted)
                }
            }
            ColumnType::Date | ColumnType::Datetime | ColumnType::DatetimeTz => {
                let cells = rows.iter().map(|row| temporal_cell(context, name, row.get(name), kind, tiers, formats)).collect::<Result<Vec<_>, _>>()?;
                if matches!(kind, ColumnType::Date) && cells.iter().any(|cell| matches!(cell, TableCell::Date(_))) {
                    // Every cell of a `date` column is date-like, so it aligns right, and `is_date` makes it a
                    // lane. Any other authored alignment leaves the lane unless the column's format makes a null a lane cell
                    // (`has_lane_cell`); the dates then paint as numeral-face text at that alignment.
                    let has_lane_cell = formatted && cells.iter().any(|cell| matches!(cell, TableCell::Null));
                    let lane = date_lane(boxed.align, true, true, has_lane_cell);
                    if lane {
                        default_align = CellAlign::Right;
                        column_lane = ColumnLane::Date;
                        // `null_body_font`: a null paints in the body face at the column's midpoint unless the column has a
                        // format, when it paints in the lane's numeral face.
                        in_numeral_face(cells, rows, name, kind, formatted)
                    } else {
                        cells.into_iter().map(|cell| match cell { TableCell::Date(text) => TableCell::Tabular(text), other => other }).collect()
                    }
                } else {
                    in_numeral_face(cells, rows, name, kind, formatted)
                }
            }
            // `format_table_cell_value` prints a `datetime.time` as `str()` gives it, the wire's ISO text, under any number or
            // time format, which paints it in the numeral face; a text format links it as any text cell (`text_formats`).
            ColumnType::Time => {
                let cells = rows.iter().map(|row| match row.get(name) {
                    None | Some(Value::Null) => Ok(TableCell::Null),
                    Some(Value::String(text)) => Ok(TableCell::Text(text.clone())),
                    Some(other) => Err(diag::err_internal(format!("a time column {name} holds the cell {other}"))),
                }).collect::<Result<Vec<_>, _>>()?;
                in_numeral_face(cells, rows, name, kind, formatted)
            }
        };
        // table/layout.rs:`lay_out`'s list pass: the values of each array a `list: true` column holds are the lines its cell
        // opens to. A transposed table prints each cell as its text, and a table over no rows draws none.
        let cells = if list && !transposed && !no_rows {
            match list_lines(name, kind, rows) {
                Err(error) => {
                    deferred.get_or_insert_with(|| chart_failure(id, error));
                    cells
                }
                Ok(lines) => cells.into_iter().zip(lines).map(|(cell, lines)| match lines {
                    Some(lines) if lines.is_empty() => TableCell::Text(String::new()),
                    Some(lines) => TableCell::List(lines),
                    None => cell,
                }).collect(),
            }
        } else {
            cells
        };
        // A leaf named by a dimension value (every single-measure leaf) heads with that value verbatim, as the group levels above it do.
        let leaf_value = config.and_then(|c| c.label.as_ref()).is_none() && leaf.is_some_and(|pivot| pivot.values.len() == 1);
        let label = match config.and_then(|c| c.label.as_ref()) {
            _ if leaf_value => labeled.as_ref().zip(leaf).and_then(|(labeled, wide)| labeled.tuples[index - wide.n_row_dims].last().cloned()).ok_or_else(|| diag::err_internal(format!("the pivot leaf column {name} has no column label")))?,
            Some(label) => label.as_str().to_string(),
            None => display_text::slug_to_text(key).map_err(diag::err_internal)?,
        };
        let header = if leaf_value { label.clone() } else { display_text::case::apply_case(&label, case).map_err(diag::err_internal)? };
        labels.push(label);
        let align = boxed.align.unwrap_or(default_align);
        let width = boxed.width.map(column_width).transpose()?.flatten();
        let max_width = boxed.max_width.map(column_width).transpose()?.flatten();
        let background = boxed.background.filter(|_| read.background.is_none()).and_then(|color| cell_color(color.as_str()));
        let font = boxed.font.map(|font| font_paint(font, &read, &placed.style.fonts)).transpose()?.unwrap_or_default();
        // layout.rs:`paint_data_rows`: an authored font color stands in for the link color even when it paints nothing.
        let ink_authored = font_ink.is_some();
        // A swatch column paints its squares before any rule is read (`paint_data_rows`).
        let base = CellPaint { background, ink_authored, glyph: config.and_then(|c| c.glyph.as_ref()).map(|glyph| glyph.as_str().to_string()), glyph_color: config.and_then(|c| c.glyph_color.as_ref()).map(|color| color.as_str().to_string()), ..font };
        // A glyph rides in front of a text cell's value, and a number or date column paints it in its glyph lane. A swatch column
        // paints none.
        let glyphs = table_conditional::can_glyph(config, name, &style.row.conditional);
        let (paint, scale) = if swatch {
            (rows.iter().map(|row| read.paint(&base, row)).collect::<Result<Vec<_>, _>>()?, None)
        } else {
            let own_rules = config.map_or(&[][..], |c| c.conditional.as_slice());
            let scale = table_conditional::ColumnScale::new(config.and_then(|c| c.scale.as_ref()), rows, name, scale_format.as_ref().map(|format| format.spec.as_str()), carve.as_ref())?;
            let paint = rows.iter().map(|row| table_conditional::cell_paint(&read.paint(&base, row)?, &placed.style.tones, &placed.style.fonts, name, own_rules, &style.row.conditional, row)).collect::<Result<Vec<_>, _>>()?;
            (paint, Some(scale).filter(table_conditional::ColumnScale::is_set))
        };
        // layout.rs:`emit_header_labels`: the header link is the authored href as written, with no template and no link context.
        let header_link = match config.and_then(|c| c.header_link.as_ref()).map(|spec| links::spec_link(spec, board).and_then(|(href, open)| Ok(CellLink { href: Href::new(href)?, open }))).transpose() {
            Err(error) if error.code == codes::ERR_LINK_SCHEME_UNSAFE_AT_RENDER.id => {
                let diagnostic = error.with_sink_param("source_path", json!(format!("charts.{id}"))).with_sink_param("chart_id", json!(id.as_str()));
                deferred.get_or_insert(Failure { chart: id.clone(), diagnostic, table: None });
                None
            }
            link => link?,
        };
        let header_max_lines = config.and_then(|c| c.header_max_lines);
        // Below an authored link and the filter link, and a page like any link a column bakes.
        let implied = text_format.map(|(format, _)| format).filter(|_| own_link.is_none() && !filter).map(|format| table_text_format::link_template(format, name));
        drawn.push(Drawn { name: name.as_str(), swatch, own_link, filter, implied });
        let sort = sort_facts(context, rows, name, kind);
        let tips = match config.map(|c| c.tooltip.as_slice()).filter(|entries| !entries.is_empty()) {
            Some(entries) => column_tips(id, name, entries, (pivot.as_ref(), index), (dataset, &style.columns), (placed, board, source.query), formats)?,
            None => Vec::new(),
        };
        let description = config.and_then(|c| c.description.clone()).or_else(|| {
            // A flattened table's columns and a pivot's leaves are no query column's.
            if source.authored.is_some() || leaf.is_some() { return None; }
            source.query.and_then(|query| run.derived_descriptions.get(query)).and_then(|columns| columns.get(name)).cloned()
        }).filter(|text| !text.trim().is_empty());
        columns.push(TableColumn { key: name.to_string(), header, description, cells, lane: column_lane, align, width, swatch, list, max_width, paint, scale, header_max_lines, header_link, sort: Some(sort), spark, glyphs, flaws: if flawed { flaws } else { Vec::new() }, format: named_format(config, declared.get(name.as_str()), defaults_format.as_ref(), rows, name), tips });
    }
    if columns.is_empty() {
        return Err(diag::err_table_shape_invalid("no column is visible"));
    }
    let summary: Vec<bool> = roles.iter().map(|role| role.is_summary()).collect();
    // A column `scale_palettes_follow_ink` shades in tints of the ink.
    let shaded = |name: &str| {
        style.scale_palettes_follow_ink == Some(true)
            && style.columns.get(name).and_then(|column| column.scale.as_ref()).and_then(|scale| scale.background.as_ref()).is_some_and(|target| matches!(&target.palette, ColumnPalette::Name(name) if board_model::palette::palette_family(name.as_str()).is_ok_and(|family| matches!(family, "sequential" | "diverging"))))
    };
    let numbers: Vec<Vec<Option<&serde_json::Number>>> = pending.iter().map(|column| column.numbers.iter().map(Option::as_ref).collect()).collect();
    let inputs: Vec<NumberInput<'_>> = pending
        .iter()
        .zip(&numbers)
        .map(|(column, cells)| NumberInput { cells, name: &column.name, tiers: Tiers { own: column.own.as_ref(), column: column.declared, board: column.board, inferred: None }, at: &column.at, every_row: pivot.as_ref().is_some_and(|wide| wide.col_order.iter().skip(wide.n_row_dims).any(|leaf| *leaf == column.name)) || shaded(&column.name), role: if column.out.is_some() { Role::Painted } else if column.text { Role::TextVote } else { Role::Vote }, written: crate::rows::recorded_places(&dataset.cell_text, &[pivot.as_ref().and_then(|wide| wide.col_order.iter().skip(wide.n_row_dims).position(|leaf| *leaf == column.name).map(|at| wide.leaves[at].measure.as_str())).unwrap_or(&column.name)]) })
        .collect();
    match number_columns(&inputs, formats, style.symbol_mode, &summary, source.shared_scale) {
        Err(error) if error.code == codes::ERR_PERCENT_RANGE.id => return Ok(Err(chart_failure(id, error))),
        Err(error) if error.code == codes::ERR_FORMAT_SIGN_PLACEMENT_TABLE_UNSUPPORTED.id => {
            return Ok(Err(raised(id, error)));
        }
        baked => {
            for (column, cells) in pending.iter().zip(baked?) {
                if let Some(out) = column.out {
                    // A text cell of a number lane (`format_numeric_col`) keeps the text it printed in place of a number.
                    columns[out].cells = cells.into_iter().enumerate().map(|(row, baked)| match columns[out].cells.get(row) {
                        Some(shown @ TableCell::Tabular(_)) => shown.clone(),
                        _ => baked,
                    }).collect();
                }
            }
        }
    }
    // The engine binds the flattened two-column table from scratch, under its own spanners, links and pivot.
    if transposed {
        return bind_flattened(id, placed, board, run, &source, &columns, labels);
    }
    if let Some(stub) = columns.first_mut().filter(|_| !levels.is_empty()) {
        if stub.align != CellAlign::Left || stub.has_lane() || stub.swatch || stub.list || stub.spark.is_some() {
            return Ok(Err(chart_failure(id, diag::err_table_row_level_unsupported(format!("its first column '{}' is not left-aligned text", stub.key)))));
        }
        let top = css_weight(&style.row.level.top_weight);
        // A summary or total row's stub keeps its role's weight.
        for ((paint, _), _) in stub.paint.iter_mut().zip(&levels).zip(&roles).filter(|((_, level), role)| **level == 0 && !role.is_summary()) {
            paint.weight.get_or_insert_with(|| top.clone());
        }
    }
    let header_spans = match header_spans(id, chart, pivot.as_ref().zip(labeled.as_ref().map(|labeled| labeled.levels.as_slice())), &drawn, first) {
        // A spanner error is raised at draw, after the measure hugged the table: it keeps the table it bound.
        Err(error) if error.code == codes::ERR_TABLE_SPANNER_UNKNOWN_COLUMN.id || error.code == codes::ERR_TABLE_SPANNER_NOT_ADJACENT.id => {
            deferred.get_or_insert_with(|| chart_failure(id, error));
            Vec::new()
        }
        Err(error) if is_pivot_error(error.code) => return Ok(Err(chart_failure(id, error))),
        spans => spans?,
    };
    // A paged table opens on the page `{chart_id}_page` names (`page_variable`).
    let page = run.variables.get(&format!("{id}_page")).map_or(1, page_variable);
    let links = match bind_links(chart, placed.public_id, &drawn, (rows, &roles), first, board, run) {
        Err(error) if error.code == codes::ERR_TABLE_LINK_FILTER_UNKNOWN.id || error.code == codes::ERR_LINK_SCHEME_UNSAFE_AT_RENDER.id => {
            let diagnostic = error.with_sink_param("source_path", json!(format!("charts.{}", placed.public_id))).with_sink_param("chart_id", json!(placed.public_id));
            deferred.get_or_insert(Failure { chart: id.clone(), diagnostic, table: None });
            Default::default()
        }
        links => links?,
    };
    let table = Table { columns, empty: no_rows.then(|| Empty {
            filters: run.empty_filters_line(placed.public_id),
        }), header_spans, links, page, page_runtime: run.env.page_runtime, row_levels: levels, row_roles: roles,
        pins, truncation: dataset.truncation, column_order };
    // A check only the draw raises (`slot::table_hug`) leaves the table bound: the engine hugs its slot before the card.
    Ok(match deferred {
        Some(failure) => Err(Failure { table: Some(Box::new(table)), ..failure }),
        None => Ok(Family::Table(table)),
    })
}

/// The hover rows each body cell of column `name` adds to its card, read from the query row behind it: a flat table's own row, a
/// pivot leaf's filling row (none for a leaf no row filled). A pivot's row dimension has no one query row to read.
fn column_tips(
    id: &ChartId,
    name: &str,
    entries: &[TooltipField],
    (pivot, index): (Option<&PivotResult>, usize),
    (dataset, authored): (&Dataset, &IndexMap<String, TableColumnConfig>),
    (placed, board, query): (&Placed, &Board, Option<&QueryId>),
    formats: Formats,
) -> Result<Vec<Option<Vec<String>>>, Diagnostic> {
    let at = format!("chart {id} style.columns.{name}.tooltip");
    if pivot.is_some_and(|wide| index < wide.n_row_dims) {
        return Err(Diagnostic::refused(format!("{at}: a pivot row dimension's cell has no one query row behind it; put the tooltip on a pivoted value")));
    }
    if let Some(entry) = entries.iter().find(|entry| !dataset.schema.0.contains_key(entry.column.as_str())) {
        let mut columns: Vec<&str> = dataset.schema.0.keys().map(String::as_str).collect();
        columns.sort_unstable();
        return Err(Diagnostic::raised_by_resolve(format!("{at} names {:?}, which the query result does not return (columns: {})", entry.column.as_str(), columns.join(", "))));
    }
    let field_labels: IndexMap<String, String> = authored.iter().filter_map(|(column, config)| config.label.as_ref().map(|label| (column.clone(), label.as_str().to_string()))).collect();
    let tooltip = crate::tooltip::resolve(entries, &field_labels, board, query, &dataset.rows, formats, placed.public_id, 1)?;
    let context = placed.context;
    let rows = pivot.map_or(dataset.rows.len(), |wide| wide.rows.len());
    (0..rows)
        .map(|row| {
            let source = match pivot {
                Some(wide) => wide.leaf_sources[row].get(name).map(|&query_row| &dataset.rows[query_row]),
                None => Some(&dataset.rows[row]),
            };
            source.map(|query_row| tooltip.rows(context, query_row, &dataset.schema, &context.number_locale)).transpose()
        })
        .collect()
}

/// A spark's marks are scaled over the value rows alone and a summary row draws none (`paint_data_rows`): its cell keeps its text.
fn bind_value_rows_spark(
    name: &str,
    spec: &SparkSpec,
    kind: &ColumnType,
    rows: &[serde_json::Map<String, Value>],
    roles: &[RowRole],
    (style, negative, seed): (&SparkStyle, &str, &str),
) -> Result<(crate::bound::Spark, Vec<Option<Diagnostic>>), Diagnostic> {
    if !roles.iter().any(|role| role.is_summary()) {
        return bind_spark(name, spec, kind, rows, style, (negative, seed));
    }
    let value_rows: Vec<_> = rows
        .iter()
        .zip(roles)
        .filter(|(_, role)| !role.is_summary())
        .map(|(row, _)| row.clone())
        .collect();
    let (mut spark, flaws) = bind_spark(name, spec, kind, &value_rows, style, (negative, seed))?;
    let (mut marks, mut flaws) = (
        std::mem::take(&mut spark.marks).into_iter(),
        flaws.into_iter(),
    );
    let (marks, flaws) = roles
        .iter()
        .map(|role| {
            if role.is_summary() {
                (None, None)
            } else {
                (marks.next().flatten(), flaws.next().flatten())
            }
        })
        .unzip();
    spark.marks = marks;
    Ok((spark, flaws))
}

/// `resolve_row_roles`: each row's role is its `row_role` column's text, trimmed and lowercased; any other cell is a value row.
pub fn resolve_row_roles(rows: &[serde_json::Map<String, Value>], row_role: Option<&str>) -> Vec<RowRole> {
    rows.iter()
        .map(|row| match row_role.and_then(|column| row.get(column)) {
            Some(Value::String(text)) => match text.trim().to_lowercase().as_str() {
                "summary" => RowRole::Summary,
                "total" => RowRole::Total,
                _ => RowRole::Value,
            },
            _ => RowRole::Value,
        })
        .collect()
}

/// The template and target the chart's `link:` (else the host's automatic one) gives each row.
fn chart_row_link<'a>(chart: Option<&'a TableChart>, public_id: &str, board: &Board, run: &'a RunResult) -> Result<Option<(&'a str, LinkOpen)>, Diagnostic> {
    let authored_link = match chart.and_then(|chart| chart.shared.base.link.as_ref()) {
        Some(ChartLink::On(spec)) if is_blank(spec) => None,
        link => link,
    };
    links::chart_link(authored_link, links::automatic(run, public_id), board)
}

/// Each row's indent level from its `row_level` column: a non-negative integer, 0 on the first row and at most one deeper than the
/// row before, else the error naming the row. A column the query does not return, or a transposed table, which has no first column
/// of row labels, is an error too.
fn row_levels(column: &str, first: &serde_json::Map<String, Value>, rows: &[serde_json::Map<String, Value>], transposed: bool) -> Result<Vec<u32>, Diagnostic> {
    if !first.contains_key(column) {
        return Err(diag::err_table_row_level_not_found(column, json!(first.keys().collect::<std::collections::BTreeSet<_>>())));
    }
    if transposed {
        return Err(diag::err_table_row_level_unsupported("a transposed table has no first column of row labels"));
    }
    let mut levels = Vec::with_capacity(rows.len());
    for (row, cells) in rows.iter().enumerate() {
        let value = cells.get(column).unwrap_or(&Value::Null);
        let level = value.as_u64().and_then(|level| u32::try_from(level).ok()).ok_or_else(|| diag::err_table_row_level_invalid(row + 1, value.clone(), column))?;
        let deepest = levels.last().map_or(0, |previous| previous + 1);
        if level > deepest {
            return Err(diag::err_table_row_level_skipped(row + 1, level, deepest, column));
        }
        levels.push(level);
    }
    Ok(levels)
}

/// The failure of a table whose `row_role` names a column the query does not return, reported on its chart.
fn row_role_failure(id: &ChartId, role: &str, first: &serde_json::Map<String, Value>) -> Option<Failure> {
    if first.contains_key(role) {
        return None;
    }
    Some(chart_failure(id, diag::err_table_row_role_not_found(role, json!(first.keys().collect::<std::collections::BTreeSet<_>>()))))
}

/// One value of a list cell as it paints: text as written, a null as the em dash, anything else as its JSON.
pub fn list_item_text(item: &Value) -> String {
    match item {
        Value::String(text) => text.clone(),
        Value::Null => d3rs::native::NULL_DISPLAY.to_string(),
        other => other.to_string(),
    }
}

/// table/layout.rs:`lay_out`'s list pass: what each row of a `list: true` column opens to, its values as they paint, one per
/// line; `None` for a null cell. A column declared as anything but a list of single values (`json` is judged cell by cell),
/// a cell that is no array, and a value that is itself an array or an object are `ERR-TABLE-LIST-COLUMN-TYPE`: text is
/// never split into a list.
pub fn list_lines(column: &str, kind: &ColumnType, rows: &[serde_json::Map<String, Value>]) -> Result<Vec<Option<Vec<String>>>, Diagnostic> {
    match kind {
        ColumnType::Json => {}
        ColumnType::List(element) if !matches!(**element, ColumnType::List(_) | ColumnType::Struct(_)) => {}
        other => return Err(diag::err_table_list_column_type(column, format!("the query declares it as {other}"))),
    }
    rows.iter()
        .enumerate()
        .map(|(row, cells)| match cells.get(column) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Array(items)) => match items.iter().find(|item| matches!(item, Value::Array(_) | Value::Object(_))) {
                Some(nested) => Err(diag::err_table_list_column_type(column, format!("row {row} holds {nested} inside its list"))),
                None => Ok(Some(items.iter().map(list_item_text).collect())),
            },
            Some(other) => Err(diag::err_table_list_column_type(column, format!("row {row} holds {other}"))),
        })
        .collect()
}

/// A resolve-time error the engine raises for this chart alone.
fn raised(id: &ChartId, diagnostic: Diagnostic) -> Failure {
    Failure { chart: id.clone(), diagnostic: diagnostic.with_sink_param("chart_id", json!(id.as_str())), table: None }
}

fn chart_failure(id: &ChartId, diagnostic: Diagnostic) -> Failure {
    Failure { chart: id.clone(), diagnostic: diagnostic.with_sink_param("source_path", json!(format!("charts.{id}"))).with_sink_param("chart_id", json!(id.as_str())), table: None }
}

/// The entry each wide column of a pivot reads: one named for its own key (a row dimension, or a
/// leaf's innermost dimension value or measure), else on a leaf the single measure's, which fans out without its `label` or
/// `header_link` or rules; a fanned leaf, or any leaf of a pivot with group levels, never takes a `width`. The second is
/// the keys the entries address beyond the wide columns' own names.
fn leaf_columns<'a>(authored: &IndexMap<String, TableColumnConfig>, wide: &'a PivotResult, materialized: &dyn Fn(&str) -> bool, queried: &dyn Fn(&str) -> bool) -> (IndexMap<String, TableColumnConfig>, std::collections::BTreeSet<&'a str>) {
    let mut columns = IndexMap::new();
    let mut addressed = std::collections::BTreeSet::new();
    for (index, name) in wide.col_order.iter().enumerate() {
        let key = name.rsplit(PIVOT_LEAF_SEP).next().unwrap_or(name);
        let leaf = index >= wide.n_row_dims;
        // A key the query materialized has an entry of its own, however bare, so the measure's never fans over it.
        let present = authored.contains_key(key) || materialized(key);
        let measure = wide.single_measure.as_deref().filter(|_| leaf && !present).filter(|measure| authored.contains_key(*measure));
        let Some(mut config) = authored.get(key).or_else(|| measure.and_then(|measure| authored.get(measure))).cloned() else {
            if leaf && present {
                addressed.insert(key);
            }
            continue;
        };
        if let Some(measure) = measure {
            (config.label, config.description, config.header_link, config.conditional) = (None, None, None, Vec::new());
            addressed.insert(measure);
        }
        if leaf && (measure.is_some() || !wide.levels.is_empty()) {
            (config.width, config.max_width) = (None, None);
        }
        if leaf && present {
            addressed.insert(key);
        }
        columns.insert(name.clone(), config);
    }
    // The measure a pivot fans onto its leaves is a name its table answers to, though no entry reads it
    // with no group levels the first measure when a leaf is no column, else per leaf its last part
    // when that is a column, or the single measure when it is neither a column nor a measure.
    let resolved = |key: &str| authored.contains_key(key) || queried(key);
    let leaves = wide.col_order.iter().skip(wide.n_row_dims).map(String::as_str);
    if wide.levels.is_empty() {
        if let Some(measure) = wide.values.first().map(String::as_str).filter(|measure| resolved(measure)) {
            if leaves.clone().any(|leaf| !resolved(leaf)) {
                addressed.insert(measure);
            }
        }
    } else {
        for leaf in leaves {
            let last = leaf.rsplit(PIVOT_LEAF_SEP).next().unwrap_or(leaf);
            if resolved(last) {
                addressed.insert(last);
            } else if wide.values.len() == 1 && !wide.values.iter().any(|value| value == last) {
                if let Some(measure) = wide.values.first().map(String::as_str).filter(|measure| resolved(measure)) {
                    addressed.insert(measure);
                }
            }
        }
    }
    (columns, addressed)
}

/// The pivot's authored `rows`, `columns` and `values` as column names.
fn pivot_fields(chart: Option<&TableChart>) -> (Vec<String>, Vec<String>, Option<Vec<String>>) {
    let Some(chart) = chart else { return (Vec::new(), Vec::new(), None) };
    let names = |channels: &Option<Vec<Channel>>| channels.iter().flatten().map(|channel| channel.as_str().to_string()).collect::<Vec<_>>();
    (names(&chart.rows), names(&chart.columns), chart.values.is_some().then(|| names(&chart.values)))
}

/// The wide rows a pivot table lays out, `None` for a flat table. A pivot reads the query's rows as long-form and
/// binds the reshaped ones as it binds any query's; what it cannot yet style per leaf is refused.
/// `text_format::lower`'s columns: each column that prints as text resolves its tiers, as the scale-stops bake resolves each
/// column's, and the ones a text name (`email`, `url`) resolves to are returned with that name and whether a cell is a number.
fn text_named_columns<'r>(
    rows: &'r [serde_json::Map<String, Value>],
    types: &column_types::ColumnTypes,
    authored: &IndexMap<String, TableColumnConfig>,
    declared: &IndexMap<&str, AuthoredFormat>,
    defaults_format: Option<&AuthoredFormat>,
    formats: Formats<'_>,
    row_role: Option<&str>,
) -> Result<IndexMap<&'r str, (&'static str, bool)>, Diagnostic> {
    let mut text_formats = IndexMap::new();
    let Some(first) = rows.first() else { return Ok(text_formats) };
    for name in first.keys().filter(|name| Some(name.as_str()) != row_role) {
        let config = authored.get(name);
        let spark = config.is_some_and(|c| c.spark.is_some());
        let kind = types.get(name).map_err(diag::err_internal)?;
        let prints_text = match kind {
            ColumnType::String | ColumnType::Boolean | ColumnType::Date | ColumnType::Datetime | ColumnType::DatetimeTz | ColumnType::Time => true,
            ColumnType::List(_) | ColumnType::Json => spark,
            _ => false,
        };
        // A number column under a text name is the text-link check's kind error, not a number format.
        let number_column = matches!(kind, ColumnType::Integer | ColumnType::Float | ColumnType::Decimal);
        if !(prints_text || number_column) || config.is_some_and(|c| c.swatch == Some(true)) {
            continue;
        }
        let numeric = number_column || rows.iter().any(|row| coerced_number(row.get(name)).is_some());
        let own_format = config.and_then(|c| c.format.as_ref()).map(authored_format);
        let tiers = Tiers { own: own_format.as_ref(), column: declared.get(name.as_str()), board: defaults_format, inferred: None };
        if let Some(format) = table_text_format::text_name(tiers, numeric, formats)? {
            text_formats.insert(name.as_str(), (format, numeric));
        }
    }
    Ok(text_formats)
}

#[allow(clippy::too_many_arguments)]
fn bind_pivot(id: &ChartId, chart: Option<&TableChart>, placed: &Placed, board: &Board, run: &RunResult, dataset: &Dataset, long_rows: &[serde_json::Map<String, Value>], transposed: bool) -> Result<Result<Option<PivotResult>, Failure>, Diagnostic> {
    // The engine transposes first, so a pivot only ever sees the two-column rows (`bind_table` refuses it there).
    if transposed {
        return Ok(Ok(None));
    }
    let (rows, columns, values) = pivot_fields(chart);
    // `is_pivot=bool(normalized.columns)`: `rows` or `values` alone reshape nothing, so the table draws its query's columns.
    if columns.is_empty() {
        return Ok(Ok(None));
    }
    let row_role = chart.and_then(|chart| chart.row_role.as_deref());
    if let Some(failure) = row_role.zip(dataset.rows.first()).and_then(|(role, first)| row_role_failure(id, role, first)) {
        return Ok(Err(failure));
    }
    let has_link = chart_row_link(chart, placed.public_id, board, run)?.is_some();
    let fields = PivotFields { rows: &rows, columns: &columns, values: values.as_deref() };
    let pivot = match pivot_for(&fields, row_role, has_link, long_rows, &dataset.schema, &dataset.cell_text) {
        Err(error) if is_pivot_error(error.code) => return Ok(Err(chart_failure(id, error))),
        pivot => pivot?,
    };
    Ok(Ok(pivot))
}

/// The header bands over the drawn columns: a pivot's column-dimension groups (their leaf indexes shifted past the
/// drawn row dimensions), else the authored `spanners`.
fn header_spans(id: &ChartId, chart: Option<&TableChart>, pivot: Option<(&PivotResult, &[Vec<PivotLevel>])>, drawn: &[Drawn<'_>], first: &serde_json::Map<String, Value>) -> Result<Vec<Vec<HeaderSpan>>, Diagnostic> {
    let span = |(label, first, columns): (String, usize, usize)| HeaderSpan { label, first, columns };
    if let Some((pivot, levels)) = pivot {
        let (dims, leaves) = pivot.col_order.split_at(pivot.n_row_dims);
        let drawn_here = |name: &String| drawn.iter().any(|column| column.name == name.as_str());
        let shown_dims = dims.iter().filter(|name| drawn_here(name)).count();
        // A hidden leaf narrows the group over it, and a group left with no leaf draws no band.
        let new_index: Vec<usize> = leaves.iter().scan(0, |count, name| {
            *count += usize::from(drawn_here(name));
            Some(*count)
        }).collect();
        let before = |old: usize| if old == 0 { 0 } else { new_index[old - 1] };
        return Ok(levels.iter().map(|level| level.iter().filter_map(|(label, first, columns)| {
            let (start, end) = (before(*first), before(first + columns));
            (end > start).then(|| span((label.clone(), shown_dims + start, end - start)))
        }).collect::<Vec<_>>()).filter(|level| !level.is_empty()).collect());
    }
    let Some(spanners) = chart.and_then(|chart| chart.spanners.as_ref()).filter(|spanners| !spanners.is_empty()) else { return Ok(Vec::new()) };
    let spanners: Vec<Spanner> = spanners.iter().map(|spanner| Spanner { label: spanner.label.clone(), columns: spanner.columns.0.clone() }).collect();
    let queried: Vec<&str> = first.keys().map(String::as_str).filter(|name| Some(*name) != chart.and_then(|chart| chart.row_role.as_deref())).collect();
    let visible: Vec<&str> = drawn.iter().map(|column| column.name).collect();
    let level = authored_spanner_level(id.as_str(), &spanners, &queried, &visible)?;
    Ok(if level.is_empty() { Vec::new() } else { vec![level.into_iter().map(span).collect()] })
}

/// The transpose's two input errors: a transposed table reads exactly one row, and a `visible: false`
/// entry (`hidden`, the authored names) must name one of its columns.
pub fn check_transpose_input<'a>(hidden: impl IntoIterator<Item = &'a str>, rows: &[serde_json::Map<String, Value>]) -> Result<(), Diagnostic> {
    let [row] = rows else {
        return Err(diag::err_table_transpose_row_count(rows.len()));
    };
    let unaddressed: std::collections::BTreeSet<&str> = hidden.into_iter().filter(|name| !row.contains_key(*name)).collect();
    if unaddressed.is_empty() {
        return Ok(());
    }
    let available: std::collections::BTreeSet<&String> = row.keys().collect();
    Err(diag::err_table_transpose_visible_unknown_column(json!(unaddressed), json!(available)))
}

/// The keys of a transposed table's two columns, and the facts they carry:
/// the `Metric` column pins this percent of the table, the `Value` column aligns right.
pub const METRIC_KEY: &str = "__metric__";
pub const VALUE_KEY: &str = "__value__";
pub const METRIC_WIDTH_PERCENT: f64 = 40.0;
pub const VALUE_ALIGN: CellAlign = CellAlign::Right;

/// A transposed table's rows: one `(label, value)` pair per source column, the value as that column prints it.
pub fn transposed_rows(pairs: impl IntoIterator<Item = (String, String)>) -> Vec<serde_json::Map<String, Value>> {
    pairs.into_iter().map(|(label, value)| serde_json::Map::from_iter([(METRIC_KEY.to_string(), json!(label)), (VALUE_KEY.to_string(), json!(value))])).collect()
}

/// A transposed table's `(Metric, Value)` headers, in the board language and before the header's case.
pub fn transposed_headers() -> Result<(String, String), Diagnostic> {
    let word = |key: &str| display_text::language::tr(key, None, &[]).map_err(diag::err_internal);
    Ok((word("table.metric")?, word("table.value")?))
}

/// A transposed table, flattened: the one row's columns become `(label, value)` rows, each value as its source column prints it,
/// and the two-column table of those rows under "Metric" and "Value" binds as any table does, under
/// the chart's `column_defaults`, link and pivot.
fn bind_flattened(id: &ChartId, placed: &Placed, board: &Board, run: &RunResult, source: &Source<'_>, columns: &[TableColumn], labels: Vec<String>) -> Result<Result<Family, Failure>, Diagnostic> {
    let rows = transposed_rows(columns.iter().zip(labels).map(|(column, label)| (label, column.cells[0].text().into_owned())));
    let (metric, value) = transposed_headers()?;
    let schema = ColumnTypes::default().with(METRIC_KEY, ColumnType::String).with(VALUE_KEY, ColumnType::String);
    let dataset = Dataset { truncation: None, rows: rows.into(), schema, cell_text: Vec::new() };
    let column = |label: String, width: Option<PixelWidth>, align: Option<CellAlign>| -> Result<TableColumnConfig, Diagnostic> {
        let label = Some(DisplayText::try_from(label).map_err(diag::err_internal)?);
        Ok(TableColumnConfig { visible: None, label, description: None, r#type: None, format: None, spark: None, swatch: None, list: None, width, max_width: None, align, header_max_lines: None, header_link: None, link: None, background: None, font: None, scale: None, glyph: None, glyph_color: None, conditional: Vec::new(), tooltip: Vec::new() })
    };
    let flat_columns: IndexMap<String, TableColumnConfig> = IndexMap::from([
        (METRIC_KEY.to_string(), column(metric, Some(PixelWidth::Css(format!("{METRIC_WIDTH_PERCENT}%"))), None)?),
        (VALUE_KEY.to_string(), column(value, None, Some(VALUE_ALIGN))?),
    ]);
    let mut style = placed.style.clone();
    style.charts.table.transpose = false;
    let chart = source.chart.map(|chart| TableChart { spanners: None, row_role: None, ..chart.clone() });
    let flat = Placed { chart: placed.chart, chain: placed.chain.clone(), style: &style, own: placed.own, scope: placed.scope, rhythm_slot: placed.rhythm_slot, asks_labels: placed.asks_labels, asks_totals: placed.asks_totals, inks_labels: placed.inks_labels, authored_looks: placed.authored_looks, board_layer_labels: placed.board_layer_labels, public_id: placed.public_id, styles: placed.styles, context: placed.context };
    bind_table(id, &flat, board, run, Source { dataset: &dataset, query: source.query, chart: chart.as_ref(), shared_scale: source.shared_scale,
            authored: Some(&flat_columns) })
}

/// A column's own link: its authored `link:`, or the host's foreign-key drill template.
#[derive(Clone, Copy)]
enum OwnLink<'a> {
    Authored(&'a LinkSpec),
    Drilled(&'a str),
}

impl<'a> OwnLink<'a> {
    /// The template and how it opens: a drill is a bare template, as an authored bare URL is.
    fn resolve(self, board: &Board) -> Result<(&'a str, LinkOpen), Diagnostic> {
        match self {
            OwnLink::Authored(spec) => links::spec_link(spec, board),
            OwnLink::Drilled(template) => Ok((template, links::link_open(None, template, board))),
        }
    }
}

/// A drawn column's link facts: its source name, whether it paints swatches (which carry no cell link), its own
/// link, and whether it is named for a board variable and authors none (the implied filter link).
struct Drawn<'a> {
    name: &'a str,
    swatch: bool,
    own_link: Option<OwnLink<'a>>,
    filter: bool,
    /// The template a text-named column implies.
    implied: Option<String>,
}

/// The 1-based page a board variable names (`table/layout.rs`:`page_variable`): a number truncated, text trimmed and read
/// as an integer, a boolean as 0 or 1; anything else, or below 1, is page 1.
fn page_variable(value: &VariableValue) -> usize {
    let page = match value {
        VariableValue::One(Atom::Int(n)) => Some(*n),
        VariableValue::One(Atom::Float(f)) => Some(f.trunc() as i64),
        VariableValue::One(Atom::Text(text)) => text.trim().parse::<i64>().ok(),
        VariableValue::One(Atom::Bool(flag)) => Some(i64::from(*flag)),
        _ => None,
    };
    page.map_or(1, |page| page.max(1) as usize)
}

/// A table's links: the
/// chart's `link:` (else the host's automatic one) expanded per row, and each non-swatch column's own `link:` per cell, a column's `link:` naming
/// no template when it is empty. Each target is resolved in the host's link context and its scheme checked.
fn bind_links(chart: Option<&TableChart>, public_id: &str, drawn: &[Drawn<'_>], (rows, roles): (&[serde_json::Map<String, Value>], &[RowRole]), first: &serde_json::Map<String, Value>, board: &Board, run: &RunResult) -> Result<Option<TableLinks>, Diagnostic> {
    let href = |template: &str, row: &serde_json::Map<String, Value>| -> Result<Option<Href>, Diagnostic> {
        expand_link(template, row, first)?.map(|expanded| links::resolve(&expanded, run)).transpose()
    };
    let rows_link = chart_row_link(chart, public_id, board, run)?;
    let row_links = rows_link
        .map(|(template, open)| {
            // `row_link_label_col`: the first drawn column that is no swatch, else the first.
            let label_column = drawn.iter().find(|column| !column.swatch).or(drawn.first()).map(|column| column.name);
            rows.iter()
                .zip(roles)
                // `paint_data_rows`: a summary or total row draws no row band, so its link is never resolved.
                .map(|(row, role)| {
                    if role.is_summary() {
                        return Ok(None);
                    }
                    Ok(href(template, row)?.map(|href| {
                        let label = label_column.and_then(|name| row.get(name)).map(py_str).filter(|text| !text.is_empty()).unwrap_or_else(|| href.as_str().to_string());
                        RowLink { link: CellLink { href, open }, label }
                    }))
                })
                .collect::<Result<Vec<_>, Diagnostic>>()
        })
        .transpose()?;
    let mut cells = Vec::with_capacity(drawn.len());
    for column in drawn {
        let links = match column.own_link.map(|own| own.resolve(board)).transpose()?.filter(|_| !column.swatch) {
            Some((template, open)) => rows.iter().map(|row| Ok(href(template, row)?.map(|href| CellLink { href, open }))).collect::<Result<Vec<_>, Diagnostic>>()?,
            // layout.rs:`paint_data_rows`: the implied `?column=value` filter link, a page link, on each non-null cell.
            _ if column.filter && !column.swatch => rows
                .iter()
                .map(|row| {
                    let value = row.get(column.name).filter(|value| !value.is_null());
                    Ok(value.map(|value| format!("?{}={}", links::quote_plus(column.name), links::quote_plus(&py_str(value)))).map(|href| Href::new(&href)).transpose()?.map(|href| CellLink { href, open: LinkOpen::Page }))
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?,
            _ => match &column.implied {
                Some(template) => rows
                    .iter()
                    .map(|row| Ok(href(template, row)?.map(|href| CellLink { href, open: LinkOpen::Page })))
                    .collect::<Result<Vec<_>, Diagnostic>>()?,
                None => vec![None; rows.len()],
            },
        };
        cells.push(links);
    }
    let authored = rows_link.is_some() || drawn.iter().any(|column| !column.swatch && (column.own_link.is_some() || column.filter || column.implied.is_some()));
    Ok(authored.then_some(TableLinks { rows: row_links, cells }))
}

/// An authored empty `link:` is no link (`de_nonempty_string` on the chart's, `if link_raw:` on a column's).
fn is_blank(spec: &LinkSpec) -> bool {
    match spec {
        LinkSpec::Url(url) => url.as_str().is_empty(),
        LinkSpec::Block(block) => block.url.as_deref() == Some(""),
    }
}

/// `resolve_cell_link`: a `link:` that names a query column verbatim is
/// that row's value, none when it is null or empty. Otherwise each `{{ column }}` or `{{ column | urlencode }}`
/// is replaced by the row's value (`urlencode` is `quote_plus`), a template-free string is the href as written, a
/// null placeholder drops the whole row's link, and an empty result is no link. A `{{ }}` that holds no
/// `\w+` or `\w+ | \w+` stays literal text; another filter is `ERR-TABLE-LINK-FILTER-UNKNOWN`, and only for a
/// non-null value the cell before the filter.
fn expand_link(template: &str, row: &serde_json::Map<String, Value>, columns: &serde_json::Map<String, Value>) -> Result<Option<String>, Diagnostic> {
    if columns.contains_key(template) {
        return Ok(row.get(template).filter(|value| !value.is_null()).map(py_str).filter(|text| !text.is_empty()));
    }
    let (mut out, mut has_template, mut has_none, mut at) = (String::new(), false, false, 0);
    while at < template.len() {
        if let Some((inner_len, column, filter)) = template[at..].strip_prefix("{{").and_then(|rest| Some((rest.find("}}")?, rest))).and_then(|(close, rest)| placeholder(&rest[..close]).map(|(column, filter)| (close, column, filter))) {
            has_template = true;
            match links::row_cell(row, column)? {
                None | Some(Value::Null) => has_none = true,
                Some(value) => match filter {
                    None => out.push_str(&py_str(value)),
                    Some("urlencode") => out.push_str(&links::quote_plus(&py_str(value))),
                    Some(other) => return Err(diag::err_table_link_filter_unknown(other)),
                },
            }
            at += 2 + inner_len + 2;
            continue;
        }
        let ch = template[at..].chars().next().expect("at < template.len()");
        out.push(ch);
        at += ch.len_utf8();
    }
    Ok(match (has_template, has_none) {
        (false, _) => Some(template.to_string()),
        (true, true) => None,
        (true, false) => Some(out).filter(|text| !text.is_empty()),
    })
}

/// `parse_template_inner`: the `(column, filter)` of `\s*(\w+)(?:\s*\|\s*(\w+))?\s*`, `\w` being Python's
/// `re` word class (`is_py_word`); none when the span does not match whole.
fn placeholder(inner: &str) -> Option<(&str, Option<&str>)> {
    let word = |text: &str| !text.is_empty() && text.chars().all(d3rs::py_str::is_py_word);
    let trimmed = inner.trim_matches(d3rs::py_str::is_py_space);
    match trimmed.split_once('|') {
        Some((column, filter)) => {
            let (column, filter) = (column.trim_matches(d3rs::py_str::is_py_space), filter.trim_matches(d3rs::py_str::is_py_space));
            (word(column) && word(filter)).then_some((column, Some(filter)))
        }
        None => word(trimmed).then_some((trimmed, None)),
    }
}

/// The swatch cell's `sanitize_color`: a color `sanitized_color` accepts, a hex one as written, else `None`, which
/// raises `ERR-TABLE-SWATCH-NOT-COLOR`. The hex pattern's `$` (`colors.py`) also matches before one final
/// `\n`, which stays in the returned color; a keyword takes no newline.
pub fn swatch_color(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    sanitized_color(text).or_else(|| text.strip_suffix('\n').filter(|body| body.starts_with('#') && sanitized_color(body).is_some()).map(|_| text.to_string()))
}

/// A cell as drawn: a null
/// or empty value is the null dash, a boolean prints `True` or `False` (`str(value)`), and a plain
/// string prints as is. The engine paints a date-shaped string in the numeral face and a temporal
/// one through a date format. A date-shaped string no date format reads (`format_date_col`: US, short, quarter,
/// year-month, year) prints as written, under a number format too (the caller paints it in the numeral face); an ISO date or
/// timestamp prints through the column's time format.
pub(crate) fn table_cell(cell: Option<&Value>, kind: &ColumnType) -> Result<TableCell, Diagnostic> {
    match (cell, kind) {
        (None | Some(Value::Null), _) => Ok(TableCell::Null),
        (Some(Value::Bool(flag)), ColumnType::Boolean) => Ok(TableCell::Text(if *flag { "True" } else { "False" }.to_string())),
        (Some(Value::String(text)), ColumnType::String) if text.trim().is_empty() => Ok(TableCell::Null),
        // A string column's text prints as stored, however date-shaped.
        (Some(Value::String(text)), ColumnType::String) => Ok(TableCell::Text(text.clone())),
        (Some(other), kind) => Err(diag::err_internal(format!("a {kind} column holds the cell {other}"))),
    }
}

/// `column_type::format_fits`: whether `format` writes the kind of value a column of `column_type` holds. A format of another kind
/// says nothing about a typed column, so it does not apply; an untyped column takes any.
fn format_fits(column_type: Option<TableColumnType>, format: &AuthoredFormat, formats: Formats<'_>) -> bool {
    let Some(column_type) = column_type else {
        return true;
    };
    let name = format.spec.as_deref().unwrap_or_default();
    table_column_type::spec_kind(&formats.alias_spec(name).unwrap_or_else(|| name.to_string())) == table_column_type::format_kind(column_type)
}

/// A column aligns right when the author says so, or says nothing and every
/// non-blank cell is date-shaped (`verdict`); it is then a date lane if some cell is date text (`has_date_like`) or a format
/// makes a cell a lane cell (`has_lane_cell`).
fn date_lane(align: Option<CellAlign>, verdict: bool, has_date_like: bool, has_lane_cell: bool) -> bool {
    table_numeral::is_date_lane(false, has_date_like, align.map_or(verdict, |align| align == CellAlign::Right), has_lane_cell)
}

/// `wants_tabular_font` over a column's cells: those that paint in the numeral face (`table_numeral`) become `Tabular` and
/// `TabularNull`; a date keeps its lane, a boolean its body face.
fn in_numeral_face(cells: Vec<TableCell>, rows: &[serde_json::Map<String, Value>], name: &str, kind: &ColumnType, formatted: bool) -> Vec<TableCell> {
    cells
        .into_iter()
        .zip(rows)
        .map(|(cell, row)| match cell {
            TableCell::Text(text) if table_numeral::wants_tabular_font(formatted, kind, row.get(name)) => TableCell::Tabular(text),
            TableCell::Null if table_numeral::wants_tabular_font(formatted, kind, row.get(name)) => TableCell::TabularNull,
            other => other,
        })
        .collect()
}

/// A `date` or `datetime` cell as `format_table_cell_value` prints it (`format_temporal_cell`): the wire's ISO text
/// through the column's time format, a null the null dash. A date paints in its column's date lane, a timestamp as text.
fn temporal_cell(context: &Context, name: &str, cell: Option<&Value>, kind: &ColumnType, tiers: Tiers<'_>, formats: Formats<'_>) -> Result<TableCell, Diagnostic> {
    let text = match cell {
        None | Some(Value::Null) => return Ok(TableCell::Null),
        // A blank cell is the null dash, as in every other lane.
        Some(Value::String(text)) if text.trim().is_empty() => return Ok(TableCell::Null),
        // Any other date spelling a `type: date` cast keeps (`03/15/2024`, `Mar 15`, `2024-03`, `Q1 2024`) prints as written, whatever the format
        // (`format_date_col`).
        Some(Value::String(text)) if matches!(crate::table_dates::parse_temporal(text.trim(), kind), Ok(None)) => text.clone(),
        Some(Value::String(text)) => crate::display_text::temporal_text(context, text, kind, tiers, formats)?,
        Some(other) => return Err(Diagnostic::refused(format!("table: date column '{name}' holds {other}"))),
    };
    Ok(if matches!(kind, ColumnType::Date) { TableCell::Date(text) } else { TableCell::Text(text) })
}

/// A column's `width` or `max_width` through `ColumnWidth::parse`, whose error is the engine's.
fn column_width(width: &PixelWidth) -> Result<Option<ColumnWidth>, Diagnostic> {
    let text = match width {
        PixelWidth::Pixels(px) => return Ok(Some(ColumnWidth::Pixels(f64::from(*px)))),
        PixelWidth::Css(text) => text,
    };
    ColumnWidth::parse(text).map_err(Diagnostic::refused)
}

/// A column's boxed keys once `style.column_defaults` has filled what it leaves unset.
struct ColumnBox<'a> {
    width: Option<&'a PixelWidth>,
    max_width: Option<&'a PixelWidth>,
    align: Option<CellAlign>,
    background: Option<&'a ColorOrColumn>,
    font: Option<&'a ColumnFontStyle>,
}

/// `fill_table_column_defaults` for the keys the engine draws: a column's
/// own value beats `style.column_defaults`, which fills a key only when the column leaves it unset, a `font`
/// as one whole object. `width` and `max_width` are one sizing slot: a column that claims either is never
/// filled the other from the defaults.
fn column_box<'a>(config: Option<&'a TableColumnConfig>, defaults: &'a TableColumnDefaultsConfig) -> ColumnBox<'a> {
    let sizing_claimed = config.is_some_and(|c| c.width.is_some() || c.max_width.is_some());
    ColumnBox {
        width: config.and_then(|c| c.width.as_ref()).or(defaults.width.as_ref().filter(|_| !sizing_claimed)),
        max_width: config.and_then(|c| c.max_width.as_ref()),
        align: config.and_then(|c| c.align).or(defaults.align),
        background: config.and_then(|c| c.background.as_ref()).or(defaults.background.as_ref()),
        font: config.and_then(|c| c.font.as_ref()).or(defaults.font.as_ref()),
    }
}

/// `sanitize_color` (`core/colors.py`) for a color that is present: a 3- or 6-digit hex color stands as written,
/// a CSS color name is its hex, `transparent` and `none` in any case are `transparent`, anything else is not a color.
pub fn sanitized_color(color: &str) -> Option<String> {
    let hex = color.strip_prefix('#').is_some_and(|digits| matches!(digits.len(), 3 | 6) && digits.bytes().all(|b| b.is_ascii_hexdigit()));
    if hex {
        Some(color.to_string())
    } else if color.eq_ignore_ascii_case("transparent") || color.eq_ignore_ascii_case("none") {
        Some("transparent".to_string())
    } else {
        ::color::css_named_color_to_hex(color).map(str::to_string)
    }
}

/// `colors.sanitize_color` over an authored color: empty is unset, a color `sanitized_color` accepts stands, anything
/// else is `ERR-CSS-COLOR-INVALID-AT-RENDER`.
pub fn sanitize_color(color: Option<&str>) -> Result<Option<String>, Diagnostic> {
    let Some(color) = color.filter(|color| !color.is_empty()) else { return Ok(None) };
    sanitized_color(color).map(Some).ok_or_else(|| diag::err_css_color_invalid_at_render(color, "expected a hex color, a CSS color name, transparent or none"))
}

/// `column_font_lanes` / `resolve_cell_style` for a static color: `sanitized_color`, so an
/// empty color or one that is no hex color, `transparent` or `none` paints nothing. A color that names a query column is read
/// per row instead (`StyleInputs`).
fn cell_color(color: &str) -> Option<String> {
    sanitized_color(color)
}

/// The body's and the header's stacks the chart's own `style:` pins: the authored body family, and the header's (its own, else the
/// board's, which the body family's override would otherwise drag along).
fn own_families(own: &model_core::Patch<TableChartStyle>, board: &TableChartStyle) -> (Option<String>, Option<String>) {
    let body = own
        .font
        .family
        .as_ref()
        .map(|family| family.as_str().to_string());
    let header = match (&own.header.font.family, &body) {
        (Some(family), _) => Some(family.as_str().to_string()),
        (None, Some(_)) => Some(board.header.font.family.as_str().to_string()),
        (None, None) => None,
    };
    (body, header)
}

/// `expand_named_fonts`: a column's `font`, the defaults' and every column rule's that extends a named font must name a
/// registered one, matched or not, as compile raises it (`rule_font`'s `ERR-FONT-UNKNOWN`, naming the font's path).
fn check_named_fonts(id: &ChartId, authored: &IndexMap<String, TableColumnConfig>, defaults: &TableColumnDefaultsConfig, row_rules: &table_conditional::RowRules, fonts: &IndexMap<String, board_model::style::font::NamedFont>) -> Result<(), Diagnostic> {
    // In the order `TableChartStyle` declares its fields, which the expansion walks: `row`, `column_defaults`, `columns`.
    let at = |path: String, extends: Option<&String>| crate::conditional::named_font(extends, fonts, &format!("charts.{id}.style.{path}")).map(|_| ());
    for (tested, rules) in row_rules {
        for (index, rule) in rules.iter().enumerate() {
            at(format!("row.conditional.{tested}[{index}].font"), rule.font.as_ref().and_then(|font| font.extends.as_ref()))?;
            for (target, patch) in &rule.columns {
                at(format!("row.conditional.{tested}[{index}].columns.{target}.font"), patch.font.as_ref().and_then(|font| font.extends.as_ref()))?;
            }
        }
    }
    at("column_defaults.font".to_string(), defaults.font.as_ref().and_then(|font| font.extends.as_ref()))?;
    for (name, config) in authored {
        at(format!("columns.{name}.font"), config.font.as_ref().and_then(|font| font.extends.as_ref()))?;
        for (index, rule) in config.conditional.iter().enumerate() {
            at(format!("columns.{name}.conditional[{index}].font"), rule.font.as_ref().and_then(|font| font.extends.as_ref()))?;
        }
    }
    Ok(())
}

/// A column font's color as `expand_named_fonts` leaves it: its own, else the color of the named font it extends.
fn font_ink(font: &ColumnFontStyle, fonts: &IndexMap<String, board_model::style::font::NamedFont>) -> Result<Option<String>, Diagnostic> {
    let named = crate::conditional::named_font(font.extends.as_ref(), fonts, "a table column font")?;
    Ok(font.color.as_ref().map(|color| color.as_str().to_string()).or_else(|| named.and_then(|named| named.color.as_ref()).map(|color| color.as_str().to_string())).filter(|ink| !ink.is_empty()))
}

/// `effective_table_ink`: the column defaults' font color, else the table's own, which a named scale palette must hold.
fn table_ink(style: &TableChartStyle, fonts: &IndexMap<String, board_model::style::font::NamedFont>) -> Result<String, Diagnostic> {
    let defaults = style.column_defaults.font.as_ref().map(|font| font_ink(font, fonts)).transpose()?.flatten();
    Ok(sanitize_color(defaults.as_deref())?.unwrap_or_else(|| style.font.color.as_str().to_string()))
}

/// table/bind.rs:`resolve_style_input`: a style spec that names a field of `row` reads that row's value (a null or empty one is
/// none), and any other spec is itself.
pub(crate) fn style_value(spec: &str, row: &serde_json::Map<String, Value>) -> Option<String> {
    match row.get(spec) {
        None => Some(spec.to_string()),
        Some(Value::Null) => None,
        Some(value) => Some(py_str(value)).filter(|text| !text.is_empty()),
    }
}

/// `color` must parse as exactly one CSS color (`color::parse_css_color`), else
/// `ERR-CSS-COLOR-INVALID-AT-RENDER`.
fn css_color(color: &str) -> Result<(), Diagnostic> {
    match color::parse_css_color(color) {
        Ok(_) => Ok(()),
        // The parser's message quotes the value with Rust's `{:?}`; Python's quotes it with `repr`.
        Err(reason) => Err(diag::err_css_color_invalid_at_render(color, reason.replacen(&format!("{color:?}"), &pyrepr::py_str_repr(color), 1))),
    }
}

/// A column style's `background`, `font` color and `font` weight specs: a name, a column or nothing.
fn style_specs<'a>(background: Option<&'a ColorOrColumn>, font: Option<&'a ColumnFontStyle>) -> [Option<&'a str>; 3] {
    let weight = font.and_then(|font| match &font.weight {
        Some(FontWeightValue::Name(name)) => Some(name.as_str()),
        _ => None,
    });
    [background.map(ColorOrColumn::as_str), font.and_then(|font| font.color.as_ref()).map(ColorOrColumn::as_str), weight]
}

/// The query columns a `background`, `font.color` or
/// `font.weight` names in any authored entry or the defaults, whether or not any drawn column inherits it.
fn style_input_columns<'a>(authored: impl Iterator<Item = &'a TableColumnConfig>, defaults: &'a TableColumnDefaultsConfig, first: Option<&serde_json::Map<String, Value>>) -> std::collections::BTreeSet<&'a str> {
    let Some(first) = first else { return std::collections::BTreeSet::new() };
    authored
        .map(|c| (c.background.as_ref(), c.font.as_ref()))
        .chain([(defaults.background.as_ref(), defaults.font.as_ref())])
        .flat_map(|(background, font)| style_specs(background, font))
        .flatten()
        .filter(|spec| first.contains_key(*spec))
        .collect()
}

/// The query columns one drawn column's own `background`, `font` color and `font` weight read per row.
#[derive(Default)]
struct StyleInputs<'a> {
    background: Option<&'a str>,
    ink: Option<&'a str>,
    weight: Option<&'a str>,
}

impl<'a> StyleInputs<'a> {
    fn of(boxed: &ColumnBox<'a>, inputs: &std::collections::BTreeSet<&str>) -> Self {
        let [background, ink, weight] = style_specs(boxed.background, boxed.font).map(|spec| spec.filter(|spec| inputs.contains(spec)));
        StyleInputs { background, ink, weight }
    }

    /// `resolve_table_style_value` over `row`: each key that names a column takes the row's value, a null or empty
    /// one paints nothing, and so does one that is no color or no CSS weight (the engine drops it unpainted).
    fn paint(&self, base: &CellPaint, row: &serde_json::Map<String, Value>) -> Result<CellPaint, Diagnostic> {
        let value = |column: &str| style_value(column, row);
        let mut paint = base.clone();
        if let Some(column) = self.background {
            paint.background = value(column).and_then(|text| cell_color(&text));
        }
        if let Some(column) = self.ink {
            paint.ink_authored = true;
            paint.ink = value(column).and_then(|text| cell_color(&text));
        }
        if let Some(column) = self.weight {
            paint.weight = value(column).filter(|text| VALID_FONT_WEIGHTS.contains(&text.as_str()));
        }
        Ok(paint)
    }
}

/// The color, weight, style and decoration a column's `font` paints (`column_font_lanes`), the keys the engine's cell reads, over those
/// of the named font it extends (`rule_font`): its family, size, case and line height paint nothing. A color that is no color and a
/// weight outside `VALID_FONT_WEIGHTS` paint nothing too.
fn font_paint(font: &ColumnFontStyle, read: &StyleInputs<'_>, fonts: &IndexMap<String, board_model::style::font::NamedFont>) -> Result<CellPaint, Diagnostic> {
    // Destructured whole, so a key added to `ColumnFontStyle` must be decided here.
    let ColumnFontStyle { extends, family: _, features: _, color, size: _, weight, style, decoration, case: _, line_height: _ } = font;
    let (named_ink, named_weight) = crate::conditional::rule_font(extends.as_ref(), None, None, fonts, "a table column font")?;
    let named = crate::conditional::named_font(extends.as_ref(), fonts, "a table column font")?;
    let slant = style.or(named.and_then(|named| named.style)).map(|slant| slant.as_str().to_string());
    let decoration = decoration.or(named.and_then(|named| named.decoration)).map(|decoration| decoration.as_str().to_string());
    let ink = match color {
        Some(color) => cell_color(color.as_str()).filter(|_| read.ink.is_none()),
        None => named_ink.and_then(|ink| cell_color(ink.as_str())),
    };
    let weight = match weight.as_ref().or(named_weight.as_ref()) {
        None => None,
        _ if read.weight.is_some() => None,
        Some(weight) => Some(css_weight(weight)).filter(|css| VALID_FONT_WEIGHTS.contains(&css.as_str())),
    };
    Ok(CellPaint { ink, weight, slant, decoration, ..CellPaint::default() })
}

/// board.py's `VALID_FONT_WEIGHTS`: the CSS weights a table cell, a KPI slot and a rule-painted
/// pie label paint.
pub const VALID_FONT_WEIGHTS: &[&str] = &["normal", "bold", "100", "200", "300", "400", "500", "600", "700", "800", "900"];

/// `font_weight_as_css`: a weight as CSS text, a name as written and a number as its shortest form.
pub fn css_weight(weight: &FontWeightValue) -> String {
    match weight {
        FontWeightValue::Name(name) => name.clone(),
        FontWeightValue::Number(n) => format!("{n}"),
    }
}

/// `coerce_numeric_cell` (`core/utils.py`) as a JSON number: the cells the engine's bake reads of a text column.
/// A number keeps its own form (whole numbers infer `integer`), a numeric string reads as a float.
fn coerced_number(cell: Option<&Value>) -> Option<serde_json::Number> {
    match cell {
        Some(Value::Number(n)) => Some(n.clone()),
        other => crate::rows::coerce_numeric_cell(other).and_then(serde_json::Number::from_f64),
    }
}

fn number_of(cell: Option<&Value>) -> Result<Option<&serde_json::Number>, Diagnostic> {
    match cell {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => Ok(Some(n)),
        Some(other) => Err(diag::err_internal(format!("a numeric column holds the cell {other}"))),
    }
}

/// What a numeric input is for: `Painted` cells print, a vote only joins the bake (the scale-stops bake reads a hidden
/// or text column through `coerce_numeric_cell` but prints none of its cells as numbers), and a text vote differs
/// from the other only in `prints_si`, which is read from the column's non-string cells.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Painted,
    Vote,
    TextVote,
}

/// One numeric column's cells, its name (its type default reads it: a `year` column) and the tiers that name
/// its format; `at` is the path a refusal of its format names.
pub struct NumberInput<'a> {
    pub cells: &'a [Option<&'a serde_json::Number>],
    pub name: &'a str,
    pub tiers: Tiers<'a>,
    pub at: &'a str,
    pub role: Role,
    /// The column prints its symbols on every row: a pivot's leaf, whose cross-tab has no top row to carry a unit down, or a
    /// column a one-ink theme shades in tints, whose fills leave no row to carry it.
    pub every_row: bool,
    /// The decimal places the column records (`rows::recorded_places`), which a house number keeps.
    pub written: u32,
}

/// What a column bakes before its cells are formatted.
struct Baked {
    format: ResolvedFormat,
    scale: Option<ColumnScale>,
    /// The vote declined to compact the column: its format is the exact digits `,.6~f`.
    exact: bool,
    pad_precision: Option<usize>,
    /// A house column's shared tier and places when it has strays (`d3rs::numeral_scale::has_strays`): a stray cell
    /// prints as the bound of the column's smallest step (`stray_step`).
    strays: Option<(i32, u32)>,
}

/// A table's numeric columns (`summary` marks the rows that are summary or total rows; `allow_shared_scale` false is a chart-attached table's: each value prints at its
/// own magnitude, no column vote): each value through its column's format into the lanes it paints in, a null as the
/// null dash. The one place a table number is formatted, with `tiers` naming each column's format.
///
/// A warehouse types a column from its schema, so a numeric column can hold no value; the engine draws
/// it as dashes under a format it resolved from no values, which is not modeled.
///
/// An SI spec prints each value at its own magnitude, the word in the suffix lane; a money name takes its
/// sub-unit sibling per value (`format_magnitudes`), never the slot-wide vote. A trimmed column is padded
/// to its deepest cell. The numeric columns are baked together (a text column of
/// numeric strings that would mix units is refused, `refuse_numeric_text`): an SI column whose values vote one magnitude prints them all in it, a column with no spec of its
/// own whose cells would mix units prints exact digits, and a sibling that prints a unit forces the others
/// onto one scale and one precision.
///
/// A table column paints its prefix in a lane of its own and keeps the sign with the digits, so a format
/// with `sign_placement` is `ERR-FORMAT-SIGN-PLACEMENT-TABLE-UNSUPPORTED` at its `at`.
pub fn number_columns(inputs: &[NumberInput<'_>], formats: Formats<'_>, symbols: SymbolMode, summary: &[bool], allow_shared_scale: bool) -> Result<Vec<Vec<TableCell>>, Diagnostic> {
    let mut resolved = Vec::with_capacity(inputs.len());
    let mut tiers = Vec::with_capacity(inputs.len());
    for input in inputs {
        // Each column's type default is inferred for every caller, a chart-attached table's included.
        let input_tiers = Tiers { inferred: inferred_number_format(input.name, input.cells), ..input.tiers };
        let values = input.cells.iter().flatten().map(|n| as_double(n)).collect::<Result<Vec<_>, _>>()?;
        if values.is_empty() {
            return Err(diag::err_internal(format!(
                "the number column {} holds no number",
                input.name)));
        }
        // No values to vote over: a money name's sub-unit sibling is picked per value.
        let format = column_format(Kind::Number, input_tiers, formats, None, None, &[])?.recorded(input.written);
        if format.sign_placement.is_some() {
            return Err(diag::err_format_sign_placement_table_unsupported(input.at));
        }
        refuse_dollar_percent(&format.spec)?;
        let has_format = input_tiers.inferred.is_some() || input_tiers.own.is_some() || input_tiers.column.is_some() || input_tiers.board.is_some();
        resolved.push((values, format, has_format));
        tiers.push(input_tiers);
    }
    let locale = formats.locale;
    let sub_unit_specs = board_sub_unit_specs(formats)?;
    let texts: Vec<bool> = inputs.iter().map(|input| input.role == Role::TextVote).collect();
    let baked = bake_columns(&tiers, &resolved, &texts, formats, allow_shared_scale)?;
    inputs
        .iter()
        .zip(baked)
        .zip(&resolved)
        .map(|((input, baked), (values, _, has_format))| {
            // A vote prints nothing: its cells never reach the painter, so a value it would refuse is no error.
            if input.role != Role::Painted {
                return Ok(Vec::new());
            }
            // `column_symbol_mode`: the format's own `repeat` over the table's.
            let symbols = match baked.format.repeat {
                None if input.every_row => SymbolMode::All,
                None => symbols,
                Some(Repeat::Anchor) => SymbolMode::Anchors,
                Some(Repeat::Every) => SymbolMode::All,
            };
            // `symbol_mode: anchors` paints a currency prefix and a unit suffix on the first value row that is no summary or
            // total row (`format_magnitudes`' `symbol_anchor_row`), and on every summary or total row.
            let anchor_row = input.cells.iter().zip(summary).position(|(cell, &summary)| cell.is_some() && !summary);
            input
                .cells
                .iter()
                .enumerate()
                .map(|(row, cell)| {
                    // `null_body_font`: a null paints in the numeral lane only when the column has a format, its inferred or default-baked exact digits included.
                    let Some(number) = cell else { return Ok(if *has_format || baked.exact { TableCell::TabularNull } else { TableCell::Null }) };
                    let value = as_double(number)?;
                    // The engine passes a printed sign through the digits, not into the prefix lane; `cell` quotes a percent-range refusal as the cell's own number, `25` and not `25.0`.
                    let step = baked.strays.and_then(|(exponent, places)| d3rs::numeral_scale::stray_step(value, exponent, places));
                    let printed = step.unwrap_or(value);
                    let paint = |anchored: bool| -> Result<_, Diagnostic> {
                        let lanes_at = |v: f64| format_kpi_parts(formats.locale, v, &baked.format.at_value(v)?.parts(), &PartsOptions { keep_affix_gaps: true, anchored, shared_scale: baked.scale.as_ref().map(ColumnScale::scaled), sub_unit_specs: Some(&sub_unit_specs), cell: Some(number), ..PartsOptions::default() });
                        let mut lanes = lanes_at(printed)?;
                        lanes.number = match step {
                            Some(_) => d3rs::numeral_scale::bound(value, &lanes.number),
                            // A lone value is its whole set, mostly fractions when it is one: it prints as its format does.
                            None if values.len() > 1 => d3rs::numeral_scale::bounded(value, |v| lanes_at(v).map(|lanes| lanes.number))?,
                            None => lanes.number,
                        };
                        Ok(lanes)
                    };
                    let lanes = paint(symbols == SymbolMode::Anchors)?;
                    // table/bind.rs:`bind_numbers`' `measured`: width reads the cell unanchored, in the locale's own currency
                    // placement; a shared scale reads its lanes, any other cell as `format_value` wraps it.
                    let measured = if symbols == SymbolMode::Anchors { paint(false)? } else { lanes.clone() };
                    let (measured_prefix, measured_suffix) = if baked.scale.is_some() { (measured.prefix, measured.suffix) } else { (measured.measured_prefix, measured.measured_suffix) };
                    let lane = |text: &str| Some(text.to_string()).filter(|text| !text.is_empty());
                    let magnitude_suffix = locale.magnitude_suffixes().any(|word| word == lanes.suffix.trim());
                    let pad = match baked.pad_precision {
                        Some(precision) => decimal_pad(precision, d3rs::numeral_pad::fractional_digit_count(&lanes.number, &locale.locale.decimal))?,
                        None => DecimalPad::default(),
                    };
                    // table/bind.rs:`bind_numbers`' `painted`: the affixes a row paints, as an anchor row or not.
                    let painted = |anchor: bool| if anchor { (lane(&lanes.prefix), lane(&lanes.suffix)) } else { (None, non_anchor_suffix(&lanes.suffix, &baked.format.suffix, locale)) };
                    let (prefix, suffix) = painted(symbols == SymbolMode::All || anchor_row == Some(row) || summary[row]);
                    // `by_anchor`: the cell as a row that is no anchor paints it, and as an anchor.
                    let by_anchor = (symbols == SymbolMode::Anchors).then(|| Box::new([painted(false), painted(true)]));
                    Ok(TableCell::Number(NumberCell {
                        prefix,
                        number: lanes.number,
                        suffix,
                        measured_prefix,
                        measured_suffix,
                        pad,
                        value: if number.is_f64() { format!("{value:?}") } else { number.to_string() },
                        magnitude_suffix,
                        by_anchor,
                        fit_affixes: baked.scale.is_some().then(|| (lanes.prefix.clone(), lanes.suffix.clone())),
                    }))
                })
                .collect()
        })
        .collect()
}
/// What the page runtime sorts column `name` by: each cell's raw value (table/layout.rs:`sort_key`) and, in a column
/// of ISO dates or timestamps (table/bind.rs:`ColMeta.is_day`, no number column is one), each cell's day (`iso_day`).
fn sort_facts(context: &Context, rows: &[serde_json::Map<String, Value>], name: &str, kind: &ColumnType) -> SortFacts {
    // A column sorts as numbers when some cell is a JSON number
    // reads no text), whatever its declared type.
    let is_number = rows.iter().any(|row| row.get(name).and_then(Value::as_f64).is_some());
    fn raw<'a>(row: &'a serde_json::Map<String, Value>, name: &str) -> Option<&'a Value> {
        row.get(name).filter(|value| !value.is_null())
    }
    let mut filled = rows.iter().filter_map(|row| raw(row, name)).filter(|value| !matches!(value, Value::String(text) if text.trim().is_empty())).peekable();
    let is_day = !is_number && kind.is_temporal() && filled.peek().is_some() && filled.all(|value| iso_day(context, value).is_some());
    let kind = if is_number {
        SortKind::Number
    } else if is_day {
        SortKind::Date
    } else {
        SortKind::Text
    };
    let days: Vec<Option<String>> = if is_day { rows.iter().map(|row| raw(row, name).and_then(|value| iso_day(context, value))).collect() } else { Vec::new() };
    let keys = rows
        .iter()
        .enumerate()
        .map(|(at, row)| {
            let key = match raw(row, name)? {
                Value::Number(number) => number.to_string(),
                Value::String(text) => text.clone(),
                Value::Bool(flag) => flag.to_string(),
                _ => return None,
            };
            (!is_day || days[at].is_some()).then_some(key)
        })
        .collect();
    SortFacts { kind, keys, days }
}

/// table/bind.rs:`iso_day`: the wall day an ISO date or timestamp cell prints in, as `YYYY-MM-DD`; a year, a month or a
/// date followed by anything but a clock has none.
fn iso_day(context: &Context, value: &Value) -> Option<String> {
    let Value::String(text) = value else { return None };
    if text.len() < 10 {
        return None;
    }
    crate::time_axis::date_text_day(text)?;
    let (year, month, day) = crate::time_axis::parse_iso_date(&context.zone, text)?;
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

/// Every column baked once, then again with the unit its siblings
/// force and the precision they share.
fn bake_columns(tiers: &[Tiers<'_>], resolved: &[(Vec<f64>, ResolvedFormat, bool)], texts: &[bool], formats: Formats<'_>, allow_shared_scale: bool) -> Result<Vec<Baked>, Diagnostic> {
    let bake = |force_one_unit: bool, floors: &BTreeMap<i32, usize>| -> Result<Vec<Baked>, Diagnostic> {
        tiers.iter().zip(resolved).map(|(tiers, (values, format, has_format))| bake_column(*tiers, values, format, *has_format, formats, allow_shared_scale, force_one_unit, floors)).collect()
    };
    let mut baked = bake(false, &BTreeMap::new())?;
    if !allow_shared_scale {
        return Ok(baked);
    }
    let prints_exact: Vec<bool> = baked.iter().zip(resolved).map(|(column, (_, _, has_format))| column.exact || (*has_format && column.format.spec == UNCOMPACTED_COLUMN_SPEC)).collect();
    // A column with no format of its own prints SI when its default `number` does.
    let prints_si = |index: usize| -> Result<bool, Diagnostic> {
        let (values, format, has_format) = &resolved[index];
        if baked[index].scale.is_some() {
            return Ok(true);
        }
        // A text cell prints as written, so only a column's non-text cells are evidence of a printed unit.
        if *has_format || baked[index].exact || texts[index] {
            return Ok(false);
        }
        Ok(si_cell_texts(format, formats, values)?.is_some_and(|texts| d3rs::numeral_pad::prints_si_suffix(&texts, &formats.locale.locale.currency[1])))
    };
    let printing: Vec<bool> = (0..baked.len()).map(&prints_si).collect::<Result<_, _>>()?;
    let anchored: Vec<bool> = baked.iter().map(|column| column.scale.is_some()).collect();
    // A column printing its unit on every cell beside one printing it once reads as two notations.
    let mixed_anchoring = anchored.iter().any(|&a| a) && anchored.iter().zip(&printing).any(|(&a, &si)| !a && si);
    let force_one_unit = (prints_exact.iter().any(|&e| e) || mixed_anchoring) && printing.iter().any(|&si| si);
    if force_one_unit {
        baked = bake(true, &BTreeMap::new())?;
    }
    // Columns on one scale share the largest precision any of them needs; the digit spec trims.
    let precision = |scale: &ColumnScale| digit_precision(&scale.digit_spec);
    let mut floors: BTreeMap<i32, usize> = BTreeMap::new();
    for scale in baked.iter().filter_map(|column| column.scale.as_ref()) {
        let floor = floors.entry(scale.exponent).or_insert(0);
        *floor = (*floor).max(precision(scale)?);
    }
    for scale in baked.iter().filter_map(|column| column.scale.as_ref()) {
        if precision(scale)? != floors[&scale.exponent] {
            return bake(force_one_unit, &floors);
        }
    }
    Ok(baked)
}

/// The scale-stops bake, one column: its shared magnitude, the exact digits that replace a default
/// SI spec whose cells would mix units, and the precision its decimals are padded to.
#[allow(clippy::too_many_arguments)]
fn bake_column(tiers: Tiers<'_>, values: &[f64], format: &ResolvedFormat, has_format: bool, formats: Formats<'_>, allow_shared_scale: bool, force_one_unit: bool, floors: &BTreeMap<i32, usize>) -> Result<Baked, Diagnostic> {
    let locale = formats.locale;
    let si_parts = d3rs::format::parse_parts(&format.spec).ok().filter(|parts| parts.type_ == 's');
    let scale = match (&si_parts, allow_shared_scale) {
        (Some(parts), true) => d3rs::numeral_scale::shared_scale_for_column(values)
            .or_else(|| force_one_unit.then(|| d3rs::numeral_scale::forced_shared_scale(values)).flatten())
            .map(|raw| -> Result<ColumnScale, Diagnostic> {
                let floor = floors.get(&raw.exponent).copied().unwrap_or(0);
                let repeat = raw.mode == d3rs::numeral_scale::SuffixMode::Repeat;
                if format.is_house() {
                    let places = house_places(values, raw.exponent, parts.precision);
                    return Ok(ColumnScale { exponent: raw.exponent, digit_spec: d3rs::numeral_scale::digit_spec_str(parts.sign, places as usize), repeat, places: Some(places), written: format.written });
                }
                let places = d3rs::numeral_scale::set_places(values, raw.exponent, d3rs::numeral_scale::Ceiling::Figures(parts.precision), false).ok_or_else(|| diag::err_internal(format!("the column's shared scale 10^{} has no value in its tier", raw.exponent)))?;
                Ok(ColumnScale { exponent: raw.exponent, digit_spec: d3rs::numeral_scale::digit_spec_str(parts.sign, (places.decimals as usize).max(floor)), repeat, places: None, written: format.written })
            })
            .transpose()?,
        _ => None,
    };
    let mut format = format.clone();
    let mut exact = false;
    // The vote declined to compact a column whose spec is the engine's default or a house SI format: print every row as
    // exact digits rather than letting each pick its own tier. An author-written SI spec keeps its letters.
    if allow_shared_scale && scale.is_none() {
        if let Some(texts) = si_cell_texts(&format, formats, values)? {
            if !d3rs::numeral_pad::column_shares_one_printed_unit(&texts, &locale.locale.currency[1]) {
                let mut defaulted = column_format(Kind::Number, Tiers { inferred: None, ..tiers }, formats, Some(UNCOMPACTED_COLUMN_SPEC), None, &[])?;
                if format.is_house_si() && defaulted.is_house_si() {
                    let parts = d3rs::format::parse_parts(&format.spec).map_err(Diagnostic::refused)?;
                    let sign = if parts.sign == '-' { String::new() } else { parts.sign.to_string() };
                    // Money writes out whole units, and cents where a value under a hundred has them (`cents_spec`).
                    let spec = if parts.symbol { format!("{sign}$,.0f") } else { format!("{sign}{UNCOMPACTED_COLUMN_SPEC}") };
                    defaulted = ResolvedFormat { spec, ..format.clone() };
                }
                if d3rs::format::parse_parts(&defaulted.spec).is_ok_and(|parts| parts.type_ != 's') {
                    // Exact digits already print every place a value has: a recorded column fills each cell to its depth.
                    if format.written > 0 {
                        defaulted.spec = format!(",.{}f", format.written);
                    }
                    format = defaulted;
                    exact = true;
                }
            }
        }
    }
    // A column's shared magnitude reads as a column (analytic) unless the scale repeats it on every cell, each cell then
    // standing alone (narrative); with no shared scale only a house format spells a register, a literal spec keeps d3's letters.
    format.register = match &scale {
        Some(scale) if scale.repeat => Some(Notation::Narrative),
        Some(_) => Some(Notation::Analytic),
        None => format.is_house().then_some(Notation::Analytic),
    };
    if scale.is_none() {
        format = format.shared_percent(values)?;
    }
    let strays = match &scale {
        Some(scale) => scale.places.map(|places| (scale.exponent, places)),
        None if exact => Some((0, exact_places(values, d3rs::format::parse_parts(&format.spec).map_err(Diagnostic::refused)?.precision.unwrap_or(6) as u32))),
        None if format.is_house_si() => Some((0, house_places(values, 0, d3rs::format::parse_parts(&format.spec).map_err(Diagnostic::refused)?.precision))),
        None if format.places_shared.is_some() && format.spec.ends_with('%') => d3rs::format::parse_parts(&format.spec).map_err(Diagnostic::refused)?.precision.map(|places| (-2, places as u32)),
        None => None,
    }
    .filter(|(exponent, _)| d3rs::numeral_scale::has_strays(&values.iter().map(|value| value / 10_f64.powi(*exponent)).collect::<Vec<f64>>()));
    // The cells as they print: a stray as the step it is the bound of.
    let printed: Vec<f64> = values.iter().map(|&value| strays.and_then(|(exponent, places)| d3rs::numeral_scale::stray_step(value, exponent, places)).unwrap_or(value)).collect();
    let values = printed.as_slice();
    let decimal = &locale.locale.decimal;
    let (pad_spec, pad_values): (&str, Vec<f64>) = match &scale {
        Some(scale) => (&scale.digit_spec, values.iter().map(|value| value / 10_f64.powi(scale.exponent)).collect()),
        // A column with no format of its own pads only through the SI fallback below (`resolved_fmt` is "" without `has_format`), even where the board redefines `number`.
        None => (if has_format || exact { format.spec.as_str() } else { "" }, values.to_vec()),
    };
    // A shared percent prints each cell's places where its raw number carries them ([`ResolvedFormat::at_value`]), so its
    // cells' depths differ as a trimmed spec's do.
    let per_value = scale.is_none() && !pad_spec.is_empty() && format.places_shared.is_some() && format.spec.ends_with('%');
    let pad_precision = match d3rs::numeral_pad::pad_table_precision(pad_spec).or_else(|| per_value.then(|| digit_precision(pad_spec).ok()).flatten().filter(|&precision| precision > 0)) {
        Some(precision) => {
            let mut depths = std::collections::HashSet::new();
            for (&value, &raw) in pad_values.iter().zip(values) {
                // The depth gate uses the bare `d3_format` package, which reads en-US text whatever the board's locale.
                let spec = match &scale {
                    _ if per_value || (scale.is_none() && format.written > 0) => format.at_value(value)?.spec,
                    Some(scale) => scale.scaled().cell_spec(raw),
                    None => pad_spec.to_string(),
                };
                let text = d3rs::format::format(&d3rs::format::Locale::en_us(), &spec, value).map_err(Diagnostic::refused)?;
                let floored = scale.is_some() && value != 0.0 && !text.chars().any(|c| ('1'..='9').contains(&c));
                depths.insert(if floored {
                    // The bound prints the smallest step, as deep as the spec.
                    digit_precision(pad_spec)?
                } else {
                    d3rs::numeral_pad::fractional_digit_count(&text, ".")
                });
            }
            match depths.iter().max() {
                _ if depths.len() <= 1 => None,
                // The cells this bake formats itself are all as deep as the deepest observed.
                Some(&deepest) if scale.is_some() || exact => Some(precision.min(deepest)),
                _ => Some(precision),
            }
        }
        None => None,
    };
    let pad_precision = match (pad_precision, &scale) {
        (None, None) => match si_cell_texts(&format, formats, values)? {
            Some(texts) => d3rs::numeral_pad::unscaled_pad_precision(&texts, decimal, &locale.locale.currency[1]),
            None => None,
        },
        (pad, _) => pad,
    };
    Ok(Baked { format, scale, exact, pad_precision, strays })
}

/// The places a house column shares in `10^exponent` units at `figures` (`set_value_places`).
fn house_places(values: &[f64], exponent: i32, figures: Option<usize>) -> u32 {
    let scaled: Vec<f64> = values.iter().map(|value| value.abs() / 10_f64.powi(exponent)).collect();
    d3rs::numeral_scale::set_value_places(&scaled, figures.unwrap_or(6).max(1))
}

/// The places an exact-digits column shares: its deepest voter's own (`lossless_places` up to `places`), a stray left out.
fn exact_places(values: &[f64], places: u32) -> u32 {
    let deepest = |set: &[f64]| set.iter().map(|value| d3rs::numeral_scale::lossless_places(*value, places)).max().unwrap_or(0);
    deepest(&d3rs::numeral_scale::voters(values, 0, deepest))
}

/// `non_anchor_suffix`: a row that is
/// no anchor keeps no prefix, and a suffix only when it opens with a magnitude word once the authored
/// suffix is peeled off (it is never a magnitude: "EUR" starts with E).
fn non_anchor_suffix(suffix: &str, explicit_suffix: &str, locale: &NumberLocale) -> Option<String> {
    let computed = suffix.strip_suffix(explicit_suffix.trim_end_matches(d3rs::py_str::is_py_space)).unwrap_or(suffix);
    let magnitude = locale.magnitude_suffixes().any(|word| computed.starts_with(word));
    (magnitude && !suffix.is_empty()).then(|| suffix.to_string())
}

/// Each value as an SI spec prints it at its own magnitude, or `None` for a spec that
/// is not SI.
fn si_cell_texts(format: &ResolvedFormat, formats: Formats<'_>, values: &[f64]) -> Result<Option<Vec<(f64, String)>>, Diagnostic> {
    if d3rs::format::parse_parts(&format.spec).map_or(true, |parts| parts.type_ != 's') {
        return Ok(None);
    }
    values
        .iter()
        .map(|&value| {
            let spec = crate::formats::sub_unit_spec_for_value(format.raw.as_deref(), &format.spec, value, formats)?;
            Ok((value, crate::formats::locale::d3_format(formats.locale, &spec, value).map_err(Diagnostic::refused)?))
        })
        .collect::<Result<Vec<_>, Diagnostic>>()
        .map(Some)
}

/// The decimals of a baked digit spec, which always names them.
fn digit_precision(spec: &str) -> Result<usize, Diagnostic> {
    d3rs::format::parse_parts(spec).ok().and_then(|parts| parts.precision).ok_or_else(|| diag::err_internal(format!("the baked digit spec {spec} has no precision")))
}

/// `decimal_pad_for`: a whole number takes the `precision + 1`
/// slot of the pad table, a value with `frac` fractional digits `precision - frac`.
fn decimal_pad(precision: usize, frac: usize) -> Result<DecimalPad, Diagnostic> {
    let missing = if frac == 0 {
        precision + 1
    } else {
        precision.checked_sub(frac).ok_or_else(|| diag::err_internal(format!("a trimmed cell prints {frac} fractional digits past its pad table's precision {precision}")))?
    };
    Ok(DecimalPad { missing, dot_kept: missing < precision + 1 })
}

fn as_double(n: &serde_json::Number) -> Result<f64, Diagnostic> {
    n.as_f64().ok_or_else(|| diag::err_internal(format!("the number {n} is not a double")))
}

/// table/bind.rs:`bind_numbers`: the engine paints `$` as a lane of its own but measures the cell through d3 with the `$` still in
/// the spec, where it displaces a `%` or `p` suffix; one cell carries only one of the two strings, so it refuses the pair.
pub fn refuse_dollar_percent(spec: &str) -> Result<(), Diagnostic> {
    match d3rs::format::parse_parts(spec) {
        Ok(parts) if spec.contains('$') && matches!(parts.type_, '%' | 'p') => Err(Diagnostic::refused(format!("table: format {spec:?}: `$` with a `%` or `p` type is not supported"))),
        _ => Ok(()),
    }
}

/// Whether a text column's numeric strings (`coerce_numeric_cell` reads text) would print more than one unit under the default `number`.
fn numeric_text_mixes_units(rows: &[serde_json::Map<String, Value>], name: &str, formats: Formats<'_>) -> Result<bool, Diagnostic> {
    let values: Vec<f64> = rows.iter().filter_map(|row| crate::rows::coerce_numeric_cell(row.get(name))).collect();
    if values.is_empty() {
        return Ok(false);
    }
    let default = column_format(Kind::Number, Tiers::default(), formats, None, None, &[])?;
    Ok(si_cell_texts(&default, formats, &values)?.is_some_and(|texts| !d3rs::numeral_pad::column_shares_one_printed_unit(&texts, &formats.locale.locale.currency[1])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn swatch(text: &str) -> Option<String> {
        swatch_color(&json!(text))
    }

    #[test]
    fn a_css_color_name_sanitizes_to_its_hex_in_any_case() {
        assert_eq!(sanitized_color("white").as_deref(), Some("#ffffff"));
        assert_eq!(sanitized_color("WHITE").as_deref(), Some("#ffffff"));
        assert_eq!(sanitized_color("#abc").as_deref(), Some("#abc"));
        assert_eq!(sanitized_color("None").as_deref(), Some("transparent"));
        assert_eq!(sanitized_color("whit"), None);
    }

    fn row(value: Value) -> serde_json::Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    fn expanded(template: &str, data: Value) -> Result<Option<String>, Diagnostic> {
        let data = row(data);
        expand_link(template, &data, &data)
    }

    /// table/bind.rs:`is_numeric`: the cells decide, never the declared type, so a column with no number sorts as text.
    #[test]
    fn a_column_sorts_as_numbers_only_when_some_cell_is_a_number() {
    let context = &Context::default();
        let rows = [row(json!({"n": null, "m": 3})), row(json!({"n": null, "m": null}))];
        assert_eq!(sort_facts(context, &rows, "n", &ColumnType::String).kind, SortKind::Text);
        assert_eq!(sort_facts(context, &rows, "m", &ColumnType::String).kind, SortKind::Number);
    }

    #[test]
    fn a_link_naming_a_column_is_that_rows_value_and_none_when_null_or_empty() {
        assert_eq!(expanded("url", json!({"url": "https://a.io"})).unwrap().as_deref(), Some("https://a.io"));
        assert_eq!(expanded("url", json!({"url": null})).unwrap(), None);
        assert_eq!(expanded("url", json!({"url": ""})).unwrap(), None);
    }

    #[test]
    fn a_placeholder_takes_the_rows_value_and_urlencode_quotes_it() {
        let data = json!({"name": "A b&c", "n": 3});
        assert_eq!(expanded("/p/{{ name }}/{{n}}", data.clone()).unwrap().as_deref(), Some("/p/A b&c/3"));
        assert_eq!(expanded("/p?q={{ name | urlencode }}", data).unwrap().as_deref(), Some("/p?q=A+b%26c"));
    }

    #[test]
    fn a_null_placeholder_drops_the_whole_link_even_beside_an_unknown_filter() {
        let data = json!({"name": "A", "slug": null});
        assert_eq!(expanded("/p/{{ name }}/{{ slug }}", data.clone()).unwrap(), None);
        assert_eq!(expanded("/p/{{ slug | upper }}", data).unwrap(), None);
    }

    #[test]
    fn an_unknown_filter_on_a_value_is_the_recorded_error() {
        let error = expanded("/p/{{ name | upper }}", json!({"name": "A"})).unwrap_err();
        assert_eq!(error.code, codes::ERR_TABLE_LINK_FILTER_UNKNOWN.id);
        assert_eq!(error.params["filter_name"], "upper");
    }

    #[test]
    fn braces_that_hold_no_placeholder_stay_text_and_an_empty_expansion_is_no_link() {
        let data = json!({"a": ""});
        assert_eq!(expanded("/p/{{ a b }}", data.clone()).unwrap().as_deref(), Some("/p/{{ a b }}"));
        assert_eq!(expanded("/p", data.clone()).unwrap().as_deref(), Some("/p"));
        assert_eq!(expanded("{{ a }}", data).unwrap(), None);
    }

    #[test]
    fn a_placeholder_is_python_s_word_class_so_a_devanagari_name_stays_text() {
        // `\w` takes `isalnum()` characters, and the vowel signs of this word are not (they are marks).
        let data = json!({"हिंदी": "x"});
        assert_eq!(expanded("/p/{{ हिंदी }}", data).unwrap().as_deref(), Some("/p/{{ हिंदी }}"));
        assert_eq!(placeholder("a_1"), Some(("a_1", None)));
    }

    #[test]
    fn a_swatch_hex_keeps_its_one_trailing_newline() {
        assert_eq!(swatch("#3164a3\n").unwrap(), "#3164a3\n");
    }

    #[test]
    fn a_swatch_none_or_transparent_is_transparent_in_any_case() {
        for text in ["none", "NONE", "Transparent", "transparent"] {
            assert_eq!(swatch(text).unwrap(), "transparent", "{text}");
        }
    }

    #[test]
    fn a_swatch_hex_of_four_or_eight_digits_is_refused() {
        for text in ["#3164", "#3164a3ff", "#31", "3164a3"] {
            assert!(swatch(text).is_none(), "{text}");
        }
    }

    #[test]
    fn a_column_width_reads_as_the_recording_parses_it() {
        let css = |text: &str| column_width(&PixelWidth::Css(text.into()));
        assert_eq!(column_width(&PixelWidth::Pixels(90)).unwrap(), Some(ColumnWidth::Pixels(90.0)));
        for (text, width) in [(" 120 ", Some(ColumnWidth::Pixels(120.0))), ("40%", Some(ColumnWidth::Percent(40.0))), (" 12.5 %", Some(ColumnWidth::Percent(12.5))), ("120px", None), ("120 PX", None), ("", None), ("0", None), ("-5", None), ("0%", None), ("NaN", None)] {
            assert_eq!(css(text).unwrap(), width, "{text}");
        }
        for text in ["auto", "5em", "%"] {
            assert_eq!(ColumnWidth::parse(text), Err(format!("table: invalid column width {text:?}")), "{text}");
            assert!(css(text).is_err(), "{text}");
        }
        // An infinite width is no width: no layout can place it, so it is the same error an unreadable one is.
        for text in ["inf", "-inf", "Infinity", "inf%"] {
            assert_eq!(ColumnWidth::parse(text), Err(format!("table: invalid column width {text:?}")), "{text}");
            assert!(css(text).is_err(), "{text}");
        }
    }
}
