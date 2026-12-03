//! `style.conditional` on a mark family that draws one mark per row (bar, line, area, scatter, heatmap): production's
//! `resolve_mark_conditional` and the walk each family's draw makes over the rules it returns
//! (`resolve/chart/_conditional.py`). A rule is one predicate beside the leaves of its mark; a row's patch is every
//! matching rule's leaves, the later match winning per leaf and a `default: true` rule firing only when nothing in
//! its column matched ([`crate::conditional::matching`]). A named font in a rule is expanded as production's
//! `expand_named_fonts` does before resolve reads it. The leaves a rule may set are each family's; this module is the
//! one reading of the rest.

use std::collections::HashMap;

use board_model::chart::conditional_formatting::Predicate;
use board_model::facet::{Color, FontWeightValue};
use board_model::style::axis::AxisLabelFontConditional;
use board_model::style::font::NamedFont;
use board_model::style::marks::PointMarkStyleConditional;
use board_model::style::marks::FontStyleConditional;
use column_types::Dataset;
use diagnostic::Diagnostic;
use indexmap::IndexMap;
use serde_json::{Map, Value};

use crate::conditional::{matching, named_font};

/// What a row's matching rules set on its mark, leaf by leaf. A leaf no rule set stays `None`: the static style.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MarkPatch {
    /// The mark's fill: a bar's, an area's or a heatmap cell's `color`, a point's `color`.
    pub color: Option<String>,
    pub opacity: Option<f64>,
    /// The mark's outline: a bar's `border`, a cell's `stroke`.
    pub stroke: Option<String>,
    pub stroke_width: Option<f64>,
    /// A point's `size`, `shape`, `filled`, interior `fill` and ring `stroke_width` (`stroke_width` above).
    pub size: Option<f64>,
    pub shape: Option<String>,
    pub filled: Option<bool>,
    pub fill: Option<String>,
    /// `marks.line.stroke`: the color, width and dash of the line a line or area draws between points. A point's own
    /// `color` and `stroke_width` are separate leaves of the same rule. The dash is parsed when the rules are drawn.
    pub line_color: Option<String>,
    pub line_width: Option<f64>,
    pub line_dash: Option<Vec<f64>>,
    /// `marks.area`: the fill color and opacity of the area a line chart does not draw.
    pub area_color: Option<String>,
    pub area_opacity: Option<f64>,
    /// `marks.text.font`: the mark's value label.
    pub label_color: Option<String>,
    pub label_weight: Option<String>,
}

/// A family's rule: its predicate and the leaves it sets. `fonts` are the leaves common to every family, so a family
/// writes only its own marks.
pub trait Rule: Clone {
    fn predicate(&self) -> &Predicate;
    fn predicate_mut(&mut self) -> &mut Predicate;
    /// The `marks.text.font` the rule sets, if the family has a text mark.
    fn text_font(&self) -> Option<&FontStyleConditional>;
    /// The `axis_x.labels.font` the rule sets.
    fn axis_font(&self) -> Option<&AxisLabelFontConditional>;
    /// The dotted paths of the mark leaves the rule sets (`_patched_properties`); the fonts' are read from the
    /// accessors above.
    fn leaves(&self) -> Vec<&'static str>;
    /// Sets the mark leaves of the rule on `patch`, a later rule overwriting an earlier per leaf.
    fn paint(&self, patch: &mut MarkPatch);
    /// Whether the rule has a mark that restyles the line or the area drawn between points, whichever leaves it sets.
    fn restyles_run(&self) -> bool {
        false
    }
}

/// A rule with its fonts expanded: the label's color and weight and the axis labels' color it sets.
#[derive(Debug, Clone)]
struct Entry<R> {
    rule: R,
    label: (Option<Color>, Option<FontWeightValue>),
    axis_color: Option<Color>,
}

impl<R: Rule> Entry<R> {
    fn leaves(&self) -> Vec<&'static str> {
        let fonts = [
            (self.label.0.is_some(), "marks.text.font.color"),
            (self.label.1.is_some(), "marks.text.font.weight"),
            (self.axis_color.is_some(), "axis_x.labels.font.color"),
        ];
        self.rule.leaves().into_iter().chain(fonts.into_iter().filter_map(|(set, leaf)| set.then_some(leaf))).collect()
    }
}


/// A family's rules with their named fonts expanded (`expand_named_fonts`), which production runs before resolve reads the
/// chart: an unknown font in any rule is the chart's error, matched or not.
#[derive(Debug, Clone)]
pub struct Expanded<R> {
    by_column: IndexMap<String, Vec<Entry<R>>>,
    family: &'static str,
}

/// A family's rules as production resolves them: their fonts expanded and their aggregates computed.
#[derive(Debug, Clone)]
pub struct MarkRules<R> {
    by_column: IndexMap<String, Vec<Entry<R>>>,
    /// A multi-y chart's measures: a rule on one reads only that measure's rows.
    measures: Vec<String>,
    family: &'static str,
}

/// `expand_named_fonts` over a family's rules; an unknown name is `ERR-FONT-UNKNOWN` at the font's authored path under
/// chart `chart`.
pub fn expand<R: Rule>(family: &'static str, chart: &str, rules: &IndexMap<String, Vec<R>>, fonts: &IndexMap<String, NamedFont>) -> Result<Expanded<R>, Diagnostic> {
    let mut by_column = IndexMap::new();
    for (column, column_rules) in rules {
        let mut entries = Vec::new();
        for (i, rule) in column_rules.iter().enumerate() {
            let at = format!("charts.{chart}.style.conditional.{column}[{i}]");
            let label = match rule.text_font() {
                Some(font) => {
                    let named = named_font(font.extends.as_ref(), fonts, &format!("{at}.marks.text.font"))?;
                    (font.color.clone().or_else(|| named.and_then(|named| named.color.clone())), font.weight.clone().or_else(|| named.and_then(|named| named.weight.clone())))
                }
                None => (None, None),
            };
            let axis_color = match rule.axis_font() {
                Some(font) => font.color.clone().or(named_font(font.extends.as_ref(), fonts, &format!("{at}.axis_x.labels.font"))?.and_then(|named| named.color.clone())),
                None => None,
            };
            entries.push(Entry { rule: rule.clone(), label, axis_color });
        }
        by_column.insert(column.clone(), entries);
    }
    Ok(Expanded { by_column, family })
}

/// `resolve_mark_conditional`: the rules after every check production's resolve raises, in its order: the named fonts
/// (`expand_named_fonts`, which runs first), a rule column the query lacks and two columns patching one property, then each rule's aggregate
/// operands over the column's cells. `measures` is a multi-y `y` list: two of its measures may patch the same mark
/// leaf, each on its own marks. The errors are production's `ValueError` text. A family that raises its own error
/// between the checks and the aggregates calls the three stages itself.
pub fn resolve<R: Rule>(
    family: &'static str,
    chart: &str,
    rules: &IndexMap<String, Vec<R>>,
    dataset: &Dataset,
    fonts: &IndexMap<String, NamedFont>,
    measures: &[String],
) -> Result<MarkRules<R>, Diagnostic> {
    let expanded = expand(family, chart, rules, fonts)?;
    expanded.check(&dataset.rows, measures)?;
    expanded.resolve(dataset, measures)
}

impl<R: Rule> Expanded<R> {
    /// The checks of `resolve_mark_conditional` that read the rows' keys and the rules' leaves, column by column. No row means
    /// no column is missing.
    pub fn check(
        &self,
        rows: &[Map<String, Value>],
        measures: &[String],
    ) -> Result<(), Diagnostic> {
        let mut owner: HashMap<&str, &str> = HashMap::new();
        for (column, entries) in &self.by_column {
            if let Some(first) = rows.first().filter(|first| !first.contains_key(column.as_str())) {
                return Err(crate::conditional::missing_column(column, first));
            }
            for leaf in entries.iter().flat_map(Entry::leaves) {
                let first = *owner.entry(leaf).or_insert(column.as_str());
                let shared = !leaf.starts_with("axis_x.") && measures.iter().any(|m| m == first) && measures.iter().any(|m| m == column);
                if first != column && !shared {
                    return Err(Diagnostic::raised_by_resolve(format!("ValueError: style.conditional columns '{first}' and '{column}' both patch {leaf}; rules on two columns may not set the same property")));
                }
            }
        }
        Ok(())
    }

    /// Each rule's aggregate operands computed over its column's cells in `dataset`; a rule over a column holding no value matches
    /// no row, so it is dropped.
    pub fn resolve(self, dataset: &Dataset, measures: &[String]) -> Result<MarkRules<R>, Diagnostic> {
        let mut by_column = IndexMap::new();
        for (column, entries) in &self.by_column {
            let at = format!("style.conditional.{column}");
            let kept = crate::conditional::resolve_column_aggregates(entries, |entry| entry.rule.predicate(), |entry| entry.rule.predicate_mut(), column, dataset, &at)?;
            if !kept.is_empty() {
                by_column.insert(column.clone(), kept);
            }
        }
        Ok(MarkRules { by_column, measures: measures.to_vec(), family: self.family })
    }
}

impl<R: Rule> MarkRules<R> {
    /// Whether `column`'s rules skip the mark drawn for `row`: a multi-y fold draws one mark per measure from one source
    /// row, and a rule on a folded measure restyles that measure's marks only.
    fn other_series(&self, row: &Map<String, Value>, column: &str) -> bool {
        self.measures.iter().any(|m| m == column) && row.get(crate::wide::WIDE_KEY_FIELD).and_then(Value::as_str).is_some_and(|key| key != column)
    }

    /// Every rule that applies to a cell of `column`, in rule order: each match, else the default.
    fn hits<'a>(&self, entries: &'a [Entry<R>], column: &str, cell: Option<&Value>) -> Result<Vec<&'a Entry<R>>, Diagnostic> {
        matching(entries, |entry: &Entry<R>| entry.rule.predicate(), column, cell, self.family)
    }

    /// The patch the rules make to the mark of `row`: every matching rule applies, the later winning per leaf. Rules on two
    /// columns never set one leaf ([`resolve`]), so column order is immaterial.
    pub fn patch(&self, row: &Map<String, Value>) -> Result<MarkPatch, Diagnostic> {
        let mut patch = MarkPatch::default();
        for (column, entries) in &self.by_column {
            if self.other_series(row, column) {
                continue;
            }
            for entry in self.hits(entries, column, row.get(column.as_str()).filter(|cell| !cell.is_null()))? {
                entry.rule.paint(&mut patch);
                patch.label_color = entry.label.0.as_ref().map(|color| color.as_str().to_string()).or(patch.label_color);
                if let Some(weight) = &entry.label.1 {
                    let css = crate::table::css_weight(weight);
                    if !crate::table::VALID_FONT_WEIGHTS.contains(&css.as_str()) {
                        return Err(Diagnostic::refused(format!("{}: conditional font weight {css:?} is not a CSS weight", self.family)));
                    }
                    patch.label_weight = Some(css);
                }
            }
        }
        Ok(patch)
    }

    /// The largest point `size` any rule sets, matched or not (production reserves the reach of the biggest point a datum can draw).
    pub fn point_size_ceiling(&self) -> Option<f64> {
        let sizes = self.by_column.values().flatten().filter_map(|entry| {
            let mut set = MarkPatch::default();
            entry.rule.paint(&mut set);
            set.size
        });
        sizes.reduce(f64::max)
    }

    /// Whether any rule restyles the line or the area drawn between points, matched or not (`sets_segment_style`).
    pub fn restyles_run(&self) -> bool {
        self.by_column.values().flatten().any(|entry| entry.rule.restyles_run())
    }

    /// The first column whose rules color the x-axis labels: an axis that does not draw its labels per value refuses it.
    pub fn label_column(&self) -> Option<&str> {
        self.by_column.iter().find(|(_, entries)| entries.iter().any(|entry| entry.axis_color.is_some())).map(|(column, _)| column.as_str())
    }

    /// The rules that color a time axis' labels, a column at a time in name order, over the source `rows` standing on `row_days`.
    pub fn time_label_rules(&self, family: &'static str, x: &str, rows: &[Map<String, Value>], (row_days, data_unit): (Vec<f64>, Option<crate::temporal::TimeUnit>)) -> crate::bound::TimeLabelRules {
        let mut colored: Vec<&String> = self.by_column.iter().filter(|(_, entries)| entries.iter().any(|entry| entry.axis_color.is_some())).map(|(column, _)| column).collect();
        colored.sort();
        let columns = colored
            .into_iter()
            .map(|column| crate::bound::TimeLabelColumn {
                column: column.clone(),
                rules: self.label_rules(column),
                cells: if column == x { Vec::new() } else { rows.iter().map(|row| (!self.other_series(row, column)).then(|| row.get(column.as_str()).cloned())).collect() },
            })
            .collect();
        crate::bound::TimeLabelRules { x_field: x.to_string(), family, columns, row_days, data_unit }
    }

    /// `column`'s rules as a time axis' labels read them, in rule order: each rule's predicate and the color it paints a label.
    pub fn label_rules(&self, column: &str) -> Vec<(Predicate, Option<String>)> {
        self.by_column.get(column).into_iter().flatten().map(|entry| (entry.rule.predicate().clone(), entry.axis_color.as_ref().map(|color| color.as_str().to_string()))).collect()
    }

    /// The color of each x-axis label that a rule colors, keyed by its category (the labels of an axis that draws one per
    /// category). A rule on the x column tests a label's own value; a rule on another column tests the rows the label
    /// names, which must agree on it, and the later match wins.
    pub fn label_fills(&self, x: &str, categories: &[String], rows: &[Map<String, Value>]) -> Result<HashMap<String, String>, Diagnostic> {
        // A column whose rules color no label is not read: its default rule must not fire for a label it does not color.
        let colored: Vec<(&String, &Vec<Entry<R>>)> = self.by_column.iter().filter(|(_, entries)| entries.iter().any(|entry| entry.axis_color.is_some())).collect();
        let mut fills = HashMap::new();
        if colored.is_empty() {
            return Ok(fills);
        }
        for category in categories {
            let named: Vec<&Map<String, Value>> = rows.iter().filter(|row| crate::rows::row_str(row, x) == *category).collect();
            // The label's value as its rows carry it, so a number category compares as a number.
            let tick = named.first().and_then(|row| row.get(x)).cloned().unwrap_or_else(|| Value::String(category.clone()));
            let mut fill = None;
            for (column, entries) in &colored {
                let cell: Option<&Value> = if *column == x {
                    Some(&tick)
                } else {
                    // A label reads its rows' value of the column only when they all agree: several rows that
                    // disagree would need combining, which a label never does.
                    let mut values = named.iter().filter(|row| !self.other_series(row, column)).map(|row| row.get(column.as_str()));
                    let Some(first) = values.next() else { continue };
                    if values.any(|value| value != first) {
                        return Err(Diagnostic::refused(format!(
                            "{}: the x-axis label {category:?} names several rows whose {column} differs (its period spans several x values, or several series share it), so style.conditional.{column} cannot color it; key the rule on the x column instead",
                            self.family
                        )));
                    }
                    first.filter(|cell| !cell.is_null())
                };
                for entry in self.hits(entries, column, cell)? {
                    fill = entry.axis_color.as_ref().map(|color| color.as_str().to_string()).or(fill);
                }
            }
            if let Some(fill) = fill {
                fills.insert(category.clone(), fill);
            }
        }
        Ok(fills)
    }
}

/// The dotted leaves a point mark's rule body sets (`marks.point`), common to every family that draws points.
pub fn point_leaves(point: Option<&PointMarkStyleConditional>) -> Vec<&'static str> {
    let Some(point) = point else { return Vec::new() };
    [
        (point.size.is_some(), "marks.point.size"),
        (point.color.is_some(), "marks.point.color"),
        (point.shape.is_some(), "marks.point.shape"),
        (point.opacity.is_some(), "marks.point.opacity"),
        (point.filled.is_some(), "marks.point.filled"),
        (point.fill.is_some(), "marks.point.fill"),
        (point.stroke_width.is_some(), "marks.point.stroke_width"),
    ]
    .into_iter()
    .filter_map(|(set, leaf)| set.then_some(leaf))
    .collect()
}

/// Sets a point mark's rule body on `patch`, a later rule overwriting an earlier per leaf.
pub fn paint_point(point: &PointMarkStyleConditional, patch: &mut MarkPatch) {
    patch.size = point.size.or(patch.size);
    patch.color = point.color.as_ref().map(|color| color.as_str().to_string()).or(patch.color.take());
    patch.shape = point.shape.as_ref().map(|shape| shape.as_str().to_string()).or(patch.shape.take());
    patch.opacity = point.opacity.or(patch.opacity);
    patch.filled = point.filled.or(patch.filled);
    patch.fill = point.fill.as_ref().map(|color| color.as_str().to_string()).or(patch.fill.take());
    patch.stroke_width = point.stroke_width.or(patch.stroke_width);
}
