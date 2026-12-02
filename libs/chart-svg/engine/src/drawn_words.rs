//! A chart's `drawn` line in the text document: what its picture shows (the [`crate::drawn`] record read off its painted nodes)
//! worded for a reader without the picture, beside the facts only the chart's model holds (its annotations, the alignment its
//! author set, how many values its x column holds).

use serde_json::{Map, Value};

use crate::drawn::Record;

/// What the line needs beyond the record: the chart's family, whether a `color` channel splits its marks (its legend names the
/// colors), how many distinct values its x column holds (a category axis that labels fewer says so), its annotations already
/// worded, and a table's columns in paint order, each with the label its header draws and the `align` its author set.
pub struct About<'a> {
    pub family: &'a str,
    pub colored: bool,
    pub x_values: Option<usize>,
    pub annotations: &'a [String],
    pub columns: &'a [(String, Option<String>)],
}

/// Families that draw no title of their own (a KPI's label, a callout's message and a custom chart's template say it elsewhere).
const UNTITLED: [&str; 3] = ["kpi", "callout", "custom"];

/// Families whose marks can carry value labels, so "off" is worth saying.
const LABELED: [&str; 5] = ["bar", "histogram", "line", "area", "scatter"];

/// Families whose x axis has a tick per value it could label, so a thinned axis is worth counting.
const VALUE_PER_TICK: [&str; 4] = ["bar", "line", "area", "heatmap"];

/// An ordered list this long or shorter is stated whole; a longer one by its ends and count.
const IN_ORDER: usize = 15;

/// Unordered lists (cut texts, headers) named before the rest are counted.
const LISTED: usize = 12;

/// Rows set apart named before the rest are counted.
const ROWS_NAMED: usize = 5;

/// The chart's `drawn` line, or `None` when it states nothing. A record missing a key its entry always carries is the error.
pub fn line(record: &Record, about: &About) -> Result<Option<String>, String> {
    let parts = parts(record, about)?;
    Ok((!parts.is_empty()).then(|| parts.join(" | ")))
}

fn text<'a>(record: &'a Record, key: &str) -> Option<&'a str> {
    record.get(key)?.as_str()
}

fn list<'a>(record: &'a Record, key: &str) -> &'a [Value] {
    record.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn object<'a>(record: &'a Record, key: &str) -> Option<&'a Map<String, Value>> {
    record.get(key)?.as_object()
}

fn str_of(value: &Value, key: &str) -> Result<String, String> {
    value.get(key).and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("a drawn record entry has no {key}: {value}"))
}

fn count_of(value: &Value) -> Result<u64, String> {
    value.as_u64().ok_or_else(|| format!("a drawn record count is not a count: {value}"))
}

/// The side an axis sits on, else its name when the record could not read one (`x axis`).
fn side_of<'a>(axes: Option<&'a Map<String, Value>>, name: &'a str) -> &'a str {
    axes.and_then(|a| a.get(name)?.get("side")?.as_str()).unwrap_or(name)
}

fn ranked(items: &[String]) -> Vec<String> {
    items.iter().enumerate().map(|(i, item)| format!("{} {item}", i + 1)).collect()
}

fn in_order(items: &[String]) -> String {
    match items {
        [first, .., last] if items.len() > IN_ORDER => format!("{first} … {last} ({})", items.len()),
        _ => items.join(", "),
    }
}

fn listed(items: &[String]) -> String {
    if items.len() > LISTED {
        format!("{}, +{} more", items[..LISTED].join(", "), items.len() - LISTED)
    } else {
        items.join(", ")
    }
}

fn quoted(items: impl IntoIterator<Item = String>) -> Vec<String> {
    items.into_iter().map(|t| format!("\"{t}\"")).collect()
}

/// `#166534 (dark green)`: a color and its coarse name.
fn colored(hex: &str) -> String {
    match color_name(hex) {
        Some(name) => format!("{hex} ({name})"),
        None => hex.to_string(),
    }
}

/// A coarse, fixed name for a color, from its OKLCH lightness, chroma and hue: low chroma reads black, gray or white;
/// otherwise a hue name, `dark` below a lightness of 0.45 and `light` above 0.82. `None` for a paint that is not a color
/// (a pattern or gradient reference).
pub fn color_name(paint: &str) -> Option<String> {
    let (r, g, b, _) = color::parse_css_color(paint).ok()?;
    let hex = color::rgb01_to_hex(r, g, b);
    let (l, c, h) = color::hex_to_oklch(&hex).ok()?;
    if c < 0.035 {
        return Some(
            match l {
                l if l < 0.25 => "black",
                l if l < 0.45 => "dark gray",
                l if l < 0.75 => "gray",
                l if l < 0.95 => "light gray",
                _ => "white",
            }
            .to_string(),
        );
    }
    let hue = match h {
        h if !(35.0..358.0).contains(&h) => "red",
        h if h < 75.0 => "orange",
        h if h < 110.0 => "yellow",
        h if h < 165.0 => "green",
        h if h < 210.0 => "teal",
        h if h < 270.0 => "blue",
        h if h < 330.0 => "purple",
        _ => "pink",
    };
    let hue = if l < 0.5 && matches!(hue, "orange" | "yellow") { "brown" } else { hue };
    Some(match l {
        l if l < 0.45 && hue != "brown" => format!("dark {hue}"),
        l if l > 0.82 => format!("light {hue}"),
        _ => hue.to_string(),
    })
}

fn parts(record: &Record, about: &About) -> Result<Vec<String>, String> {
    let mut parts = Vec::new();
    if !UNTITLED.contains(&about.family) {
        parts.push(match text(record, "title") {
            Some(title) => format!("title \"{title}\""),
            None => "no title".to_string(),
        });
    }
    if let Some(subtitle) = text(record, "subtitle") {
        parts.push(format!("subtitle \"{subtitle}\""));
    }
    // A chart with nothing to plot draws its placeholder in place of every axis, mark and label.
    if let Some(placeholder) = text(record, "no_data") {
        parts.push(format!("no data (\"{placeholder}\")"));
        return Ok(parts);
    }
    if about.family == "custom" {
        parts.extend(custom(record)?);
        return Ok(parts);
    }
    let axes = object(record, "axes");
    if let Some(axes) = axes {
        let titles: Vec<String> = ["x", "y"]
            .iter()
            .filter_map(|name| {
                let axis = axes.get(*name)?;
                Some(format!("{} axis title \"{}\"", side_of(Some(axes), name), axis.get("title")?.as_str()?))
            })
            .collect();
        if titles.is_empty() && !axes.is_empty() {
            parts.push("axis titles hidden".to_string());
        }
        parts.extend(titles);
    }
    parts.extend(colors(record, about)?);
    if let Some(panels) = record.get("panels").and_then(Value::as_array) {
        let names: Vec<String> = quoted(panels.iter().filter_map(Value::as_str).map(str::to_string));
        parts.push(format!("panels: {}", in_order(&ranked(&names))));
    }
    let category = object(record, "category_ticks");
    if about.family == "bar" {
        let on = |side: &str| category.is_some_and(|c| c.contains_key(side));
        if on("x") != on("y") {
            parts.push(if on("y") { "horizontal bars" } else { "vertical bars" }.to_string());
        }
    }
    parts.extend(ticks(record, about, category)?);
    parts.extend(about.annotations.iter().cloned());
    if LABELED.contains(&about.family) {
        parts.push(value_labels(record)?);
    }
    parts.extend(table(record, about)?);
    let cut: Vec<String> = list(record, "truncated")
        .iter()
        .filter(|c| c.get("column").is_none())
        .map(|c| Ok(format!("{} \"{}\"", str_of(c, "role")?, str_of(c, "text")?)))
        .collect::<Result<_, String>>()?;
    if !cut.is_empty() {
        parts.push(format!("cut short: {}", listed(&cut)));
    }
    Ok(parts)
}

/// One label a custom chart's template drew: its text, anchor point in the drawing box and fill.
struct Label {
    text: String,
    x: f64,
    y: f64,
    color: String,
}

/// A custom chart's drawing: the colors `color_for` handed out, one part per column, in the order the template asked; then labels
/// that line up along a column or row as one ranked list each (`right edge, top to bottom: 1 Pop …`), and the rest ranked in
/// reading order. The ranks are written out because a reader told "top to bottom" still reads a list in the order it expects.
fn custom(record: &Record) -> Result<Vec<String>, String> {
    let mut parts = Vec::new();
    let mut columns: Vec<(Option<&str>, Vec<String>)> = Vec::new();
    for call in list(record, "color_for") {
        let column = call.get("column").and_then(Value::as_str);
        let entry = format!("{} {}", str_of(call, "value")?, colored(&str_of(call, "color")?));
        match columns.iter_mut().find(|(seen, _)| *seen == column) {
            Some((_, entries)) => entries.push(entry),
            None => columns.push((column, vec![entry])),
        }
    }
    for (column, entries) in columns {
        parts.push(format!("{}: {}", column.map_or("color_for".to_string(), |c| format!("color_for {c}")), listed(&entries)));
    }
    let Some(drawing) = record.get("custom") else {
        return Ok(parts);
    };
    let number = |value: &Value, key: &str| value.get(key).and_then(Value::as_f64).ok_or_else(|| format!("a custom drawing has no {key}: {value}"));
    let (width, height) = (number(drawing, "width")?, number(drawing, "height")?);
    let labels = drawing
        .get("labels")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("a custom drawing has no labels: {drawing}"))?
        .iter()
        .map(|l| Ok(Label { text: str_of(l, "text")?, x: number(l, "x")?, y: number(l, "y")?, color: str_of(l, "color")? }))
        .collect::<Result<Vec<Label>, String>>()?;
    let reading = |a: &&Label, b: &&Label| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x));
    // Labels sharing a coordinate to half a pixel line up; the longest lines claim their labels first.
    let lines_up = |key: fn(&Label) -> f64| {
        let mut lines: std::collections::BTreeMap<i64, Vec<usize>> = std::collections::BTreeMap::new();
        for (at, label) in labels.iter().enumerate() {
            lines.entry((key(label) * 2.0).round() as i64).or_default().push(at);
        }
        lines.into_values().filter(|line| line.len() > 1).collect::<Vec<_>>()
    };
    let mut candidates: Vec<(bool, Vec<usize>)> = lines_up(|l| l.x).into_iter().map(|line| (true, line)).collect();
    candidates.extend(lines_up(|l| l.y).into_iter().map(|line| (false, line)));
    candidates.sort_by_key(|(_, line)| std::cmp::Reverse(line.len()));
    let xs: Vec<f64> = labels.iter().map(|l| l.x).collect();
    let ys: Vec<f64> = labels.iter().map(|l| l.y).collect();
    let mut placed = vec![false; labels.len()];
    let mut groups: Vec<(&Label, String)> = Vec::new();
    for (column, line) in candidates {
        let mut members: Vec<&Label> = line.iter().filter(|at| !placed[**at]).map(|at| &labels[*at]).collect();
        if members.len() < 2 {
            continue;
        }
        line.iter().for_each(|at| placed[*at] = true);
        let heading = if column {
            members.sort_by(reading);
            let at = members[0].x;
            match side(at, &xs, width, ("left", "right")) {
                Some(side) => format!("{side} edge, top to bottom"),
                None => format!("labels at x={at:.0}, top to bottom"),
            }
        } else {
            members.sort_by(|a, b| a.x.total_cmp(&b.x));
            let at = members[0].y;
            match side(at, &ys, height, ("top", "bottom")) {
                Some(side) => format!("{side} edge, left to right"),
                None => format!("labels at y={at:.0}, left to right"),
            }
        };
        // A column is sorted in reading order, and a row's labels share its y: either way the first reads first.
        groups.push((members[0], labels_phrase(&heading, &members)));
    }
    groups.sort_by(|a, b| reading(&a.0, &b.0));
    parts.extend(groups.into_iter().map(|(_, phrase)| phrase));
    let mut rest: Vec<&Label> = labels.iter().zip(&placed).filter(|(_, placed)| !**placed).map(|(label, _)| label).collect();
    rest.sort_by(reading);
    if !rest.is_empty() {
        parts.push(labels_phrase("other labels", &rest));
    }
    Ok(parts)
}

/// The edge a line of labels at `at` sits on: the side no other label lies beyond, or for the only line, the half of the drawing
/// box it is in; `None` when labels lie on both sides of it.
fn side<'a>(at: f64, all: &[f64], extent: f64, (low, high): (&'a str, &'a str)) -> Option<&'a str> {
    let first = all.iter().all(|other| at <= other + 0.5);
    let last = all.iter().all(|other| at >= other - 0.5);
    match (first, last) {
        (true, true) => Some(if at > extent / 2.0 { high } else { low }),
        (true, false) => Some(low),
        (false, true) => Some(high),
        (false, false) => None,
    }
}

/// `labels` ranked in the order given, each with its color, or the one color they share after `heading`.
fn labels_phrase(heading: &str, labels: &[&Label]) -> String {
    let shared = labels.iter().all(|l| l.color == labels[0].color);
    let ranked: Vec<String> = labels.iter().enumerate().map(|(i, l)| if shared { format!("{} {}", i + 1, l.text) } else { format!("{} {} {}", i + 1, l.text, colored(&l.color)) }).collect();
    let shared = if shared { format!(" ({})", colored(&labels[0].color)) } else { String::new() };
    format!("{heading}{shared}: {}", in_order(&ranked))
}

/// The legend (edge, title, ranked entries), a color scale, or with neither the marks' own colors; the mark kinds in the
/// order they paint, the last on top, whenever more than one kind draws.
fn colors(record: &Record, about: &About) -> Result<Vec<String>, String> {
    let mut parts = Vec::new();
    let head = |kind: &str, title: Option<&str>| {
        let mut at: Vec<String> = text(record, "legend_edge").map(str::to_string).into_iter().collect();
        at.push(title.map_or("no title".to_string(), |t| format!("title \"{t}\"")));
        format!("{kind} ({})", at.join(", "))
    };
    let legend = list(record, "legend");
    let marks = list(record, "marks");
    let mut kinds: Vec<String> = Vec::new();
    for mark in marks {
        let kind = str_of(mark, "kind")?;
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    if !legend.is_empty() {
        let entries: Vec<String> = legend.iter().map(|e| Ok(format!("{} {}", str_of(e, "value")?, colored(&str_of(e, "color")?)))).collect::<Result<_, String>>()?;
        parts.push(format!("{}: {}", head("legend", text(record, "legend_title")), in_order(&ranked(&entries))));
        if kinds.len() > 1 {
            parts.push(marks_in_order(marks, true)?);
        }
    } else if let Some(scale) = record.get("color_scale") {
        let labels: Vec<&str> = scale.get("labels").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
        if let (Some(first), Some(last)) = (labels.first(), labels.last()) {
            parts.push(format!("{}: \"{first}\" … \"{last}\"", head("color scale", scale.get("title").and_then(Value::as_str))));
        }
    } else if !marks.is_empty() && !about.colored {
        parts.push(marks_in_order(marks, kinds.len() > 1)?);
    }
    Ok(parts)
}

/// `marks: area #166534 (dark green), line #14532d (dark green) on top`: each kind of mark with its color, in the order they
/// paint, the last over the rest.
fn marks_in_order(marks: &[Value], layered: bool) -> Result<String, String> {
    let shown: Vec<String> = marks.iter().map(|m| Ok(format!("{} {}", str_of(m, "kind")?, colored(&str_of(m, "color")?)))).collect::<Result<_, String>>()?;
    Ok(format!("marks: {}{}", listed(&shown), if layered { " on top" } else { "" }))
}

/// Each axis's ticks by the side it sits on: a value axis's first and last label, a category axis's labels in drawn order,
/// and how many of the x column's values it labels when it labels fewer. Two y scales name the series each one carries.
fn ticks(record: &Record, about: &About, category: Option<&Map<String, Value>>) -> Result<Vec<String>, String> {
    let mut parts = Vec::new();
    let axes = object(record, "axes");
    let side = |name| side_of(axes, name);
    let counts = object(record, "tick_counts");
    // The x column's values run along a horizontal bar's y axis.
    let x_axis = if about.family == "bar" && category.is_some_and(|c| c.contains_key("y") && !c.contains_key("x")) { "y" } else { "x" };
    let shown = |name: &str| -> String {
        let drawn = counts.and_then(|c| c.get(name)).and_then(Value::as_u64);
        match (drawn, about.x_values) {
            (Some(n), Some(of)) if name == x_axis && VALUE_PER_TICK.contains(&about.family) && (n as usize) < of => format!(" ({n} of {of} shown)"),
            _ => String::new(),
        }
    };
    let y_axes = list(record, "y_axes");
    if !y_axes.is_empty() {
        let sides: Vec<String> = y_axes
            .iter()
            .map(|a| {
                let series = a.get("title").and_then(Value::as_str).unwrap_or("untitled");
                Ok(format!("{} axis: {series} (\"{}\" … \"{}\")", str_of(a, "side")?, str_of(a, "first")?, str_of(a, "last")?))
            })
            .collect::<Result<_, String>>()?;
        parts.push(sides.join("; "));
    }
    if let Some(value) = object(record, "ticks") {
        for (name, pair) in value {
            if name == "y" && !y_axes.is_empty() {
                continue;
            }
            let pair: Vec<&str> = pair.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            if let [first, last] = pair[..] {
                parts.push(format!("{} axis ticks \"{first}\" … \"{last}\"{}", side(name), shown(name)));
            }
        }
    }
    for (name, tick) in category.into_iter().flatten() {
        let labels: Vec<String> = quoted(tick.get("labels").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string));
        let count = shown(name);
        if !labels.is_empty() && labels.len() <= IN_ORDER {
            parts.push(format!("{} axis: {}{count}", side(name), in_order(&ranked(&labels))));
        } else {
            let total = if count.is_empty() { format!(" ({})", count_of(tick.get("count").unwrap_or(&Value::Null))?) } else { count };
            parts.push(format!("{} axis \"{}\" … \"{}\"{total}", side(name), str_of(tick, "first")?, str_of(tick, "last")?));
        }
    }
    Ok(parts)
}

fn value_labels(record: &Record) -> Result<String, String> {
    if count_of(record.get("value_labels").unwrap_or(&Value::Null))? == 0 {
        return Ok("data labels off".to_string());
    }
    let mut said: Vec<String> = object(record, "value_label_places")
        .into_iter()
        .flatten()
        .map(|(place, n)| {
            let place = match place.as_str() {
                "above" => "above bar",
                "below" => "below bar",
                "inside" => "inside bar",
                _ => "past bar end",
            };
            Ok(format!("{} {place}", count_of(n)?))
        })
        .collect::<Result<_, String>>()?;
    if let Some(n) = record.get("unlabeled_bars").and_then(Value::as_u64) {
        said.push(format!("{n} bar{} unlabeled", if n > 1 { "s" } else { "" }));
    }
    Ok(if said.is_empty() { "data labels on".to_string() } else { format!("data labels on ({})", said.join(", ")) })
}

/// A table's headers when they differ from its columns' labels, each column's alignment where it is not the default or its
/// author set one, spark-only columns, cut and wrapped cells, rows set apart and shaded columns.
fn table(record: &Record, about: &About) -> Result<Vec<String>, String> {
    let headers: Vec<String> = list(record, "headers").iter().filter_map(Value::as_str).map(str::to_string).collect();
    if headers.is_empty() {
        return Ok(Vec::new());
    }
    let mut parts = Vec::new();
    let labels: Vec<&String> = about.columns.iter().map(|(label, _)| label).collect();
    if headers.iter().collect::<Vec<_>>() != labels {
        parts.push(format!("headers: {}", listed(&ranked(&quoted(headers.iter().cloned())))));
    }
    let text_align = object(record, "align");
    let numbers = object(record, "number_align");
    let authored = |i: usize| about.columns.len() == headers.len() && about.columns.get(i).is_some_and(|(_, align)| align.is_some());
    let mut align = Vec::new();
    for (i, header) in headers.iter().enumerate() {
        let side = |of: Option<&'_ Map<String, Value>>| -> Option<String> { of?.get(header)?.as_str().map(str::to_string) };
        if let Some(side) = side(numbers) {
            if side != "right" || authored(i) {
                align.push(format!("{header} numbers {side}"));
            }
        } else if let Some(side) = side(text_align) {
            align.push(format!("{header} {side}"));
        } else if authored(i) {
            align.push(format!("{header} left"));
        }
    }
    if !align.is_empty() {
        parts.push(format!("align: {}", align.join(", ")));
    }
    for spark in list(record, "spark_columns") {
        parts.push(format!("{}: {} spark {}, no numbers", str_of(spark, "column")?, str_of(spark, "kind")?, colored(&str_of(spark, "color")?)));
    }
    let mut fit: Vec<(String, usize, u64)> = Vec::new();
    for cut in list(record, "truncated") {
        let Some(column) = cut.get("column").and_then(Value::as_str) else { continue };
        match fit.iter_mut().find(|(c, ..)| c == column) {
            Some(entry) => entry.1 += 1,
            None => fit.push((column.to_string(), 1, 0)),
        }
    }
    for (column, n) in object(record, "wrapped_cells").into_iter().flatten() {
        let n = count_of(n)?;
        match fit.iter_mut().find(|(c, ..)| c == column) {
            Some(entry) => entry.2 = n,
            None => fit.push((column.clone(), 0, n)),
        }
    }
    for (column, cut, wrapped) in fit {
        let said: Vec<String> = [(cut as u64, "cut"), (wrapped, "wrapped")].iter().filter(|(n, _)| *n > 0).map(|(n, word)| format!("{n} {word}")).collect();
        parts.push(format!("{column}: {}", said.join(", ")));
    }
    let rows = list(record, "row_emphasis");
    for row in rows.iter().take(ROWS_NAMED) {
        let mut how = Vec::new();
        if row.get("bold").and_then(Value::as_bool) == Some(true) {
            how.push("bold".to_string());
        }
        if let Some(cells) = row.get("bold_cells").and_then(Value::as_array) {
            let names: Vec<&str> = cells.iter().filter_map(Value::as_str).collect();
            how.push(format!("{} bold", names.join(", ")));
        }
        if let Some(shade) = row.get("shade").and_then(Value::as_str) {
            how.push(format!("shaded {}", colored(shade)));
        }
        let named = row.get("text").and_then(Value::as_str).map_or(String::new(), |t| format!(" \"{t}\""));
        parts.push(format!("row {}{named} {}", count_of(row.get("row").unwrap_or(&Value::Null))?, how.join(", ")));
    }
    if rows.len() > ROWS_NAMED {
        parts.push(format!("+{} more rows set apart", rows.len() - ROWS_NAMED));
    }
    for shaded in list(record, "shaded_columns") {
        let colors: Vec<String> = shaded.get("colors").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(colored).collect();
        let shade = match &colors[..] {
            [only] => format!("{} shaded {only}", count_of(shaded.get("cells").unwrap_or(&Value::Null))?),
            [low, .., high] => format!("shaded {low}…{high}"),
            [] => continue,
        };
        parts.push(format!("{}: {shade}", str_of(shaded, "column")?));
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn about<'a>(family: &'a str) -> About<'a> {
        About { family, colored: false, x_values: None, annotations: &[], columns: &[] }
    }

    fn record(value: Value) -> Record {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn colors_read_by_a_fixed_hue_and_lightness_name() {
        let names: Vec<Option<String>> = ["#166534", "#14532d", "#86efac", "#E8782A", "#7c3aed", "#2e1065", "#FFFFFF", "#6b7280", "#000000", "#92400e", "#DC2626", "#ec4899", "#0d9488", "#2563eb"].iter().map(|c| color_name(c)).collect();
        assert_eq!(
            names.iter().map(|n| n.as_deref().unwrap_or("-")).collect::<Vec<_>>(),
            ["dark green", "dark green", "light green", "orange", "purple", "dark purple", "white", "gray", "black", "brown", "red", "pink", "teal", "blue"]
        );
        assert_eq!(color_name("url(#grad)"), None);
    }

    #[test]
    fn a_bar_reads_by_screen_side_with_named_colors_and_thinned_ticks() {
        let r = record(json!({
            "title": "Launches",
            "axes": {"x": {"side": "bottom", "title": "Hour"}, "y": {"side": "left"}},
            "marks": [{"kind": "bar", "color": "#E8782A"}],
            "ticks": {"y": ["0", "20"]},
            "category_ticks": {"x": {"first": "0", "last": "20", "count": 5, "labels": ["0", "5", "10", "15", "20"]}},
            "tick_counts": {"x": 5, "y": 3},
            "value_labels": 0,
        }));
        let bar = About { x_values: Some(24), ..about("bar") };
        assert_eq!(
            line(&r, &bar).unwrap().unwrap(),
            "title \"Launches\" | bottom axis title \"Hour\" | marks: bar #E8782A (orange) | vertical bars | left axis ticks \"0\" … \"20\" | bottom axis: 1 \"0\", 2 \"5\", 3 \"10\", 4 \"15\", 5 \"20\" (5 of 24 shown) | data labels off"
        );
    }

    #[test]
    fn layered_marks_read_in_z_order() {
        let r = record(json!({"marks": [{"kind": "area", "color": "#166534"}, {"kind": "line", "color": "#14532d"}], "value_labels": 0}));
        assert_eq!(line(&r, &about("area")).unwrap().unwrap(), "no title | marks: area #166534 (dark green), line #14532d (dark green) on top | data labels off");
    }

    #[test]
    fn a_table_states_authored_alignment_marker_rows_and_its_empty_placeholder() {
        let r = record(json!({
            "headers": ["Family", "Spend"],
            "number_align": {"Spend": "right"},
            "row_emphasis": [{"row": 13, "text": "TOTAL", "bold_cells": ["Family"]}],
        }));
        let columns = [("Family".to_string(), None), ("Spend".to_string(), Some("right".to_string()))];
        let table = About { columns: &columns, ..about("table") };
        assert_eq!(line(&r, &table).unwrap().unwrap(), "no title | align: Spend numbers right | row 13 \"TOTAL\" Family bold");
        let empty = record(json!({"title": "Landings", "no_data": "No results", "axes": {"x": {"side": "bottom", "title": "Outcome"}}}));
        assert_eq!(line(&empty, &about("bar")).unwrap().unwrap(), "title \"Landings\" | no data (\"No results\")");
    }

    #[test]
    fn more_mark_layers_than_are_named_are_counted() {
        let marks: Vec<Value> = (0..14).map(|i| json!({"kind": if i % 2 == 0 { "line" } else { "point" }, "color": "#14532d"})).collect();
        let r = record(json!({"marks": marks, "value_labels": 0}));
        assert!(line(&r, &about("line")).unwrap().unwrap().contains("point #14532d (dark green), +2 more on top"));
    }

    #[test]
    fn an_axis_whose_side_was_not_read_is_named_not_placed() {
        let r = record(json!({"axes": {"x": {"title": "Hour"}}, "ticks": {"x": ["0", "9"]}, "value_labels": 0}));
        assert_eq!(line(&r, &about("scatter")).unwrap().unwrap(), "no title | x axis title \"Hour\" | x axis ticks \"0\" … \"9\" | data labels off");
    }

    #[test]
    fn a_record_missing_an_entry_key_is_the_error() {
        let r = record(json!({"marks": [{"kind": "bar"}], "value_labels": 0}));
        assert!(line(&r, &about("bar")).unwrap_err().contains("no color"));
    }

    #[test]
    fn a_custom_chart_reads_as_its_colors_then_ranked_edges_then_the_rest() {
        let label = |text: &str, x: f64, y: f64, color: &str| json!({"text": text, "x": x, "y": y, "color": color});
        let r = record(json!({
            "value_labels": 0,
            "color_for": [
                {"column": "genre", "value": "Hip-hop", "color": "#40639c"},
                {"column": "genre", "value": "Pop", "color": "#779bc9"},
                {"column": null, "value": "x", "color": "#608470"},
            ],
            "custom": {"width": 600.0, "height": 300.0, "labels": [
                label("Hip-hop", 560.0, 120.0, "#40639c"),
                label("Pop", 560.0, 60.0, "#779bc9"),
                label("100", 40.0, 10.0, "#626366"),
                label("0", 40.0, 250.0, "#626366"),
                label("Jan", 60.0, 280.0, "#626366"),
                label("Dec", 500.0, 280.0, "#626366"),
                label("note", 300.0, 150.0, "#222222"),
            ]},
        }));
        assert_eq!(
            line(&r, &about("custom")).unwrap().unwrap(),
            "color_for genre: Hip-hop #40639c (blue), Pop #779bc9 (blue) | color_for: x #608470 (green) \
             | left edge, top to bottom (#626366 (gray)): 1 100, 2 0 \
             | right edge, top to bottom: 1 Pop #779bc9 (blue), 2 Hip-hop #40639c (blue) \
             | bottom edge, left to right (#626366 (gray)): 1 Jan, 2 Dec \
             | other labels (#222222 (dark gray)): 1 note"
        );
    }
}
