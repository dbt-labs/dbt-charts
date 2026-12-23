//! A KPI card's data: the headline cell of its one row, cut into the lanes it draws in (glyph, prefix,
//! number, suffix), its label and its support row. What this slice does not model is refused by name.
//!
//! The headline's format is the chart's own `style.value.format` over the placement's (`kpi_format_native`
//! decides whether d3's raw magnitude letter stays). The support value is one string with its affix
//! gaps kept; its color is the row's own ink, else the tone's (a delta format colors by sign), else
//! the board's secondary ink (`resolve_support_row`).
//!
//! The headline cell is cut into its lanes by `formats/lanes.rs` (`format_kpi_parts`)
//! under the KPI's compaction policy. A row count, value column or cell type the engine fails on
//! is the chart's error card.

use crate::context::Context;
use crate::board::{declared_query, ChartStyles};
use board_model::board::Board;
use board_model::chart::kpi::{KpiBackground, KpiSupportConfig};
use board_model::chart::KpiChart;
use board_model::primitives::ScaleDomainPatch;
use board_model::unit::Number;
use board_model::facet::{Color, FormatName};
use board_model::ids::{ChartId, QueryId};
use board_model::primitives::{FormatSpec, LinkOpen, ScalePalette, Tone, NumberTimeFormatSpec};
use board_model::query::Query;
use board_model::rule::Auto;
use board_model::style::font::LetterCase;
use board_model::style::kpi::{KpiChartStyle, KpiChartStyleConditional};
use board_model::style::style::Style;
use column_types::{CellTag, ColumnType, Dataset};
use diagnostic::{codes, diag, refuse, Diagnostic};
use indexmap::IndexMap;
use model_core::{first_set, Engine, Tri};
use serde_json::{json, Value};

use crate::color_scale;
use crate::column_refs;
use crate::conditional::{self, card_patch, good_overrides, CardPatch, Signed};
use crate::formats::{board_sub_unit_specs, format_kpi_parts, PartsOptions, column_format, is_time_format, resolve_format, tier_fields, AuthoredFormat, Formats, Kind, Notation, ResolvedFormat, Tiers, TEXT_NAMES};
use crate::bound::{Family, Failure, Href, Kpi, KpiSupport};
use crate::derived::Placed;
use crate::links;
use crate::run::RunResult;
use crate::table_dates;
use crate::table_text_format;

/// Binds `chart` to its query's one row, with the total `style` of the placement it is bound at and
/// the chart's `own` style alone and the placing `scope`'s (the board tier of the headline's format,
/// which the chart's own layer is not folded into). A row count or a column the engine fails on is that chart's
/// error card, a query that returned no rows included (`bind` adds the zero-rows warning beside it).
pub fn bind_kpi(id: &ChartId, chart: &KpiChart, placed: &Placed, board: &Board, styles: &ChartStyles, run: &RunResult) -> Result<Result<Family, Failure>, Diagnostic> {
    let context = placed.context;
    let (style, own, scope) = (placed.style, placed.own, placed.scope());
    let kpi = &style.charts.kpi;
    // The board's `style.formats`: the names a KPI's format may take beyond the engine's own.
    let aliases = crate::formats::aliases(&scope.formats);
    let formats = Formats::new(&context.number_locale, Some(&aliases));
    let query = crate::hoisted(chart.base.query.as_ref())?;
    let dataset: &Dataset = run.rows_of(query, id)?;
    let failure = |diagnostic: Diagnostic| {
        Ok(Err(Failure { chart: id.clone(), diagnostic: diagnostic.with_sink_param("chart_id", json!(id.as_str())).with_sink_param("source_path", json!(format!("charts.{id}"))), table: None }))
    };
    // `channel_error`: a KPI naming no `value` and holding no query has no column to bind by position.
    if chart.value.is_none() && query.is_none() {
        return failure(diag::err_chart_channels_no_query(
            styles.public_id(id)?,
            "kpi",
            "`value`",
        ));
    }
    // With no row there is no column to spell a rule's key against; `bound_channels` checks the renamed keys.
    if dataset.rows.is_empty() {
        if let Some(error) = conditional::aggregate_operand(id, &chart.style.conditional) {
            return failure(error);
        }
    }
    if let Err(mismatch) = dataset.schema.check_rows(&dataset.rows) {
        // The sink stamps the chart a data error belongs to (`stamp_chart_diagnostic`); the KPI
        // codes carry it in their own template.
        return failure(mismatch.into_diagnostic().with_sink_param("chart_id", json!(id.as_str())));
    }
    // `resolve_mark_conditional` raises a rule column the query lacks before the card reads its rows.
    if let Some(first) = dataset.rows.first() {
        let columns: Vec<&str> = first.keys().map(String::as_str).collect();
        if let Some(key) = chart.style.conditional.keys().find(|key| column_refs::renamed(key, &columns, "").map_or(true, |column| !first.contains_key(&column))) {
            return failure(conditional::missing_column(key, first));
        }
    }
    // `kpi_background_channel`: a `{column, scale}` background reads a column the rows hold. An ambiguous spelling is
    // `bound_channels`' to report, at its own location.
    if let (Some(first), Some(KpiBackground::Gradient(gradient))) = (dataset.rows.first(), &kpi.background) {
        let mut columns: Vec<&str> = first.keys().map(String::as_str).collect();
        if let Some(column) = gradient.column.as_deref().and_then(|column| column_refs::renamed(column, &columns, "").ok()) {
            if !first.contains_key(&column) {
                columns.sort_unstable();
                let name = query.map_or_else(String::new, |query| query.name().as_str().to_string());
                return failure(diag::err_chart_column_not_in_result(styles.public_id(id)?, "background", column, name, pyrepr::py_repr(&json!(columns))));
            }
        }
    }
    // No row, or one row whose value cell is NULL: the card has nothing to draw.
    let empty = match (dataset.rows.as_slice(), &chart.value) {
        ([], _) => true,
        // A NaN or infinity is a null on the wire with a tag, and prints as its text.
        ([row], Some(value)) => {
            row.get(value.as_str()).is_some_and(Value::is_null)
                && !crate::rows::tag_at(&dataset.cell_text, 0, value.as_str()).is_some_and(|tag| tag.non_finite.is_some())
        }
        _ => false,
    };
    // The engine reports a color it rejects (`InvalidColorError`) as `ERR-INTERNAL` on this chart.
    let internal_error = |error: Diagnostic| if error.code == codes::ERR_INTERNAL.id { failure(error.with_sink_param("chart_id", json!(id.as_str()))) } else { Err(error) };
    // A scale palette the engine cannot interpolate is its raised error: that chart's own card, which the host draws
    // rather than hand the board to another renderer (`raised`).
    let scale_error = |error: Diagnostic| if [codes::ERR_ENGINE_REFUSED.id, codes::ERR_SCALE_PALETTE_UNRESOLVED.id].contains(&error.code) { failure(error.with_sink_param("chart_id", json!(id.as_str())).with_sink_param("raised", json!(true))) } else { internal_error(error) };
    if empty {
        let (painted, patch) = match (dataset.rows.first(), query) {
            (Some(row), Some(query)) => match bound_channels(id, chart, kpi, &dataset.rows, query.name().as_str(), declared_query(board, query)) {
                Ok(channels) => match (gradient_fill(kpi, channels.background.as_deref(), row, ""), card_patch(&channels.conditional, row, &style.fonts)) {
                    (Ok(painted), Ok(patch)) => (painted, patch),
                    (Err(error), _) => return scale_error(error),
                    (_, Err(error)) => return internal_error(error),
                },
                Err(error) => return failure(error),
            },
            _ => match validate_palette_type(kpi) {
                Ok(()) => (Painted::default(), CardPatch::default()),
                Err(error) => return internal_error(error),
            },
        };
        let title = crate::display_text::filled_chart_text(context, id, chart.label.as_ref().map(|label| label.as_str()), styles, run, &aliases)?;
        let null_value = chart.value.as_ref().filter(|_| !dataset.rows.is_empty()).map(|value| value.as_str().to_string());
        return match empty_card(chart, placed, (painted, patch), (title, null_value), board, run) {
            Ok(card) => Ok(Ok(card)),
            Err(error) => internal_error(error),
        };
    }
    // Only a query yields a row, and a chart with no row drew its empty card above.
    let query = query.ok_or_else(|| diag::err_internal(format!("chart {id} bound a row with no query")))?;
    let channels = match bound_channels(id, chart, kpi, &dataset.rows, query.name().as_str(), declared_query(board, query)) {
        Ok(channels) => channels,
        Err(error) => return failure(error),
    };
    let declared_tier = |column: &str| channels.formats.get(column).map(|name| AuthoredFormat::named(name.as_str()));
    let support_column = channels.support.as_deref();
    let support_tier = support_column.and_then(declared_tier);
    let row = match dataset.rows.as_slice() {
        [] => return Err(diag::err_internal(format!("KPI {id}'s empty result reaches the card's row"))),
        [row] => row,
        rows => return failure(diag::err_kpi_multirow(id.as_str(), rows.len())),
    };
    let column = channels.value.as_deref().ok_or_else(|| diag::err_internal(format!("KPI {id}'s row has no column to bind its value to")))?;
    let column_tier = declared_tier(column);
    let Some(cell) = row.get(column) else {
        return failure(diag::err_kpi_value_column_not_found(id.as_str(), column));
    };
    if let Some(missing) = support_column.filter(|column| !row.contains_key(*column)) {
        return failure(diag::err_kpi_value_column_not_found(id.as_str(), missing));
    }
    // A ratio-shaped value in a percent format, a support date under a number format, a number under a
    // text format or a url that is not absolute is that chart's error card.
    let data_error = |error: Diagnostic| {
        if matches!(error.code, "ERR-PERCENT-RANGE" | "ERR-KPI-FORMAT-KIND-MISMATCH" | "ERR-KPI-TEMPORAL-FORMAT-INVALID" | "ERR-TABLE-FORMAT-KIND-MISMATCH" | "ERR-URL-VALUE-NOT-ABSOLUTE") {
            failure(error.with_sink_param("chart_id", json!(id.as_str())))
        } else {
            Err(error)
        }
    };
    let value_authored = scope.charts.kpi.value.format.as_ref().map(authored_format);
    let value_own = match &own.charts.kpi.value.format {
        Tri::Value(format) => Some(authored_format(format)),
        Tri::Unset | Tri::Null => None,
    };
    let tiers = Tiers { own: value_own.as_ref(), board: value_authored.as_ref(), column: column_tier.as_ref(), inferred: None };
    // A headline under an `email` / `url` format is text that links, and a number under
    // one is an error even when the chart links.
    let value_spec = column_format(Kind::Number, tiers, formats, None, None, &[])?.spec;
    let text_format = TEXT_NAMES.contains(&value_spec.as_str()).then(|| value_spec.clone());
    if let Some(name) = &text_format {
        let reads_as_number = match cell {
            Value::Number(_) => true,
            Value::String(text) => crate::display_text::python_float(text).is_some_and(f64::is_finite),
            _ => false,
        };
        if reads_as_number {
            return data_error(table_text_format::numbers_under_text_name(name));
        }
    }
    let good_needs_number = |key: &str, column: &str, got: String| {
        let error = Diagnostic::raised_by_resolve(format!("ValueError: KPI '{id}': `{key}` needs a numeric `{column}` column to read a sign from, got {got}."));
        Ok(Err(Failure {
            chart: id.clone(),
            diagnostic: error.with_sink_param("chart_id", json!(id.as_str())),
 table: None,
        }))
    };
    // The `good` rules over the support: a NaN or infinity the wire tagged is no number, though its null reads as absent.
    if let (Some(support), Some(column)) = (chart.support.as_ref().filter(|support| support.good.is_some()), support_column) {
        let declared = dataset.schema.get(column).map_err(Diagnostic::from)?;
        if support.value.is_some() {
            let cell = row.get(column).ok_or_else(|| diag::err_internal(format!("the support column {column} is not in the row")))?;
            if let Some(got) = rejected_by_good(cell, declared, crate::rows::tag_at(&dataset.cell_text, 0, column))? {
                return good_needs_number("support.good", column, got);
            }
        }
    }
    let (prefix, number, suffix, as_text, headline_is_text) = match headline(cell, dataset.schema.get(column).map_err(Diagnostic::from)?, crate::rows::tag_at(&dataset.cell_text, 0, column))? {
        // `kpi_value_text`: any other cell prints as plain text, whatever the format says.
        Headline::Text(text) => {
            // The engine's `good` raises a bare `ValueError` on a cell `coerce_numeric_cell`
            // reads no finite number from, which its renderer reports as `ERR-INTERNAL` on this chart. A
            // numeric-text cell passes, and its sign rules match no text,
            // so it draws with no glyph or tone. A null here is a NaN or infinity
            // the wire tagged (an untagged null is the empty card), named as Python's `repr` names it.
            if chart.good.is_some() {
                let declared = dataset.schema.get(column).map_err(Diagnostic::from)?;
                let got = rejected_by_good(cell, declared, crate::rows::tag_at(&dataset.cell_text, 0, column))?;
                let got = if cell.is_null() { got.or_else(|| Some(pyrepr::py_repr(cell))) } else { got };
                if let Some(got) = got {
                    return good_needs_number("good", column, got);
                }
            }
            (String::new(), text.clone(), String::new(), text, true)
        }
        // `kpi_value_text`: a date or timestamp prints through the time format its tiers name.
        Headline::Moment(text) => {
            if chart.good.is_some() {
                return good_needs_number("good", column, cell_repr(cell, dataset.schema.get(column).map_err(Diagnostic::from)?)?);
            }
            let parsed = table_dates::parse_temporal(text.trim(), dataset.schema.get(column).map_err(Diagnostic::from)?);
            let painted = match paint_date(context, id, parsed, &text, tiers, formats, true) {
                Ok(painted) => painted,
                Err(error) => return data_error(error),
            };
            (String::new(), painted.clone(), String::new(), painted, false)
        }
        Headline::Number(value) => {
            let compact = &kpi.value.compact;
            let compacted = if value.abs() >= compact.threshold { compact.spec.as_str() } else { "" };
            let format = column_format(Kind::Number, tiers, formats, Some(compacted), Some(Notation::Narrative), &[value])?.shared_percent(&[value])?.at_value(value)?;
            // `kpi_format_native`: a literal d3 spec a layer wrote, with no notation of its own, prints d3's
            // raw magnitude letter.
            // `kpi_format_native`'s `not from_default`: some kept tier resolves to a spec. An alias that sets only
            // an affix names a spec and resolves to none, and a time format on a number is no tier at all.
            let wrote_spec = tier_fields(Kind::Number, tiers, formats)?.iter().any(|tier| !tier.spec.is_empty());
            // The theme's own compaction and a house format take the numeral law; a spec an author wrote prints as written.
            let theme_compaction = !wrote_spec && format.spec == compacted && !placed.authored("compact_spec");
            let format = if format.is_house_si() || theme_compaction { format.run_of_one(value)? } else { format };
            let native = wrote_spec && format.notation.is_none() && !format.is_house_si();
            let sub_unit_specs = board_sub_unit_specs(formats)?;
            let options = PartsOptions { native, sign_in_prefix: true, sub_unit_specs: Some(&sub_unit_specs), ..PartsOptions::default() };
            let lanes = match format_kpi_parts(&context.number_locale, value, &format.parts(), &options) {
                Ok(lanes) => lanes,
                Err(error) => return data_error(error),
            };
            // One string for a host that prints no lanes: the affixes keep the gaps their author wrote.
            let kept = PartsOptions { keep_affix_gaps: true, ..options };
            let whole = match format_kpi_parts(&context.number_locale, value, &format.parts(), &kept) {
                Ok(lanes) => format!("{}{}{}", lanes.prefix, lanes.number, lanes.suffix),
                Err(error) => return data_error(error),
            };
            (lanes.prefix, lanes.number, lanes.suffix, whole, false)
        }
    };
    let title = crate::display_text::filled_chart_text(context, id, chart.label.as_ref().map(|label| label.as_str()), styles, run, &aliases)?;
    let painted = match gradient_fill(kpi, channels.background.as_deref(), row, &value_spec) {
        Ok(painted) => painted,
        Err(error) => return scale_error(error),
    };
    let patch = match card_patch(&channels.conditional, row, &style.fonts) {
        Ok(patch) => patch,
        Err(error) => return internal_error(error),
    };
    let support = match &chart.support {
        Some(support) => match bind_support(context, id, support, &patch, style, row, dataset, (support_column, support_tier.as_ref(), formats, crate::display_text::filled_chart_text(context, id, support.label.as_ref().map(|label| label.as_str()), styles, run, &aliases)?.unwrap_or_default())) {
            Ok(support) => support,
            Err(error) => return data_error(error),
        },
        None => None,
    };
    // `good` draws the glyph and tone of the headline's sign: the glyph in the arrow face, the whole
    // run in the tone's color.
    let signed = match chart.good {
        Some(good) => good_overrides(good, &kpi.value.glyph.glyphs, &style.tones, cell.is_number().then_some(cell))?,
        None => Signed::default(),
    };
    let drawn_by_good = signed.glyph.is_some();
    let glyph = signed.glyph.or_else(|| chart.glyph.clone()).unwrap_or_default();
    // Each text under its slot's case transform (`slots.value.cased` and its siblings).
    let glyph = cased(&glyph, if drawn_by_good { kpi.value.glyph.arrow.font.case } else { kpi.value.glyph.slot.font.case })?;
    let (prefix, suffix) = (cased(&prefix, kpi.value.affix.font.case)?, cased(&suffix, kpi.value.affix.font.case)?);
    let number = cased(&number, kpi.value.font.case)?;
    let (link, link_open) = match (link(chart, placed.public_id, board, run, Some(row))?, &text_format) {
        (Some((href, open)), _) => (Some(href), open),
        (None, Some(name)) => match kpi_text(cell).map_or(Ok(None), |text| table_text_format::text_format_link(name, &text, &format!("KPI '{id}'"))) {
            Ok(Some(href)) => (Some(Href::new(&href)?), LinkOpen::Page),
            Ok(None) => (None, LinkOpen::Page),
            Err(error) => return data_error(error),
        },
        (None, None) => (None, LinkOpen::Page),
    };
    let label = title.as_ref().map(|text| cased(text, kpi.label.font.case)).transpose()?;
    Ok(Ok(Family::Kpi(Box::new(Kpi { glyph, arrow: drawn_by_good, ink: patch.value_color.clone().or(signed.tone_color), value_weight: patch.value_weight.clone(), label_color: patch.label_color.clone(), label_weight: patch.label_weight.clone(), support_weight: patch.support_weight.clone(), prefix, number, suffix, text: as_text, headline_is_text, label, title, support, fill: patch.background.clone().or(painted.fill).or(match card_fill(kpi, scope) { Ok(fill) => fill, Err(error) => return internal_error(error) }), link, link_open, hinge_mismatch: painted.hinge_mismatch, null_value: None }))))
}

/// A KPI headline cell as the text its `email` / `url` format links (`text_format_link`'s `str(value)`), `None`
/// for a null cell.
fn kpi_text(cell: &Value) -> Option<String> {
    (!cell.is_null()).then(|| pyrepr::py_str(cell))
}

/// `cell_to_display`: a cell that reads as no number prints as plain text, a list or an
/// object as the compact JSON the host serialized it to.
pub fn cell_to_display(cell: &Value) -> String {
    match cell {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Bool(flag) => if *flag { "True" } else { "False" }.to_string(),
        other => other.to_string(),
    }
}

/// What the engine's `{cell!r}` prints in the `good` rules' error when `coerce_numeric_cell` reads no finite
/// number from the cell: numeric text, a number and an untagged null (absent) pass. A cell the query hands
/// the engine as a date or timestamp is a `datetime` object there, though the wire carries its ISO text.
fn rejected_by_good(cell: &Value, declared: &ColumnType, tag: Option<&CellTag>) -> Result<Option<String>, Diagnostic> {
    Ok(match cell {
        Value::Number(_) => None,
        Value::Null => non_finite_repr(tag, declared),
        Value::String(text) if crate::display_text::python_float(text).is_some_and(f64::is_finite) => None,
        _ => Some(cell_repr(cell, declared)?),
    })
}

fn cell_repr(cell: &Value, declared: &ColumnType) -> Result<String, Diagnostic> {
    let Value::String(text) = cell else { return Ok(pyrepr::py_repr(cell)) };
    let bad = |what: &str| diag::err_internal(format!("the {what} cell {text:?} is not ISO text"));
    let moment = match declared {
        ColumnType::Date => text.parse::<jiff::civil::Date>().map_err(|_| bad("date"))?.to_datetime(jiff::civil::Time::midnight()),
        ColumnType::Datetime => text.parse::<jiff::civil::DateTime>().map_err(|_| bad("datetime"))?,
        ColumnType::DatetimeTz => text.parse::<jiff::Timestamp>().map_err(|_| bad("datetime"))?.to_zoned(jiff::tz::TimeZone::UTC).datetime(),
        _ => return Ok(pyrepr::py_repr(cell)),
    };
    let (year, month, day) = (moment.year(), moment.month(), moment.day());
    if *declared == ColumnType::Date {
        return Ok(format!("datetime.date({year}, {month}, {day})"));
    }
    let (hour, minute, second, micro) = (moment.hour(), moment.minute(), moment.second(), moment.subsec_nanosecond() / 1000);
    let tail = match (second, micro) {
        (0, 0) => String::new(),
        (second, 0) => format!(", {second}"),
        (second, micro) => format!(", {second}, {micro}"),
    };
    let zone = if *declared == ColumnType::DatetimeTz { ", tzinfo=datetime.timezone.utc" } else { "" };
    Ok(format!("datetime.datetime({year}, {month}, {day}, {hour}, {minute}{tail}{zone})"))
}

/// A NaN or infinity the wire tagged on a null cell, named as Python's `repr` names it (a Decimal's
/// carries its type); none for any other null.
fn non_finite_repr(tag: Option<&CellTag>, declared: &ColumnType) -> Option<String> {
    let tag = tag.filter(|tag| tag.non_finite.is_some())?;
    Some(if *declared == ColumnType::Decimal { format!("Decimal('{}')", tag.text) } else { tag.text.clone() })
}

/// `resolve_support_row`: the support value as one string
/// (affix gaps kept), its glyph, the explainer and the inks each paints in. `None` when all three
/// are empty.
#[allow(clippy::too_many_arguments)]
fn bind_support(context: &Context, id: &ChartId, support: &KpiSupportConfig, patch: &CardPatch, style: &Style, row: &serde_json::Map<String, Value>, dataset: &Dataset, (column, column_tier, formats, explainer): (Option<&str>, Option<&AuthoredFormat>, Formats<'_>, String)) -> Result<Option<KpiSupport>, Diagnostic> {
    let kpi = &style.charts.kpi;
    let secondary = crate::derived::secondary_ink(style)?;
    let (cell, declared) = match column {
        Some(column) => {
            let cell = row.get(column).ok_or_else(|| diag::err_internal(format!("the support column {column} is not in the row")))?;
            (cell, dataset.schema.get(column).map_err(Diagnostic::from)?)
        }
        None => (&Value::Null, &ColumnType::String),
    };
    let format = kpi.support.format.as_ref().map(authored_format);
    let numbers: Vec<f64> = cell.as_f64().into_iter().collect();
    // `resolve_support_row`: the support's own format is used whole when set, else the query's format
    // for the column; the two never merge field by field.
    let column_tier = if format.is_some() { None } else { column_tier };
    let resolved = match (&format, column_tier) {
        (None, None) => None,
        (own, column) => {
            // The tier the engine reads (`resolve_support_row`): the own format, else the query's for the column,
            // a time format on a number being none. A tier that sets no spec (an affix alone) prints exact digits
            // behind its affix, as no format does: the support row never takes the board's `number` default.
            let tiers = Tiers { own: own.as_ref(), column, ..Tiers::default() };
            match tier_fields(Kind::Number, tiers, formats)?.into_iter().next() {
                None => None,
                Some(fields) if fields.spec.is_empty() => Some(fields),
                Some(_) => {
                    // A strip's numbers read down as a column; only a house format spells a register, a literal spec keeps d3's letters.
                    let format = column_format(Kind::Number, tiers, formats, None, None, &numbers)?;
                    Some(ResolvedFormat { register: format.is_house().then_some(Notation::Analytic), ..format })
                }
            }
        }
    };
    let value = match cell {
        Value::Null => String::new(),
        Value::String(text) => match table_dates::parse_temporal(text.trim(), declared) {
            Ok(None) => text.clone(),
            parsed => paint_date(context, id, parsed, text, Tiers { own: format.as_ref(), column: column_tier, ..Tiers::default() }, formats, false)?,
        },
        Value::Number(n) => {
            let number = n.as_f64().ok_or_else(|| diag::err_internal(format!("the number {n} is not a double")))?;
            let sub_unit_specs = board_sub_unit_specs(formats)?;
            let options = PartsOptions { keep_affix_gaps: true, sign_in_prefix: true, sub_unit_specs: Some(&sub_unit_specs), ..PartsOptions::default() };
            let format = resolved.clone().unwrap_or_default().shared_percent(&[number])?.at_value(number)?;
            let format = if format.is_house_si() { format.run_of_one(number)? } else { format };
            let lanes = format_kpi_parts(&context.number_locale, number, &format.parts(), &options)?;
            format!("{}{}{}", lanes.prefix, lanes.number, lanes.suffix)
        }
        // `str(value)` of a boolean; any other cell shape is not a column kind a KPI reads.
        Value::Bool(flag) => if *flag { "True" } else { "False" }.to_string(),
        Value::Array(_) | Value::Object(_) => cell_to_display(cell),
    };
    // A number that prints as zero (`+0` for 0.004) shows no change, so its sign is zero's: no arrow and no tone.
    let zero = Value::from(0);
    let printed_zero = cell.is_number() && value.chars().any(|c| c.is_ascii_digit()) && value.chars().all(|c| !c.is_ascii_digit() || c == '0');
    let cell = if printed_zero { &zero } else { cell };
    // `good` sees a number cell alone: numeric text matches no sign rule.
    let cell_or_null = Some(cell).filter(|cell| cell.is_number());
    let signed = match (support.good, support.value.is_some()) {
        (Some(good), true) => good_overrides(good, &kpi.support.glyph.glyphs, &style.tones, cell_or_null)?,
        _ => Signed::default(),
    };
    let drawn_by_good = signed.glyph.is_some();
    let glyph = signed.glyph.clone().or_else(|| support.glyph.clone()).unwrap_or_default();
    if value.is_empty() && explainer.is_empty() && glyph.is_empty() {
        return Ok(None);
    }
    // Each text under its slot's case transform (`slots.support.cased`).
    let (value, explainer) = (cased(&value, kpi.support.font.case)?, cased(&explainer, kpi.support.font.case)?);
    let glyph = cased(&glyph, kpi.support.glyph.font.case)?;
    let tone_color = |tone: Tone| conditional::tone_color(&style.tones, tone).to_string();
    let is_delta = resolved.as_ref().and_then(|format| format.raw.as_deref()).is_some_and(|raw| DELTA_FORMATS.contains(&raw));
    // A delta value is colored by its sign and `tone` is the direction (positive, the default: up is
    // good; negative: up is bad); zero and a non-number stay un-toned. Any other tone is a fixed color.
    let authored_tone = patch.tone.or(kpi.support.tone);
    let tone = match (authored_tone, is_delta) {
        (None, false) => None,
        (None | Some(Tone::Positive | Tone::Negative), true) => {
            let up_is_good = authored_tone != Some(Tone::Negative);
            match cell.as_f64() {
                Some(v) if v != 0.0 => Some(tone_color(if (v > 0.0) == up_is_good { Tone::Positive } else { Tone::Negative })),
                _ => None,
            }
        }
        (Some(tone), _) => Some(tone_color(tone)),
    };
    let ink = |color: &Engine<Color, Auto>| match color {
        Engine::Value(color) => Some(color.as_str().to_string()).filter(|c| !c.is_empty()),
        Engine::Rule(_) => None,
    };
    let (row_color, glyph_ink) = (ink(&kpi.support.font.color), ink(&kpi.support.glyph.font.color));
    // `good`'s tone colors the value and glyph unless a matched rule sets the tone itself; a matched
    // rule's `font.color` outranks both.
    let good_color = if patch.tone.is_some() { None } else { signed.tone_color };
    let rule_color = patch.color.clone().filter(|color| !color.is_empty()).or(good_color);
    let value_fill = rule_color.clone().or_else(|| row_color.clone()).or_else(|| tone.clone()).unwrap_or_else(|| secondary.clone());
    let glyph_fill = rule_color.or(glyph_ink).or(tone).or(row_color).unwrap_or_else(|| secondary.clone());
    Ok(Some(KpiSupport { glyph, arrow: drawn_by_good, value, explainer, value_fill, glyph_fill, explainer_fill: secondary }))
}

/// The predefined formats that write a signed change.
pub const DELTA_FORMATS: [&str; 4] = ["delta", "percent_delta", "percent_number_delta", "percentage_points_delta"];

/// A KPI's column references in its result's spelling (`bind_channels`): `value` (bound by position
/// when the chart names none), `support.value`, a `{column, scale}` background's column, the
/// `style.conditional` columns and its query's `formats:` keys. `value` is `None` only for a result
/// with no rows.
struct Channels {
    value: Option<String>,
    support: Option<String>,
    background: Option<String>,
    conditional: IndexMap<String, Vec<KpiChartStyleConditional>>,
    formats: IndexMap<String, FormatName>,
}

/// `positional.py`'s `POSITIONAL_CHANNELS["kpi"]`: one column binds `value`.
const KPI_SHAPES: &[(usize, &[&str])] = &[(1, &["value"])];

fn bound_channels(id: &ChartId, chart: &KpiChart, kpi: &KpiChartStyle, rows: &[serde_json::Map<String, Value>], name: &str, query: Option<&Query>) -> Result<Channels, Diagnostic> {
    let columns: Vec<&str> = rows.first().map(|row| row.keys().map(String::as_str).collect()).unwrap_or_default();
    let at = |path: &str| format!("chart {} {path}", pyrepr::py_str_repr(id.as_str()));
    let value = match &chart.value {
        Some(value) => Some(column_refs::renamed(value.as_str(), &columns, &at("value"))?),
        None => column_refs::by_position(id.as_str(), "kpi", KPI_SHAPES, &columns)?.and_then(|bound| bound.first().map(|(_, column)| column.to_string())),
    };
    let support = match chart.support.as_ref().and_then(|support| support.value.as_ref()) {
        Some(column) => Some(column_refs::renamed(column.as_str(), &columns, &at("support.value"))?),
        None => None,
    };
    let background = match &kpi.background {
        Some(KpiBackground::Gradient(gradient)) => match gradient.column.as_deref() {
            Some(column) => Some(column_refs::renamed(column, &columns, &at("style.background.column"))?),
            None => None,
        },
        _ => None,
    };
    let mut conditional = IndexMap::new();
    let mut authored: IndexMap<String, &str> = IndexMap::new();
    for (key, rules) in &chart.style.conditional {
        let column = column_refs::renamed(key, &columns, &at(&format!("style.conditional.{key}")))?;
        if let Some(first) = authored.get(&column) {
            return Err(diag::err_column_ref_duplicate(at("style.conditional"), *first, key.as_str(), column.as_str()));
        }
        authored.insert(column.clone(), key);
        conditional.insert(column, rules.clone());
    }
    if let Some(error) = conditional::aggregate_operand(id, &conditional) {
        return Err(error);
    }
    let formats = match query {
        Some(query) => declared_column_formats(name, query, &columns)?.into_iter().map(|(column, format)| (column.to_string(), format.clone())).collect(),
        None => IndexMap::new(),
    };
    Ok(Channels { value, support, background, conditional, formats })
}

/// `style.value.format` or `style.support.format` as the formats law takes it.
pub(crate) fn authored_format(spec: &FormatSpec) -> AuthoredFormat {
    match spec {
        FormatSpec::Name(name) => AuthoredFormat::named(name.as_str()),
        FormatSpec::Block(block) => crate::formats::authored_whole(block),
    }
}

/// `authored_format` for a number or date slot.
pub(crate) fn authored_number_time_format(spec: &NumberTimeFormatSpec) -> AuthoredFormat {
    match spec {
        NumberTimeFormatSpec::Name(name) => AuthoredFormat::named(name.as_str()),
        NumberTimeFormatSpec::Block(block) => crate::formats::authored_whole(block),
    }
}

/// The query's `formats:` per result column (`declared_format`): a key names a column exactly or up to
/// case folding.
pub(crate) fn declared_column_formats<'c, 'q>(query_name: &str, query: &'q Query, columns: &[&'c str]) -> Result<IndexMap<&'c str, &'q FormatName>, Diagnostic> {
    let at = format!("query {} formats", pyrepr::py_str_repr(query_name));
    let mut declared = IndexMap::new();
    for (key, format) in declared_formats(query) {
        if let Some(column) = column_refs::match_column(key, columns, &at)? {
            declared.insert(column, format);
        }
    }
    Ok(declared)
}

/// The name the query's `formats:` declares for every one of `columns`, of whatever kind (`declared_format`): none unless each has
/// an entry and they all agree.
pub(crate) fn declared_named_format(board: &Board, query: Option<&QueryId>, columns: &[&str]) -> Result<Option<AuthoredFormat>, Diagnostic> {
    // A chart that names no query declares no format.
    let Some(query) = query else { return Ok(None) };
    let Some(declared) = declared_query(board, query) else {
        return Ok(None);
    };
    let found = declared_column_formats(query.name().as_str(), declared, columns)?;
    let mut entries = columns.iter().map(|column| found.get(column).copied());
    let Some(Some(first)) = entries.next() else { return Ok(None) };
    Ok(entries.all(|entry| entry == Some(first)).then(|| AuthoredFormat::named(first.as_str())))
}

/// `declared_column_format(query.formats, columns, formats, time=time)`: the format the query's
/// `formats:` declares for `columns` when it is of the asked kind. A text name is no number or time
/// format.
pub(crate) fn declared_column_format(board: &Board, query: Option<&QueryId>, columns: &[&str], formats: Formats, time: bool) -> Result<Option<AuthoredFormat>, Diagnostic> {
    let Some(format) = declared_named_format(board, query, columns)? else { return Ok(None) };
    let resolved = resolve_format(&format, formats)?;
    Ok((!TEXT_NAMES.contains(&resolved.as_str()) && is_time_format(&resolved) == time).then_some(format))
}

pub(crate) fn declared_formats(query: &Query) -> &IndexMap<String, FormatName> {
    match query {
        Query::Sql(q) => &q.base.formats,
        Query::Values(q) => &q.base.formats,
        Query::Schema(q) => &q.base.formats,
    }
}

/// The card's `link`, each `{{ column }}` filled from the card's one row. With no row, a link that
/// names a column leaves the card unlinked.
fn link(chart: &KpiChart, public_id: &str, board: &Board, run: &RunResult, row: Option<&serde_json::Map<String, Value>>) -> Result<Option<(Href, LinkOpen)>, Diagnostic> {
    let Some((template, open)) = links::chart_link(chart.base.link.as_ref(), links::automatic(run, public_id), board)? else { return Ok(None) };
    let mut named = false;
    let href = links::expand_channels(template, |column| {
        named = true;
        row.map_or(Ok(String::new()), |row| links::row_column(row, column))
    })?;
    if named && row.is_none() {
        return Ok(None);
    }
    Ok(Some((links::resolve(&href, run)?, open)))
}

/// `SlotFont::cased`: `text` under a slot's letter-case transform.
fn cased(text: &str, case: LetterCase) -> Result<String, Diagnostic> {
    display_text::case::apply_case(text, case.as_str()).map_err(diag::err_internal)
}

/// `bind` with no row, or a NULL value cell: the value slot draws a muted
/// dash and the support row the one "No results" line, with the filters that reach the chart. The glyph, the
/// authored support row and the value rules stand down: none has a cell to read; the one row's conditional weights and label color still apply. A gradient still paints its `null_color` over a NULL cell.
fn empty_card(chart: &KpiChart, placed: &Placed, (painted, patch): (Painted, CardPatch), (title, null_value): (Option<String>, Option<String>), board: &Board, run: &RunResult) -> Result<Family, Diagnostic> {
    let (style, scope) = (placed.style, placed.scope());
    let kpi = &style.charts.kpi;
    let secondary = crate::derived::secondary_ink(style)?;
    // The dash and the line beneath it share the support text's own ink.
    let ink = match &kpi.support.font.color {
        Engine::Value(color) if !color.as_str().is_empty() => color.as_str().to_string(),
        _ => secondary.clone(),
    };
    let link = link(chart, placed.public_id, board, run, None)?;
    let support = KpiSupport {
        glyph: String::new(),
        arrow: false,
        value: cased(&no_results_line(placed.public_id, run)?, kpi.support.font.case)?,
        explainer: String::new(),
        value_fill: ink.clone(),
        glyph_fill: ink.clone(),
        explainer_fill: secondary,
    };
    Ok(Family::Kpi(Box::new(Kpi {
        glyph: String::new(),
        arrow: false,
        ink: Some(ink),
        value_weight: patch.value_weight,
        label_color: patch.label_color,
        label_weight: patch.label_weight,
        support_weight: patch.support_weight,
        prefix: String::new(),
        number: cased(EMPTY_VALUE, kpi.value.font.case)?,
        suffix: String::new(),
        text: EMPTY_VALUE.to_string(),
        headline_is_text: false,
        label: title.as_ref().map(|text| cased(text, kpi.label.font.case)).transpose()?,
        title,
        support: Some(support),
        fill: patch.background.clone().or(painted.fill).or(card_fill(kpi, scope)?),
        link: link.as_ref().map(|(href, _)| href.clone()),
        link_open: link.map_or(LinkOpen::Page, |(_, open)| open),
        hinge_mismatch: painted.hinge_mismatch,
        null_value,
    })))
}

/// `no_results::kpi_line`: the one wording of an empty result, then the filters that reach this chart.
fn no_results_line(public_id: &str, run: &RunResult) -> Result<String, Diagnostic> {
    let headline = display_text::language::tr("chart.no_results", None, &[]).map_err(diag::err_internal)?;
    Ok(match run.empty_filters_line(public_id) {
        Some(filters) => format!("{headline} \u{b7} {filters}"),
        None => headline,
    })
}

/// What the value slot shows when there is no value to draw.
const EMPTY_VALUE: &str = "\u{2014}";

/// `scale_color`: the color a `{column, scale}` background gives
/// this card. The domain is the one row's own value unless the scale bounds it, so an unbounded scale
/// reads the middle of its palette. A cell that is not a finite number takes `null_color`, else the card
/// keeps its own fill.
/// What a `{column, scale}` background gives the card: its color and, when the scale's hinge does not
/// fit its palette or data, what to warn.
#[derive(Default)]
struct Painted {
    fill: Option<String>,
    hinge_mismatch: Option<(String, String)>,
}

fn gradient_fill(kpi: &KpiChartStyle, column: Option<&str>, row: &serde_json::Map<String, Value>, value_spec: &str) -> Result<Painted, Diagnostic> {
    let Some(KpiBackground::Gradient(gradient)) = &kpi.background else { return Ok(Painted::default()) };
    let scale = &gradient.scale.rest;
    let column = column.ok_or_else(|| diag::err_internal("a KPI background gradient reaches bind with no column"))?;
    let palette = gradient.scale.palette.as_ref().ok_or_else(|| diag::err_internal("a KPI background scale reaches bind with no palette"))?;
    let domain = first_set([scale.domain.as_ref()]);
    let end = |pick: fn(&ScaleDomainPatch) -> Tri<&Number>| domain.and_then(|d| first_set([pick(d)])).map(|n| n.get());
    let (min, max) = (end(|d| d.min.as_ref()), end(|d| d.max.as_ref()));
    let hinge = first_set([scale.hinge.as_ref()]).map(|hinge| match hinge {
        Engine::Value(pivot) => json!(pivot),
        Engine::Rule(Auto::Auto) => json!("auto"),
    });
    validate_palette_type(kpi)?;
    let number = row.get(column).and_then(Value::as_f64).filter(|n| n.is_finite());
    let format = Some(value_spec).filter(|spec| !spec.is_empty()).map(|spec| d3rs::format::predefined_spec(spec).map_or(spec, |predefined| predefined.d3));
    let hinge_mismatch = color_scale::hinge_problem(
        palette,
        hinge.as_ref(),
        (min.or(number), max.or(number)),
        format,
    )
    .map(|problem| (column.to_string(), problem));
    // `scale_color` hands `null_color` back as authored and `resolve_colors` paints it unsanitized.
    let fill = match number {
        None => first_set([scale.null_color.as_ref()]).map(|color: &Color| color.as_str().to_string()).filter(|color| !color.is_empty()),
        Some(number) => {
            let raw = color_scale::scale_domain([number], min, max);
            let (lo, hi) = color_scale::nice_domain(min, max, first_set([scale.nice.as_ref()]).copied().unwrap_or(false), raw);
            let hinge = color_scale::resolve_hinge(hinge.as_ref(), raw.0, raw.1, format);
            let stops = scale_stops(palette)?;
            Some(color_scale::ContinuousColor::table(&stops, (lo, hi), hinge, scale.arm_mode.map_or("asymmetric", |mode| mode.as_str()))?.fill(number))
        }
    };
    Ok(Painted { fill, hinge_mismatch })
}

/// A background gradient over numeric stops raises at resolve, whatever the query returned.
fn validate_palette_type(kpi: &KpiChartStyle) -> Result<(), Diagnostic> {
    match &kpi.background {
        Some(KpiBackground::Gradient(gradient)) if matches!(gradient.scale.palette, Some(ScalePalette::Stops(_))) => Err(stops_palette_error()),
        _ => Ok(()),
    }
}

fn stops_palette_error() -> Diagnostic {
    Diagnostic::raised_by_resolve("ValueError: Channel 'background' expects a color palette (list of strings), got numeric values. Use strings like '#ffffff'.")
}

/// A color list passes through, a shipped palette name resolves to its stops, and a continuous Vega scheme to its
/// control colors; a categorical scheme has no ramp to interpolate.
fn scale_stops(palette: &ScalePalette) -> Result<Vec<String>, Diagnostic> {
    match palette {
        ScalePalette::Colors(colors) => Ok(colors.iter().map(|color| color.as_str().to_string()).collect()),
        ScalePalette::Stops(_) => Err(stops_palette_error()),
        ScalePalette::Name(name) => match d3rs::vega_schemes::scheme(name.as_str()) {
            Some(scheme) if scheme.continuous => Ok(scheme.colors.iter().map(|(r, g, b)| format!("#{r:02x}{g:02x}{b:02x}")).collect()),
            Some(_) => Err(diag::err_scale_palette_unresolved(format!("names the categorical Vega scheme {name:?}, which has no ramp to interpolate", name = name.as_str()))),
            None => board_model::palette::palette_stops(name.as_str()).map_err(|raised| diag::err_internal(raised.to_string())),
        },
    }
}

/// The chart's own background color, else the card fill `charts.background`; either counts only when it
/// differs from the board's, since the board's own is already painted behind the card.
/// A color is sanitized: hex stands, a CSS name is its hex, `transparent` and `none` are
/// `transparent`, and any other is the engine's invalid-color error.
fn card_fill(kpi: &KpiChartStyle, board: &Style) -> Result<Option<String>, Diagnostic> {
    let color = match &kpi.background {
        Some(KpiBackground::Color(color)) => color.as_str(),
        Some(_) => return Ok(None),
        None if board.charts.background.eq_ignore_ascii_case("transparent") => return Ok(None),
        None => board.charts.background.as_str(),
    };
    if color == board.background.as_str() {
        return Ok(None);
    }
    sanitized_color(color).map(Some)
}

/// `sanitize_color` (`core/colors.py`): a hex color stands, `transparent` and `none` are `transparent`, and any
/// other text raises `InvalidColorError`, reported as `ERR-INTERNAL` with its message.
pub fn sanitized_color(color: &str) -> Result<String, Diagnostic> {
    crate::table::sanitized_color(color).ok_or_else(|| diag::err_internal(format!("Invalid color value: {}", pyrepr::py_str_repr(color))))
}

/// The headline as the card draws it: a number prints through the format, and any other cell prints
/// as plain text, a null as nothing and a string as it is, even one that reads as a number (the
/// card's own paint reads only a numeric cell as a number). A moment prints through a date format.
enum Headline {
    Number(f64),
    Text(String),
    /// A date or timestamp, as the wire text a date format paints.
    Moment(String),
}

fn headline(cell: &Value, declared: &ColumnType, tag: Option<&CellTag>) -> Result<Headline, Diagnostic> {
    match (cell, declared) {
        // A non-finite float or Decimal reaches the card as `null`, and prints as the text the wire tagged.
        (Value::Null, ColumnType::Float | ColumnType::Decimal) if tag.is_some_and(|tag| tag.non_finite.is_some()) => {
            Ok(Headline::Text(tag.map_or_else(String::new, |tag| tag.text.clone())))
        }
        (Value::Number(n), ColumnType::Integer | ColumnType::Float | ColumnType::Decimal) => {
            n.as_f64().map(Headline::Number).ok_or_else(|| diag::err_internal(format!("the number {n} is not a double")))
        }
        (Value::Null, ColumnType::String | ColumnType::Integer | ColumnType::Float | ColumnType::Decimal | ColumnType::Boolean | ColumnType::Date | ColumnType::Datetime | ColumnType::DatetimeTz) => Ok(Headline::Text(String::new())),
        (Value::String(text), ColumnType::String) => {
            // A string shaped like a date is a moment, which the engine formats as one.
            if !matches!(crate::table_dates::parse_temporal(text.trim(), declared), Ok(None)) {
                return Ok(Headline::Moment(text.clone()));
            }
            Ok(Headline::Text(text.clone()))
        }
        (Value::String(text), ColumnType::Date | ColumnType::Datetime | ColumnType::DatetimeTz) => Ok(Headline::Moment(text.clone())),
        (Value::Bool(flag), ColumnType::Boolean) => Ok(Headline::Text(if *flag { "True" } else { "False" }.to_string())),
        (Value::Array(_) | Value::Object(_), _) => Ok(Headline::Text(cell_to_display(cell))),
        _ => Err(Diagnostic::refused(refuse!("a KPI value that is not a number, text or boolean is not supported"))),
    }
}

/// A date painted through the time format its tiers name, `date_short` by default
/// (`resolve_support_row`, `kpi_value_text`). A number format over a date, an invalid spec or a directive the painter does not
/// reach is not modeled. A number format over a date is the engine's `ERR-KPI-FORMAT-KIND-MISMATCH` on the support
/// value; on the headline, whose format may be a board-wide default shared by every KPI, it falls back to `date_short`.
fn paint_date(context: &Context, id: &ChartId, parsed: Result<Option<table_dates::Moment>, table_dates::TemporalError>, text: &str, tiers: Tiers, formats: Formats<'_>, headline: bool) -> Result<String, Diagnostic> {
    let mut dated = column_format(Kind::Time, tiers, formats, None, None, &[])?;
    if !table_dates::is_time_format(&dated.spec) {
        if !headline {
            let spec = d3rs::format::predefined_spec(&dated.spec).map_or(dated.spec.as_str(), |predefined| predefined.d3);
            return Err(diag::err_kpi_format_kind_mismatch(id.as_str(), spec));
        }
        dated = column_format(Kind::Time, Tiers::default(), formats, None, None, &[])?;
    }
    match table_dates::paint_cell(context, parsed, &dated.spec, &dated.prefix, &dated.suffix) {
        Ok(Some(painted)) => Ok(painted),
        Ok(None) => Err(diag::err_internal(format!("the date {text:?} holds no date"))),
        // A modifier on a directive that takes none, a trailing `%`, or an instant outside years 1 to 9999 in UTC has no date to print.
        Err(table_dates::TemporalError::Invalid(reason) | table_dates::TemporalError::Unported(reason)) => Err(diag::err_kpi_temporal_format_invalid(id.as_str(), text, dated.spec.as_str(), reason)),
    }
}
