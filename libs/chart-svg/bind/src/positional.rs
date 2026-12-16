//! A cartesian chart's columns, bound the way the engine binds them before it resolves the chart
//! (Python's `bind_channels` and
//! `match_column_refs`): every column reference takes the spelling its query's result has, and a
//! chart naming none of its channels reads the result's shape, dimensions first and the measure last.
//!
//! `rewrite` is the board-wide pass `board::bind` runs first, so the category color plan and every
//! family read a chart whose channels are named. [`bound`] is the per-chart law both it and
//! `bind_chart` call: a chart whose columns cannot bind is that chart's error card, and one with no
//! rows to bind from stays unbound and draws the no-data card.

use std::borrow::Cow;
use std::fmt::Display;

use board_model::board::Board;
use board_model::chart::annotation::Annotation;
use board_model::chart::layer::CartesianLayer;
use board_model::chart::support_table::{SupportTableEntry, SupportTableSpec};
use board_model::chart::{CartesianChartFields, Chart, Columns, LayerQuery};
use board_model::ids::{ChartId, ItemId};
use model_core::{Leaf, Tri};
use board_model::style::style::Style;
use diagnostic::{diag, Diagnostic};
use pyrepr::py_str_repr;

use crate::board::ChartStyles;
use crate::column_refs;
use crate::run::RunResult;

type Shapes = &'static [(usize, &'static [&'static str])];

/// `POSITIONAL_CHANNELS` of bar, line and area.
const CARTESIAN: Shapes = &[(2, &["x", "y"]), (3, &["x", "color", "y"])];
const SCATTER: Shapes = &[(2, &["x", "y"]), (3, &["color", "x", "y"])];
const HEATMAP: Shapes = &[(3, &["x", "y", "color"])];
const HISTOGRAM: Shapes = &[(1, &["x"])];

/// `REQUIRED_CHANNELS`: the channels a chart names together.
const REQUIRED: &[&str] = &["x", "y"];

/// A family's `type:` and its `POSITIONAL_CHANNELS`; `None` for a chart that does not bind by
/// position here (the radial and one-value families bind their own).
fn shapes(chart: &Chart) -> Option<(&'static str, Shapes)> {
    Some(match chart {
        Chart::Bar(_) => ("bar", CARTESIAN),
        Chart::Funnel(_) => ("funnel", CARTESIAN),
        Chart::Line(_) => ("line", CARTESIAN),
        Chart::Area(_) => ("area", CARTESIAN),
        Chart::Scatter(_) => ("scatter", SCATTER),
        Chart::Heatmap(_) => ("heatmap", HEATMAP),
        Chart::Histogram(_) => ("histogram", HISTOGRAM),
        _ => return None,
    })
}

/// The column counts a chart binds by position, each with its channels in column order, by
/// decimal count; empty for a family that does not.
pub fn positional_channels(chart: &Chart) -> std::collections::BTreeMap<String, Vec<String>> {
    shapes(chart).map_or_else(Default::default, |(_, shapes)| {
        shapes
            .iter()
            .map(|(count, channels)| (count.to_string(), channels.iter().map(|c| c.to_string()).collect()))
            .collect()
    })
}

/// The fields every cartesian family shares.
pub fn cartesian(chart: &Chart) -> Option<&CartesianChartFields> {
    shapes(chart)?;
    Some(match chart {
        Chart::Bar(c) | Chart::Histogram(c) | Chart::Funnel(c) => &c.cartesian,
        Chart::Line(c) => &c.cartesian,
        Chart::Area(c) => &c.cartesian,
        Chart::Scatter(c) => &c.cartesian,
        Chart::Heatmap(c) => &c.cartesian,
        _ => return None,
    })
}

fn cartesian_mut(chart: &mut Chart) -> &mut CartesianChartFields {
    match chart {
        Chart::Bar(c) | Chart::Histogram(c) | Chart::Funnel(c) => &mut c.cartesian,
        Chart::Line(c) => &mut c.cartesian,
        Chart::Area(c) => &mut c.cartesian,
        Chart::Scatter(c) => &mut c.cartesian,
        Chart::Heatmap(c) => &mut c.cartesian,
        _ => unreachable!("`shapes` admits only the cartesian families"),
    }
}

/// The columns an unbound chart names for a side use, by field (`SIDE_FIELDS`): an
/// order, a table beside the chart, and a mark label on the chart itself.
fn label_field(field: &Tri<String>) -> Option<&str> {
    match field {
        Tri::Value(field) => Some(field.as_str()),
        _ => None,
    }
}

type StylePatch = <Style as Leaf>::Patch;

fn side_columns<'a>(chart: &'a Chart, own: &'a StylePatch) -> Vec<(&'static str, Vec<&'a str>)> {
    let fields = cartesian(chart).expect("a positional chart is cartesian");
    let sort: Vec<&str> = fields.sort.iter().map(|sort| sort.by.as_str()).collect();
    let table: Vec<&str> = fields
        .support_table
        .iter()
        .flat_map(|spec| spec.entries())
        .filter_map(|entry| match entry {
            SupportTableEntry::Source(e) => e.source.as_deref(),
            SupportTableEntry::Aggregate(e) => e.source.as_deref(),
            SupportTableEntry::PerSeries(e) => e.per_series.as_deref(),
            SupportTableEntry::Percent(e) => e.percent.as_deref(),
            SupportTableEntry::ChangeOfPrevious(e) => e.change_of_previous.as_deref(),
        })
        .collect();
    let charts = &own.charts;
    let labels: Vec<Option<&str>> = match chart {
        Chart::Bar(_) | Chart::Funnel(_) => vec![label_field(&charts.bar.marks.bar.labels.labels.base.field)],
        Chart::Line(_) => vec![label_field(&charts.line.marks.line.labels.base.field), label_field(&charts.line.marks.point.labels.base.field)],
        Chart::Area(_) => vec![label_field(&charts.area.marks.line.labels.base.field), label_field(&charts.area.marks.point.labels.base.field)],
        Chart::Scatter(_) => vec![label_field(&charts.scatter.marks.point.point.labels.base.field)],
        _ => Vec::new(),
    };
    let labels: Vec<&str> = labels.into_iter().flatten().filter(|field| !field.is_empty()).collect();
    let mut out = vec![("sort", sort)];
    if matches!(chart, Chart::Bar(_) | Chart::Funnel(_) | Chart::Line(_) | Chart::Area(_)) {
        out.push(("support_table", table));
    }
    if !matches!(chart, Chart::Heatmap(_) | Chart::Histogram(_)) {
        out.push(("labels", labels));
    }
    out
}

/// The engine's column-reference walk over one chart: each reference replaced by the result column
/// it names (`match_column_refs`). A layer that names its own query reads that query's columns,
/// and keeps its references as authored when the run has none.
struct Respell<'a> {
    public_id: &'a str,
    columns: Vec<&'a str>,
    run: &'a RunResult,
}

impl Respell<'_> {
    fn name(&self, reference: &str, columns: &[&str], path: &str) -> Result<String, Diagnostic> {
        let at = format!("chart {} {path}", py_str_repr(self.public_id));
        column_refs::renamed(reference, columns, &at)
    }

    fn slot<T>(&self, slot: &mut Option<T>, columns: &[&str], path: &str) -> Result<(), Diagnostic>
    where
        T: AsRef<str> + for<'x> TryFrom<&'x str>,
        for<'x> <T as TryFrom<&'x str>>::Error: Display,
    {
        if let Some(value) = slot {
            let name = self.name(value.as_ref(), columns, path)?;
            *value = T::try_from(name.as_str()).map_err(|e| diag::err_internal(format!("a result column {name:?} is not a valid reference: {e}")))?;
        }
        Ok(())
    }

    fn cartesian(&self, fields: &mut CartesianChartFields) -> Result<(), Diagnostic> {
        let columns = &self.columns;
        self.slot(&mut fields.x, columns, "x")?;
        match &mut fields.y {
            Some(Columns::One(y)) => self.channel(y, "y")?,
            Some(Columns::Many(ys)) => {
                for (i, y) in ys.iter_mut().enumerate() {
                    self.channel(y, &format!("y[{i}]"))?;
                }
            }
            None => {}
        }
        self.slot(&mut fields.color, columns, "color")?;
        if let Some(sort) = &mut fields.sort {
            sort.by = self.name(&sort.by, columns, "sort.by")?;
        }
        if let Some(multiples) = &mut fields.multiples {
            self.slot(&mut multiples.rows, columns, "multiples.rows")?;
            self.slot(&mut multiples.columns, columns, "multiples.columns")?;
        }
        let mut labels = indexmap::IndexMap::new();
        for (key, text) in std::mem::take(&mut fields.labels.field_labels) {
            let column = self.name(&key, columns, &format!("field_labels.{key}"))?;
            if labels.insert(column.clone(), (key.clone(), text)).is_some() {
                let (first, _) = &labels[&column];
                return Err(diag::err_column_ref_duplicate(format!("chart {} field_labels", py_str_repr(self.public_id)), first.as_str(), key.as_str(), column.as_str()));
            }
        }
        fields.labels.field_labels = labels.into_iter().map(|(column, (_, text))| (column, text)).collect();
        Ok(())
    }

    fn channel(&self, slot: &mut board_model::facet::Channel, path: &str) -> Result<(), Diagnostic> {
        let name = self.name(slot.as_str(), &self.columns, path)?;
        *slot = board_model::facet::Channel::try_from(name.as_str()).map_err(|e| diag::err_internal(format!("a result column {name:?} is not a valid reference: {e}")))?;
        Ok(())
    }

    fn annotations(&self, annotations: &mut [Annotation]) -> Result<(), Diagnostic> {
        for (i, annotation) in annotations.iter_mut().enumerate() {
            let base = match annotation {
                Annotation::Rule(a) => &mut a.base,
                Annotation::Band(a) => &mut a.base,
                Annotation::Note(a) => &mut a.base,
                Annotation::Trend(a) => &mut a.base,
            };
            self.slot(&mut base.y_column, &self.columns, &format!("annotations[{i}].y_column"))?;
        }
        Ok(())
    }

    fn support_table(&self, table: &mut Option<SupportTableSpec>) -> Result<(), Diagnostic> {
        let Some(SupportTableSpec(table)) = table else { return Ok(()) };
        for (i, entry) in table.entries.iter_mut().flatten().enumerate() {
            let (slot, field) = match entry {
                SupportTableEntry::Source(e) => (&mut e.source, "source"),
                SupportTableEntry::Aggregate(e) => (&mut e.source, "source"),
                SupportTableEntry::PerSeries(e) => (&mut e.per_series, "per_series"),
                SupportTableEntry::Percent(_) | SupportTableEntry::ChangeOfPrevious(_) => continue,
            };
            self.slot(slot, &self.columns, &format!("support_table.entries[{i}].{field}"))?;
        }
        Ok(())
    }

    fn tooltip(&self, tooltip: &mut [board_model::chart::TooltipField]) -> Result<(), Diagnostic> {
        for (i, entry) in tooltip.iter_mut().enumerate() {
            self.channel(&mut entry.column, &format!("tooltip[{i}].column"))?;
        }
        Ok(())
    }

    fn layers(&self, layers: &mut [CartesianLayer]) -> Result<(), Diagnostic> {
        for (i, layer) in layers.iter_mut().enumerate() {
            let (base, y_start) = match layer {
                CartesianLayer::Bar(l) => (&mut l.base, Some(&mut l.y_start)),
                CartesianLayer::Line(l) => (&mut l.base, None),
                CartesianLayer::Area(l) => (&mut l.base, None),
                CartesianLayer::Scatter(l) => (&mut l.base, None),
            };
            let own: Option<Vec<&str>> = match &base.query {
                Some(LayerQuery::Hoisted(query)) => Some(self.run.datasets.get(query).map(|dataset| dataset.rows.first().map(|row| row.keys().map(String::as_str).collect()).unwrap_or_default()).unwrap_or_default()),
                _ => None,
            };
            let columns = own.as_deref().unwrap_or(&self.columns);
            self.slot(&mut base.x, columns, &format!("layers[{i}].x"))?;
            self.slot(&mut base.y, columns, &format!("layers[{i}].y"))?;
            self.slot(&mut base.color, columns, &format!("layers[{i}].color"))?;
            if let Some(y_start) = y_start {
                self.slot(y_start, columns, &format!("layers[{i}].y_start"))?;
            }
        }
        Ok(())
    }
}

/// The channels a cartesian chart names, and the columns outside the set that it pins (`CHANNELS`, `PINNED_FIELDS`), in
/// the order `channel_error` reports them.
fn named_and_pinned(chart: &Chart) -> (Vec<&'static str>, Vec<&'static str>) {
    let fields = cartesian(chart).expect("a positional chart is cartesian");
    let mut named: Vec<&'static str> = [
        fields.x.is_some().then_some("x"),
        fields.y.is_some().then_some("y"),
        fields.color.is_some().then_some("color"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if matches!(chart, Chart::Histogram(_)) {
        named.retain(|channel| *channel == "x");
    }
    let mut pinned: Vec<&'static str> = Vec::new();
    let (pattern, size, shape, y_start, connect, layers, tooltip) = match chart {
        Chart::Bar(c) | Chart::Funnel(c) => (
            c.pattern.pattern.is_some(),
            false,
            false,
            c.y_start.is_some(),
            false,
            !c.layers.is_empty(),
            !c.tooltip.tooltip.is_empty(),
        ),
        Chart::Line(c) => (
            false,
            false,
            false,
            false,
            c.connect.is_some(),
            !c.layers.is_empty(),
            !c.tooltip.tooltip.is_empty(),
        ),
        Chart::Area(c) => (
            c.pattern.pattern.is_some(),
            false,
            false,
            false,
            false,
            !c.layers.is_empty(),
            !c.tooltip.tooltip.is_empty(),
        ),
        Chart::Scatter(c) => (
            false,
            c.size.is_some(),
            c.shape.is_some(),
            false,
            false,
            !c.layers.is_empty(),
            !c.tooltip.tooltip.is_empty(),
        ),
        Chart::Heatmap(c) => (
            c.pattern.pattern.is_some(),
            false,
            false,
            false,
            false,
            false,
            false,
        ),
        _ => (false, false, false, false, false, false, false),
    };
    named.extend(
        [
            pattern.then_some("pattern"),
            size.then_some("size"),
            shape.then_some("shape"),
        ]
        .into_iter()
        .flatten(),
    );
    let multiples = fields.multiples.is_some();
    // `PINNED_FIELDS`: a heatmap pins `multiples` alone, and a histogram none.
    let pins_layered = !matches!(chart, Chart::Heatmap(_) | Chart::Histogram(_));
    pinned.extend(
        [y_start.then_some("y_start"), connect.then_some("connect")]
            .into_iter()
            .flatten(),
    );
    if pins_layered {
        pinned.extend([layers.then_some("layers")].into_iter().flatten());
    }
    if multiples && !matches!(chart, Chart::Histogram(_)) {
        pinned.push("multiples");
    }
    if pins_layered && tooltip {
        pinned.push("tooltip");
    }
    (named, pinned)
}

/// `channel_error` over the chart's own fields, whatever its query returns: a chart naming some of its channels or
/// pinning a column outside the set is `ERR-CHART-CHANNELS-INCOMPLETE`, and one naming nothing with no query has no
/// columns to bind by position, `ERR-CHART-CHANNELS-NO-QUERY`. An unnamed chart with a query binds by position, which needs its columns.
fn channel_error(chart: &Chart, public_id: &str, family: &str) -> Option<Diagnostic> {
    let (named, pinned) = named_and_pinned(chart);
    let required: &[&str] = if matches!(chart, Chart::Histogram(_)) {
        &["x"]
    } else {
        REQUIRED
    };
    if !named.is_empty() || !pinned.is_empty() {
        return diagnostic::channels::incomplete(public_id, family, &named, &pinned, required);
    }
    let has_query = chart.base().and_then(|base| base.query.as_ref()).is_some();
    (!has_query).then(|| {
        diag::err_chart_channels_no_query(
            public_id,
            family,
            diagnostic::channels::names(required, "and"),
        )
    })
}

/// `chart` with its columns bound to its query's result (`bind_channels`): references in the
/// result's spelling, and a chart that names no channel reading the result by position. `None` is
/// a chart with no rows to bind from, which stays unbound and draws the no-data card. The error is
/// the chart's own: a shape no rule takes (`ERR-CHART-CHANNELS-UNBOUND`), or a side column that would
/// otherwise fill a channel (`ERR-CHART-CHANNELS-INCOMPLETE`). Only a cartesian chart is passed.
pub fn bound(chart: &Chart, own: &StylePatch, id: &ChartId, public_id: &str, run: &RunResult) -> Result<Option<Chart>, Diagnostic> {
    let (family, shapes) = shapes(chart).expect("`bound` is called for a cartesian chart");
    if let Some(error) = channel_error(chart, public_id, family) {
        return Err(error);
    }
    // A chart with no `query:` holds no rows (the engine hands it empty data), so it draws the no-data card.
    let Some(query) = crate::hoisted(chart.base().and_then(|base| base.query.as_ref()))? else { return Ok(None) };
    let dataset = run.dataset(query, id)?;
    let columns: Vec<&str> = dataset.rows.first().map(|row| row.keys().map(String::as_str).collect()).unwrap_or_default();
    let respell = Respell { public_id, columns: columns.clone(), run };
    let mut chart = chart.clone();
    respell.cartesian(cartesian_mut(&mut chart))?;
    respell.support_table(&mut cartesian_mut(&mut chart).support_table)?;
    match &mut chart {
        Chart::Bar(c) | Chart::Funnel(c) => {
            respell.slot(&mut c.pattern.pattern, &columns, "pattern")?;
            respell.slot(&mut c.y_start, &columns, "y_start")?;
            respell.slot(&mut c.style.marks.bar.labels.labels.base.field, &columns, "style.marks.bar.labels.field")?;
            respell.annotations(&mut c.annotations)?;
            respell.tooltip(&mut c.tooltip.tooltip)?;
            respell.layers(&mut c.layers)?;
        }
        Chart::Line(c) => {
            respell.slot(&mut c.connect, &columns, "connect")?;
            respell.slot(&mut c.style.marks.line.labels.base.field, &columns, "style.marks.line.labels.field")?;
            respell.slot(&mut c.style.marks.point.labels.base.field, &columns, "style.marks.point.labels.field")?;
            respell.annotations(&mut c.annotations)?;
            respell.tooltip(&mut c.tooltip.tooltip)?;
            respell.layers(&mut c.layers)?;
        }
        Chart::Area(c) => {
            respell.slot(&mut c.pattern.pattern, &columns, "pattern")?;
            respell.slot(&mut c.style.marks.line.labels.base.field, &columns, "style.marks.line.labels.field")?;
            respell.slot(&mut c.style.marks.point.labels.base.field, &columns, "style.marks.point.labels.field")?;
            respell.annotations(&mut c.annotations)?;
            respell.tooltip(&mut c.tooltip.tooltip)?;
            respell.layers(&mut c.layers)?;
        }
        Chart::Scatter(c) => {
            respell.slot(&mut c.size, &columns, "size")?;
            respell.slot(&mut c.shape, &columns, "shape")?;
            respell.slot(&mut c.style.marks.point.point.labels.base.field, &columns, "style.marks.point.labels.field")?;
            respell.annotations(&mut c.annotations)?;
            respell.tooltip(&mut c.tooltip.tooltip)?;
            respell.layers(&mut c.layers)?;
        }
        Chart::Heatmap(c) => respell.slot(&mut c.pattern.pattern, &columns, "pattern")?,
        _ => {}
    }
    // Normalize refuses a chart that names some channels and not the rest, so a chart without `x:` names none.
    if cartesian(&chart).is_some_and(|fields| fields.x.is_some()) {
        return Ok(Some(chart));
    }
    let Some(bound) = column_refs::by_position(public_id, family, shapes, &columns)? else {
        return Ok(None);
    };
    let order = bound.iter().map(|(channel, _)| *channel).collect::<Vec<_>>();
    if order.len() > REQUIRED.len() {
        let measure = columns.last().copied().expect("a bound shape has columns");
        let sided: Vec<&str> = side_columns(&chart, own).into_iter().filter(|(_, named)| named.iter().any(|column| columns.contains(column) && *column != measure)).map(|(field, _)| field).collect();
        if let Some(error) = diagnostic::channels::incomplete(public_id, family, &sided, &[], REQUIRED) {
            return Err(error);
        }
    }
    let attach = |channel: &str| bound.iter().find(|(name, _)| *name == channel).map(|(_, column)| *column);
    let invalid = |column: &str, e: String| diag::err_internal(format!("a result column {column:?} cannot bind a channel: {e}"));
    let fields = cartesian_mut(&mut chart);
    fields.x = attach("x").map(|column| board_model::facet::Channel::try_from(column).map_err(|e| invalid(column, e))).transpose()?;
    fields.y = attach("y").map(|column| board_model::facet::Channel::try_from(column).map(Columns::One).map_err(|e| invalid(column, e))).transpose()?;
    fields.color = attach("color").map(|column| board_model::chart::ColorColumn::try_from(column).map_err(|e| invalid(column, e))).transpose()?;
    Ok(Some(chart))
}

/// `with_bound_channels`' re-slot of the single-series rhythm: a chart that bound a `color:` or several
/// measures paints no one ink, so it gives its slot back and the charts after it move up
/// (`single_series_allocation.allocate`, over the bound board). `styles` is returned as given when no
/// chart lost its slot.
pub fn reslot<'a>(board: &Board, styles: &'a ChartStyles) -> Result<Cow<'a, ChartStyles>, Diagnostic> {
    let order = crate::placements(board);
    let mut ink = Vec::with_capacity(order.len());
    for (_, place, id) in &order {
        let paints_one_ink = styles.rhythm.contains_key(place)
            && !cartesian(crate::board::chart_named(board, id)?).is_some_and(|fields| fields.color.is_some() || matches!(&fields.y, Some(Columns::Many(y)) if y.len() > 1));
        ink.push(paints_one_ink);
    }
    if order.iter().zip(&ink).all(|((_, place, _), ink)| *ink == styles.rhythm.contains_key(place)) {
        return Ok(Cow::Borrowed(styles));
    }
    let mut held: std::collections::BTreeMap<(&ItemId, &ChartId), u32> = std::collections::BTreeMap::new();
    for (slot, (owner, _, id)) in order.iter().zip(&ink).filter(|(_, ink)| **ink).map(|(placement, _)| placement).enumerate() {
        held.insert((owner, id), slot as u32);
    }
    let mut styles = styles.clone();
    styles.rhythm = order.iter().filter_map(|(owner, place, id)| held.get(&(owner, id)).map(|slot| (place.clone(), *slot))).collect();
    Ok(Cow::Owned(styles))
}

/// The board with every cartesian chart's columns bound (`board::bind`'s first pass). A chart that
/// cannot bind is left as authored, and `bind_chart` raises the same error as its card; one
/// with no rows stays unbound for the same reason.
pub fn rewrite<'a>(board: &'a Board, styles: &ChartStyles, run: &RunResult) -> Result<Cow<'a, Board>, Diagnostic> {
    let mut rewritten: Vec<(String, Chart)> = Vec::new();
    for (id, at, chart) in crate::placed_charts(board)? {
        if shapes(chart).is_none() || run.chart_errors.contains_key(id) {
            continue;
        }
        if let Ok(Some(bound)) = bound(chart, styles.own_at(&at)?, id, styles.public_id(id)?, run) {
            if bound != *chart {
                rewritten.push((id.as_str().to_string(), bound));
            }
        }
    }
    if rewritten.is_empty() {
        return Ok(Cow::Borrowed(board));
    }
    let mut board = board.clone();
    for (id, chart) in rewritten {
        board.body.charts.insert(id, chart);
    }
    Ok(Cow::Owned(board))
}
