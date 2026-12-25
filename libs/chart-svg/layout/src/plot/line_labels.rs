//! A line's value labels (`line/layout.rs`: the value-label text layer).
//! Where they sit depends on what the plot drew, the y axis' text included, so [`Late`] is placed by `plot_body`
//! once the axis exists; the ink of each label at its preferred spot grows the plot's margins ([`reach_inks`]). A layer's
//! captions (`layer_labels`) sit at the same spots, never moved.

use bind::context::Context;
use bind::bound::{self, LineLabels};
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::Node;
use serde_json::Value;
use board_model::primitives::LinkOpen;

use crate::chrome::font::{weight_css, ShapedWidth};
use crate::contract::{linked, value_label_group};
use crate::geom::Size;
use crate::plot::annotation::DataMark;
use crate::plot::seat::Seats;
use crate::plot::bar_labels::{label_node, weight_value, LabelFace, LabelSpot};
use crate::plot::placement::{touches,
    segment_box_distance, grid_rows, label_budget, obstacles, pair_sides, pair_spot, place_slid, priority_order, slid_spot, repeats_axis, repeats_axis_in, level_ends, gutter_spot, top_of_each_cluster, Gutter, Obstacle, warn_value_labels_no_markers, CaptionSpot, Field, LabelReq, Priority,
};
use crate::text_ink::{numeral_shift, text_ink};
use crate::vega_bounds::Bounds;

/// How near the plot's edge a datum stands to read in the label gutter of the axis there.
const AXIS_GUTTER_REACH: f64 = 12.0;

/// How far outside the plot's left edge a start label stands when several series start there beside a right axis.
pub const START_LABEL_GAP: f64 = 6.0;

/// How far a struck last value stands from its point, to the side of it.
const VALUE_SIDE_STEP: f64 = 6.0;

/// One tick label of the y axis as drawn: its measured box, its text, and where its text is anchored (plot frame).
pub struct Tick {
    pub ink: Bounds,
    pub text: String,
    pub x: f64,
    pub align: &'static str,
    /// The label's measured width, unclamped.
    pub width: f64,
    /// A tick label, which shapes the axis' label channel; the axis title does not.
    pub channel: bool,
}

/// The label channel of the y axis whose tick labels are `ticks`: where their text stands, the alignment it takes and
/// the widest label; `None` where it draws no tick text.
fn axis_channel(ticks: &[Tick]) -> Option<(f64, &'static str, f64)> {
    let first = ticks.iter().find(|tick| tick.channel)?;
    Some((first.x, first.align, ticks.iter().filter(|tick| tick.channel).map(|tick| tick.width).fold(0.0, f64::max)))
}

/// The amount a printed number stands for, its currency and magnitude suffix read; `None` for text that is not one number.
fn amount(text: &str, locale: &d3rs::format::Locale) -> Option<f64> {
    let grouped = locale.grouping.as_ref().map_or(text.to_string(), |grouping| text.replace(&grouping.separator, ""));
    let plain = locale.currency.iter().filter(|mark| !mark.is_empty()).fold(grouped, |text, mark| text.replace(mark.as_str(), ""));
    let plain = plain.replace(&locale.decimal, ".").replace(&locale.minus, "-");
    let (number, scale) = [("k", 1e3), ("K", 1e3), ("M", 1e6), ("B", 1e9), ("G", 1e9), ("T", 1e12), (locale.percent.as_str(), 1e-2)]
        .into_iter()
        .find_map(|(suffix, scale)| Some((plain.trim().strip_suffix(suffix)?, scale)))
        .unwrap_or((plain.trim(), 1.0));
    number.trim().parse::<f64>().ok().map(|number| number * scale)
}

/// Marks a theme's turn label until the plot's scale has read it; no render carries it.
pub(crate) const TURN_KEY: &str = "data-dbt-turn";

/// The anchor of the dot drawn for a label alone, on that label until the plot's scale has read it; no render carries it.
pub(crate) const DOT_KEY: &str = "data-dbt-dot";

/// One label before it is placed: its datum's pixel, what it prints and measures, and the hover text it announces.
struct Site {
    /// Its place among the labels, which draw in this order.
    at: usize,
    /// The datum it labels, by its place among the panel's datums.
    datum: usize,
    anchor: (f64, f64),
    width: f64,
    /// How far a centered spot slides so the anchor stands inside the label's digits.
    shift: f64,
    text: Option<String>,
    aria: String,
    value: f64,
    /// The datum's link, which wraps a scatter point's label.
    href: Option<bound::Href>,
    /// The datum's series, which owns the label's path and (beside several) its ink.
    series: usize,
    /// The datum's own marker radius (0 where it draws none).
    radius: f64,
    /// The datum stands at the first x of the plot, where several series start.
    first: bool,
    /// The datum is its series' last labeled one.
    last: bool,
    /// The ink and weight a matched `style.conditional` rule sets on this label.
    patch: Option<(Option<String>, Option<String>)>,
    /// The spot of a label on a plateau's band, where it differs from the plot's.
    spot: Option<CaptionSpot>,
    /// A turn the theme picked, not the author: a static export's gridline takes its place (`cartesian::xray_scale`).
    turn: bool,
    /// An area's start value whose seat over its point collides: it stands in the start column instead.
    aside: bool,
}

/// What an unstacked area's start values are read against: every series' edge, and each patterned fill with its series.
pub struct Ground {
    pub edges: Vec<DataMark>,
    pub patterned: Vec<(usize, DataMark)>,
}

/// Whose placement law a plot's labels follow.
#[derive(Clone)]
pub enum Law {
    /// A line's: its datums' series clusters, the axis' label channel, one path per series. `named` is per series whether it has a name:
    /// a lone uncolored line is keyed by "", and a tick never tells the value of a series so keyed.
    Line { named: Vec<bool> },
    /// A scatter's: every point owns its label and its path, and a pair of nearby points splits to either side
    /// (`pair_sides`). The labels' text group is named `group` (`layer_{fired rules + 1}_marks`).
    Points { group: String },
}

/// What a plot's marks are to the labels: the law that places them, whether they draw markers at all, each datum's
/// marker radius and each series' name in a warning ([`series_names`]).
pub struct Marks<'a> {
    pub law: Law,
    pub drawn: bool,
    /// The line draws points only at its labeled datums (`lines::Metrics::labeled_only`).
    pub labeled_only: bool,
    pub radius: &'a dyn Fn(&bound::Datum) -> f64,
    pub names: Vec<Option<String>>,
    /// `bound::Plane::one_ink`: every series shares one ink, so close line end values thin ([`Late::level_ends`]).
    pub one_ink: bool,
    /// Each series' ink, given where a line chart of several inks prints neutral labels: a crowded value puts every label in them.
    pub inks: Option<Vec<String>>,
    /// A lone area's first and last values (`bound::AreaStyle::flank_dot`).
    pub flanks: bool,
    /// That area also prints its high and low (`bound::EndDot::extremes`).
    pub extremes: bool,
}

/// The gap within which another line is about as close to a value as the value's own.
pub(crate) const NEAR_TIE: f64 = 8.0;

/// A datum's pixel on its line, and whether the line draws through it.
type Traced = ((f64, f64), bool);

/// Whether some line but `own` of `lines` lies within [`NEAR_TIE`] of `ink`.
fn crowded(lines: &[Vec<Traced>], own: usize, ink: &Bounds) -> bool {
    lines.iter().enumerate().any(|(series, line)| series != own && line.windows(2).any(|w| w[0].1 && w[1].1 && segment_box_distance(w[0].0, w[1].0, ink) <= NEAR_TIE))
}

/// Each of `series`' name as a left-out warning gives it: none for a plot's only series.
pub fn series_names(series: &[bound::Series]) -> Vec<Option<String>> {
    series.iter().map(|one| (series.len() > 1).then(|| one.display.clone())).collect()
}

/// A drawn tick's claim on a dropped value: its index, the series (`None`: unnamed, or a second one at the point) and the point.
type Claim = (usize, Option<usize>, (f64, f64));

/// Where the labels settled, and what that leaves of the plot around them.
pub struct Placed {
    /// The labels' text group.
    pub nodes: Vec<Node>,
    /// The anchors of the anchor-only dots whose label is neither drawn nor told: they draw nothing.
    pub gone: Vec<(f64, f64)>,
    /// A value stands past the card's edge, so its svg must not clip.
    pub spilled: bool,
}

/// The labels of a plot, waiting for the y axis they keep off.
pub struct Late {
    sites: Vec<Site>,
    spot: CaptionSpot,
    auto: bool,
    one_ink: bool,
    /// The author asked for the labels: one left out is told.
    asked: bool,
    /// The labels name their points (`LineLabels::names`).
    named: bool,
    /// Each series' name in that warning.
    names: Vec<Option<String>>,
    /// [`Marks::inks`] with each series' line in pixels.
    traced: Option<(Vec<String>, Vec<Vec<Traced>>)>,
    /// The facet panel the labels sit in: each panel's left-out labels are told apart, then summed for the chart.
    panel: usize,
    right: bool,
    has_points: bool,
    /// How a linked point's label opens its link.
    open: LinkOpen,
    law: Law,
    /// The line draws points only at its labels' anchors.
    anchored_only: bool,
    /// Those points dot every label of a dense line, so a dropped label takes its dot even beside a rail.
    dense_only: bool,
    size: Size,
    family: String,
    features: Vec<String>,
    font_size: f64,
    /// How far a `middle` label drops so its capitals center on its point, as a bar's do; none where `dy` is authored.
    optical: f64,
    weight: String,
    slant: Option<&'static str>,
    color: Option<String>,
    neutral: String,
    chart_id: String,
    /// Several series start at the plot's first x.
    several_starts: bool,
    /// The gridlines and numbers chart hover draws over the plot, and how far a value keeps from a gridline.
    hover_scale: Vec<Bounds>,
    /// Each number of that scale with its value, and how the chart writes a number.
    numbers: (Vec<(Bounds, f64)>, Option<d3rs::format::Locale>),
    /// Each series' ink, which a label takes where no color is authored: set beside several series.
    fills: Option<Vec<String>>,
    /// The canvas of an area's fill the labels lie over: with no authored color the ink or the canvas, whichever reads
    /// better against the fills under the label.
    over: Option<String>,
    /// The labels are an unstacked area's.
    over_area: bool,
    /// How many of the painter's marks stand before the labels, which they are placed against; `None` places them over all.
    after: Option<usize>,
    /// The points of the turns the label budget leaves out: an anchor-only dot is drawn for its label, so they take none.
    unbudgeted: Vec<(f64, f64)>,
    /// How far past the plot's right edge a value read first in a right axis' gutter may reach: the card's free space.
    spill: f64,
    /// The card's free space left of the plot.
    spill_left: f64,
    /// The free room past the card's left and right edges, which a lone area's end values alone may run into.
    reach: (f64, f64),
    flanks: bool,
    extremes: bool,
}

/// The plot width each label past a series' first two takes in its budget at rest (`label_budget`).
const LABEL_WIDTH: f64 = 150.0;

/// The labels of `labels` in panel `panel`, over its `datums`, on a plot of `size`: `at` is a datum's pixel. A turn picked by no
/// other anchor prints only within its series' budget (`label_budget` per [`LABEL_WIDTH`]) less the series' other anchors, the
/// most prominent first.
///
/// `axis` is the value axis the labels stand beside, which repaints a run of them (`value_axis::run_format`); a
/// nominal y has none.
pub fn plan(context: &Context, labels: &LineLabels, panel: usize, datums: &[bound::Datum], at: impl Fn(&bound::Datum) -> Result<(f64, f64), Diagnostic>, marks: Marks<'_>, size: Size, fills: Option<Vec<String>>, axis: Option<&bound::ValueAxis>, (book, chart_id): (&FontBook, &str)) -> Result<Late, Diagnostic> {
    let run = match (&labels.run, axis) {
        (Some(run), Some(axis)) => Some(crate::plot::value_axis::run_format(run, axis, size.height, d3rs::ticks::VERTICAL)?),
        _ => None,
    };
    let locale = &context.number_locale;
    let spot = CaptionSpot::of(&labels.position, (labels.dx, labels.dy), None).map_err(diag::err_internal)?;
    // The first x: every datum's, including one with no value, whose row still starts a series
    // there.
    let mut first_x: Option<f64> = None;
    for datum in datums {
        let x = at(datum)?.0;
        first_x = Some(first_x.map_or(x, |held| held.min(x)));
    }
    let starting: std::collections::HashSet<usize> = datums.iter().filter(|datum| at(datum).is_ok_and(|(x, _)| Some(x) == first_x)).map(|datum| datum.series).collect();
    let mut sites = Vec::with_capacity(labels.sites.len());
    let budget = label_budget(size.width, LABEL_WIDTH);
    let mut anchors: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for site in labels.sites.iter().filter(|site| site.panel == panel && site.turn.is_none()) {
        *anchors.entry(datums[site.datum].series).or_default() += 1;
    }
    let turns = |series: usize| budget.saturating_sub(anchors.get(&series).copied().unwrap_or(0));
    let mut unbudgeted = Vec::new();
    for site in labels.sites.iter().filter(|site| site.panel == panel) {
        if site.turn.is_some_and(|rank| rank >= turns(datums[site.datum].series)) {
            unbudgeted.push(at(&datums[site.datum])?);
            continue;
        }
        let datum = &datums[site.datum];
        let (text, digits) = match &run {
            Some(format) => {
                let text = format.paint_label(locale, site.value)?;
                let digits = bind::formats::DigitRun::of(&text);
                (Some(text), digits)
            }
            None => (site.text.clone(), site.digits),
        };
        let measure = |text: &str| book.shaped_width(text, measure::Typeface { family: &labels.family, features: &labels.features }, labels.size);
        let width = measure(text.as_deref().unwrap_or("")).map_err(diag::err_internal)?;
        let shift = match (&text, digits) {
            (Some(text), Some(digits)) => numeral_shift(text, digits, width, measure).map_err(diag::err_internal)?,
            _ => 0.0,
        };
        let anchor = at(datum)?;
        sites.push(Site { at: sites.len(), datum: site.datum, anchor, width, shift, text, aria: datum.tooltip.text(), value: datum.y1, href: datum.href.clone(), series: datum.series, radius: (marks.radius)(datum), first: Some(anchor.0) == first_x, last: false, patch: None, spot: None, turn: site.turn.is_some() && !labels.asked, aside: false });
    }
    let mut last_x: std::collections::HashMap<usize, f64> = std::collections::HashMap::new();
    for site in &sites {
        let held = last_x.entry(site.series).or_insert(site.anchor.0);
        *held = held.max(site.anchor.0);
    }
    for site in &mut sites {
        site.last = last_x[&site.series] == site.anchor.0;
    }
    let weight = weight_css(labels.weight.as_ref().map(weight_value).transpose()?.as_ref());
    let traced = match marks.inks {
        Some(inks) => {
            let mut lines = vec![Vec::new(); inks.len()];
            for datum in datums {
                lines[datum.series].push((at(datum)?, datum.defined));
            }
            // As drawn: in x order, and broken where a datum is undefined.
            lines.iter_mut().for_each(|line: &mut Vec<Traced>| line.sort_by(|a, b| a.0 .0.total_cmp(&b.0 .0)));
            Some((inks, lines))
        }
        None => None,
    };
    Ok(Late {
        traced,
        sites,
        spot,
        auto: labels.auto,
        one_ink: marks.one_ink,
        asked: labels.asked,
        named: labels.names,
        names: marks.names,
        panel,
        right: labels.right,
        has_points: marks.drawn,
        open: LinkOpen::Page,
        law: marks.law,
        anchored_only: marks.labeled_only,
        dense_only: labels.dense_only,
        size,
        family: labels.family.clone(),
        features: labels.features.clone(),
        font_size: labels.size,
        optical: if labels.dy.is_some() { 0.0 } else { measure::optical_middle_drop(book.cap_height_em(&labels.family).map_err(diag::err_internal)?, labels.size) },
        weight,
        slant: labels.slant.map(|slant| slant.as_str()),
        color: labels.color.clone(),
        neutral: labels.neutral.clone(),
        chart_id: chart_id.to_string(),
        several_starts: starting.len() > 1,
        fills,
        over: None,
        over_area: false,
        after: None,
        hover_scale: Vec::new(),
            numbers: (Vec::new(), None),
        unbudgeted,
        spill: 0.0,
        spill_left: 0.0,
        reach: (0.0, 0.0),
        flanks: marks.flanks,
        extremes: marks.extremes,
    })
}

impl Late {
    /// The labels follow the painter's first `marks` marks and are placed against them alone: a scatter's base labels lie under
    /// its layers' dots.
    pub fn after(self, marks: usize) -> Late {
        Late { after: Some(marks), ..self }
    }

    /// Where among the painter's marks the labels go, if not at the end.
    pub fn after_marks(&self) -> Option<usize> {
        self.after
    }

    /// A linked point's label opens its link as the point does.
    pub fn opening(self, open: LinkOpen) -> Late {
        Late { open, ..self }
    }

    /// Each label takes the ink and weight a `style.conditional` rule sets on its datum; `patches` is per panel datum.
    pub fn patched(mut self, patches: impl Fn(&bound::Datum) -> Option<(Option<String>, Option<String>)>, datums: &[bound::Datum]) -> Late {
        for site in &mut self.sites {
            site.patch = patches(&datums[site.datum]);
        }
        self
    }

    /// Each label on a plateau takes the spot of its band: `left` and `right` anchor at the band's edge, and the domain's leading or
    /// trailing band, with no room on that side, falls back to `top` at the band's center (`CaptionSpot::of`). `band` is a datum's
    /// `(leading, trailing)`, `None` off a plateau.
    pub fn banded(mut self, band: impl Fn(&bound::Datum) -> Option<(bool, bool)>, datums: &[bound::Datum], labels: &LineLabels) -> Result<Late, Diagnostic> {
        for site in &mut self.sites {
            if let Some(band) = band(&datums[site.datum]) {
                site.spot = Some(CaptionSpot::of(&labels.position, (labels.dx, labels.dy), Some(band)).map_err(diag::err_internal)?);
            }
        }
        Ok(self)
    }

    /// An unstacked area's labels over `ground`: a start value whose seat crosses an edge or another label, or lies on another
    /// series' pattern (where neither ink reads), stands outside the plot.
    pub fn of_area(mut self, ground: Option<&Ground>) -> Late {
        let Some(ground) = ground else { return self };
        let seats: Vec<Bounds> = self.sites.iter().map(|site| self.ink(site.anchor, site.width, &site.spot.unwrap_or(self.spot))).collect();
        let starts = self.auto && matches!(self.law, Law::Line { .. });
        for (at, site) in self.sites.iter_mut().enumerate().filter(|(_, site)| starts && site.first) {
            let mut others = Seats::of(&ground.edges, &[]);
            seats.iter().enumerate().filter(|(other, _)| *other != at).for_each(|(_, seat)| others.hold(*seat));
            let on_pattern = ground.patterned.iter().any(|(series, fill)| *series != site.series && fill.touches(&seats[at]));
            site.aside = on_pattern || !others.clear(&seats[at], site.anchor, None);
        }
        Late { over_area: true, ..self }
    }

    /// The card's free space left and right of the plot: how far a side value, or one read first in a right axis' gutter, may reach.
    pub fn spilling(self, (spill_left, spill): (f64, f64), reach: (f64, f64)) -> Late {
        Late { spill_left, spill, reach, ..self }
    }

    /// The labels read over the fills of an area on `canvas`.
    pub fn keeping(self, (hover_scale, numbers): (Vec<Bounds>, Vec<(Bounds, f64)>), locale: &d3rs::format::Locale) -> Late {
        Late { hover_scale, numbers: (numbers, Some(locale.clone())), ..self }
    }

    pub fn over_fills(self, canvas: Option<&str>) -> Late {
        Late { over: canvas.map(str::to_string), ..self }
    }

    /// The box of the scale number standing for the same amount as `text` prints.
    fn equal_number(&self, text: Option<&str>) -> Option<Bounds> {
        let (numbers, locale) = &self.numbers;
        let amount = amount(text?, locale.as_ref()?)?;
        numbers.iter().find(|(_, value)| (value - amount).abs() <= 1e-9 * value.abs().max(1.0)).map(|(b, _)| *b)
    }

    /// Several one-ink lines' end values, and those of them that print (`level_ends`).
    fn level_ends(&self) -> Option<(Vec<usize>, Vec<usize>)> {
        if !(self.auto && self.one_ink && matches!(self.law, Law::Line { .. })) {
            return None;
        }
        let edge = self.sites.iter().filter(|site| site.last).fold(f64::NEG_INFINITY, |x, site| x.max(site.anchor.0));
        // Where the rail prints the ends, each line's one labeled point is its first and its last: a start, not an end.
        let ends: Vec<&Site> = self.sites.iter().filter(|site| site.last && !site.first && site.anchor.0 >= edge - 1.0).collect();
        if ends.len() < 2 {
            return None;
        }
        let heights: Vec<f64> = ends.iter().map(|site| site.anchor.1).collect();
        let shown = level_ends(&heights, self.font_size).into_iter().map(|at| ends[at].at).collect();
        Some((ends.iter().map(|site| site.at).collect(), shown))
    }

    /// Start labels outside the plot: an area's colliding ones ([`Late::of_area`]) and several lines' beside a right axis.
    fn starts_outside(&self, site: &Site) -> bool {
        self.auto && site.first && matches!(self.law, Law::Line { .. }) && ((self.over_area && site.aside) || (self.right && self.several_starts))
    }

    /// The spot a site prefers: a start label outside the plot stands level with its point and [`START_LABEL_GAP`] left of it, an
    /// area's left of the plot's edge, as its end labels stand right of the other; the fit indents the plot to hold it.
    fn preferred(&self, site: &Site) -> CaptionSpot {
        // Beside a right axis a level value takes the axis' gutter instead (`place`), which costs the plot no width.
        if !self.right && self.level_ends().is_some_and(|(_, shown)| shown.contains(&site.at)) {
            return CaptionSpot { edge: None, align: "left", baseline: "middle", dx: site.radius + 4.0, dy: 0.0 };
        }
        if let Some(spot) = site.spot {
            return spot;
        }
        if self.starts_outside(site) {
            let edge = if self.over_area { site.anchor.0 } else { 0.0 };
            CaptionSpot { edge: None, align: "right", baseline: "middle", dx: -edge - START_LABEL_GAP, dy: 0.0 }
        } else {
            self.spot
        }
    }

    /// The ink of each label at its preferred spot, before the plot's own ink moves it: what the fit unions in.
    pub fn inks(&self) -> Vec<Bounds> {
        // A lone area's end values spill into the card's own space and never move the plot; room is reserved for its high and low.
        self.sites.iter().filter(|site| !self.flanks || (self.extremes && !site.first && !site.last)).map(|site| self.ink(site.anchor, site.width, &self.preferred(site))).collect()
    }

    /// What a series name keeps off beside its last value. A last value whose usual spot a gridline drawn at text contrast
    /// (`struck`) crosses moves to the side of its point, and the value is tied to its point where the name is not, so the name
    /// keeps off that side.
    pub fn struck_last_values(&self, struck: &[crate::plot::placement::Obstacle]) -> Vec<crate::plot::placement::Obstacle> {
        self.sites
            .iter()
            .filter(|site| site.last)
            .filter_map(|site| {
                let ink = self.ink(site.anchor, site.width, &self.preferred(site));
                struck.iter().any(|o| o.overlap(&ink) > 0.0).then(|| crate::plot::placement::Obstacle::label(Bounds::new(site.anchor.0 - site.width - VALUE_SIDE_STEP, ink.y1, site.anchor.0, ink.y2)))
            })
            .collect()
    }

    fn ink(&self, anchor: (f64, f64), width: f64, spot: &CaptionSpot) -> Bounds {
        text_ink(anchor.0 + spot.dx, anchor.1 + spot.dy, width, self.font_size, spot.align, spot.baseline)
    }

    /// The labels' text group, placed against `plot` (the grids, marks and rules drawn so far), the y axis' tick labels and
    /// the endpoint `rail` beside the plot, in its own frame.
    ///
    /// A label whose text the tick level with it already prints is dropped, and that tick, in the axis ink, stands for it
    /// (two series on one tick leave it plain).
    pub fn place(self, plot: &[Node], axis: &[Tick], rail: Option<crate::plot::placement::Frame<'_>>, canvas: &str) -> Result<Placed, Diagnostic> {
        let (plot_w, plot_h) = (self.size.width, self.size.height);
        let ticks: Vec<(f64, f64, String)> = axis.iter().map(|tick| (tick.ink.y1, tick.ink.y2, tick.text.clone())).collect();
        let edge_x = if self.right { plot_w } else { 0.0 };
        let line = matches!(self.law, Law::Line { .. });
        let mut kept: Vec<&Site> = self.sites.iter().collect();
        let mut thinned: Vec<&Site> = Vec::new();
        // Points that read as one take one label, on the series painted on top.
        if self.auto && line {
            let points: Vec<(f64, f64)> = kept.iter().map(|site| site.anchor).collect();
            let ranks: Vec<usize> = kept.iter().map(|site| site.series).collect();
            let keep = top_of_each_cluster(&points, &ranks);
            let level = self.level_ends();
            thinned = self.sites.iter().filter(|site| level.as_ref().is_some_and(|(ends, shown)| ends.contains(&site.at) && !shown.contains(&site.at))).collect();
            kept = kept.into_iter().zip(keep).filter(|(site, keep)| match &level { Some((ends, shown)) if ends.contains(&site.at) => shown.contains(&site.at), _ => *keep }).map(|(site, _)| site).collect();
        }
        // A scatter's labels are placed left to right, whatever order its rows came in. Names of points on one exact spot tell neither
        // from the other, so none is drawn; a value they share at an authored position prints once.
        let mut nameless: Vec<&Site> = Vec::new();
        // A point its author left unlabeled keeps its empty text and takes no seat.
        let mut blank: Vec<&Site> = Vec::new();
        if !line {
            (blank, kept) = kept.into_iter().partition(|site| site.text.as_deref().unwrap_or("").is_empty());
            kept.sort_by(|a, b| a.anchor.0.total_cmp(&b.anchor.0).then(a.anchor.1.total_cmp(&b.anchor.1)).then_with(|| a.text.cmp(&b.text)).then_with(|| a.aria.cmp(&b.aria)));
            if self.named {
                let (shared, alone): (Vec<_>, Vec<_>) = kept.chunk_by(|a, b| a.anchor == b.anchor).partition(|spot| spot.len() > 1);
                (nameless, kept) = (shared.concat(), alone.concat());
            } else if !self.auto {
                kept.dedup_by(|a, b| a.anchor == b.anchor && a.text == b.text);
            }
        }
        // An end point beside the value axis may read in that axis' label gutter when the plot has no room for it.
        let channel = axis_channel(axis).filter(|_| self.auto && line);
        // The gridlines' levels, drawn or only ticked. A scale the x-ray draws never hides a value: it only moves one.
        let levels: Vec<f64> = grid_rows(plot).into_iter().chain(ticks.iter().map(|(y1, y2, _)| (y1 + y2) / 2.0)).collect();
        let ceiling = |site: &Site| levels.iter().copied().filter(|y| *y < site.anchor.1).fold(f64::NEG_INFINITY, f64::max);
        let gutter_at = |site: &Site| {
            if self.flanks && site.first {
                let spot = CaptionSpot { edge: None, align: "right", baseline: "middle", dx: -START_LABEL_GAP, dy: 0.0 };
                return Some(Gutter { spot, x: (-self.spill_left - self.reach.0, site.anchor.0), first: true, only: true, ceiling: ceiling(site) });
            }
            if self.flanks && site.last {
                let dx = channel.map_or(0.0, |(lx, ..)| lx - site.anchor.0);
                let spot = CaptionSpot { edge: None, align: "left", baseline: "middle", dx, dy: 0.0 };
                return Some(Gutter { spot, x: (site.anchor.0, plot_w + self.spill + self.reach.1), first: true, only: true, ceiling: ceiling(site) });
            }
            // With no value axis beside the plot, a last value still reads first right of its dot, in the card's free space.
            let Some((lx, align, widest)) = channel else {
                let free = self.auto && line && site.last && axis.is_empty();
                return free.then_some(Gutter { spot: CaptionSpot { edge: None, align: "left", baseline: "middle", dx: 0.0, dy: 0.0 }, x: (site.anchor.0, plot_w + self.spill), first: true, only: false, ceiling: f64::NEG_INFINITY });
            };
            let beside = if self.right { site.last && plot_w - site.anchor.0 <= AXIS_GUTTER_REACH } else { site.first && self.several_starts && site.anchor.0 <= AXIS_GUTTER_REACH };
            // A value is set smaller than the ticks, so it starts flush at the gutter's plot side.
            let x = if align == "left" { (lx, lx + widest) } else { (lx - widest, lx) };
            // Beside a right axis the value starts at the gutter's plot side whatever the ticks' alignment; beside a left one it ends at the ticks' edge.
            let (align, at) = if self.right { ("left", x.0) } else { (align, lx) };
            let spot = CaptionSpot { edge: None, align, baseline: "middle", dx: at - site.anchor.0, dy: 0.0 };
            let level = self.ink(site.anchor, site.width, &spot);
            let first = self.right && ticks.iter().all(|(y1, y2, _)| level.y2 <= *y1 || level.y1 >= *y2);
            // A value that reads first there may spill past the ticks into the card's free space.
            let x = if first { (x.0, x.1.max(plot_w + self.spill)) } else { x };
            beside.then_some(Gutter { spot, x, first, only: false, ceiling: f64::NEG_INFINITY })
        };
        // A label on the y axis, or one beside it that fits its gutter, reading the text of the drawn tick level with its
        // point only repeats the axis: it is dropped and the tick, in the axis ink, stands for it (RJ 2026-12-21: on a collision the axis label
        // wins). Per drawn tick: the series (`None`: a second one at the same point) whose value it tells.
        let mut told_by_tick: Vec<Claim> = Vec::new();
        if self.auto {
            kept.retain(|site| {
                let beside = gutter_at(site).is_some_and(|gutter| site.width <= gutter.x.1 - gutter.x.0);
                let on_axis = (site.anchor.0 - edge_x).abs() < 1.0;
                let text = site.text.as_deref().unwrap_or("");
                // A value whose gutter seat would read onto the tick that spells it is told by that tick, whatever its height beside the point's.
                let tick = if on_axis || beside {
                    repeats_axis(site.anchor.1, text, &ticks).or_else(|| gutter_at(site).filter(|_| beside).and_then(|gutter| repeats_axis_in(&self.ink(site.anchor, site.width, &gutter.spot), text, &ticks)))
                } else {
                    None
                };
                let Some(tick) = tick else { return true };
                // A scatter's label that only repeats the axis is dropped and tells nothing (`scatter/layout.rs`).
                if let Law::Line { named } = &self.law {
                    told_by_tick.push((tick, named[site.series].then_some(site.series), site.anchor));
                    let peer = self.sites.iter().any(|other| other.series != site.series && (other.anchor.0 - site.anchor.0).abs() < 1.0 && (other.anchor.1 - site.anchor.1).abs() < 1.0);
                    if peer {
                        told_by_tick.push((tick, None, site.anchor));
                    }
                }
                false
            });
        }
        let sole: Vec<&Claim> = told_by_tick.iter().filter(|(tick, series, ..)| series.is_some() && told_by_tick.iter().filter(|other| other.0 == *tick).all(|other| other.1 == *series)).collect();
        // An anchor-only dot marks the point its label names: no drawn label and no tick telling it, no dot. A rail that
        // names each series beside its end already labels the dot there.
        let dots_of = |drawn: &[(f64, f64)]| -> Vec<(f64, f64)> {
            if !self.anchored_only {
                return Vec::new();
            }
            if rail.is_some() && !self.dense_only {
                return self.unbudgeted.clone();
            }
            let told_at: Vec<(f64, f64)> = sole.iter().map(|entry| entry.2).collect();
            self.sites.iter().map(|site| site.anchor).filter(|at| !drawn.contains(at) && !told_at.contains(at)).chain(self.unbudgeted.iter().copied()).collect()
        };
        if kept.is_empty() && nameless.is_empty() && blank.is_empty() {
            return Ok(Placed { nodes: Vec::new(), gone: dots_of(&[]), spilled: false });
        }
        let mut owners: Vec<usize> = Vec::new();
        let mut paths: Vec<Vec<(f64, f64)>> = Vec::new();
        let grid = grid_rows(plot);
        // A scatter's nearest pairs split to either side of their marks, where the grid rows leave room.
        let sides = match self.law {
            Law::Points { .. } if self.auto => pair_sides(&kept.iter().map(|site| site.anchor).collect::<Vec<_>>()),
            _ => vec![None; kept.len()],
        };
        let reqs: Vec<LabelReq> = kept
            .iter()
            .enumerate()
            .map(|(index, site)| {
                let preferred = match sides[index] {
                    Some(side) => pair_spot(side, site.anchor, site.width, self.font_size, plot_w, &grid),
                    None => self.preferred(site),
                };
                // A line's series own a path each; a scatter's points are a path of one.
                let key = if line { site.series } else { index };
                let owner = owners.iter().position(|owned| *owned == key).unwrap_or_else(|| {
                    owners.push(key);
                    paths.push(Vec::new());
                    owners.len() - 1
                });
                paths[owner].push(site.anchor);
                let outside = self.starts_outside(site);
                let gutter = gutter_at(site);
                // A scale number in the column sends a value that does not equal it back to the values that move.
                let level = self.level_ends().is_some_and(|(_, shown)| shown.contains(&site.at))
                    && gutter.is_none_or(|gutter| {
                        let at = self.ink(site.anchor, site.width, &gutter_spot(&gutter, site.radius));
                        !touches(&self.hover_scale, &at) || self.equal_number(site.text.as_deref()).is_some_and(|number| touches(&[number], &at))
                    });
                // It never moves, so its column is its preferred spot.
                let preferred = gutter.filter(|_| level).map_or(preferred, |gutter| gutter_spot(&gutter, site.radius));
                // An area leaves its high and low no seat by right: each takes one that touches nothing, or none.
                let clear = (self.extremes && !site.first && !site.last).then(|| site.value.to_bits());
                                LabelReq { clear, anchor: site.anchor, width: site.width, preferred, movable: !level && (self.auto || !line), authored: !self.auto, name: self.named, owner, group: if line { owner } else { 0 }, own_radius: site.radius, outside, gutter: if self.auto { gutter } else { None }, shift: site.shift, equal: self.equal_number(site.text.as_deref()), holds: self.over_area && site.first }
            })
            .collect();
        // A point that draws no name is still one a name could be read as belonging to.
        paths.extend(blank.iter().chain(&nameless).map(|site| vec![site.anchor]));
        let beside: Vec<crate::plot::placement::Frame<'_>> = rail.into_iter().collect();
        let mut field = Field { plot: (plot_w, plot_h), obstacles: obstacles(plot, &beside, canvas)?.into_iter().chain(axis.iter().map(|tick| Obstacle::mark(tick.ink))).collect(), paths, hover_scale: self.hover_scale.clone() };
        let values: Vec<f64> = kept.iter().map(|site| site.value).collect();
        let series_ix: Vec<usize> = reqs.iter().map(|req| req.owner).collect();
        let mut priority = if line { priority_order(&series_ix, &values) } else { Priority::in_order(reqs.len()) };
        // A tied high or low is tried from its latest point back, a line's tie rule.
        let tied: Vec<usize> = priority.order.iter().enumerate().filter(|(_, &i)| reqs[i].clear.is_some()).map(|(at, _)| at).collect();
        let mut latest: Vec<usize> = tied.iter().map(|&at| priority.order[at]).collect();
        latest.sort_unstable_by(|a, b| b.cmp(a));
        for (at, i) in tied.into_iter().zip(latest) {
            priority.order[at] = i;
        }
        let placed = place_slid(&reqs, &priority, self.font_size, &mut field);
        let spots: Vec<Option<CaptionSpot>> = placed.iter().map(|p| p.map(slid_spot)).collect();
        let face = LabelFace { family: &self.family, features: &self.features, size: self.font_size, weight: &self.weight, slant: self.slant };
        // One value about as near another line as its own puts every value in its series' ink.
        let told_apart = self.traced.as_ref().filter(|(_, lines)| self.color.is_none() && kept.iter().zip(&reqs).zip(&spots).any(|((site, req), spot)| spot.is_some_and(|spot| crowded(lines, site.series, &self.ink(req.anchor, req.width, &spot))))).map(|(inks, _)| inks);
        let mut nodes = Vec::new();
        let mut spilled = false;
        let drawn: Vec<(f64, f64)> = kept.iter().zip(&spots).filter(|(_, spot)| spot.is_some()).map(|(site, _)| site.anchor).collect();
        let seats = kept.iter().zip(&spots).filter_map(|(site, spot)| Some((*site, (*spot)?)));
        for (site, spot) in seats.chain(blank.iter().map(|site| (*site, self.preferred(site)))) {
            let ink = self.ink(site.anchor, site.width, &spot);
            spilled |= self.flanks && (ink.x1 < -self.spill_left || ink.x2 > plot_w + self.spill);
            let drop = if spot.baseline == "middle" { self.optical } else { 0.0 };
            let at = LabelSpot { x: site.anchor.0 + spot.dx, y: site.anchor.1 + spot.dy + drop, baseline: spot.baseline, anchor: match spot.align { "left" => "start", "right" => "end", _ => "middle" } };
            // No authored color: the label takes its series' ink where the theme asks or a value is crowded, else the neutral ink.
            let inherited = self.color.as_deref().or_else(|| self.fills.as_ref().or(told_apart).map(|inks| inks[site.series].as_str())).unwrap_or(&self.neutral);
            let painted = LabelFace { weight: site.patch.as_ref().and_then(|(_, weight)| weight.as_deref()).unwrap_or(face.weight), ..face };
            // A rule's label color is the ink outright; one that sets none leaves the contrast pick over the area's fills alone.
            let picked = match (&self.over, &self.color) {
                (Some(canvas), None) => crate::plot::annotation::text_over_fills(&crate::plot::annotation::DataMark::plot_marks(plot), canvas, &ink, inherited)?,
                _ => inherited,
            };
            let fill = site.patch.as_ref().and_then(|(color, _)| color.as_deref()).unwrap_or(picked);
            let label = label_node(&at, (0.0, 0.0), &painted, fill, Some(&site.aria), true, Some(site.text.as_deref().unwrap_or("")), Some(ink.into())).map_err(diag::err_internal)?;
            let mut label = label;
            if site.turn {
                label.attrs = std::mem::take(&mut label.attrs).set(TURN_KEY, "");
            }
            if self.anchored_only {
                label.attrs = std::mem::take(&mut label.attrs).set(DOT_KEY, format!("{} {}", site.anchor.0, site.anchor.1));
            }
            nodes.push((site.at, linked(site.href.as_ref(), self.open, label)));
        }
        nodes.sort_by_key(|(at, _)| *at);
        let mut left_out: Vec<bind::value_labels::LeftOut> = Vec::new();
        let seated = kept.iter().zip(&reqs).zip(&spots).filter(|((_, req), _)| req.movable).map(|((site, _), spot)| (site, spot.is_some()));
        for (site, drawn) in seated.chain(nameless.iter().chain(&thinned).map(|site| (site, false))) {
            let name = &self.names[site.series];
            let at = left_out.iter().position(|(held, ..)| held == name).unwrap_or_else(|| {
                left_out.push((name.clone(), 0, 0));
                left_out.len() - 1
            });
            left_out[at].1 += usize::from(!drawn);
            left_out[at].2 += 1;
        }
        left_out.retain(|(_, out, _)| *out > 0);
        if self.asked && !left_out.is_empty() {
            diagnostic::warn(bind::value_labels::left_out(&self.chart_id, &left_out).with_sink_param("panel", Value::from(self.panel)));
        }
        if self.asked && line && self.auto && !self.has_points && owners.len() > 1 {
            warn_value_labels_no_markers(&self.chart_id);
        }
        let group = match &self.law {
            Law::Line { .. } => "layer_4_marks",
            Law::Points { group } => group,
        };
        Ok(Placed { nodes: vec![value_label_group(group, nodes.into_iter().map(|(_, label)| label).collect()).map_err(diag::err_internal)?], gone: dots_of(&drawn), spilled })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn late(anchors: &[(f64, f64)], auto: bool) -> Late {
        let sites = anchors.iter().enumerate().map(|(at, &anchor)| Site { at, datum: 0, anchor, width: 20.0, shift: 0.0, text: Some("1".into()), aria: String::new(), value: 1.0, href: None, series: 0, radius: 0.0, first: false, last: false, patch: None, spot: None, turn: false, aside: false }).collect();
        Late {
            sites,
            spot: CaptionSpot::top(),
            auto,
            one_ink: false,
            asked: true,
            named: false,
            names: vec![None],
            panel: 0,
            right: false,
            has_points: true,
            open: LinkOpen::Page,
            law: Law::Line { named: vec![true] },
            anchored_only: false,
            dense_only: false,
            size: Size { width: 200.0, height: 200.0 },
            family: "Inter".into(),
            features: Vec::new(),
            font_size: 11.0,
            optical: 0.0,
            weight: "400".into(),
            slant: None,
            color: None,
            neutral: "#313233".into(),
            chart_id: "c".into(),
            several_starts: false,
            fills: None,
            traced: None,
            over: None,
            over_area: false,
            after: None,
            hover_scale: Vec::new(),
            numbers: (Vec::new(), None),
            unbudgeted: Vec::new(),
            spill: 0.0,
            spill_left: 0.0,
            reach: (0.0, 0.0),
            flanks: false,
            extremes: false,
        }
    }

    fn drawn(late: Late) -> usize {
        let placed = late.place(&[], &[], None, "#ffffff").unwrap().nodes;
        assert_eq!(placed.len(), 1, "one text group");
        placed[0].children().len()
    }

    #[test]
    fn points_that_read_as_one_take_one_label_unless_the_position_is_authored() {
        let anchors = [(100.0, 100.0), (102.0, 100.0), (150.0, 60.0)];
        assert_eq!(drawn(late(&anchors, true)), 2, "the coincident pair keeps one label");
        assert_eq!(drawn(late(&anchors, false)), 3, "an authored position labels every point");
    }

    /// A scatter's label at the axis edge that reads the text of the tick level with it is dropped: a scatter filters such a label out and tells nothing, where a line's dot is told by the tick.
    /// No recorded board reaches the case, since a scatter's x scale insets its points by `point_x_padding`, so a point rarely sits within the filter's pixel of the axis edge.
    #[test]
    fn a_scatter_label_that_repeats_a_tick_is_dropped() {
        let mut labels = late(&[(0.0, 100.0)], true);
        labels.law = Law::Points { group: "layer_1_marks".into() };
        let tick = Tick { ink: Bounds::new(-20.0, 95.0, -6.0, 105.0), text: "1".into(), x: -6.0, align: "right", width: 14.0, channel: true };
        let placed = labels.place(&[], &[tick], None, "#ffffff").unwrap();
        assert!(placed.nodes.iter().all(|group| group.children().is_empty()), "the repeating label is dropped");
    }

    /// A label that only repeats the tick level with it is dropped and the tick tells its value: asked for or not, it is not
    /// left out.
    #[test]
    fn a_label_that_repeats_its_tick_is_not_counted_as_left_out() {
        let labels = late(&[(0.0, 100.0)], true);
        let tick = Tick { ink: Bounds::new(-20.0, 95.0, -6.0, 105.0), text: "1".into(), x: -6.0, align: "right", width: 14.0, channel: true };
        let (placed, warned) = diagnostic::collect(|| labels.place(&[], &[tick], None, "#ffffff").unwrap());
        assert!(placed.nodes.iter().all(|group| group.children().is_empty()), "the repeat is dropped");
        assert!(warned.is_empty(), "{warned:?}");
    }

    #[test]
    fn a_conditional_rules_ink_and_weight_paint_its_points_label() {
        let mut labels = late(&[(50.0, 100.0), (150.0, 100.0)], false);
        labels.sites[1].patch = Some((Some("#ff0000".into()), Some("700".into())));
        let placed = labels.place(&[], &[], None, "#ffffff").unwrap().nodes;
        let texts = placed[0].children();
        assert_eq!((texts[0].attrs.get("fill"), texts[0].attrs.get("font-weight")), (Some("#313233"), Some("400")));
        assert_eq!((texts[1].attrs.get("fill"), texts[1].attrs.get("font-weight")), (Some("#ff0000"), Some("700")));
    }
}
