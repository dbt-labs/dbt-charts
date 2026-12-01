//! Line and area bind: what the resolved chart and its rows decide before any pixel. The wide
//! fold, the labeled-bucket rewrite and the calendar gap fill give the rows layout reads, and each
//! temporal x is parsed once into its instant and the domain seated by it. Nothing here measures text.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::{validate_line_layers, LineResolved};
use ::bind::rows::{is_year_shaped, row_str};
use diagnostic::Diagnostic;
use crate::families::layers::OverlayLayer;
use ::bind::temporal::{VegaType};
use ::bind::temporal::{TimePart, TimeUnit};
use ::bind::x_type::XResolution;
use ::bind::time_axis::{Grain, TimeAxis};
use crate::Payload;

/// A line or area chart bound to its rows.
pub struct Bound<'a> {
    /// The rows layout reads: the payload's own, or, after a wide fold, a labeled-bucket rewrite or
    /// the calendar gap fill, the payload over the rewritten rows.
    pub(super) payload: Cow<'a, Payload>,
    pub(super) r: LineResolved,
    pub(super) overlays: Vec<OverlayLayer>,
    /// An area chart draws its fills; a line chart its strokes alone.
    pub(super) draw_areas: bool,
    /// A wide chart's series, sorted and complete over the authored measures.
    pub(super) wide_series: Vec<String>,
    pub(super) wide_labels: HashMap<String, String>,
    pub(super) x: XAxis,
    /// The slot of each series of a chart drawn with a line palette, chosen once for every panel of
    /// a small-multiples chart: the composer sets it after a probe pass, and layout reads it.
    pub(super) line_slots: std::cell::OnceCell<HashMap<String, usize>>,
    /// `key.direct.position: auto`: the chart bound with its series named inside the plot, for layout
    /// to draw in place of this one unless a name finds no clear spot. `None` also where that
    /// binding failed: the chart then draws as resolved.
    pub(super) overlay_attempt: Option<Box<Bound<'a>>>,
    /// This is another chart's `overlay_attempt`: its names decide `auto`'s choice straight.
    pub(super) auto_attempt: bool,
    /// The payload this was bound from, before any wide fold or view narrowing.
    pub(super) origin: Cow<'a, Payload>,
}

impl Bound<'_> {
    /// Whether the chart draws its series with the theme's line palette: lines with no areas, no
    /// authored `dashes`, which outrank it. Every line layer's series join the base's pool.
    pub(super) fn line_styled(&self) -> bool {
        !self.draw_areas && self.r.style.dashes.is_empty() && !self.r.style.line_styles.is_empty()
    }

    fn into_owned(self) -> Bound<'static> {
        Bound {
            payload: Cow::Owned(self.payload.into_owned()),
            r: self.r,
            overlays: self.overlays,
            draw_areas: self.draw_areas,
            wide_series: self.wide_series,
            wide_labels: self.wide_labels,
            x: self.x,
            overlay_attempt: self.overlay_attempt.map(|attempt| Box::new(attempt.into_owned())),
            auto_attempt: self.auto_attempt,
            origin: Cow::Owned(self.origin.into_owned()),
            line_slots: self.line_slots,
        }
    }

    /// `payload` bound as this chart is: with its series named inside the plot when this one names them so.
    pub(super) fn rebind<'p>(&self, payload: &'p Payload) -> Result<Bound<'p>, Diagnostic> {
        bind_chart(payload, self.draw_areas, self.r.style.endpoint_labels.overlay)
    }

    /// This chart bound again with `key` named in a legend of only those series: above the plot in
    /// the top legend slot, or in the side slot (`edge`) where the top has no room.
    pub(super) fn keyed(&self, key: &[String], edge: &str) -> Result<Bound<'static>, Diagnostic> {
        let mut keyed = self.origin.as_ref().clone();
        let legend = &mut keyed.resolved["legend"];
        legend["visible"] = true.into();
        legend["position"] = serde_json::json!({"edge": edge, "align": "start", "overlay": false, "corners": [{"edge": edge, "align": "start"}]});
        legend["direction"] = (if edge == "top" { "horizontal" } else { "vertical" }).into();
        legend["columns"] = 0.into();
        legend["title"]["visible"] = false.into();
        keyed.resolved["style"]["endpoint_labels"]["key"] = key.into();
        let (bound, _) = diagnostic::collect(|| self.rebind(&keyed).map(Bound::into_owned));
        bound.map(|keyed| Bound { auto_attempt: self.auto_attempt, ..keyed })
    }
}

/// The x axis as the rows decide it.
pub(super) struct XAxis {
    pub(super) law: XResolution,
    /// A null x on a date axis is no bucket.
    pub(super) is_dates: bool,
    /// Nominal or ordinal after the x-type law.
    pub(super) is_band: bool,
    /// The labeled buckets and years the law rewrote to their ISO start.
    pub(super) rows_rewritten: bool,
    /// Every distinct x of the rows and of the layers' own columns, read once.
    pub(super) time: TimeAxis,
    /// The first x value no date parses from, on an axis that is not a time scale (a time scale refuses it).
    pub(super) unparsed: Option<String>,
    /// The distinct x values: first-appearance order, but for a temporal axis, where each bucket
    /// seats by its instant whatever order the query returned.
    pub(super) domain: Vec<String>,
}

pub fn bind(payload: &Payload, draw_areas: bool) -> Result<Bound<'_>, Diagnostic> {
    let mut bound = bind_chart(payload, draw_areas, false)?;
    if bound.r.style.overlay.is_some() {
        let (attempted, _) = diagnostic::collect(|| bind_chart(payload, draw_areas, true));
        bound.overlay_attempt = attempted.ok().map(|attempt| Box::new(Bound { auto_attempt: true, ..attempt }));
    }
    Ok(bound)
}

fn bind_chart(payload: &Payload, draw_areas: bool, name_inside: bool) -> Result<Bound<'_>, Diagnostic> {
    let mut r = LineResolved::from_payload(payload)?;
    if name_inside {
        r.style.name_inside();
    }
    let faceted = r.multiples.is_some();

    let overlays = validate_line_layers(&r, payload)?;
    // A wide (`y: [a, b]`) chart unfolds into long rows once, here, before
    // any other law runs: the resolver already bakes `y` as
    // `WIDE_VALUE_FIELD` (`bake_wide_measures_kwargs`), so the only
    // substitution left is the rows themselves and the synthetic color
    // field — every downstream law (rail, legend, palette, domains) then
    // runs exactly as it would for an authored `color:` chart, since it's
    // already generic over `color_field`/`payload.rows`. `wide_series` is
    // the SORTED, authored-measure-COMPLETE color domain
    // (`wide_series_names`, computed off the pre-fold rows/dimension,
    // before either is overwritten below) — production threads this exact
    // list into the palette index, never a scan of the folded rows, so a
    // measure null on every row still owns its domain/palette slot
    // (`_wide.py::fold_wide_measures`). Seeds `spatial_domain` in layout.
    let wide = unfold_wide(&mut r, payload)?;
    let mut prepared: Cow<Payload> = Cow::Borrowed(payload);
    if let Some(folded) = wide.payload {
        prepared = Cow::Owned(folded);
    }
    r.use_numeric_color(&prepared.rows);
    // A facet composite keys its quarterly dates as they are.
    if !faceted {
        if let Some(rekeyed) = rekey_to_enclosing_buckets(&r, &prepared, draw_areas)? {
            prepared = Cow::Owned(rekeyed);
        }
    }
    if let Some(filled) = fill_calendar_buckets(&r, &prepared, draw_areas)? {
        prepared = Cow::Owned(filled);
    }
    let mut x = x_axis(&r, &prepared, &overlays, draw_areas)?;
    if let Some(order) = &r.connect {
        let payload = prepared.to_mut();
        ::bind::rows::order_rows(&r.id, order, &mut payload.rows)?;
        x.domain = key_revisits(&r, &overlays, payload)?;
    }
    r.legend_view = crate::legend_view::of(
        &prepared,
        &crate::legend_view::ViewFacts {
            family: crate::legend_view::Family::Line,
            color: r.color.as_deref(),
            panel_fields: r.panel_axes.iter().map(|axis| axis.field.as_str()).collect(),
            wide: !r.wide_measures.is_empty(),
            normalized: r.stack.as_deref() == Some("normalize"),
            layered: !overlays.is_empty() || r.support_table.is_some(),
            continuous_color: r.numeric_color.is_some(),
        },
    )?;
    // The value axis fits what a legend view draws; resolve baked its bounds and ladder off every row.
    if let Some(narrowed) = r.legend_view.clone().and_then(|view| crate::legend_view::narrowed(&view, &prepared, r.color.as_deref().expect("a legend view needs a color field"))) {
        if narrowed.refits_axes() {
            let shown: Vec<f64> = narrowed.payload.rows.iter().filter_map(|row| ::bind::rows::row_num(row, &r.y)).collect();
            if r.stack.is_some() {
                crate::legend_view::unbake(&mut r.style.axis_y, true);
            } else {
                crate::legend_view::refit(&mut r.style.axis_y, &shown, true);
            }
        }
        r.unviewed = r.legend_view.as_ref().map(|view| crate::legend_view::unviewed(view, payload));
        r.whole_rows = Some(narrowed.whole);
        prepared = Cow::Owned(narrowed.payload);
    }
    Ok(Bound { payload: prepared, r, overlays, draw_areas, wide_series: wide.series, wide_labels: wide.labels, x, overlay_attempt: None, auto_attempt: false, origin: Cow::Borrowed(payload), line_slots: std::cell::OnceCell::new() })
}

/// The marker a revisited x carries after its value: `3\u{1}1` is the second time a series is at
/// x = 3. Only a numeric x is keyed (`key_revisits` checks), so no real value contains it. It never
/// leaves layout; [`x_number`] reads the value back.
const REVISIT: char = '\u{1}';

/// The x value a key stands for, as the reader sees it.
pub(super) fn x_text(key: &str) -> &str {
    key.split(REVISIT).next().unwrap_or(key)
}

/// The number an x key stands for: its value, a revisit's marker dropped.
pub(crate) fn x_number(key: &str) -> Option<f64> {
    x_text(key).parse().ok()
}

/// `connect:` draws one mark per row, so a series that comes back to an x must not share a join
/// key with its earlier visit. Each later visit's x is rewritten to `x`+marker+n in `payload`; the
/// returned domain is the keys in row order.
fn key_revisits(r: &LineResolved, overlays: &[OverlayLayer], payload: &mut Payload) -> Result<Vec<String>, Diagnostic> {
    if r.multiples.is_some() || !overlays.is_empty() {
        return Err(format!("line {:?}: connect does not combine with layers or multiples", r.id).into());
    }
    let mut visits: HashMap<(String, String), usize> = HashMap::new();
    let mut domain = Vec::new();
    let mut seen = HashSet::new();
    for (i, row) in payload.rows.iter_mut().enumerate() {
        let x = match row.get(&r.x) {
            None | Some(Value::Null) => return Err(format!("line {:?}: connect needs an x on every row; row {} has none", r.id, i + 1).into()),
            Some(v) => ::bind::rows::cell_str(Some(v)),
        };
        if x.parse::<f64>().is_err() {
            return Err(format!("line {:?}: connect needs a quantitative x, but row {} has {x:?}", r.id, i + 1).into());
        }
        let series = r.color.as_deref().map(|c| row_str(row, c)).unwrap_or_default();
        let visit = visits.entry((x.clone(), series)).or_default();
        let key = if *visit == 0 { x } else { format!("{x}{REVISIT}{visit}") };
        *visit += 1;
        if seen.insert(key.clone()) {
            domain.push(key.clone());
        }
        // Links and labels read the cell as the query wrote it, not the join key.
        if let Some(raw) = row.insert(r.x.clone(), Value::String(key)) {
            row.insert(::bind::wide::RAW_X.to_string(), raw);
        }
    }
    Ok(domain)
}

/// The x law over the chart's rows, and each distinct x value parsed once.
fn x_axis(r: &LineResolved, payload: &Payload, overlays: &[OverlayLayer], draw_areas: bool) -> Result<XAxis, Diagnostic> {
    let x_field = &r.x;
    let domain_rows = &payload.rows;
    let curve_name = if draw_areas {
        r.style.area_mark.as_ref().and_then(|a| a.curve.as_deref())
    } else {
        r.style.line_mark.curve.as_deref()
    };
    let fam = if draw_areas { "area" } else { "line" };
    // The one x-type law (`::bind::x_type::resolve_cartesian_x_type`) decides the grain
    // and whether x is a category; the labeled-bucket and year rewrites run
    // ahead of it exactly as production's emitters apply them.
    let x_axis = r.style.axis_x.x_axis();
    let law_rows = x_axis.law_rows(&payload.schema.rows, &payload.rows, x_field)?;
    let law = ::bind::x_type::resolve_cartesian_x_type(
        &payload.schema.rows,
        &law_rows,
        x_field,
        &x_axis,
        fam,
        // A multi-measure chart's axis is built without the curve.
        curve_name == Some("step") && r.wide_measures.is_empty(),
        &r.panel_axes.iter().map(|a| a.field.as_str()).collect::<Vec<_>>(),
    )?;
    // The law's rewrite of each labeled bucket or year to its ISO start; the raw label stays the join key.
    let rewritten: HashMap<String, String> = law_rows
        .iter()
        .zip(&payload.rows)
        .map(|(normalized, raw)| (row_str(raw, x_field), row_str(normalized, x_field)))
        .filter(|(raw, normalized)| raw != normalized)
        .collect();
    let rows_rewritten = law_rows.iter().zip(&payload.rows).any(|(normalized, raw)| normalized.get(x_field) != raw.get(x_field));
    // A null x on a date axis is no bucket: production's ordinal scaffold places rows
    // by their bucket and drops the rest, though the row still counts toward the y domain.
    let is_dates = !x_axis.is_nominal()
        && (is_year_shaped(&payload.schema.rows, domain_rows, x_field)?
            || law.vl_type == VegaType::Temporal
            || matches!(::bind::temporal::infer_vega_type(&payload.schema.rows, domain_rows, x_field)?, VegaType::Temporal | VegaType::Ordinal));
    let unit: Option<TimeUnit> = match law.grain {
        ::bind::x_type::Grain::Calendar(tu) => Some(tu),
        _ => None,
    };
    // A time-part axis (`monthofyear`, ...) collapses every date onto the part's own cycle.
    let part: Option<TimePart> = match law.grain {
        ::bind::x_type::Grain::Part(part) => Some(part),
        _ => None,
    };
    // A band x: nominal or ordinal after the x-type law, which a literal `step` flips a
    // calendar grain onto, an authored `axis_x.type: ordinal` forces and a fiscal start
    // flips a year or quarter grain to. `pin_sorted_domain` sorts exactly these; a
    // quantitative or temporal x ignores the sort.
    let is_band = matches!(law.vl_type, VegaType::Nominal | VegaType::Ordinal);
    let mut time = TimeAxis::new(Grain { unit, part, band: is_band }, rewritten);
    let mut domain: Vec<String> = {
        let mut seen = HashSet::new();
        let mut domain = Vec::new();
        for row in domain_rows.iter().filter(|row| !is_dates || row.get(x_field).is_some_and(|v| !v.is_null())) {
            let v = row_str(row, x_field);
            if seen.insert(v.clone()) {
                domain.push(v);
            }
        }
        domain
    };
    // A layer's own x column joins the shared scale, at its place in time whichever order the layer lists it.
    let mut layer_keys: Vec<(String, &str)> = Vec::new();
    for overlay in overlays {
        let layer_x = overlay.x().unwrap_or(x_field.as_str());
        let layer_rows = crate::families::layers::resolve_layer_rows(payload, overlay.query_name(), r.query_name.as_deref(), fam)?;
        let layer_types = crate::families::layers::resolve_layer_types(payload, overlay.query_name(), r.query_name.as_deref(), fam)?;
        let normalized = x_axis.law_rows(layer_types, layer_rows, layer_x)?;
        time.rewrite(
            layer_rows
                .iter()
                .zip(normalized.iter())
                .map(|(raw, normalized)| (row_str(raw, layer_x), row_str(normalized, layer_x)))
                .filter(|(raw, normalized)| raw != normalized),
        );
        layer_keys.extend(layer_rows.iter().filter(|row| row.get(layer_x).is_some_and(|v| !v.is_null())).map(|row| (row_str(row, layer_x), layer_x)));
    }
    // First value no date parses from; a time axis refuses it, any other reads its dates only when all parse.
    let mut unparsed: Option<String> = None;
    for (key, field) in domain.iter().map(|key| (key, x_field.as_str())).chain(layer_keys.iter().map(|(key, field)| (key, *field))) {
        match time.add(key) {
            Ok(()) => {}
            Err(_) if law.vl_type != VegaType::Temporal => {
                unparsed.get_or_insert_with(|| key.clone());
            }
            Err(unreadable) => return Err(unreadable.diagnostic(&r.id, field, fam)),
        }
    }
    if law.vl_type == VegaType::Temporal {
        // A line or area mark draws its vertices along the x it plots, so a temporal axis
        // seats its buckets left to right whatever order the query returned them in.
        time.sort(&mut domain);
    }
    Ok(XAxis { law, is_dates, is_band, rows_rewritten, time, unparsed, domain })
}

/// A quarterly date a fiscal start places inside another quarter's bucket is keyed by the
/// bucket that encloses it (`_enclosing_bucket`); the link still reads the date it carried.
/// `None` when no row moves.
fn rekey_to_enclosing_buckets(r: &LineResolved, payload: &Payload, draw_areas: bool) -> Result<Option<Payload>, String> {
    let curve = if draw_areas { r.style.area_mark.as_ref().and_then(|a| a.curve.as_deref()) } else { r.style.line_mark.curve.as_deref() };
    if payload.rows.is_empty() {
        return Ok(None);
    }
    let normalized = r.style.axis_x.x_axis().law_rows(&payload.schema.rows, &payload.rows, &r.x)?;
    let panel_fields: Vec<&str> = r.panel_axes.iter().map(|a| a.field.as_str()).collect();
    let filled = ::bind::x_type::resolve_filled_x(
        &payload.schema.rows,
        &normalized,
        &r.x,
        &r.style.axis_x.x_axis(),
        if draw_areas { "area" } else { "line" },
        curve == Some("step"),
        &panel_fields,
    )?;
    let (Some(tu @ TimeUnit::YearQuarter), ::bind::x_type::Grain::Calendar(_)) = (filled.filled, filled.resolution.grain) else {
        return Ok(None);
    };
    let fiscal = r.style.axis_x.fiscal_year_start_month;
    Ok(::bind::temporal::rekey_rows(&payload.rows, &r.x, tu, fiscal, Some(::bind::wide::RAW_X)).map(|rows| payload.with_inputs(payload.resolved.clone(), rows)))
}

/// A calendar-bucketed x that resolves an ordinal axis (a `curve: step`'s band
/// axis, `step_band.is_band_step`, an authored `axis_x.type: ordinal`, a fiscal
/// start's year or quarter grain) is gap-filled by production before anything
/// else reads the rows: labeled buckets rewritten to their ISO start, then one
/// row per bucket and panel, in chronological order, the missing ones null in
/// every measure (`gap_fill_ordinal_time_per_panel`). `None` when no fill applies.
fn fill_calendar_buckets(r: &LineResolved, payload: &Payload, draw_areas: bool) -> Result<Option<Payload>, Diagnostic> {
    let curve = if draw_areas { r.style.area_mark.as_ref().and_then(|a| a.curve.as_deref()) } else { r.style.line_mark.curve.as_deref() };
    if payload.rows.is_empty() {
        return Ok(None);
    }
    let axis = &r.style.axis_x;
    let normalized = r.style.axis_x.x_axis().law_rows(&payload.schema.rows, &payload.rows, &r.x)?;
    let panel_fields: Vec<&str> = r.panel_axes.iter().map(|a| a.field.as_str()).collect();
    let mark = if draw_areas { "area" } else { "line" };
    let filled = ::bind::x_type::resolve_filled_x(
        &payload.schema.rows,
        &normalized,
        &r.x,
        &axis.x_axis(),
        mark,
        curve == Some("step"),
        &panel_fields,
    )?;
    let Some(tu) = filled.filled.filter(|_| matches!(filled.resolution.vl_type, VegaType::Nominal | VegaType::Ordinal)) else {
        return Ok(None);
    };
    let fill = axis.fill.as_deref().ok_or("x-axis fill must be resolved before ordinal time-series completion")?;
    // A color field that is itself a partition field is constant within a panel:
    // nothing is left to cross-join over (`gap_fill_ordinal_time_per_panel`).
    let dims: Vec<&str> = r.color.as_deref().into_iter().filter(|c| !panel_fields.contains(c)).collect();
    let mut rows = Vec::with_capacity(normalized.len());
    for panel in ::bind::multiples::regroup(&r.panel_axes, &normalized)? {
        let mut completed =
            ::bind::temporal::complete_ordinal_rows(&panel.rows, &r.x, &dims, tu, fill, axis.fiscal_year_start_month)?;
        // `regroup` strips the partition columns; the pooled rows carry them back.
        for row in &mut completed {
            for (field, value) in panel_fields.iter().zip(&panel.key) {
                row.insert((*field).to_string(), value.clone());
            }
        }
        rows.extend(completed);
    }
    // A stable chronological re-sort of the pooled panels (disjoint ranges concatenate out of order).
    let mut instants = TimeAxis::new(Grain::default(), HashMap::new());
    for row in &rows {
        instants.add(&row_str(row, &r.x)).map_err(|e| e.diagnostic(&r.id, &r.x, mark))?;
    }
    rows.sort_by(|a, b| instants.day(&row_str(a, &r.x)).total_cmp(&instants.day(&row_str(b, &r.x))));
    let cloned = payload.with_inputs(payload.resolved.clone(), rows);
    Ok(Some(cloned))
}

/// A wide (`y: [a, b]`) chart's long form: the rows unfolded once, before any
/// other law runs, the synthetic color field set on `r`, and the sorted,
/// authored-measure-complete series domain with its humanized labels.
struct WideFold {
    payload: Option<Payload>,
    series: Vec<String>,
    labels: HashMap<String, String>,
}

fn unfold_wide(r: &mut LineResolved, payload: &Payload) -> Result<WideFold, String> {
    if r.wide_measures.is_empty() {
        return Ok(WideFold { payload: None, series: Vec::new(), labels: HashMap::new() });
    }
    // A wide chart always renders solid: production's dash encoding lives only
    // in `_apply_line_color_encoding`, which the folded arm never reaches
    // (`emitters/line.py:462`).
    let series = ::bind::wide::wide_series_names(&r.wide_measures, r.color.as_deref(), &payload.rows);
    let cloned = payload
        .with_inputs(payload.resolved.clone(), ::bind::wide::unfold_wide_rows(&payload.rows, &r.wide_measures, r.color.as_deref()))
        .with_row_types(::bind::wide::unfold_wide_types(&payload.schema.rows, &r.wide_measures)?);
    r.series_from_measures = r.color.is_none();
    r.prefold_rows = payload.rows.clone();
    r.link_color = Some(r.color.clone().unwrap_or_else(|| ::bind::wide::WIDE_KEY_FIELD.to_string()));
    r.link_y = r.wide_measures[0].clone();
    r.color = Some(::bind::wide::WIDE_LABEL_FIELD.to_string());
    let labels = display_text::wide_measure_labels(&r.wide_measures, &r.field_labels)?.labels;
    Ok(WideFold { payload: Some(cloned), series, labels })
}

/// `bind::legend`'s warning fed from this payload's bind, for the line or area chart it renders where a legend names the series: the authored
/// `legend.values` against the series the legend lists, the law the engine's bind reads (`series_warning` for an unlayered chart,
/// `layered_warning` for a layered one). Whether a legend names them or the end rail does is the card's width's to settle (`series_on_rail`),
/// which only this bind sees. The warning carries the `path` and `field` its sink reads.
pub fn unresolved_legend_values(payload: &Payload, draw_areas: bool) -> Result<Option<Diagnostic>, Diagnostic> {
    use ::bind::legend::{layered_warning, series_warning, LayerEntry, LayeredBase, SeriesSource};
    let bound = bind_chart(payload, draw_areas, false)?;
    let r = &bound.r;
    let layered = !bound.overlays.is_empty();
    let on_rail = if layered { r.layered_rail(&bound.overlays) } else { r.series_on_rail(false) };
    let Some(authored) = r.legend.values.as_deref().filter(|_| r.legend.visible && !on_rail && (layered || r.color.is_some())) else {
        return Ok(None);
    };
    let chart_id = payload.chart_id()?;
    let wide = !r.wide_measures.is_empty();
    let (warning, field) = if layered {
        if wide {
            return Ok(None);
        }
        let labels = &r.field_labels;
        let mut entries = Vec::with_capacity(bound.overlays.len());
        for overlay in &bound.overlays {
            let rows = crate::families::layers::resolve_layer_rows(payload, overlay.query_name(), r.query_name.as_deref(), "line")?;
            let label = crate::common::axis_title_text(overlay.y(), overlay.label(), labels)?;
            entries.push(LayerEntry { label, y: overlay.y(), legend: overlay.legend(), own_values: overlay.color().and_then(|field| ::bind::layers::own_values_in(rows, field)) });
        }
        let name = crate::common::axis_title_text(&r.y, None, labels)?;
        let color = r.color.as_deref().map(|field| (field, ::bind::rows::color_domain_of(&bound.payload.rows, field)));
        let base = LayeredBase { chart_id, color, name: &name, y: &r.y, quantitative_y: true };
        (layered_warning(&base, Some(authored), &entries, labels)?, Some(r.color.as_deref().unwrap_or(&r.y)))
    } else {
        let dimension = r.link_color.as_deref().filter(|field| *field != ::bind::wide::WIDE_KEY_FIELD);
        let source = match (wide, r.color.as_deref()) {
            (true, _) => SeriesSource::Wide { measures: &r.wide_measures, dimension, rows: &r.prefold_rows, field_labels: &r.field_labels },
            (false, Some(field)) => SeriesSource::Color { field, rows: &bound.payload.rows },
            (false, None) => return Ok(None),
        };
        (series_warning(chart_id, authored, &source)?, if wide { None } else { r.color.as_deref() })
    };
    Ok(warning.map(|warning| {
        let warning = warning.with_sink_param("path", format!("charts.{chart_id}.style.key.legend.values").into());
        match field {
            Some(field) => warning.with_sink_param("field", field.into()),
            None => warning,
        }
    }))
}

/// `bind::plot::missing_periods::detect` fed from this payload's bind, for the line or area chart it renders: the one law the engine's
/// own bind reads, over the rows this chart draws (after its wide fold, bucket rekey and calendar gap fill). `None` where the chart is not
/// on a time scale, piles its series, or carries layers, as the engine's bind gates it.
pub fn missing_periods(payload: &Payload, draw_areas: bool) -> Result<Option<Diagnostic>, Diagnostic> {
    let bound = bind_chart(payload, draw_areas, false)?;
    let r = &bound.r;
    let piled = draw_areas && r.stack.as_deref().is_some_and(|mode| mode != "none");
    if !bound.x.is_dates || bound.x.is_band || piled || !bound.overlays.is_empty() {
        return Ok(None);
    }
    let wide = !r.wide_measures.is_empty();
    let y_names: Vec<&str> = if wide { r.wide_measures.iter().map(String::as_str).collect() } else { vec![r.y.as_str()] };
    // A wide chart's series colors are its measures; its authored dimension is the only color field there is.
    let color = if wide { r.link_color.as_deref().filter(|field| *field != ::bind::wide::WIDE_KEY_FIELD) } else { r.color.as_deref() };
    let panels = r.multiples.iter().flat_map(|multiples| [&multiples.rows, &multiples.columns]).flatten().map(String::as_str);
    let groups: Vec<&str> = panels.chain(color).collect();
    let rows: &[serde_json::Map<String, Value>] = if wide { &r.prefold_rows } else { &bound.payload.rows };
    let series = ::bind::plot::missing_periods::Series { x: r.x.as_str(), groups: &groups, y_fields: &y_names, wide };
    Ok(::bind::plot::missing_periods::detect(payload.chart_id()?, if draw_areas { "area" } else { "line" }, rows, &series, r.style.line_mark.connect == Some(true)))
}
