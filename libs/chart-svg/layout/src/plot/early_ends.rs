//! The endpoint labels of series that stop before the chart's last x. A rail would name such a series far from its line, so
//! each is named beside its own last point instead, running no further than the rail's own column. One with no clear spot
//! there joins that column by name alone, stacked by its last value, and one the column cannot hold either is left out; both
//! are warned of.

use crate::legend_view::LegendView;
use crate::plot::placement::{clear_of, obstacles, Obstacle, EPS};
use crate::plot::rail::RailFonts;
use crate::vega_bounds::Bounds;
use diagnostic::{codes, diag, Diagnostic};
use measure::shaped::FontBook;
use scene::{Attrs, Node, Role};
use serde_json::json;

/// One series' label, at its last point.
pub struct End {
    pub name: String,
    /// What it reads: the name, led by its last value where the rail prints values.
    pub text: String,
    pub ink: String,
    /// The point, in plot pixels, and its marker's radius.
    pub at: (f64, f64),
    pub radius: f64,
}

pub struct EarlyEnds {
    pub chart_id: String,
    pub ends: Vec<End>,
    /// The gap the rail leaves between the plot and a name, which a name here leaves past its point.
    pub offset: f64,
    pub plot: (f64, f64),
    pub canvas: String,
    /// The view a click on a name sets, as on its rail label.
    pub view: Option<LegendView>,
}

impl EarlyEnds {
    /// The names that stand beside their points, in the rail's type, and the rail itself. Each stands past its point, level with
    /// it where that is clear, else just above or below, clear of `under`'s marks, rules and text, of `ticks` and of the names on
    /// `rail`, which stands `rail_x` right of the plot's origin and holds names `pane_w` wide. A series with no such seat joins
    /// the rail instead: `column` stacks the rail with the given series (indices into `ends`) and says whether it folded and
    /// what it newly warns of. One whose joining would fold the rail is left out.
    #[allow(clippy::type_complexity)]
    pub fn place(self, under: &[Node], ticks: Vec<Obstacle>, (mut rail, rail_x, pane_w): (Node, f64, f64), face: &(String, f64, String, &'static str), book: &FontBook, column: impl Fn(&[usize]) -> Result<(Node, bool, Vec<Diagnostic>), Diagnostic>) -> Result<(Vec<Node>, Node), Diagnostic> {
        let (mut joined, mut left_out, mut raised) = (Vec::new(), Vec::new(), Vec::new());
        // A joining name restacks the rail, which can take a seat beside a point, so the seats are found again after each.
        let nodes = loop {
            let skip: Vec<usize> = joined.iter().chain(&left_out).copied().collect();
            let (nodes, unseated) = self.beside(under, &ticks, (&rail, rail_x, pane_w), face, book, &skip)?;
            let Some(next) = unseated else { break nodes };
            let with: Vec<usize> = joined.iter().copied().chain([next]).collect();
            let (group, folded, warnings) = column(&with)?;
            if folded {
                left_out.push(next);
            } else {
                (joined, rail, raised) = (with, group, warnings);
            }
        };
        raised.into_iter().for_each(diagnostic::warn);
        for (code, mut at) in [(&codes::WARN_ENDPOINT_LABEL_IN_COLUMN, joined), (&codes::WARN_ENDPOINT_LABEL_LEFT_OUT, left_out)] {
            if !at.is_empty() {
                at.sort_unstable();
                let names: Vec<&str> = at.iter().map(|&at| self.ends[at].name.as_str()).collect();
                diagnostic::warn(Diagnostic::new(code, [("chart_id", json!(self.chart_id)), ("names", json!(names.join(", ")))]));
            }
        }
        Ok((nodes, rail))
    }

    /// The names of the ends not in `skip` beside their points, up to the first with no seat there, which is returned.
    fn beside(&self, under: &[Node], ticks: &[Obstacle], (rail, rail_x, pane_w): (&Node, f64, f64), (family, size, weight, slant): &(String, f64, String, &'static str), book: &FontBook, skip: &[usize]) -> Result<(Vec<Node>, Option<usize>), Diagnostic> {
        let size = *size;
        let rail = std::slice::from_ref(rail);
        let mut taken = obstacles(under, &[(rail, (rail_x, 0.0))], &self.canvas)?;
        taken.extend_from_slice(ticks);
        let right = scene::drawn(rail, |_| true).iter().fold(rail_x + pane_w, |right, drawn| right.max(rail_x + drawn.bounds.x2));
        let rise = crate::text_ink::baseline_rise(size, "alphabetic");
        let mut nodes = Vec::new();
        for (at, end) in self.ends.iter().enumerate().filter(|(at, _)| !skip.contains(at)) {
            let x = end.at.0 + end.radius + self.offset;
            let width = book.painted(&end.text, family, size, weight).map_err(diag::err_internal)?;
            let seat = [0.0, -size / 2.0, size / 2.0, size * 0.75]
                .into_iter()
                .map(|dy| Bounds::new(x, end.at.1 + dy - size / 2.0, x + width, end.at.1 + dy + size / 2.0))
                .find(|b| b.x2 <= right + EPS && b.y1 >= -EPS && b.y2 <= self.plot.1 + EPS && clear_of(&taken, end.at, b));
            let Some(b) = seat else { return Ok((nodes, Some(at))) };
            let attrs = Attrs::new().set("text-anchor", "start").vega("font-family", family.as_str()).num("font-size", size).set("font-weight", weight.as_str()).set("font-style", *slant).set("fill", end.ink.as_str()).set(crate::contract::SERIES_KEY, end.name.as_str());
            let attrs = crate::legend_view::direct_label(self.view.as_ref(), attrs, &end.name);
            nodes.push(Node::text(Role::Label, (b.x1, b.y1 + rise), attrs, &end.text, b.into()));
            taken.push(Obstacle::label(b));
        }
        Ok((nodes, None))
    }
}
