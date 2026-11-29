//! Test-only readers of a rendered support-table strip's painted ink.

use measure::FontBook;


/// The painted boxes of a rendered chart's legend and its strip, read back
/// from the SVG: every rect and text under `role-legend`, and every text
/// under the strip's mark group, measured with the shipped fonts.
#[cfg(test)]
pub(crate) fn legend_and_strip_boxes(svg: &str, fonts: &FontBook) -> (crate::vega_fit::Bounds, crate::vega_fit::Bounds) {
    use crate::vega_fit::Bounds;
    fn offset(node: roxmltree::Node) -> (f64, f64) {
        node.ancestors().filter_map(|a| a.attribute("transform")).filter_map(|t| t.strip_prefix("translate(")).fold((0.0, 0.0), |(dx, dy), t| {
            let mut xy = t.trim_end_matches(')').split(',').map(|v| v.trim().parse::<f64>().expect("numeric translate"));
            (dx + xy.next().unwrap(), dy + xy.next().unwrap_or(0.0))
        })
    }
    let doc = roxmltree::Document::parse(svg).expect("rendered SVG parses");
    let painted = |class: &str| {
        let mut b = Bounds::empty_new();
        for group in doc.descendants().filter(|n| n.attribute("class") == Some(class)) {
            for n in group.descendants().filter(|n| n.is_element()) {
                let num = |a: &str| n.attribute(a).map(|v| v.parse::<f64>().expect("numeric attribute"));
                let (dx, dy) = offset(n);
                match n.tag_name().name() {
                    "rect" => {
                        let (x, y) = (num("x").unwrap_or(0.0) + dx, num("y").unwrap_or(0.0) + dy);
                        b.union(&Bounds::new(x, y, x + num("width").unwrap(), y + num("height").unwrap()));
                    }
                    "text" => {
                        let text: String = n.descendants().filter_map(|t| t.text()).collect();
                        let fs = num("font-size").expect("text has a font-size");
                        let family = n.attribute("font-family").expect("text has a font-family");
                        let w = fonts.measure(&text, family, fs).expect("test font measures");
                        let align = match n.attribute("text-anchor") {
                            Some("end") => "right",
                            Some("middle") => "center",
                            _ => "left",
                        };
                        b.union(&crate::vega_fit::text_ink(num("x").unwrap() + dx, num("y").unwrap() + dy, w, fs, align, "alphabetic"));
                    }
                    _ => {}
                }
            }
        }
        assert!(b.x1 <= b.x2, "no {class} paint in:\n{svg}");
        b
    };
    (painted("mark-group role-legend"), painted("mark-text role-mark strip"))
}

/// Where a rendered chart's strip paints, in canvas x: per row, each cell's
/// `(left, right)` and the row label's `(left, right)`, measured in `family`.
#[cfg(test)]
pub(crate) struct StripEdges {
    pub cells: Vec<Vec<(f64, f64)>>,
    pub stubs: Vec<(f64, f64)>,
    pub canvas_w: f64,
}

#[cfg(test)]
pub(crate) fn strip_edges(svg: &str, fonts: &FontBook, family: &str) -> StripEdges {
    let box_of = |tag: &str| {
        let attr = |name: &str| tag.split(&format!("{name}=\"")).nth(1).unwrap().split('"').next().unwrap().to_string();
        let text = tag.split_once('>').unwrap().1.split("</text>").next().unwrap();
        let w = fonts.measure_shaped(text, family, attr("font-size").parse().unwrap()).unwrap();
        let x: f64 = attr("x").parse().unwrap();
        match attr("text-anchor").as_str() {
            "end" => (x - w, x),
            _ => (x, x + w),
        }
    };
    let mut cells = Vec::new();
    let mut stubs = Vec::new();
    for part in svg.split("<g class=\"mark-text role-mark strip\"").skip(1) {
        let (group, after) = part.split_once("</g>").expect("a closed strip group");
        cells.push(group.split("<text ").skip(1).map(box_of).collect());
        stubs.push(box_of(after.split("<text ").nth(1).expect("a row label follows its cells")));
    }
    let canvas_w = svg.split("width=\"").nth(1).unwrap().split('"').next().unwrap().parse().unwrap();
    StripEdges { cells, stubs, canvas_w }
}

/// The first-row x-axis labels (canvas x, `text-anchor`, text) and the first strip row's cells (canvas x of the
/// digit edge, text) of a rendered chart.
#[cfg(test)]
pub(crate) fn labels_and_cells(svg: &str) -> (Vec<(f64, String, String)>, Vec<(f64, String)>) {
    let doc = roxmltree::Document::parse(svg).expect("rendered SVG parses");
    let canvas_x = |node: roxmltree::Node| -> f64 {
        let shift: f64 = node
            .ancestors()
            .filter_map(|a| a.attribute("transform").and_then(|t| t.strip_prefix("translate(")))
            .map(|t| t.split([',', ' ', ')']).next().unwrap().parse::<f64>().expect("numeric translate"))
            .sum();
        node.attribute("x").unwrap().parse::<f64>().unwrap() + shift
    };
    let text_of = |n: roxmltree::Node| -> String { n.descendants().filter(|t| t.is_text()).filter_map(|t| t.text()).collect() };
    let axis = doc.descendants().find(|n| n.attribute("data-dct-role") == Some("x-axis")).expect("an x axis");
    let texts: Vec<roxmltree::Node> = axis.descendants().filter(|n| n.has_tag_name("text")).collect();
    let first_row_y = texts[0].attribute("y");
    let labels = texts
        .iter()
        .filter(|n| n.attribute("y") == first_row_y)
        .map(|n| (canvas_x(*n), n.attribute("text-anchor").unwrap_or("start").to_string(), text_of(*n)))
        .collect();
    let strip = doc.descendants().find(|n| n.attribute("class") == Some("mark-text role-mark strip")).expect("a strip");
    let cells = strip.descendants().filter(|n| n.has_tag_name("text")).map(|n| (canvas_x(n), text_of(n))).collect();
    (labels, cells)
}

/// The label of `labels` whose cell a cell `cell_w` wide ending at `end` sits in: centered on a centered label,
/// beginning at one anchored at its start, ending at one anchored at its end, to the pixel the axis group's
/// half-pixel shift and an edge label's nudge move a label by.
#[cfg(test)]
pub(crate) fn label_cell_of<'a>(labels: &'a [(f64, String, String)], end: f64, cell_w: f64) -> Option<&'a (f64, String, String)> {
    labels.iter().find(|(x, anchor, _)| {
        let begins = match anchor.as_str() {
            "start" => *x,
            "end" => x - cell_w,
            _ => x - cell_w / 2.0,
        };
        (end - cell_w - begins).abs() <= 1.0 + 1e-9
    })
}

/// Asserts that each cell of the strip's first row sits in its x-axis label's cell, pairing the first-row labels
/// with the cells in paint order. The row must print a bare spec (no hung unit).
#[cfg(test)]
pub(crate) fn assert_cells_sit_in_label_cells(svg: &str, fonts: &FontBook, family: &str) {
    let (labels, cells) = labels_and_cells(svg);
    assert_eq!(cells.len(), labels.len(), "one cell per label: {cells:?} vs {labels:?}");
    let cell_w = cells.iter().map(|(_, text)| fonts.measure(text, family, 11.0).unwrap()).fold(0.0_f64, f64::max);
    for ((end, text), label) in cells.iter().zip(&labels) {
        assert!(
            label_cell_of(std::slice::from_ref(label), *end, cell_w).is_some(),
            "{text} ends at {end}, out of the cell of {label:?} ({cell_w} wide): {cells:?} vs {labels:?}"
        );
    }
}

#[cfg(test)]
pub(crate) fn assert_legend_clears_strip(svg: &str, fonts: &FontBook) {
    let (legend, strip) = legend_and_strip_boxes(svg, fonts);
    let apart = legend.x2 <= strip.x1 || strip.x2 <= legend.x1 || legend.y2 <= strip.y1 || strip.y2 <= legend.y1;
    assert!(apart, "legend {legend:?} intersects strip {strip:?}\n{svg}");
}

