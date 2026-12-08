//! What a painted chart shows, read off its own SVG by the roles the engine stamps, so the text summary states what the
//! picture shows whatever rule produced it.

use std::collections::BTreeMap;

use roxmltree::{Document, Node};
use serde_json::{json, Map, Value};

/// One chart's record: what its picture shows, keyed as [`read`] documents. A key is left out when the
/// chart draws none of it.
pub type Record = Map<String, Value>;

/// Each drawn chart's record, by its `data-chart-id` (the first placement's), read from its printed wrapper, with what its layout
/// `noted` beside it.
pub fn records(nodes: &[scene::Node], noted: &BTreeMap<String, Record>) -> Result<BTreeMap<String, Record>, diagnostic::Diagnostic> {
    fn visit(node: &scene::Node, out: &mut Vec<(String, String)>) {
        if let Some(id) = node.attrs.get("data-chart-id") {
            if !out.iter().any(|(seen, _)| seen == id) {
                out.push((id.to_string(), print::print(std::slice::from_ref(node))));
            }
            return;
        }
        node.children().iter().for_each(|child| visit(child, out));
    }
    let mut printed = Vec::new();
    nodes.iter().for_each(|node| visit(node, &mut printed));
    printed
        .into_iter()
        .map(|(id, svg)| {
            let wrapped = format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{}</svg>", pictured(&svg));
            let mut record = read(&wrapped).map_err(diagnostic::diag::err_internal)?;
            record.extend(noted.get(&id).cloned().unwrap_or_default());
            Ok((id, record))
        })
        .collect()
}

/// `svg` with each character XML 1.0 forbids (a warehouse value can carry one, and `print` passes it through) made legal:
/// a control character as its Unicode control picture (`\u{1f}` reads `␟`), a noncharacter as `�`. The record states it
/// visibly rather than failing the parse.
fn pictured(svg: &str) -> String {
    svg.chars()
        .map(|c| match c {
            '\t' | '\n' | '\r' => c,
            c if (c as u32) < 0x20 => char::from_u32(0x2400 + c as u32).unwrap_or(c),
            '\u{fffe}' | '\u{ffff}' => '\u{fffd}',
            c => c,
        })
        .collect()
}

fn has_class(node: Node, class: &str) -> bool {
    node.attribute("class").is_some_and(|c| c.split_whitespace().any(|c| c == class))
}

fn in_class(node: Node, class: &str) -> bool {
    node.ancestors().any(|a| has_class(a, class))
}

/// The characters a text element paints: every run but its `<title>`.
fn painted_text(node: Node) -> String {
    node.descendants()
        .filter(|n| n.is_text() && !n.ancestors().any(|a| a.has_tag_name("title")))
        .filter_map(|n| n.text())
        .collect::<String>()
        .trim_matches(|c: char| c.is_whitespace() || c == '\u{200b}')
        .to_string()
}

fn texts<'a>(node: Node<'a, 'a>) -> impl Iterator<Item = Node<'a, 'a>> {
    node.descendants().filter(|n| n.has_tag_name("text"))
}

/// The ink a shape paints: its first fill, else its first stroke.
fn ink(node: Node) -> Option<String> {
    let paint = |name: &str| {
        node.descendants()
            .find_map(|n| n.attribute(name).filter(|v| !matches!(*v, "none" | "transparent")).map(str::to_string))
    };
    paint("fill").or_else(|| paint("stroke"))
}

/// `point`, in `node`'s own coordinates, in the drawing's: through every `translate`, `rotate`, `scale`, `skewX`, `skewY` and
/// `matrix` on the node and its ancestors, and each nested `<svg>`'s `x`/`y`. `None` for a transform this reader does not parse.
fn canvas(node: Node, point: (f64, f64)) -> Option<(f64, f64)> {
    let mut at = point;
    for n in node.ancestors() {
        if let Some(t) = n.attribute("transform") {
            let mut ops = Vec::new();
            for op in t.split(')').map(str::trim).filter(|op| !op.is_empty()) {
                let (name, args) = op.split_once('(')?;
                let args = args.split([',', ' ']).filter(|a| !a.is_empty()).map(str::parse::<f64>).collect::<Result<Vec<_>, _>>().ok()?;
                ops.push((name.trim(), args));
            }
            for (name, args) in ops.iter().rev() {
                at = match (*name, args.as_slice()) {
                    ("translate", [x]) => (at.0 + x, at.1),
                    ("translate", [x, y]) => (at.0 + x, at.1 + y),
                    ("scale", [s]) => (at.0 * s, at.1 * s),
                    ("scale", [sx, sy]) => (at.0 * sx, at.1 * sy),
                    ("rotate", [deg]) => turned(at, *deg, (0.0, 0.0)),
                    ("rotate", [deg, cx, cy]) => turned(at, *deg, (*cx, *cy)),
                    ("skewX", [deg]) => (at.0 + at.1 * deg.to_radians().tan(), at.1),
                    ("skewY", [deg]) => (at.0, at.1 + at.0 * deg.to_radians().tan()),
                    ("matrix", [a, b, c, d, e, f]) => (a * at.0 + c * at.1 + e, b * at.0 + d * at.1 + f),
                    _ => return None,
                };
            }
        }
        if n.has_tag_name("svg") && n.parent_element().is_some() {
            at.0 += n.attribute("x").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            at.1 += n.attribute("y").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        }
    }
    Some(at)
}

/// `point` turned `deg` clockwise on screen about `about`.
fn turned(point: (f64, f64), deg: f64, about: (f64, f64)) -> (f64, f64) {
    let (sin, cos) = deg.to_radians().sin_cos();
    let (x, y) = (point.0 - about.0, point.1 - about.1);
    (about.0 + x * cos - y * sin, about.1 + x * sin + y * cos)
}

fn number(node: Node, name: &str) -> Option<f64> {
    node.attribute(name)?.parse().ok()
}

/// A text's anchor point in the drawing's own coordinates.
fn text_at(node: Node) -> Option<(f64, f64)> {
    canvas(node, (number(node, "x")?, number(node, "y")?))
}

/// The box an absolute `M`/`L`/`H`/`V`/`A`/`Z` path covers, by its endpoints; `None`
/// for any other command.
fn path_box(node: Node) -> Option<[f64; 4]> {
    let d = node.attribute("d")?;
    let mut tokens = Vec::new();
    let mut number = String::new();
    for c in d.chars() {
        if c.is_ascii_alphabetic() || c == ',' || c == ' ' || (c == '-' && !number.is_empty() && !number.ends_with('e'))
        {
            if !number.is_empty() {
                tokens.push(std::mem::take(&mut number));
            }
            if c.is_ascii_alphabetic() {
                tokens.push(c.to_string());
            } else if c == '-' {
                number.push(c);
            }
        } else {
            number.push(c);
        }
    }
    if !number.is_empty() {
        tokens.push(number);
    }
    let (mut x, mut y) = (0.0, 0.0);
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    let mut i = 0;
    let arg = |i: usize| -> Option<f64> { tokens.get(i)?.parse().ok() };
    while i < tokens.len() {
        let (step, point) = match tokens[i].as_str() {
            "M" | "L" => (3, Some((arg(i + 1)?, arg(i + 2)?))),
            "H" => (2, Some((arg(i + 1)?, y))),
            "V" => (2, Some((x, arg(i + 1)?))),
            "A" => (8, Some((arg(i + 6)?, arg(i + 7)?))),
            "Z" => (1, None),
            _ => return None,
        };
        if let Some(p) = point {
            (x, y) = p;
            let (cx, cy) = canvas(node, p)?;
            b = [b[0].min(cx), b[1].min(cy), b[2].max(cx), b[3].max(cy)];
        }
        i += step;
    }
    b[0].is_finite().then_some(b)
}

/// The distinct colors of the data marks, in paint order: bars, points and slices by
/// fill, lines by stroke. Hover bands and legend swatches are not marks.
fn mark_inks(doc: &Document) -> Vec<Value> {
    // A knockout halo strokes in the background's color under its line: not a mark.
    let backgrounds: Vec<String> = doc
        .descendants()
        .filter(|n| n.has_tag_name("svg"))
        .filter_map(|svg| svg.children().find(Node::is_element).filter(|c| c.has_tag_name("rect")))
        .filter_map(|rect| rect.attribute("fill").map(str::to_ascii_lowercase))
        .collect();
    let mut inks: Vec<(&str, String)> = Vec::new();
    for n in doc.descendants().filter(|n| n.is_element() && !in_class(*n, "hover_band_marks")) {
        let marked = |class: &str| n.has_tag_name("path") && in_class(n, class) && in_class(n, "role-mark");
        let (kind, color) = match n.attribute("data-dct-role") {
            Some("bar") => ("bar", n.attribute("fill")),
            Some("point") => ("point", n.attribute("fill")),
            Some("arc") => ("slice", n.attribute("fill")),
            _ if marked("mark-area") => ("area", n.attribute("fill")),
            _ if marked("mark-line") => ("line", n.attribute("stroke")),
            _ => continue,
        };
        let painted =
            |c: &&str| !matches!(*c, "none" | "transparent") && !backgrounds.contains(&c.to_ascii_lowercase());
        if let Some(color) = color.filter(painted) {
            if !inks.iter().any(|(k, c)| *k == kind && c == color) {
                inks.push((kind, color.to_string()));
            }
        }
    }
    inks.into_iter().map(|(kind, color)| json!({"kind": kind, "color": color})).collect()
}

/// The legend's entries in drawn order, each label with the swatch drawn before it.
fn legend(doc: &Document) -> Vec<Value> {
    let mut entries = Vec::new();
    let mut swatch: Option<String> = None;
    for node in doc.descendants() {
        if has_class(node, "role-legend-symbol") {
            swatch = ink(node);
        } else if has_class(node, "role-legend-label") {
            if let Some(color) = swatch.take() {
                entries.push(json!({"value": painted_text(node), "color": color}));
            }
        }
    }
    entries
}

/// The tick labels of the first axis drawn on each side, by its `data-dct-role`
/// (`x` or `y`, where it is drawn), and whether its caption names a quantitative
/// scale (`axis_unit`'s rule).
fn axes<'a>(doc: &'a Document<'a>) -> Vec<(String, bool, Vec<Node<'a, 'a>>)> {
    let mut sides: Vec<(String, bool, Vec<Node>)> = Vec::new();
    for axis in doc.descendants() {
        let Some(side) = axis.attribute("data-dct-role").and_then(|r| r.strip_suffix("-axis")) else {
            continue;
        };
        if sides.iter().any(|(s, ..)| s == side) {
            continue;
        }
        let caption = axis.attribute("aria-label").unwrap_or_default();
        let quantitative = ["linear scale", "log scale", "pow scale", "sqrt scale", "symlog scale"].iter().any(|s| caption.contains(s));
        let labels = texts(axis).filter(|n| !in_class(*n, "role-axis-title") && !painted_text(*n).is_empty()).collect();
        sides.push((side.to_string(), quantitative, labels));
    }
    sides
}

/// An x axis's labels on its first row only: a time axis's second row (the year under
/// `Jan`) is a heading, not a tick.
fn first_row<'a>(side: &str, labels: &[Node<'a, 'a>]) -> Vec<Node<'a, 'a>> {
    let row = labels.first().and_then(|n| number(*n, "y"));
    labels.iter().copied().filter(|n| side != "x" || number(*n, "y") == row).collect()
}

/// Each axis with the title it draws and the side of the plot it sits on, read against the other axis's labels: an `x`
/// axis is `top` when its labels sit above every `y` label, else `bottom`; a `y` axis is `right` when its labels sit right
/// of every `x` label, else `left`. Without both axes' labels the side is not read.
fn axis_frame<'a>(axes: &[(String, bool, Vec<Node<'a, 'a>>)], doc: &'a Document<'a>) -> Map<String, Value> {
    let points = |side: &str| -> Vec<(f64, f64)> {
        axes.iter().find(|(s, ..)| s == side).map(|(.., labels)| labels.iter().filter_map(|n| text_at(*n)).collect()).unwrap_or_default()
    };
    let (x, y) = (points("x"), points("y"));
    let fold = |v: &mut dyn Iterator<Item = f64>, max: bool| {
        v.fold(if max { f64::NEG_INFINITY } else { f64::INFINITY }, if max { f64::max } else { f64::min })
    };
    let mut frame = Map::new();
    for axis in doc.descendants() {
        let Some(name) = axis.attribute("data-dct-role").and_then(|r| r.strip_suffix("-axis")) else { continue };
        if frame.contains_key(name) || !matches!(name, "x" | "y") {
            continue;
        }
        let mut entry = json!({});
        if !x.is_empty() && !y.is_empty() {
            entry["side"] = json!(match name {
                "x" if fold(&mut x.iter().map(|p| p.1), true) < fold(&mut y.iter().map(|p| p.1), false) => "top",
                "x" => "bottom",
                _ if fold(&mut y.iter().map(|p| p.0), false) > fold(&mut x.iter().map(|p| p.0), true) => "right",
                _ => "left",
            });
        }
        let title = axis.descendants().find(|n| has_class(*n, "role-axis-title")).map(painted_text).filter(|t| !t.is_empty());
        if let Some(title) = title {
            entry["title"] = json!(title);
        }
        frame.insert(name.to_string(), entry);
    }
    frame
}

/// The text a chart draws as its `kind` (`title`, `subtitle`): the first text so stamped. A small-multiples panel's title is a group, not the chart's.
fn authored_text(doc: &Document, kind: &str) -> Option<String> {
    doc.descendants()
        .filter(|n| n.attribute("data-authored-kind") == Some(kind))
        .find(|n| n.has_tag_name("text") || !has_class(*n, "role-title-text"))
        .map(painted_text)
        .filter(|t| !t.is_empty())
}

/// Which edge of the plot the legend sits on, read against the tick labels: below
/// every x tick label is `bottom`, right of every tick label `right`, above every y
/// tick label `top`, left of every tick label `left`. `None` without both axes, or
/// for a legend among the tick labels.
fn legend_edge<'a>(doc: &'a Document<'a>, axes: &[(String, bool, Vec<Node<'a, 'a>>)]) -> Option<&'static str> {
    let label = doc.descendants().find(|n| has_class(*n, "role-legend-label")).and_then(|g| texts(g).next())?;
    let (lx, ly) = text_at(label)?;
    let points = |side: &str| -> Option<Vec<(f64, f64)>> {
        axes.iter().find(|(s, ..)| s == side)?.2.iter().map(|n| text_at(*n)).collect()
    };
    let (x_axis, y_axis) = (points("x")?, points("y")?);
    let all = || x_axis.iter().chain(&y_axis);
    let max = |v: &mut dyn Iterator<Item = f64>| v.fold(f64::NEG_INFINITY, f64::max);
    let min = |v: &mut dyn Iterator<Item = f64>| v.fold(f64::INFINITY, f64::min);
    Some(if ly > max(&mut x_axis.iter().map(|p| p.1)) {
        "bottom"
    } else if lx > max(&mut all().map(|p| p.0)) {
        "right"
    } else if ly < min(&mut y_axis.iter().map(|p| p.1)) {
        "top"
    } else if lx < min(&mut all().map(|p| p.0)) {
        "left"
    } else {
        return None;
    })
}

/// A table's column headers in drawn order.
fn headers(doc: &Document) -> Vec<String> {
    doc.descendants()
        .filter(|n| n.has_tag_name("text") && n.attribute("data-dct-role") == Some("table-header"))
        .map(painted_text)
        .collect()
}

/// Each table column whose text cells paint other than left, by header: a cell's
/// anchor is its own `text-anchor` or its first line's, read from the first row that
/// draws one. A number cell (`data-value`) is left out: numbers always align on one
/// midpoint, whatever the column says.
fn align(doc: &Document, headers: &[String]) -> Map<String, Value> {
    let mut anchors: Vec<Option<String>> = vec![None; headers.len()];
    for cell in doc
        .descendants()
        .filter(|n| n.attribute("data-dct-role") == Some("table-cell") && n.attribute("data-value").is_none())
    {
        let Some(slot) =
            cell.attribute("data-col").and_then(|c| c.parse::<usize>().ok()).and_then(|c| anchors.get_mut(c))
        else {
            continue;
        };
        if slot.is_none() {
            let line = cell.children().find(|c| c.has_tag_name("tspan"));
            let anchor = cell.attribute("text-anchor").or_else(|| line.and_then(|l| l.attribute("text-anchor")));
            *slot = Some(anchor.unwrap_or("start").to_string());
        }
    }
    headers
        .iter()
        .zip(anchors)
        .filter_map(|(header, anchor)| {
            let side = match anchor.as_deref() {
                Some("middle") => "center",
                Some("end") => "right",
                _ => return None,
            };
            Some((header.clone(), json!(side)))
        })
        .collect()
}

/// Each table column drawn with no text in any row, only a spark or bar, by header:
/// a row's cells paint in column order, a text cell naming its column (`data-col`)
/// and a spark cell taking the column after the cell before it.
fn spark_columns(doc: &Document, headers: &[String]) -> Vec<Value> {
    let mut texted = vec![false; headers.len()];
    let mut sparks: Vec<Option<(&str, String)>> = vec![None; headers.len()];
    for row in doc.descendants().filter(|n| has_class(*n, "dbt-table-row")) {
        let mut col: Option<usize> = None;
        for cell in row.children().filter(Node::is_element) {
            if cell.has_tag_name("text") {
                col = cell.attribute("data-col").and_then(|c| c.parse().ok());
                if let Some(c) = col.filter(|c| *c < texted.len()) {
                    texted[c] = true;
                }
            } else if cell.has_tag_name("g") {
                let c = col.map_or(0, |c| c + 1);
                col = Some(c);
                let shape = cell
                    .descendants()
                    .find(|n| n.has_tag_name("polyline") || n.has_tag_name("rect") || n.has_tag_name("path"));
                if let (Some(shape), Some(slot)) = (shape, sparks.get_mut(c)) {
                    let kind = if shape.has_tag_name("rect") { "bar" } else { "line" };
                    if let (None, Some(color)) = (&slot, ink(shape)) {
                        *slot = Some((kind, color));
                    }
                }
            }
        }
    }
    headers
        .iter()
        .zip(sparks)
        .zip(texted)
        .filter_map(|((header, spark), texted)| {
            let (kind, color) = spark.filter(|_| !texted)?;
            Some(json!({"column": header, "kind": kind, "color": color}))
        })
        .collect()
}

/// Every text the engine cut short, which carries its full text in a `<title>`; a table cell names its column's header.
fn truncated(doc: &Document, headers: &[String]) -> Vec<Value> {
    doc.descendants()
        .filter(|n| n.has_tag_name("text"))
        .filter_map(|n| {
            let text = painted_text(n);
            let cut = n.children().any(|c| c.has_tag_name("title"));
            if !cut {
                return None;
            }
            let mut entry = json!({"role": text_role(n), "text": text});
            let column = n.attribute("data-col").and_then(|c| c.parse::<usize>().ok()).and_then(|c| headers.get(c));
            if let Some(header) = column {
                entry["column"] = json!(header);
            }
            Some(entry)
        })
        .collect()
}

/// The role a text plays: its own or its nearest group's `data-dct-role`, else its
/// nearest `role-*` class other than the generic mark one.
fn text_role(node: Node) -> String {
    node.ancestors()
        .find_map(|n| {
            n.attribute("data-dct-role").map(str::to_string).or_else(|| {
                n.attribute("class")?
                    .split_whitespace()
                    .find(|c| c.starts_with("role-") && *c != "role-mark")
                    .map(|c| c.trim_start_matches("role-").to_string())
            })
        })
        .unwrap_or_else(|| "text".to_string())
}

/// A table cell's anchor as a side: its own `text-anchor`, else its first line's.
fn cell_side(cell: Node) -> &'static str {
    let line = cell.children().find(|c| c.has_tag_name("tspan"));
    match cell.attribute("text-anchor").or_else(|| line.and_then(|l| l.attribute("text-anchor"))) {
        Some("middle") => "center",
        Some("end") => "right",
        _ => "left",
    }
}

/// The lines a cell wraps onto: its runs at distinct heights.
fn cell_lines(cell: Node) -> Vec<String> {
    let mut lines: Vec<(Option<&str>, String)> = Vec::new();
    for run in cell.children().filter(|c| c.has_tag_name("tspan")) {
        let y = run.attribute("y");
        match lines.last_mut() {
            Some((last, text)) if *last == y || y.is_none() => text.push_str(&painted_text(run)),
            _ => lines.push((y, painted_text(run))),
        }
    }
    if lines.is_empty() {
        return vec![painted_text(cell)];
    }
    lines.into_iter().map(|(_, t)| t).collect()
}

/// A table body cell: its column, its node, and the fill painted behind it alone.
struct Cell<'a> {
    col: usize,
    node: Node<'a, 'a>,
    fill: Option<String>,
}

/// Each body row's number (from 1), whether it carries a row role, the fill behind the
/// whole row, and its text cells. A filled `<rect>` taller than a rule and as wide as
/// the widest any row paints backs the whole row; a narrower one painted just before a
/// cell backs that cell alone.
fn table_rows<'a>(doc: &'a Document<'a>) -> Vec<(usize, bool, Option<String>, Vec<Cell<'a>>)> {
    let fills = |row: Node<'a, 'a>| {
        row.children().filter(|n| n.has_tag_name("rect") && number(*n, "height").is_some_and(|h| h > 1.0))
    };
    let row_nodes: Vec<Node> = doc.descendants().filter(|n| has_class(*n, "dbt-table-row")).collect();
    let widest = row_nodes.iter().flat_map(|r| fills(*r)).filter_map(|n| number(n, "width")).fold(0.0, f64::max);
    let spans_row = |n: Node| number(n, "width").is_some_and(|w| w >= 0.95 * widest);
    let mut rows = Vec::new();
    for row in row_nodes {
        let row_number =
            row.attribute("data-dbt-row").and_then(|r| r.parse::<usize>().ok()).map_or(rows.len() + 1, |r| r + 1);
        let row_fill = fills(row).find(|n| spans_row(*n)).and_then(|n| n.attribute("fill")).map(str::to_string);
        let children: Vec<Node> = row.children().filter(Node::is_element).collect();
        let mut cells = Vec::new();
        for (i, child) in children.iter().enumerate() {
            if child.attribute("data-dct-role") != Some("table-cell") {
                continue;
            }
            let Some(col) = child.attribute("data-col").and_then(|c| c.parse().ok()) else { continue };
            let behind = i
                .checked_sub(1)
                .map(|j| children[j])
                .filter(|n| n.has_tag_name("rect") && number(*n, "height").is_some_and(|h| h > 1.0) && !spans_row(*n));
            cells.push(Cell { col, node: *child, fill: behind.and_then(|n| n.attribute("fill")).map(str::to_string) });
        }
        rows.push((row_number, row.attribute("data-dbt-row-role").is_some(), row_fill, cells));
    }
    rows
}

/// The fill most of a row's cells share, when more than half do.
fn row_shade(cells: &[Cell]) -> Option<String> {
    let fills: Vec<&String> = cells.iter().filter_map(|c| c.fill.as_ref()).collect();
    fills.iter().find(|f| 2 * fills.iter().filter(|g| g == f).count() > cells.len()).map(|f| (*f).clone())
}

/// Each number column's side, by header: numbers sit on one right-anchored midpoint
/// unless the column moves them.
fn number_align(doc: &Document, headers: &[String]) -> Map<String, Value> {
    let mut sides: Vec<Option<&str>> = vec![None; headers.len()];
    for cell in doc
        .descendants()
        .filter(|n| n.attribute("data-dct-role") == Some("table-cell") && n.attribute("data-value").is_some())
    {
        if let Some(slot @ None) =
            cell.attribute("data-col").and_then(|c| c.parse::<usize>().ok()).and_then(|c| sides.get_mut(c))
        {
            *slot = Some(cell_side(cell));
        }
    }
    headers.iter().zip(sides).filter_map(|(h, side)| Some((h.clone(), json!(side?)))).collect()
}

/// How many cells of each column wrap onto more than one line, by header.
fn wrapped_cells(rows: &[(usize, bool, Option<String>, Vec<Cell>)], headers: &[String]) -> Map<String, Value> {
    let mut counts: Vec<u64> = vec![0; headers.len()];
    for cell in rows.iter().flat_map(|r| &r.3) {
        if cell_lines(cell.node).len() > 1 {
            if let Some(n) = counts.get_mut(cell.col) {
                *n += 1;
            }
        }
    }
    headers.iter().zip(counts).filter(|(_, n)| *n > 0).map(|(h, n)| (h.clone(), json!(n))).collect()
}

/// Each row drawn apart from the body: every cell bold, or shaded by a row rule (most
/// cells' own fill) or by its role's fill. A plain row's own fill is the stripe.
fn row_emphasis(rows: &[(usize, bool, Option<String>, Vec<Cell>)], headers: &[String]) -> Vec<Value> {
    rows.iter()
        .filter_map(|(number, role, row_fill, cells)| {
            let heavy = |c: &&Cell| matches!(c.node.attribute("font-weight"), Some("bold" | "600" | "700" | "800" | "900"));
            let bold = !cells.is_empty() && cells.iter().all(|c| heavy(&c));
            // A row a marker cell sets apart (a bold `TOTAL`) names that cell's column.
            let bold_cells: Vec<&String> =
                if bold { Vec::new() } else { cells.iter().filter(heavy).filter_map(|c| headers.get(c.col)).collect() };
            let shade = row_shade(cells).or_else(|| row_fill.clone().filter(|_| *role));
            if !bold && bold_cells.is_empty() && shade.is_none() {
                return None;
            }
            let mut entry = json!({"row": number, "text": cells.first().map(|c| cell_lines(c.node).join(" "))});
            if bold {
                entry["bold"] = json!(true);
            }
            if !bold_cells.is_empty() {
                entry["bold_cells"] = json!(bold_cells);
            }
            if let Some(shade) = shade {
                entry["shade"] = json!(shade);
            }
            Some(entry)
        })
        .collect()
}

/// Each column whose cells carry their own fill apart from their row's shade (a heat
/// scale, a column rule), by header: how many, and the distinct fills from the lowest
/// value's to the highest's (row order where a cell holds no number).
fn shaded_columns(rows: &[(usize, bool, Option<String>, Vec<Cell>)], headers: &[String]) -> Vec<Value> {
    let mut by_col: Vec<Vec<(f64, String)>> = vec![Vec::new(); headers.len()];
    for (i, (_, _, _, cells)) in rows.iter().enumerate() {
        let shade = row_shade(cells);
        for cell in cells {
            let Some(fill) = cell.fill.clone().filter(|f| Some(f) != shade.as_ref()) else { continue };
            let value = number(cell.node, "data-value").unwrap_or(i as f64);
            if let Some(col) = by_col.get_mut(cell.col) {
                col.push((value, fill));
            }
        }
    }
    headers
        .iter()
        .zip(by_col)
        .filter(|(_, cells)| !cells.is_empty())
        .map(|(header, mut cells)| {
            cells.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut colors: Vec<String> = Vec::new();
            for (_, c) in &cells {
                if !colors.contains(c) {
                    colors.push(c.clone());
                }
            }
            json!({"column": header, "cells": cells.len(), "colors": colors})
        })
        .collect()
}

/// The placeholder a chart with nothing to plot draws in its plot box: the headline,
/// then the filters that reach it, joined by ` · `.
fn no_data(doc: &Document) -> Option<String> {
    let line = |key: &str| {
        doc.descendants()
            .find(|n| n.has_tag_name("text") && n.attribute("data-authored-kind") == Some(key))
            .map(painted_text)
    };
    let headline = line("no_results")?;
    Some(match line("no_results_filters") {
        Some(filters) => format!("{headline} \u{b7} {filters}"),
        None => headline,
    })
}

/// A continuous color legend: the gradient bar's title (the last text painted before
/// it among its siblings; a bottom legend paints its gradient's `<defs>` between them)
/// and its labels in drawn order.
fn color_scale(doc: &Document) -> Option<Value> {
    let bar = doc.descendants().find(|n| {
        n.has_tag_name("rect")
            && n.attribute("fill").is_some_and(|f| f.starts_with("url(#"))
            && n.parent().is_some_and(|p| p.children().any(|c| has_class(c, "role-legend-label")))
    })?;
    let parent = bar.parent()?;
    let labels: Vec<String> =
        parent.children().filter(|c| has_class(*c, "role-legend-label")).flat_map(texts).map(painted_text).collect();
    let title = bar.prev_siblings().find(|n| n.has_tag_name("text")).map(painted_text);
    let mut scale = json!({"labels": labels});
    if let Some(title) = title.filter(|t| !t.is_empty()) {
        scale["title"] = json!(title);
    }
    Some(scale)
}

/// The panel titles of a chart drawn as small multiples, in drawn order: each panel's
/// title is its own title group. One title is the chart's, not a panel's.
fn panels(doc: &Document) -> Vec<String> {
    let titles: Vec<String> = doc
        .descendants()
        .filter(|n| n.has_tag_name("g") && has_class(*n, "role-title-text"))
        .map(painted_text)
        .filter(|t| !t.is_empty())
        .collect();
    if titles.len() > 1 {
        titles
    } else {
        Vec::new()
    }
}

/// Each y axis of a chart with two, left then right: its side, the series its caption
/// titles it with, and its first and last tick label. Small multiples draw an axis per
/// panel, not two scales, so a chart with panels has none here.
fn y_axes(doc: &Document) -> Vec<Value> {
    let mut axes: Vec<(f64, Value)> = doc
        .descendants()
        .filter(|n| n.attribute("data-dct-role") == Some("y-axis"))
        .filter_map(|axis| {
            let labels: Vec<Node> =
                texts(axis).filter(|n| !in_class(*n, "role-axis-title") && !painted_text(*n).is_empty()).collect();
            let x = labels.first().and_then(|n| text_at(*n))?.0;
            let caption = axis.attribute("aria-label").unwrap_or_default();
            let title = caption.split_once("titled '").and_then(|(_, rest)| rest.split_once("' for")).map(|(t, _)| t);
            let mut entry = json!({
                "first": painted_text(*labels.first()?),
                "last": painted_text(*labels.last()?),
            });
            if let Some(title) = title {
                entry["title"] = json!(title);
            }
            Some((x, entry))
        })
        .collect();
    if axes.len() != 2 || !panels(doc).is_empty() {
        return Vec::new();
    }
    axes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let last = axes.len() - 1;
    axes.into_iter()
        .enumerate()
        .map(|(i, (_, mut entry))| {
            entry["side"] = json!(if i == last { "right" } else { "left" });
            entry
        })
        .collect()
}

/// Where each value label sits against the bar it names (the bar with its
/// `aria-label`): `above`/`below` it on a vertical bar, `beyond` its end on a
/// horizontal one, else `inside`. A label naming no bar is not placed.
fn label_places<'a>(doc: &'a Document<'a>, labels: &[Node<'a, 'a>]) -> Map<String, Value> {
    let bars: Vec<(&str, [f64; 4])> = doc
        .descendants()
        .filter(|n| n.attribute("data-dct-role") == Some("bar") && !in_class(*n, "hover_band_marks"))
        .filter_map(|n| Some((n.attribute("aria-label")?, path_box(n)?)))
        .collect();
    let mut places = Map::new();
    for label in labels {
        let Some((name, (x, y))) = label.attribute("aria-label").zip(text_at(*label)) else {
            continue;
        };
        let Some((_, [left, top, right, bottom])) = bars.iter().find(|(n, _)| *n == name) else {
            continue;
        };
        let place = if (*left..=*right).contains(&x) {
            if y <= *top {
                "above"
            } else if y > *bottom {
                "below"
            } else {
                "inside"
            }
        } else if x > *right || x < *left {
            "beyond"
        } else {
            "inside"
        };
        let count = places.entry(place).or_insert(json!(0));
        *count = json!(count.as_u64().unwrap_or(0) + 1);
    }
    places
}

/// The record of what `svg` shows in words; a key is left out when the chart draws
/// none of it. An SVG that does not parse is an engine bug, so it is the error.
pub fn read(svg: &str) -> Result<Record, String> {
    let doc = Document::parse(svg).map_err(|e| format!("chart svg does not parse: {e}"))?;
    let mut record = Map::new();
    let mut put = |key: &str, value: Value| {
        let empty = match &value {
            Value::Array(a) => a.is_empty(),
            Value::Object(o) => o.is_empty(),
            Value::Null => true,
            _ => false,
        };
        if !empty {
            record.insert(key.to_string(), value);
        }
    };
    put("no_data", json!(no_data(&doc)));
    put("title", json!(authored_text(&doc, "title")));
    put("subtitle", json!(authored_text(&doc, "subtitle")));
    put("marks", json!(mark_inks(&doc)));
    let axes = axes(&doc);
    put("legend", Value::Array(legend(&doc)));
    put("legend_edge", json!(legend_edge(&doc, &axes)));
    put("legend_title", json!(doc.descendants().find(|n| has_class(*n, "role-legend-title")).map(painted_text)));
    let mut value_ticks = Map::new();
    let mut category_ticks = Map::new();
    let mut tick_counts = Map::new();
    for (side, quantitative, labels) in &axes {
        let labels = first_row(side, labels);
        if !labels.is_empty() {
            tick_counts.insert(side.clone(), json!(labels.len()));
        }
        let (Some(first), Some(last)) = (labels.first(), labels.last()) else {
            continue;
        };
        let (first, last) = (painted_text(*first), painted_text(*last));
        if *quantitative {
            value_ticks.insert(side.clone(), json!([first, last]));
        } else {
            let all: Vec<String> = labels.iter().map(|n| painted_text(*n)).collect();
            category_ticks
                .insert(side.clone(), json!({"first": first, "last": last, "count": labels.len(), "labels": all}));
        }
    }
    put("ticks", Value::Object(value_ticks));
    put("axes", Value::Object(axis_frame(&axes, &doc)));
    put("tick_counts", Value::Object(tick_counts));
    put("y_axes", Value::Array(y_axes(&doc)));
    put("color_scale", json!(color_scale(&doc)));
    put("panels", json!(panels(&doc)));
    put("category_ticks", Value::Object(category_ticks));
    let headers = headers(&doc);
    put("headers", json!(headers));
    put("align", Value::Object(align(&doc, &headers)));
    put("spark_columns", Value::Array(spark_columns(&doc, &headers)));
    put("truncated", Value::Array(truncated(&doc, &headers)));
    put("number_align", Value::Object(number_align(&doc, &headers)));
    let rows = table_rows(&doc);
    put("wrapped_cells", Value::Object(wrapped_cells(&rows, &headers)));
    put("row_emphasis", Value::Array(row_emphasis(&rows, &headers)));
    put("shaded_columns", Value::Array(shaded_columns(&rows, &headers)));
    // A label the engine dropped is painted blank: not a label.
    let labels: Vec<Node> = doc
        .descendants()
        .filter(|n| n.attribute("data-dbt-value-label") == Some("true"))
        .flat_map(texts)
        .filter(|n| !painted_text(*n).is_empty())
        .collect();
    put("value_label_places", Value::Object(label_places(&doc, &labels)));
    if !labels.is_empty() {
        let named: Vec<&str> = labels.iter().filter_map(|n| n.attribute("aria-label")).collect();
        let mut bars: Vec<&str> = doc
            .descendants()
            .filter(|n| n.attribute("data-dct-role") == Some("bar") && !in_class(*n, "hover_band_marks"))
            .filter_map(|n| n.attribute("aria-label"))
            .collect();
        bars.sort_unstable();
        bars.dedup();
        let unlabeled = bars.iter().filter(|b| !named.contains(b)).count();
        if unlabeled > 0 {
            record.insert("unlabeled_bars".into(), json!(unlabeled));
        }
    }
    record.insert("value_labels".into(), json!(labels.len()));
    if let Some(custom) = custom_drawing(&doc) {
        record.insert("custom".into(), custom);
    }
    Ok(record)
}

/// Containers whose content is never painted where it sits.
const UNPAINTED: [&str; 10] = ["defs", "clipPath", "mask", "pattern", "marker", "symbol", "linearGradient", "radialGradient", "title", "desc"];

/// A presentation property as `node` sets it: its attribute, else its `style` declaration.
fn property<'a>(node: Node<'a, 'a>, name: &str) -> Option<&'a str> {
    node.attribute(name).or_else(|| {
        node.attribute("style")?.split(';').find_map(|decl| {
            let (key, value) = decl.split_once(':')?;
            (key.trim() == name).then(|| value.trim())
        })
    })
}

fn hidden(node: Node) -> bool {
    property(node, "display") == Some("none")
        || property(node, "visibility") == Some("hidden")
        || property(node, "opacity").and_then(|o| o.parse::<f64>().ok()) == Some(0.0)
}

/// The first length of a coordinate list (`x="10 20"` places the first glyph at 10), `0` when unset.
fn first_length(node: Node, name: &str) -> f64 {
    node.attribute(name)
        .and_then(|list| list.split([',', ' ']).find(|t| !t.is_empty()))
        .and_then(|t| t.trim_end_matches("px").parse().ok())
        .unwrap_or(0.0)
}

/// What a custom chart's template drew in words: every painted `<text>` in its body (the group clipped to `custom-clip-*`), its
/// anchor point in the body's box through every enclosing transform, and the fill it inherits; and the box's size.
fn custom_drawing(doc: &Document) -> Option<Value> {
    let clip = |n: &Node| n.attribute("clip-path").and_then(|c| c.strip_prefix("url(#custom-clip-")).is_some();
    let body = doc.descendants().find(clip)?;
    let clip_id = body.attribute("clip-path")?.trim_start_matches("url(#").trim_end_matches(')');
    let clip_rect = doc.descendants().find(|n| n.attribute("id") == Some(clip_id))?.descendants().find(|n| n.has_tag_name("rect"))?;
    let origin = canvas(body, (0.0, 0.0))?;
    let labels: Vec<Value> = body
        .descendants()
        .filter(|n| n.has_tag_name("text"))
        .filter(|n| n.ancestors().take_while(|a| *a != body).all(|a| !hidden(a) && !UNPAINTED.contains(&a.tag_name().name())))
        .filter_map(|n| {
            let text = painted_text(n).split_whitespace().collect::<Vec<_>>().join(" ");
            let at = canvas(n, (first_length(n, "x") + first_length(n, "dx"), first_length(n, "y") + first_length(n, "dy")))?;
            let color = n.ancestors().find_map(|a| property(a, "fill"))?;
            (!text.is_empty()).then(|| json!({"text": text, "x": at.0 - origin.0, "y": at.1 - origin.1, "color": color}))
        })
        .collect();
    let (width, height) = (number(clip_rect, "width")?, number(clip_rect, "height")?);
    (!labels.is_empty()).then(|| json!({"labels": labels, "width": width, "height": height}))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg"><rect fill="#FFFFFF"/>
<g class="mark-line role-mark layer_1_marks"><path fill="none" stroke="#ffffff" stroke-width="8"/></g>
<text class="role-title-text" data-authored-kind="title"><title>A long chart title</title><tspan>A long…</tspan></text>
<g class="mark-group role-legend">
<g class="mark-text role-legend-title"><text x="40" y="300">Status</text></g>
<g class="mark-symbol role-legend-symbol"><rect fill="#7DD3FC"/></g>
<g class="mark-text role-legend-label"><text x="60" y="300">dropped</text></g>
<g class="mark-symbol role-legend-symbol"><path fill="none" stroke="#DC2626"/></g>
<g class="mark-text role-legend-label"><text x="120" y="300">converted</text></g>
</g>
<g class="mark-rect role-mark layer_0_marks"><path data-dct-role="bar" aria-label="A" fill="#E8782A" d="M10,200L10,100A2,2,0,0,1,12,98L50,98L50,200Z"/></g>
<g class="mark-rect role-mark hover_band_marks"><path data-dct-role="bar" aria-label="A" fill="#4c78a8" d="M0,0L60,0L60,200Z"/></g>
<g data-dct-role="y-axis" aria-label="Y-axis for a linear scale with values from 0% to 100%">
<text x="5" y="200">0.000000%</text><text x="5" y="150">50.000000%</text><text x="5" y="100">100.000000%</text>
<g class="mark-text role-axis-title"><text>Share</text></g>
</g>
<g data-dct-role="x-axis" aria-label="X-axis for a discrete scale with 2 values"><text x="30" y="215">Jan</text><text x="30" y="228">2026</text><text x="80" y="215">Feb</text></g>
<g class="mark-text role-mark layer_2_marks" data-dbt-value-label="true"><text x="30" y="90" aria-label="A">20</text><text>10</text></g>
<text data-dct-role="table-header" text-anchor="start">Customer</text><text data-dct-role="table-header" text-anchor="middle">Crates</text><text data-dct-role="table-header" text-anchor="middle">Region</text><text data-dct-role="table-header" text-anchor="middle">Orders</text>
<g class="dbt-table-row"><text data-dct-role="table-cell" data-col="0"><title>Falcon 9</title>Falc…</text><g transform="translate(9,0)"><rect fill="#E8782A"/></g><text data-dct-role="table-cell" data-col="2"><tspan text-anchor="end">West</tspan></text><text data-dct-role="table-cell" data-col="3" data-value="4"><tspan text-anchor="end">4</tspan></text></g>
<text data-dct-role="kpi-support"><title>Highest count ever</title><tspan>Highest co…</tspan></text>
</svg>"##;

    #[test]
    fn a_painted_chart_reads_as_its_marks_legend_axes_table_cuts_and_labels() {
        let record = read(SVG).unwrap();
        assert_eq!(record["marks"], json!([{"kind": "bar", "color": "#E8782A"}]));
        assert_eq!(record["title"], json!("A long…"));
        assert_eq!(
            record["axes"],
            json!({"x": {"side": "bottom"}, "y": {"side": "left", "title": "Share"}})
        );
        assert_eq!(
            record["legend"],
            json!([{"value": "dropped", "color": "#7DD3FC"}, {"value": "converted", "color": "#DC2626"}])
        );
        assert_eq!(record["legend_edge"], json!("bottom"));
        assert_eq!(record["legend_title"], json!("Status"));
        assert_eq!(record["ticks"], json!({"y": ["0.000000%", "100.000000%"]}));
        assert_eq!(
            record["category_ticks"],
            json!({"x": {"first": "Jan", "last": "Feb", "count": 2, "labels": ["Jan", "Feb"]}})
        );
        assert_eq!(record["headers"], json!(["Customer", "Crates", "Region", "Orders"]));
        assert_eq!(record["align"], json!({"Region": "right"}));
        assert_eq!(record["spark_columns"], json!([{"column": "Crates", "kind": "bar", "color": "#E8782A"}]));
        assert_eq!(
            record["truncated"],
            json!([
                {"role": "title-text", "text": "A long…"},
                {"role": "table-cell", "text": "Falc…", "column": "Customer"},
                {"role": "kpi-support", "text": "Highest co…"},
            ])
        );
        assert_eq!(record["value_labels"], json!(2));
        assert_eq!(record["value_label_places"], json!({"above": 1}));
    }

    /// A table as the engine paints one: stripes on rows 2 and 3, a row rule shading row
    /// 2's cells, a heat-scaled `Crates`, a bold total row on its own fill, a wrapped name.
    const TABLE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg">
<text data-dct-role="table-header" text-anchor="start">Rocket</text><text data-dct-role="table-header" text-anchor="middle">Spend</text><text data-dct-role="table-header" text-anchor="start">Launches</text><text data-dct-role="table-header" text-anchor="middle">Crates</text>
<g class="dbt-table-row" data-dbt-row="0"><text data-dct-role="table-cell" text-anchor="start" data-col="0"><tspan x="6" y="49">Falcon</tspan><tspan x="6" y="64">Heavy</tspan></text><text data-dct-role="table-cell" data-col="1" data-value="120"><tspan text-anchor="end">120</tspan></text><text data-dct-role="table-cell" text-anchor="start" data-col="2" data-value="9"><tspan>9</tspan></text><rect x="237" y="34" width="59" height="68" fill="#c2410c"/><text data-dct-role="table-cell" data-col="3" data-value="13020"><tspan text-anchor="end">13,020</tspan></text></g>
<g class="dbt-table-row" data-dbt-row="1"><rect x="0" y="102" width="296" height="24" fill="#F7F8FA"/><rect x="0" y="102" width="70" height="24" fill="#FFF3C4"/><text data-dct-role="table-cell" text-anchor="start" data-col="0">Starship</text><rect x="70" y="102" width="53" height="24" fill="#FFF3C4"/><text data-dct-role="table-cell" data-col="1" data-value="900"><tspan text-anchor="end">900</tspan></text><rect x="123" y="102" width="72" height="24" fill="#FFF3C4"/><text data-dct-role="table-cell" text-anchor="start" data-col="2" data-value="4"><tspan>4</tspan></text><rect x="237" y="102" width="59" height="24" fill="#fde0c5"/><text data-dct-role="table-cell" data-col="3" data-value="8000"><tspan text-anchor="end">8,000</tspan></text></g>
<g class="dbt-table-row" data-dbt-row="2"><rect x="0" y="126" width="296" height="24" fill="#F7F8FA"/><text data-dct-role="table-cell" text-anchor="start" data-col="0">Dragon</text></g>
<g class="dbt-table-row" data-dbt-row="3" data-dbt-row-role="total"><rect x="0" y="135" width="296" height="38" fill="#EEEEEE"/><rect x="6" y="132" width="284" height="1" fill="#222222"/><text data-dct-role="table-cell" text-anchor="start" font-weight="700" data-col="0"><tspan x="6" y="150">Total</tspan><tspan x="6" y="165">crates</tspan></text><text data-dct-role="table-cell" font-weight="700" data-col="1" data-value="1020"><tspan text-anchor="end">1,020</tspan></text><text data-dct-role="table-cell" text-anchor="start" font-weight="700" data-col="2" data-value="13"><tspan>13</tspan></text><text data-dct-role="table-cell" font-weight="700" data-col="3" data-value="21020"><tspan text-anchor="end">21,020</tspan></text></g>
</svg>"##;

    #[test]
    fn a_table_reads_as_its_number_alignment_wraps_row_emphasis_and_shaded_columns() {
        let record = read(TABLE).unwrap();
        assert_eq!(record["number_align"], json!({"Spend": "right", "Launches": "left", "Crates": "right"}));
        assert_eq!(record["wrapped_cells"], json!({"Rocket": 2}));
        assert_eq!(
            record["row_emphasis"],
            json!([
                {"row": 2, "text": "Starship", "shade": "#FFF3C4"},
                {"row": 4, "text": "Total crates", "bold": true, "shade": "#EEEEEE"},
            ])
        );
        assert_eq!(
            record["shaded_columns"],
            json!([{"column": "Crates", "cells": 2, "colors": ["#fde0c5", "#c2410c"]}])
        );
    }

    #[test]
    fn a_category_axis_lists_its_labels_and_bars_without_a_label_are_counted() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg">
<g data-dct-role="x-axis" aria-label="X-axis for a discrete scale with 3 values"><text x="10" y="215">B</text><text x="30" y="215">A</text><text x="50" y="215">C</text></g>
<g data-dct-role="y-axis" aria-label="Y-axis for a linear scale with values from 0 to 9"><text x="0" y="200">0</text><text x="0" y="100">9</text></g>
<path data-dct-role="bar" aria-label="B" fill="#111" d="M0,200L0,100L20,100L20,200Z"/>
<path data-dct-role="bar" aria-label="A" fill="#111" d="M20,200L20,190L40,190L40,200Z"/>
<path data-dct-role="bar" aria-label="C" fill="#111" d="M40,200L40,150L60,150L60,200Z"/>
<g data-dbt-value-label="true"><text x="10" y="95" aria-label="B">9</text><text x="30" y="185" aria-label="A"></text><text x="50" y="145" aria-label="C">5</text></g></svg>"##;
        let record = read(svg).unwrap();
        assert_eq!(record["category_ticks"]["x"]["labels"], json!(["B", "A", "C"]));
        assert_eq!(record["tick_counts"], json!({"x": 3, "y": 2}));
        assert_eq!(record["value_labels"], json!(2));
        assert_eq!(record["unlabeled_bars"], json!(1));
    }

    #[test]
    fn an_empty_chart_reads_as_its_placeholder() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg"><text data-authored-kind="no_results">No results</text><text data-authored-kind="no_results_filters">Region: EMEA</text></svg>"##;
        assert_eq!(read(svg).unwrap()["no_data"], json!("No results \u{b7} Region: EMEA"));
    }

    #[test]
    fn a_heatmap_and_dual_axes_read_as_their_scale_and_axes() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg">
<g><text x="546" y="25">Crates</text><defs><linearGradient id="heat_grad-c"/></defs><rect x="546" y="33" width="16" height="200" fill="url(#heat_grad-c)"/><g class="mark-text role-legend-label"><text x="570" y="231">0</text><text x="570" y="42">30</text></g></g>
<g data-dct-role="y-axis" aria-label="Y-axis titled 'Avg rating' for a linear scale with values from 0 to 4.5"><text x="580" y="200">0</text><text x="580" y="20">4.5</text></g>
<g data-dct-role="y-axis" aria-label="Y-axis titled 'Recommend rate' for a linear scale with values from 0 to 540m"><text x="20" y="200">0 &#x200b;</text><text x="20" y="20">0.5</text></g>
</svg>"##;
        let record = read(svg).unwrap();
        assert_eq!(record["color_scale"], json!({"title": "Crates", "labels": ["0", "30"]}));
        assert_eq!(
            record["y_axes"],
            json!([
                {"side": "left", "title": "Recommend rate", "first": "0", "last": "0.5"},
                {"side": "right", "title": "Avg rating", "first": "0", "last": "4.5"},
            ])
        );
    }

    #[test]
    fn small_multiples_read_as_their_panels_and_not_as_two_scales() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg">
<g class="mark-text role-title-text"><text x="100" y="24">West</text></g><g class="mark-text role-title-text"><text x="300" y="24">East</text></g>
<g data-dct-role="y-axis" aria-label="Y-axis for a linear scale"><text x="20" y="200">0</text><text x="20" y="20">9</text></g>
<g data-dct-role="y-axis" aria-label="Y-axis for a linear scale"><text x="220" y="200">0</text><text x="220" y="20">9</text></g>
</svg>"##;
        let record = read(svg).unwrap();
        assert_eq!(record["panels"], json!(["West", "East"]));
        assert!(record.get("y_axes").is_none());
    }

    #[test]
    fn mark_layers_read_in_paint_order_and_a_marker_cell_names_its_column() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg">
<g class="mark-area role-mark layer_0_marks"><path d="M0,0L1,1Z" fill="#166534" stroke="none"/></g>
<g class="mark-line role-mark layer_1_marks"><path d="M0,0L1,1" fill="none" stroke="#14532d"/></g>
<text data-dct-role="table-header">Family</text><text data-dct-role="table-header">Crates</text>
<g class="dbt-table-row" data-dbt-row="12"><text data-dct-role="table-cell" data-col="0" font-weight="700">TOTAL</text><text data-dct-role="table-cell" data-col="1" data-value="9"><tspan text-anchor="end">9</tspan></text></g>
</svg>"##;
        let record = read(svg).unwrap();
        assert_eq!(
            record["marks"],
            json!([{"kind": "area", "color": "#166534"}, {"kind": "line", "color": "#14532d"}])
        );
        assert_eq!(record["row_emphasis"], json!([{"row": 13, "text": "TOTAL", "bold_cells": ["Family"]}]));
    }

    #[test]
    fn axes_read_by_the_side_they_sit_on() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg">
<text data-authored-kind="title">Launches</text><text data-authored-kind="subtitle">By site</text>
<g data-dct-role="y-axis" aria-label="Y-axis for a discrete scale with 2 values"><text x="10" y="50">Falcon</text><text x="10" y="90">Dragon</text></g>
<g data-dct-role="x-axis" aria-label="X-axis for a time scale"><text x="60" y="20">Jan</text><text x="200" y="20">Jun</text><g class="mark-text role-axis-title"><text>Date</text></g></g>
</svg>"##;
        let record = read(svg).unwrap();
        assert_eq!(record["title"], json!("Launches"));
        assert_eq!(record["subtitle"], json!("By site"));
        assert_eq!(record["axes"], json!({"x": {"side": "top", "title": "Date"}, "y": {"side": "left"}}));
    }

    #[test]
    fn a_label_inside_its_bar_reads_as_inside() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg">
<g transform="translate(10,5)"><path data-dct-role="bar" aria-label="B" fill="#111" d="M0,100L0,20L40,20L40,100Z"/></g>
<g data-dbt-value-label="true"><text x="30" y="40" aria-label="B">9</text></g></svg>"##;
        assert_eq!(read(svg).unwrap()["value_label_places"], json!({"inside": 1}));
    }

    #[test]
    fn a_chart_drawing_none_of_it_reads_as_no_value_labels_only() {
        assert_eq!(Value::Object(read("<svg xmlns=\"http://www.w3.org/2000/svg\"/>").unwrap()), json!({"value_labels": 0}));
    }

    #[test]
    fn records_key_each_chart_by_its_first_placement_and_stop_at_a_nested_wrapper() {
        use scene::{Attrs, Node, Role};
        let titled = |text: &str| Node::text(Role::Title, (0.0, 0.0), Attrs::new().set("data-authored-kind", "title"), text, scene::Bounds::empty_at((0.0, 0.0)));
        let wrapper = |id: &str, children: Vec<Node>| Node::group(Role::Chrome, Attrs::new().set("data-chart-id", id), children);
        let nodes = vec![
            wrapper("a", vec![titled("Crates\u{1f}by site"), wrapper("inner", vec![titled("Inner")])]),
            wrapper("a", vec![titled("Again")]),
            Node::group(Role::Chrome, Attrs::new(), vec![wrapper("b", vec![titled("Launches")])]),
        ];
        let records = records(&nodes, &BTreeMap::new()).unwrap();
        assert_eq!(records.keys().collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(records["a"]["title"], json!("Crates\u{241f}by site"));
        assert_eq!(records["b"]["title"], json!("Launches"));
    }

    #[test]
    fn rotated_tick_labels_are_placed_through_their_transform() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg">
<g data-dct-role="y-axis" aria-label="Y-axis for a linear scale"><text x="560" y="300">0</text><text x="560" y="40">9</text></g>
<g data-dct-role="x-axis" aria-label="X-axis for a discrete scale with 2 values"><text transform="translate(137,321.5) rotate(315) translate(0,9)" x="0" y="0">Alpha</text><text transform="translate(411,321.5) rotate(315) translate(0,9)" x="0" y="0">Beta</text></g>
<g class="mark-text role-legend-label"><text x="200" y="380">Sales</text></g>
</svg>"##;
        let record = read(svg).unwrap();
        assert_eq!(record["axes"], json!({"x": {"side": "bottom"}, "y": {"side": "right"}}));
        assert_eq!(record["legend_edge"], json!("bottom"));
    }

    #[test]
    fn a_legend_among_the_tick_labels_states_no_edge() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg">
<g data-dct-role="y-axis" aria-label="Y-axis for a linear scale"><text x="10" y="300">0</text><text x="10" y="40">9</text></g>
<g data-dct-role="x-axis" aria-label="X-axis for a linear scale"><text x="20" y="320">0</text><text x="400" y="320">9</text></g>
<g class="mark-text role-legend-label"><text x="200" y="150">Sales</text></g>
</svg>"##;
        assert!(read(svg).unwrap().get("legend_edge").is_none());
    }

    #[test]
    fn only_a_text_with_its_full_text_as_a_title_reads_as_cut_short() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg"><text data-authored-kind="title">Loading…</text></svg>"##;
        assert!(read(svg).unwrap().get("truncated").is_none());
    }

    #[test]
    fn pow_and_symlog_axes_read_as_value_axes() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg">
<g data-dct-role="y-axis" aria-label="Y-axis for a pow scale with values from 0 to 9"><text x="0" y="200">0</text><text x="0" y="20">9</text></g>
<g data-dct-role="x-axis" aria-label="X-axis for a symlog scale with values from 1 to 1000"><text x="20" y="215">1</text><text x="300" y="215">1000</text></g>
</svg>"##;
        let record = read(svg).unwrap();
        assert_eq!(record["ticks"], json!({"y": ["0", "9"], "x": ["1", "1000"]}));
        assert!(record.get("category_ticks").is_none());
    }

    #[test]
    fn a_custom_body_reads_as_its_labels_through_their_transforms_and_inherited_fills() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><clipPath id="custom-clip-c"><rect x="0" y="0" width="300" height="176"/></clipPath></defs>
<g transform="translate(0,24)" clip-path="url(#custom-clip-c)" fill="#222222">
<g transform="translate(100,10)"><text x="5" y="20" fill="#ff0000">A</text>
<g transform="rotate(90)"><text x="10 30">B<tspan> b</tspan><title>tip</title></text></g></g>
<g transform="matrix(1 0 0 1 50 60)"><text>M</text></g>
<g opacity="0"><text>hidden</text></g><defs><text id="d">unpainted</text></defs>
<text y="5" dy="2" style="font-size: 9px; fill: #00ff00">  C  </text><text> </text></g></svg>"##;
        let record = read(svg).unwrap();
        assert_eq!(
            record["custom"],
            json!({"labels": [
                {"text": "A", "x": 105.0, "y": 30.0, "color": "#ff0000"},
                {"text": "B b", "x": 100.0, "y": 20.0, "color": "#222222"},
                {"text": "M", "x": 50.0, "y": 60.0, "color": "#222222"},
                {"text": "C", "x": 0.0, "y": 7.0, "color": "#00ff00"},
            ], "width": 300.0, "height": 176.0})
        );
    }
}
