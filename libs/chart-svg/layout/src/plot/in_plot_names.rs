//! A line's series named inside its plot, each beside its own line, when the chart's names
//! stand over the plot instead of on a rail (`key.direct.position`). `lines` builds the job over the runs it drew; the plot's
//! body places it once the axes exist, so the names keep off every tick label, gridline, annotation and mark, and the value
//! labels placed after keep off the names.

use crate::legend_view::LegendView;
use crate::plot::rail::RailFonts;
use crate::plot::placement::{obstacles, Field, Obstacle};
use crate::plot::series_names::{band_name, follow_where_clear, place_series_names, BandFill, Geometry, Name, Outcome};
use crate::vega_bounds::Bounds;
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::{Attrs, Node, Role};

/// What one name is drawn as.
struct Label {
    text: String,
    ink: String,
    band: Option<BandFill>,
    recede: Option<crate::selected::Recede>,
}

/// The names of a plot's series, ready to place: each name measured, set against its line's runs.
pub struct Names {
    names: Vec<Name>,
    labels: Vec<Label>,
    family: String,
    size: f64,
    weight: String,
    slant: &'static str,
    /// The annotations' marks and text, which a name keeps off.
    annotations: Vec<Obstacle>,
    plot: (f64, f64),
    canvas: String,
    /// The text ink a name held on a dark tile takes where it reads better there than the canvas.
    neutral: String,
    /// A series that does not run left to right cannot be named beside its line.
    ordered: bool,
    /// Whether a name may follow its line through the data points: a stair's risers and a basis spline stand off that path.
    through_points: bool,
    /// The series a key names already, which the plot never names.
    unnamed: Vec<String>,
    /// `key.direct.position: overlay`: the names of chart `forced` stand in the plot whatever the fit, a name with no clear spot drawn where it overlaps least.
    forced: Option<String>,
    /// The view a click on a name sets, as on its legend entry or rail label.
    view: Option<LegendView>,
}

/// Why the names do not stand inside the plot: `auto` then keeps the rail, whatever the reason.
#[derive(Debug)]
pub enum Unfit {
    /// A series that does not run left to right cannot be named beside its line.
    Unordered,
    /// A name finds no clear spot (`WARN-DIRECT-OVERLAY-COLLIDES`).
    NoClearSpot,
    Failed(Diagnostic),
}

/// A series to name: its text, its ink and the line or band it is named on, in plot pixels.
pub struct Named {
    pub text: String,
    pub ink: String,
    pub geometry: Geometry,
    /// The x the name prefers inside the plot (`key.direct.overlay_x`).
    pub prefer_x: Option<f64>,
    /// What fills the band the name is set in; a line has none.
    pub band: Option<BandFill>,
    /// How far the name recedes under the variable the chart's link sets, once its ink reads against the band.
    pub recede: Option<crate::selected::Recede>,
}

impl Names {
    /// The names of `series`, measured in `family` at `size` and `weight`, over a plot of `plot` pixels.
    pub fn of(series: Vec<Named>, (family, size, weight, slant): (String, f64, String, &'static str), annotations: Vec<Obstacle>, plot: (f64, f64), (canvas, neutral): (&str, &str), through_points: bool, keyed: &[String], forced: Option<&str>, book: &FontBook) -> Result<Self, Diagnostic> {
        let xs = |geometry: &Geometry| -> Vec<f64> {
            match geometry {
                Geometry::Line(runs) => runs.iter().flatten().map(|p| p.0).collect(),
                Geometry::Band(runs) => runs.iter().map(|r| r.0).collect(),
            }
        };
        let ordered = series.iter().all(|named| xs(&named.geometry).windows(2).all(|pair| pair[1] >= pair[0]));
        let one_ink = series.windows(2).all(|pair| pair[0].ink == pair[1].ink);
        let (mut names, mut labels, mut unnamed) = (Vec::new(), Vec::new(), Vec::new());
        for (owner, named) in series.into_iter().enumerate() {
            if xs(&named.geometry).is_empty() {
                continue;
            }
            if keyed.contains(&named.text) {
                unnamed.push(named.text);
                continue;
            }
            let measure = |text: &str| book.painted(text, &family, size, &weight);
            let edges = named.text.char_indices().map(|(at, _)| at).chain([named.text.len()]).map(|at| measure(&named.text[..at])).collect::<Result<Vec<f64>, String>>().map_err(diag::err_internal)?;
            names.push(Name { owner, size: (edges[edges.len() - 1], size), text: named.text.clone(), edges, geometry: named.geometry, prefer_x: named.prefer_x, one_ink });
            labels.push(Label { text: named.text, ink: named.ink, band: named.band, recede: named.recede });
        }
        Ok(Names { names, labels, family, size, weight, slant, annotations, plot, canvas: canvas.to_string(), neutral: neutral.to_string(), ordered, through_points, unnamed, forced: forced.map(str::to_string), view: None })
    }

    /// The names, each a button as its legend entry is when `view` presses the chart's series.
    pub fn pressed(self, view: Option<LegendView>) -> Self {
        Names { view, ..self }
    }

    /// The names as nodes, placed against `plot`'s nodes and the y axis' `ticks`; an error where one finds no clear spot.
    /// Also the series left to a key: a name too short or too thin to read, or one the plane's key already lists.
    /// A name follows its line where that leaves every name clear; under `auto` a name along its line never turns the pick.
    pub fn place(mut self, plot: &[Node], ticks: Vec<Obstacle>, last_values: Vec<Obstacle>) -> Result<(Vec<Node>, Vec<String>), Unfit> {
        if !self.ordered {
            return Err(Unfit::Unordered);
        }
        let mut field_obstacles = obstacles(plot, &[], &self.canvas).map_err(Unfit::Failed)?;
        field_obstacles.extend(ticks);
        field_obstacles.extend(self.annotations.iter().cloned());
        field_obstacles.extend(last_values);
        let place = |follow: bool| {
            let mut field = Field { plot: self.plot, obstacles: field_obstacles.clone(), paths: Vec::new() };
            place_series_names(&self.names, &mut field, follow && self.through_points)
        };
        let outcomes = follow_where_clear(place, self.forced.is_none());
        let (mut nodes, mut colliding) = (Vec::new(), Vec::new());
        let above = crate::text_ink::baseline_rise(self.size, "alphabetic");
        for (k, (label, outcome)) in self.labels.iter().zip(outcomes).enumerate() {
            let spot = match outcome {
                Outcome::Placed(spot) => spot,
                Outcome::Collides(spot) => {
                    colliding.push(label.text.as_str());
                    spot
                }
                // Shorter than its name, or too thin to see: the key beside the plot names it.
                Outcome::Thin | Outcome::TooThin => {
                    self.unnamed.push(label.text.clone());
                    continue;
                }
            };
            let b: Bounds = spot.b;
            let ink = match (&label.band, &self.names[k].geometry) {
                (Some(fill), Geometry::Band(runs)) => {
                    let (ink, ground) = band_name(fill, &label.ink, &b, runs, (&self.canvas, self.size), || Ok(self.neutral.clone())).map_err(Unfit::Failed)?;
                    nodes.extend(ground);
                    ink
                }
                _ => label.ink.clone(),
            };
            let ink = crate::selected::ink(label.recede, &ink);
            let attrs = Attrs::new().set("text-anchor", "start").vega("font-family", self.family.as_str()).num("font-size", self.size).set("font-weight", self.weight.as_str()).set("font-style", self.slant).set("fill", ink.as_str()).set(crate::contract::SERIES_KEY, label.text.as_str());
            let attrs = crate::legend_view::direct_label(self.view.as_ref(), attrs, &label.text);
            nodes.push(match &spot.glyphs {
                None => Node::text(Role::Label, (b.x1, b.y1 + above), attrs, label.text.as_str(), b.into()),
                // Along its line the name stays one `<text>`, a `<tspan>` per glyph set at the glyph's start on its baseline and
                // turned there, so SVG, PNG and PDF draw it alike and it still reads, selects and hovers as the whole name.
                Some(glyphs) => {
                    let starts: Vec<(f64, f64)> = glyphs
                        .iter()
                        .zip(self.names[k].edges.windows(2))
                        .map(|((glyph, _), edge)| {
                            let (sin, cos) = glyph.angle.to_radians().sin_cos();
                            let half = (edge[1] - edge[0]) / 2.0;
                            (glyph.at.0 - half * cos, glyph.at.1 - half * sin)
                        })
                        .collect();
                    let runs = label
                        .text
                        .chars()
                        .zip(glyphs)
                        .zip(&starts)
                        .map(|((letter, (glyph, _)), &(x, y))| scene::Run::Tspan { x: Some(x), y: Some(y), dx: None, dy: None, attrs: Attrs::new().num("rotate", glyph.angle), runs: vec![scene::Run::Chars(scene::Chars::new(letter.to_string(), scene::Escape::Attr))] })
                        .collect();
                    Node::new(Role::Label, attrs, scene::Shape::Text { at: starts[0], bounds: b.into(), runs })
                }
            });
        }
        // Under `auto` a name with no clear spot turns the chart back to its rail (`named_layout`): the plot is not drawn.
        if let Some(chart_id) = &self.forced {
            crate::plot::series_names::warn_collisions(chart_id, &colliding);
        } else if !colliding.is_empty() {
            return Err(Unfit::NoClearSpot);
        }
        Ok((nodes, self.unnamed))
    }
}
