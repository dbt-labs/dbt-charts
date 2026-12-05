//! A point map's size legend: Vega's circle legend over a size scale, laid and drawn by
//! (`size_legend_grid`, `SizeLegend::new`, `SizeLegend::nodes`; cited by function, since a line number
//! moves).
//!
//! A title over one row per labeled value, bottom of the domain first. Each row is as tall as its own circle and its
//! label, so the rows' pitch grows with the circles; the circles center on the widest one's column and every label
//! starts at one x. Vega's own faces draw it (the bound [`SizeKey`] carries them), bold title included.

use bind::bound::{SizeKey, SizePaint};
use d3rs::vega_symbol::VegaSymbol;
use diagnostic::{diag, Diagnostic};
use measure::shaped::{Font, FontBook};
use measure::baseline_shift;
use scene::{Attrs, Node, PathData, Role};

use super::cartesian::Ink;
use super::legend::{ink, ROW_PADDING, SizeFootnote, STROKE, TITLE_PADDING};
use crate::contract::legend_label_attrs;
use crate::scene_path::scene_path;

/// One row in the legend's frame: the row's top, its circle's center `c` (the row's cell halved), and the row's glyph.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    label: String,
    glyph: PathData,
    y: f64,
    c: f64,
}

/// A laid-out size legend.
#[derive(Debug, Clone, PartialEq)]
pub struct SizeLegend {
    title: Option<(Ink, String)>,
    labels: Ink,
    rows: Vec<Row>,
    /// A non-proportional scale's note under the rows: its face, text and the y the rows end at.
    footnote: Option<SizeFootnote>,
    /// The circles' column center and the labels' x.
    symbol_x: f64,
    label_x: f64,
    paint: SizePaint,
    band: f64,
    width: f64,
    height: f64,
}

impl SizeLegend {
    pub fn lay_out(key: &SizeKey, book: &FontBook) -> Result<Self, Diagnostic> {
        let labels = ink(&key.base.label.element.font)?.plain(true);
        let title = (!key.title.is_empty()).then(|| Ok::<_, Diagnostic>((ink(&key.base.title.element.font)?.plain(true), key.title.clone()))).transpose()?;
        let offset = key.base.label.element.padding;
        // Every run is measured at the face's default weight (`measure_shaped`), the title's bold
        // included.
        let advance = |text: &str, ink: &Ink| book.run(text, &Font { weight: Some(400.0), italic: false, ..ink.font() }).map(|run| run.advance).map_err(diag::err_internal);
        let widths = key.labels.iter().map(|label| advance(label, &labels)).collect::<Result<Vec<_>, _>>()?;
        let size = labels.size;
        let cell = |area: f64| (area.sqrt() + STROKE).ceil().max(size);
        let cs: Vec<f64> = key.areas.iter().map(|&area| cell(area) / 2.0).collect();
        // The circle reaches `sqrt(area) / 2` each way, and the label text from `text_y1` to a font size below it.
        let text_y1 = |c: f64| c + (0.3 * size).round() - (0.8 * size).round();
        let reach = |area: f64| area.sqrt() / 2.0 + STROKE;
        let y1: Vec<f64> = key.areas.iter().zip(&cs).map(|(&area, &c)| (c - reach(area)).min(text_y1(c))).collect();
        let y2: Vec<f64> = key.areas.iter().zip(&cs).map(|(&area, &c)| (c + reach(area)).max(text_y1(c) + size)).collect();
        let behind = |v: f64| if v < 0.0 { (-v).ceil() } else { 0.0 };
        let mut ys = vec![0.0; cs.len()];
        for i in 1..cs.len() {
            ys[i] = ys[i - 1] + ROW_PADDING + behind(y1[i]) + y2[i - 1].ceil();
        }
        let box_height = ys.last().map_or(0.0, |y| (y + y2[y2.len() - 1]).ceil());
        let symbol_x = cs.iter().copied().fold(0.0, f64::max);
        let label_x = 2.0 * symbol_x + offset;
        let box_width = widths.iter().map(|w| label_x + w).fold(0.0, f64::max);
        let band = title.as_ref().map_or(0.0, |(face, _)| face.size + TITLE_PADDING);
        let title_width = title.as_ref().map(|(face, text)| advance(text, face)).transpose()?.unwrap_or(0.0);
        let footnote = key.footnote.as_ref().map(|note| SizeFootnote::lay_out(labels.inked(&note.ink), note.text.clone(), band + box_height, &advance)).transpose()?;
        let (note_width, note_band) = footnote.as_ref().map_or((0.0, 0.0), |note| (note.width, SizeFootnote::band(size)));
        let rows = key
            .labels
            .iter()
            .zip(&key.areas)
            .zip(cs.iter().zip(&ys))
            .map(|((label, &area), (&c, &y))| Row { label: label.clone(), glyph: scene_path(&VegaSymbol::Circle.draw(area)), y, c })
            .collect();
        Ok(Self { title, labels, rows, footnote, symbol_x, label_x, paint: key.paint.clone(), band, width: title_width.max(box_width).max(note_width).ceil(), height: band + box_height + note_band })
    }

    /// The box `(width, height)`.
    pub fn size(&self) -> (f64, f64) {
        (self.width, self.height)
    }

    /// The legend's nodes with its top left at `(x, y)`; the circles wear the marks' `opacity`.
    pub fn nodes(&self, (x, y): (f64, f64), opacity: f64) -> Vec<Node> {
        let mut nodes = Vec::new();
        if let Some((face, text)) = &self.title {
            nodes.push(Node::text(Role::Legend, (x, y + baseline_shift("top", face.size)), face.attrs(None), text.as_str()));
        }
        let top = y + self.band;
        for row in &self.rows {
            let at = top + row.y;
            let painted = match &self.paint {
                SizePaint::Fill(fill) => Attrs::new().set("fill", fill.as_str()).num("opacity", opacity).num("stroke-width", 1.5),
                SizePaint::Black => Attrs::new().set("fill", "black").num("fill-opacity", opacity).num("stroke-width", 1.5).num("opacity", opacity),
            };
            nodes.push(Node::path(Role::Legend, row.glyph.clone(), painted).translate(x + self.symbol_x, at + row.c));
            let text = Node::text(Role::Legend, (x + self.label_x, at + row.c + baseline_shift("middle", self.labels.size)), self.labels.attrs(None), row.label.as_str());
            nodes.push(Node::group(Role::Legend, legend_label_attrs(None, false), vec![text]));
        }
        nodes.extend(self.footnote.as_ref().map(|note| note.node((x, y))));
        nodes
    }
}
