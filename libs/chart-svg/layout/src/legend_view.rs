//! Legend view: what a chart's legend entries do when clicked, beyond what its series are.
//!
//! A chart with no color-keyed `link:` shows only the clicked series: the runtime writes the
//! per-chart param `_dct_legend_<chart-id>` (one series name, or a repeated key for several) and
//! the board re-renders; the chart then draws marks for the shown series only. Colors, legend
//! entries and stack order stay those of the whole series set, so a shown series keeps its color
//! and every entry stays drawn, a hidden one receded. The value axis fits the shown rows (a view
//! that shows none keeps the whole chart's axis) while the plot box stays where the chart with no
//! view puts it (`pin_plot_box`); category axes and the shape scale stay the whole chart's.
//!
//! A chart whose `link:` sets a declared select, radio or multiselect variable from its color
//! has its rows filtered by the query itself: its legend lists every option in option order, then
//! any series the rows hold that is no option, and recedes the ones the variable does not hold. A
//! click sets the variable. A faceted chart takes no view param: its legend only previews.
//!
//! A legend entry, and a direct label that names a series, carries the param it sets and the value a
//! click sets, so the runtime applies it as it stands.

use scene::{Attrs, Node, Role, Shape};
use serde_json::Value;

use crate::chrome::axis_style::AxisStyle;
use crate::geom::{Insets, Rect};
use crate::selected::Recede;
use bind::bound::Toggle;
use bind::legend_view::{Press, Variable};

#[derive(Clone, Debug, PartialEq)]
pub struct LegendView {
    source: Source,
    recede: Recede,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// The chart's own view param, holding the series a click left shown; nothing held shows every series.
    Param(Variable),
    /// A declared variable the chart's link sets from its color.
    Variable(Variable),
}

/// The family a legend view applies to: only bar, line and pie legends set a linked variable.
#[derive(Clone, Copy, PartialEq)]
pub enum Family {
    Bar,
    Line,
    Scatter,
    Pie,
}

/// What a chart's bind knows that decides whether its legend can hide series.
pub struct ViewFacts<'a> {
    pub family: Family,
    pub color: Option<&'a str>,
    /// The fields the chart is split into panels by.
    pub panel_fields: Vec<&'a str>,
    /// A wide chart's series are measures; its legend labels are not the values a link keys by.
    pub wide: bool,
    /// A normalized stack makes the shown series fill the whole column.
    pub normalized: bool,
    /// A layer or a strip names series of its own.
    pub layered: bool,
    /// The color is a scale over a magnitude, not a set of series.
    pub continuous_color: bool,
}

impl LegendView {
    pub fn new(source: Source, recede: Recede) -> Self {
        LegendView { source, recede }
    }

    /// The view the board holds on a legend whose entries `toggle` presses: the chart's own view param.
    pub fn of_toggle(toggle: &Toggle) -> Self {
        let source = match &toggle.declared {
            Some(variable) => Source::Variable(variable.clone()),
            None => Source::Param(Variable::view(&toggle.param, toggle.held.clone(), toggle.domain.clone())),
        };
        LegendView::new(source, Recede::new(&toggle.recede.0, toggle.recede.1))
    }

    pub fn source(&self) -> &Source {
        &self.source
    }

    /// The series whose marks the chart draws: the shown ones of a view param, the ones its rows
    /// hold under a variable (the query already filtered them).
    pub fn shows(&self, series: &str) -> bool {
        match &self.source {
            Source::Param(view) => view.holds(series),
            Source::Variable(variable) => variable.shows(series),
        }
    }

    /// Whether the entry of `series` is at full ink: shown, or held by the variable (or nothing is).
    pub(crate) fn holds(&self, series: &str) -> bool {
        match &self.source {
            Source::Param(variable) | Source::Variable(variable) => variable.holds(series),
        }
    }

    /// The board param the entries set: the chart's view param, or the variable.
    pub fn param(&self) -> &str {
        match &self.source {
            Source::Param(variable) | Source::Variable(variable) => &variable.param,
        }
    }

    /// The series a linked legend lists whole, in legend order: the variable's options, then the
    /// rows' series that are none. `None` for a view param.
    pub fn series(&self) -> Option<&[String]> {
        match &self.source {
            Source::Variable(variable) => Some(variable.domain()),
            Source::Param(_) => None,
        }
    }

    /// `series`' position in the legend, the palette slot an unbound scale gives it.
    pub fn slot(&self, series: &str) -> Option<usize> {
        match &self.source {
            Source::Variable(variable) => variable.slot(series),
            Source::Param(_) => None,
        }
    }

    /// How far `series`' entry or label recedes: it is not shown.
    pub fn recede_of(&self, series: &str) -> Option<Recede> {
        (!self.holds(series)).then_some(self.recede)
    }

    /// What a click on `series` sets, `None` for a lone series, whose click would change nothing: `bind::legend_view`'s rule.
    pub(crate) fn press(&self, series: &str) -> Option<Press> {
        match &self.source {
            Source::Param(variable) | Source::Variable(variable) => variable.press(series),
        }
    }

    /// `attrs` of the direct label naming `series`: receded when the series is hidden, and a button.
    pub fn direct_label(&self, attrs: Attrs, series: &str) -> Attrs {
        let attrs = match self.recede_of(series) {
            Some(recede) => recede.recede_attrs(attrs, &["fill", "stroke"]),
            None => attrs,
        };
        self.clickable(attrs, series)
    }

    /// `attrs` of the legend entry or direct label naming `series`, made a button: the param it
    /// sets, the value a click sets, and the keyboard and assistive-technology attributes.
    pub fn clickable(&self, attrs: Attrs, series: &str) -> Attrs {
        match self.press(series) {
            Some(press) => crate::contract::press_attrs(attrs, &press),
            None => attrs,
        }
    }

    /// Whether the chart hides anything a clear would show again: a variable holds a value, or a
    /// view param shows fewer than all the series.
    pub fn clearable(&self) -> bool {
        match &self.source {
            Source::Variable(variable) => variable.is_held(),
            Source::Param(view) => view.hides_any(),
        }
    }

    /// The JSON the runtime sends to clear, as a last click off sets it.
    fn cleared(&self) -> String {
        match &self.source {
            Source::Param(variable) | Source::Variable(variable) => variable.cleared().to_string(),
        }
    }
}

/// `attrs` of the direct label naming `series`, made a button when the chart has a legend view.
pub fn direct_label(view: Option<&LegendView>, attrs: Attrs, series: &str) -> Attrs {
    match view {
        Some(view) => view.direct_label(attrs, series),
        None => attrs,
    }
}

/// How many times the padding is renegotiated before the plot box is declared unsettled.
const PIN_PASSES: usize = 6;

/// How close two plot boxes must be, in px, to be the same box.
const PIN_TOLERANCE: f64 = 1e-6;

/// The step, in px, a ceiled fit margin moves the plot box by.
const PIN_STEP: f64 = 1.0;

fn same_box(a: Rect, b: Rect) -> bool {
    [a.x - b.x, a.y - b.y, a.width - b.width, a.height - b.height].iter().all(|delta| delta.abs() < PIN_TOLERANCE)
}

/// The farthest any edge of `a` sits from the same edge of `b`, in px.
fn edge_drift(a: Rect, b: Rect) -> f64 {
    [a.x - b.x, a.y - b.y, (a.x + a.width) - (b.x + b.width), (a.y + a.height) - (b.y + b.height)].iter().fold(0.0_f64, |m, d| m.max(d.abs()))
}

/// `lay` (a layout under the given padding, giving the plot box it settled on and whatever else the
/// caller keeps) run until that box is `whole`'s: a value axis fitted to the shown rows has other
/// tick labels, whose ink would move the plot, so the card's padding gives up what the labels
/// gain. The unviewed chart's own layout is never touched. The left and right padding never go
/// below zero, since a value axis's labels reach toward those edges: ink wider than the whole
/// chart's gutter and the authored padding together stays on the card and moves the plot by what
/// it exceeds instead. The top and bottom give way freely: the ink there is a half-line of the
/// end tick labels, over the title band and the category labels.
///
/// Vega's fit ceils each margin and stops after a fixed number of passes, so the plot box moves in
/// whole-pixel steps that can skip the unviewed box. When the renegotiation returns to a padding it
/// tried, no padding lands the box: the closest box it reached stands if every edge is within
/// [`PIN_STEP`] of the unviewed one.
pub fn pin_plot_box<T>(
    whole: Rect,
    authored: Option<Insets>,
    mut lay: impl FnMut(Insets) -> Result<(Rect, T), diagnostic::Diagnostic>,
) -> Result<T, diagnostic::Diagnostic> {
    let edges = |p: Insets| [p.left, p.right, p.top, p.bottom];
    let mut pad = authored.unwrap_or(Insets { left: 0.0, right: 0.0, top: 0.0, bottom: 0.0 });
    let (mut at, mut laid) = lay(pad)?;
    let mut tried = vec![(pad, at)];
    let mut spent = false;
    for _ in 0..PIN_PASSES {
        if same_box(at, whole) {
            return Ok(laid);
        }
        let (dx, dy, dw, dh) = (whole.x - at.x, whole.y - at.y, whole.width - at.width, whole.height - at.height);
        let wanted = Insets { left: pad.left + dx, right: pad.right - dx - dw, top: pad.top + dy, bottom: pad.bottom - dy - dh };
        let next = Insets { left: wanted.left.max(0.0), right: wanted.right.max(0.0), ..wanted };
        spent = wanted.left < 0.0 || wanted.right < 0.0;
        if edges(next) == edges(pad) {
            break;
        }
        if tried.iter().any(|&(p, _)| edges(p) == edges(next)) {
            let (closest, box_at) = tried.iter().copied().min_by(|a, b| edge_drift(a.1, whole).total_cmp(&edge_drift(b.1, whole))).expect("one padding tried");
            if edge_drift(box_at, whole) <= PIN_STEP + PIN_TOLERANCE {
                return Ok(if edges(closest) == edges(pad) { laid } else { lay(closest)?.1 });
            }
            break;
        }
        pad = next;
        (at, laid) = lay(pad)?;
        tried.push((pad, at));
    }
    if same_box(at, whole) || spent {
        return Ok(laid);
    }
    Err(format!("legend view: the plot box {at:?} does not settle on the unviewed chart's {whole:?}").into())
}

/// The rows a value axis fits: those the view draws, or the whole chart's when it draws none.
pub fn axis_rows<'a>(
    whole: Option<&'a [serde_json::Map<String, Value>]>,
    shown: &'a [serde_json::Map<String, Value>],
) -> &'a [serde_json::Map<String, Value>] {
    whole.filter(|_| shown.is_empty()).unwrap_or(shown)
}

/// Whether the legend view of a chart (if it has one) leaves `series` shown.
pub fn shown(view: Option<&LegendView>, series: &str) -> bool {
    view.is_none_or(|view| view.shows(series))
}

pub const CLEAR_FULL: &str = "\u{d7} CLEAR";
pub const CLEAR_GLYPH: &str = "\u{d7}";
pub const CLEAR_GAP: f64 = 8.0;
const CLEAR_TRACKING_EM: f64 = 0.08;

/// The control sits one size step below the labels it clears.
pub fn clear_size(label_size: f64) -> f64 {
    label_size - 2.0
}

/// `text_w`, the width of `text` at `size`, with the control's letter spacing.
fn tracked(text_w: f64, text: &str, size: f64) -> f64 {
    text_w + CLEAR_TRACKING_EM * size * text.chars().count() as f64
}

/// The words that fit `available`, the control's text width at `size` being `text_width`: the full label, else the glyph alone.
fn clear_text_fitting(text_width: &impl Fn(&str, f64) -> Result<f64, String>, available: f64, size: f64) -> Result<&'static str, String> {
    Ok(if tracked(text_width(CLEAR_FULL, size)?, CLEAR_FULL, size) <= available { CLEAR_FULL } else { CLEAR_GLYPH })
}

/// The control, hidden: a static picture states the held values in the filter bar and the runtime
/// reveals it. `font` is the labels' (family, size, weight, style); `ink` is receded halfway and
/// hover restores it (`data-dbt-clear-ink`).
pub fn clear_node(view: &LegendView, text: &str, width: f64, ink: &str, x: f64, top: f64, font: (&str, f64, &str, &str)) -> Node {
    let (family, label_size, weight, style) = font;
    let size = clear_size(label_size);
    let attrs = Attrs::new()
        .set("text-anchor", "start")
        .vega("font-family", family)
        .num("font-size", size)
        .set("font-weight", weight)
        .set("font-style", style)
        .set("letter-spacing", format!("{CLEAR_TRACKING_EM}em"))
        .set("fill", view.recede.halfway(ink))
        .set("visibility", "hidden")
        .set("pointer-events", "visiblePainted")
        .set("data-dbt-clear-var", view.param())
        .set("data-dbt-clear-next", view.cleared())
        .set("data-dbt-clear-ink", ink);
    let at = (x, top + measure::baseline_shift("top", size));
    Node::text(Role::Chrome, at, attrs, text, crate::text::line_ink(at, width, size, "start"))
}

/// The control of a direct-label rail `pane_w` wide: left-aligned at `x`, one gap below the lowest
/// of `labels` (their `(top, bottom)`); one gap above the highest when below leaves `bounds` (the
/// column's `(top, bottom)`); at the column's bottom edge when neither fits. It says "× CLEAR"
/// when that fits the pane and "×" when it does not.
pub fn clear_control(
    view: Option<&LegendView>,
    ink: Option<&str>,
    x: f64,
    labels: &[(f64, f64)],
    bounds: (f64, f64),
    pane_w: f64,
    font: (&str, f64, &str, &str),
    text_width: impl Fn(&str, f64) -> Result<f64, String>,
) -> Result<Option<Node>, String> {
    let Some(view) = view.filter(|view| view.clearable()) else { return Ok(None) };
    let ink = ink.ok_or("legend.label.font.color absent (theme required)")?;
    let size = clear_size(font.1);
    let lowest = labels.iter().map(|&(_, bottom)| bottom).fold(f64::NEG_INFINITY, f64::max);
    let highest = labels.iter().map(|&(top, _)| top).fold(f64::INFINITY, f64::min);
    let (below, above) = (lowest + CLEAR_GAP, highest - CLEAR_GAP - size);
    let top = if below + size <= bounds.1 {
        below
    } else if above >= bounds.0 {
        above
    } else {
        bounds.1 - size
    };
    let text = clear_text_fitting(&text_width, pane_w, size)?;
    Ok(Some(clear_node(view, text, tracked(text_width(text, size)?, text, size), ink, x, top, font)))
}

/// The control of a one-row key: left-aligned at `x` on the names' `baseline`, "× CLEAR" when that fits `room` and "×" when it
/// does not.
pub fn clear_in_row(
    view: &LegendView,
    ink: &str,
    (x, baseline): (f64, f64),
    room: f64,
    font: (&str, f64, &str, &str),
    text_width: impl Fn(&str, f64) -> Result<f64, String>,
) -> Result<Option<Node>, String> {
    if !view.clearable() {
        return Ok(None);
    }
    let size = clear_size(font.1);
    let text = clear_text_fitting(&text_width, room, size)?;
    let width = tracked(text_width(text, size)?, text, size);
    let top = baseline - measure::baseline_shift("top", size);
    Ok(Some(clear_node(view, text, width, ink, x, top, font)))
}

/// What the placement of a boxed legend's clear control reads off the legend: where its last row and its box stand.
#[derive(Clone, Copy, Debug)]
pub struct ClearBox {
    /// The last entry row's top, in from the entries' top; 0 for a legend with no row.
    pub last_row: f64,
    /// The entries' ink width.
    pub grid_width: f64,
    /// The swatch cell's side.
    pub swatch: f64,
    /// The padding between the entries and the box's edge.
    pub pad: f64,
    /// The title's band above the entries.
    pub title_band: f64,
    /// The box's height, any numeric legends stacked beside it included.
    pub height: f64,
    /// The legend runs its entries down a column.
    pub vertical: bool,
    /// Numeric legends stand beside the base legend along x, so the box reaches past it.
    pub numeric_beside: bool,
}

/// The control of a boxed legend drawn at `origin`, in absolute coordinates, or `None` when the view hides nothing or no
/// candidate stays inside `inset`. Candidates in order: after the last entry of a horizontal legend with no numeric legends
/// stacked beside it, below the box, above the box. "\u{d7} CLEAR" wherever it fits, else "\u{d7}" at the first candidate it
/// fits. The box keeps its size. `font` is the labels' (family, size, weight, style) and `ink` their color; `text_width` is
/// the width of a text at a size in that family and weight.
pub fn legend_clear(view: &LegendView, legend: &ClearBox, ink: &str, font: (&str, f64, &str, &str), origin: (f64, f64), inset: Inset, text_width: impl Fn(&str, f64) -> Result<f64, String>) -> Result<Option<Node>, String> {
    if !view.clearable() {
        return Ok(None);
    }
    let size = font.1;
    let (ox, oy) = origin;
    let ink_size = clear_size(size);
    let mut spots = Vec::new();
    if !legend.vertical && !legend.numeric_beside {
        let row_top = oy + legend.pad + legend.title_band + legend.last_row + (legend.swatch - ink_size) / 2.0;
        spots.push((ox + 2.0 * legend.pad + legend.grid_width + 2.0 * CLEAR_GAP, row_top));
    }
    spots.push((ox, oy + legend.height + CLEAR_GAP));
    spots.push((ox, oy - CLEAR_GAP - ink_size));
    for text in [CLEAR_FULL, CLEAR_GLYPH] {
        let width = tracked(text_width(text, ink_size)?, text, ink_size);
        let spot = spots.iter().find(|&&(x, top)| x + width <= inset.right && top >= inset.top && top + ink_size <= inset.bottom);
        if let Some(&(x, top)) = spot {
            return Ok(Some(clear_node(view, text, width, ink, x, top, font)));
        }
    }
    Ok(None)
}

/// The canvas inside its padding and below its title band, in absolute coordinates: where chrome
/// may draw.
#[derive(Clone, Copy, Debug)]
pub struct Inset {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Inset {
    /// The inset whose top is the lower of `pad_top` and the bottom of the title and subtitle
    /// text among `head`.
    pub fn below_titles(head: &[Node], pad_top: f64, right: f64, bottom: f64) -> Self {
        let titles = head.iter().filter(|node| node.role == Role::Title).filter_map(|node| match node.shape {
            Shape::Text { at, .. } => Some(at.1 + 0.25 * node.attrs.get_num("font-size").expect("title text carries a font-size")),
            _ => None,
        });
        Inset { top: titles.fold(pad_top, f64::max), right, bottom }
    }
}

/// The series of `domain` a chart's legend view (if it has one) leaves shown: what a grouped band splits among.
pub fn shown_among(view: Option<&LegendView>, domain: &[String]) -> Vec<String> {
    domain.iter().filter(|series| shown(view, series)).cloned().collect()
}

/// `axis` without the ladder resolve baked off the whole data, for an axis whose ladder the layout
/// derives (a stacked total, a nominal axis's absent one): the shown rows fit it. An authored
/// `scale.values` ladder stays, and so does an authored `scale.continuous.domain`: both are the
/// author's, not the data's.
pub fn unbake(axis: &mut AxisStyle, column_forming: bool) {
    if axis.scale.get("values").is_none_or(Value::is_null) {
        axis.tick_values.clear();
        axis.refit = true;
        axis.column_forming = column_forming;
    }
    axis.domain_min = None;
    axis.domain_max = None;
}

/// `axis` baked again from the values the shown rows plot, by the law resolve bakes the whole
/// chart's axis with (`d3rs::measure_axis::bake_ticks`): the same headroom, the same nice ladder,
/// the same domain bounds a chart holding only those rows would get. The zero anchor resolve decided
/// over every row stays, so a view of one series far from zero does not float the axis.
pub fn refit(axis: &mut AxisStyle, shown: &[f64], column_forming: bool) {
    if shown.is_empty() {
        return;
    }
    let law = d3rs::measure_axis::MeasureAxis {
        headroom: axis.scale.get("headroom").and_then(Value::as_f64),
        percent: axis.labels.format.as_ref().is_some_and(|slot| slot.spec.contains('%')),
        authored_domain: axis.authored_continuous_domain(),
        authored_ladder: axis.authored_scale_values(),
        target_count: axis.ticks.count.map(|count| count as usize),
        step: None,
        min_step: axis
            .is_quantitative
            .then(|| axis.labels.format.as_ref().and_then(|slot| d3rs::numeral_scale::tick_min_step_for_format(&slot.spec)))
            .flatten(),
    };
    let baked = d3rs::measure_axis::bake_ticks(&law, shown, axis.zero_anchored);
    axis.tick_values = baked.ticks;
    axis.domain_max = baked.domain_max;
    axis.domain_min = baked.domain_min;
    axis.refit = true;
    axis.column_forming = column_forming;
}

#[cfg(test)]
mod tests {
    use super::*;
    use measure::FontBook;

    const WHOLE: Rect = Rect { x: 40.0, y: 10.0, width: 300.0, height: 200.0 };
    const AUTHORED: Insets = Insets { left: 4.0, right: 4.0, top: 4.0, bottom: 4.0 };

    /// A chart whose value-axis labels reach `ink` px left of its plot: the plot starts at
    /// `padding.left + ink` and gives up that much width.
    fn lay(ink: f64) -> impl FnMut(Insets) -> Result<(Rect, Insets), diagnostic::Diagnostic> {
        move |padding| {
            let x = padding.left + ink;
            Ok((Rect { x, y: padding.top + 6.0, width: 400.0 - x - padding.right - 10.0, height: 220.0 - padding.top - padding.bottom - 6.0 - 10.0 }, padding))
        }
    }

    #[test]
    fn padding_gives_up_what_narrower_labels_gain() {
        let padding = pin_plot_box(WHOLE, Some(AUTHORED), lay(30.0)).expect("settles");
        assert_eq!((padding.left, padding.top), (10.0, 4.0));
    }

    #[test]
    fn labels_wider_than_the_pinned_gutter_spend_the_padding_and_stop_at_the_card_edge() {
        let padding = pin_plot_box(WHOLE, Some(AUTHORED), lay(44.0)).expect("settles");
        assert_eq!(padding.left, 0.0, "the authored 4px of padding is spent, and no more than that");
    }

    /// A fit whose top margin steps a whole pixel at a time can leave no padding that lands the
    /// box: the pin then keeps the closest box it reached, one pixel off at most.
    #[test]
    fn a_box_no_padding_lands_settles_within_a_pixel() {
        let stepping = |padding: Insets| {
            let y = if padding.top < 2.4 { padding.top + 30.0 } else { padding.top + 31.0 };
            Ok((Rect { y, height: 102.0 - y, ..WHOLE }, padding))
        };
        let whole = Rect { y: 33.0, height: 69.0, ..WHOLE };
        let padding = pin_plot_box(whole, None, stepping).expect("settles within a pixel");
        assert!([2.0, 3.0].contains(&padding.top), "{}", padding.top);
        let far = |padding: Insets| {
            let y = if padding.top < 2.4 { padding.top + 29.0 } else { padding.top + 32.0 };
            Ok((Rect { y, height: 102.0 - y, ..WHOLE }, padding))
        };
        assert!(pin_plot_box(whole, None, far).is_err(), "two pixels off is not settled");
    }

    #[test]
    fn a_plot_that_cannot_reach_the_box_is_an_error() {
        let stuck = |padding: Insets| Ok((Rect { x: 40.1, ..WHOLE }, padding));
        assert!(pin_plot_box(WHOLE, Some(AUTHORED), stuck).is_err());
    }

    fn held_view() -> LegendView {
        let held = Some(vec!["APAC".to_string()]);
        LegendView::new(Source::Variable(Variable::new("region", false, vec!["APAC".into(), "EMEA".into()], held, vec!["APAC".into(), "EMEA".into()])), Recede::new("#ffffff", 0.5))
    }

    fn control_top(labels: &[(f64, f64)], bounds: (f64, f64)) -> f64 {
        let fonts = FontBook::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../src/dbt_charts/core/render/fonts")).expect("shipped fonts load");
        let node = clear_control(Some(&held_view()), Some("#333333"), 0.0, labels, bounds, 200.0, ("Inter", 12.0, "400", "normal"), |text, size| crate::chrome::font::measure_at_css_weight(&fonts, text, "Inter", size, "400")).expect("places").expect("a held view is clearable");
        let Shape::Text { at, .. } = node.shape else { unreachable!("the control is text") };
        at.1 - measure::baseline_shift("top", clear_size(12.0))
    }

    #[test]
    fn the_control_goes_below_then_above_then_to_the_column_edge() {
        let size = clear_size(12.0);
        let below = control_top(&[(0.0, 20.0)], (0.0, 100.0));
        assert_eq!(below, 20.0 + CLEAR_GAP, "room below");
        let above = control_top(&[(60.0, 100.0)], (0.0, 100.0));
        assert_eq!(above, 60.0 - CLEAR_GAP - size, "no room below, room above");
        let edge = control_top(&[(0.0, 100.0)], (0.0, 100.0));
        assert_eq!(edge, 100.0 - size, "labels fill the column: the control sits at its bottom edge");
    }
}
