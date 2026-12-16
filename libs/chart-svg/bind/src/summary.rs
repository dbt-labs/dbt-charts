//! The generated screen-reader summary of a chart: up to three plain sentences a chart's `<desc>` holds when
//! its author wrote no `alt:`. It describes the data, never the picture, from fixed rules over the bound values;
//! no model writes it. Every sentence is a template of the board language's catalog (`summary.*`), and every number
//! is printed in the chart's own value format, so the text says what the marks say.
//!
//! One series over an ordered x (a time, a number, a line or an area):
//! 1. The change from the first point to the last: "rose" or "fell" with its percent, "was flat" under 1 percent, and
//!    no percent where the first value is 0 or the signs differ.
//! 2. The peak and the low, left out where every value is the same.
//! 3. The scope: the chart type, the point count and the first and last x.
//!
//! One series over categories (bars, a pie):
//! 1. The largest and the smallest, with the largest's share of the total where no value is negative.
//! 2. The values between them, when the chart holds five categories or fewer.
//! 3. The scope: the chart type and the category count.
//!
//! Several series:
//! 1. The series that ends highest and the one that ends lowest (an ordered x), or the largest and smallest total
//!    (categories).
//! 2. The range across every value.
//! 3. The scope: the chart type, the series count and the point or category count.
//!
//! A chart with fewer than two points has nothing to say and no summary.

use diagnostic::{diag, Diagnostic};

use crate::bound::{Mark, Plane, Pos, ScaleKind, ROLE_HEADER};
use crate::formats::locale::d3_format;

/// The chart families a summary is written for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Line,
    Area,
    Bar,
    Pie,
}

impl Kind {
    fn type_key(self) -> &'static str {
        match self {
            Kind::Line => "summary.type_line",
            Kind::Area => "summary.type_area",
            Kind::Bar => "summary.type_bar",
            Kind::Pie => "summary.type_pie",
        }
    }
}

/// One drawn value and the x label it stands at.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub x: String,
    pub value: f64,
}

/// A series' points, in the order its x runs.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub name: String,
    pub points: Vec<Point>,
}

/// What a summary reads: the chart's family, whether its x is ordered (a trend) or a set of categories, the measure's
/// name and the series.
#[derive(Debug, Clone, PartialEq)]
pub struct Facts {
    pub kind: Kind,
    pub ordered: bool,
    pub measure: String,
    pub series: Vec<Series>,
}

/// The chart's value printer.
pub type Paint<'a> = &'a dyn Fn(f64) -> Result<String, Diagnostic>;

fn say(id: &str, count: Option<u64>, args: &[(&str, &str)]) -> Result<String, Diagnostic> {
    display_text::language::tr(id, count, args).map_err(diag::err_internal)
}

/// The summary, or `None` where the chart holds fewer than two points.
pub fn describe(context: &crate::context::Context, facts: &Facts, paint: Paint<'_>) -> Result<Option<String>, Diagnostic> {
    let Some(longest) = facts.series.iter().map(|series| series.points.len()).max() else { return Ok(None) };
    if longest < 2 {
        return Ok(None);
    }
    let kind = say(facts.kind.type_key(), None, &[])?;
    let sentences = match (facts.series.as_slice(), facts.ordered) {
        ([one], true) => trend(context, &facts.measure, one, &kind, paint)?,
        ([one], false) => ranking(context, one, &kind, paint)?,
        (many, _) => comparison(facts, many, &kind, paint)?,
    };
    Ok(Some(sentences.join(" ")))
}

/// `plane` carrying its summary. A plane the rules do not cover keeps none, and its card keeps the subtitle alone: a
/// pile (a bar or an area whose marks start off zero), panels, and a mark whose x
/// the hover does not name.
pub fn of_plane(context: &crate::context::Context, plane: Plane, measure: &str, paint: Paint<'_>) -> Result<Plane, Diagnostic> {
    let text = match plane_facts(&plane, measure) {
        Some(facts) => describe(context, &facts, paint)?,
        None => None,
    };
    Ok(plane.with_summary(text))
}

fn plane_facts(plane: &Plane, measure: &str) -> Option<Facts> {
    let base = plane.layers().first()?;
    let kind = match &base.mark {
        Mark::Lines(_) => Kind::Line,
        Mark::Areas(style) if !style.stacked => Kind::Area,
        Mark::Bars => Kind::Bar,
        _ => return None,
    };
    let [datums] = base.panels.as_slice() else { return None };
    let domain = match &plane.x().kind {
        ScaleKind::Band(domain) | ScaleKind::Point { domain, .. } | ScaleKind::Plateau { domain, .. } => Some(domain),
        _ => None,
    };
    let ordered = kind != Kind::Bar
        || match &plane.x().kind {
            ScaleKind::Time(_) | ScaleKind::Linear(_) | ScaleKind::Padded(_) => true,
            _ => domain.is_some_and(|domain| domain.grain().is_some()),
        };
    let mut placed: Vec<Vec<(f64, Point)>> = plane.series().iter().map(|_| Vec::new()).collect();
    for datum in datums.iter().filter(|datum| datum.defined && !datum.x_null) {
        if datum.y0 != 0.0 || datum.pile.is_some() {
            return None;
        }
        let (at, fallback) = match (&datum.x, domain) {
            (Pos::Time(instant), _) => (instant.at, None),
            (Pos::Num(x), _) => (*x, None),
            (Pos::Span(start, _), _) => (*start, None),
            (Pos::Band(index), Some(domain)) => (*index as f64, domain.text().get(*index)),
            (Pos::Band(_), None) => return None,
        };
        let head = datum.tooltip.heads.iter().find(|head| head.marker == ROLE_HEADER).map(|head| &head.text);
        let x = head.or(fallback)?.clone();
        placed[datum.series].push((at, Point { x, value: datum.y1 }));
    }
    let series = plane
        .series()
        .iter()
        .zip(placed)
        .filter(|(_, points)| !points.is_empty())
        .map(|(series, mut points)| {
            points.sort_by(|a, b| a.0.total_cmp(&b.0));
            Series { name: series.display.clone(), points: points.into_iter().map(|(_, point)| point).collect() }
        })
        .collect();
    Some(Facts { kind, ordered, measure: measure.to_string(), series })
}

/// The percent a value moved, whole at 10 or more and to a tenth below.
fn percent(context: &crate::context::Context, change: f64) -> Result<String, Diagnostic> {
    let spec = if change.abs() >= 10.0 { ",.0f" } else { ",.1~f" };
    d3_format(&context.number_locale, spec, change.abs()).map_err(diag::err_internal)
}

fn first_max(points: &[Point]) -> &Point {
    points.iter().fold(&points[0], |best, point| if point.value > best.value { point } else { best })
}

fn first_min(points: &[Point]) -> &Point {
    points.iter().fold(&points[0], |best, point| if point.value < best.value { point } else { best })
}

fn trend(context: &crate::context::Context, measure: &str, series: &Series, kind: &str, paint: Paint<'_>) -> Result<Vec<String>, Diagnostic> {
    let points = &series.points;
    let (first, last) = (&points[0], &points[points.len() - 1]);
    let (first_value, last_value) = (paint(first.value)?, paint(last.value)?);
    let mut args = vec![
        ("measure", measure),
        ("first", first_value.as_str()),
        ("first_x", first.x.as_str()),
        ("last", last_value.as_str()),
        ("last_x", last.x.as_str()),
    ];
    let change = (last.value - first.value) / first.value.abs() * 100.0;
    let moved = if last.value > first.value { ("summary.rose", "summary.rose_plain") } else { ("summary.fell", "summary.fell_plain") };
    let change_text;
    let sentence = if last.value == first.value {
        "summary.flat"
    } else if first.value == 0.0 || (first.value < 0.0) != (last.value < 0.0) {
        moved.1
    } else if change.abs() < 1.0 {
        "summary.flat"
    } else {
        change_text = percent(context, change)?;
        args.push(("percent", change_text.as_str()));
        moved.0
    };
    let mut sentences = vec![say(sentence, None, &args)?];
    let (peak, low) = (first_max(points), first_min(points));
    if peak.value != low.value {
        let (max, min) = (paint(peak.value)?, paint(low.value)?);
        sentences.push(say("summary.extremes", None, &[("max", &max), ("max_x", &peak.x), ("min", &min), ("min_x", &low.x)])?);
    }
    let count = say("summary.points", Some(points.len() as u64), &[])?;
    sentences.push(say("summary.scope_time", None, &[("type", kind), ("count", &count), ("first_x", &first.x), ("last_x", &last.x)])?);
    Ok(sentences)
}

fn ranking(context: &crate::context::Context, series: &Series, kind: &str, paint: Paint<'_>) -> Result<Vec<String>, Diagnostic> {
    let points = &series.points;
    let count = say("summary.categories", Some(points.len() as u64), &[])?;
    let scope = say("summary.scope_categories", None, &[("type", kind), ("count", &count)])?;
    let top = first_max(points);
    if points.iter().all(|point| point.value == top.value) {
        return Ok(vec![say("summary.all_equal", None, &[("value", &paint(top.value)?)])?, scope]);
    }
    let bottom = points.iter().rev().fold(&points[points.len() - 1], |best, point| if point.value < best.value { point } else { best });
    let (top_value, bottom_value) = (paint(top.value)?, paint(bottom.value)?);
    let total: f64 = points.iter().map(|point| point.value).sum();
    let mut sentences = vec![if points.iter().all(|point| point.value >= 0.0) && total > 0.0 {
        let share = percent(context, top.value / total * 100.0)?;
        let total = paint(total)?;
        say(
            "summary.largest",
            None,
            &[("top", &top.x), ("top_value", &top_value), ("share", &share), ("total", &total), ("bottom", &bottom.x), ("bottom_value", &bottom_value)],
        )?
    } else {
        say("summary.largest_unshared", None, &[("top", &top.x), ("top_value", &top_value), ("bottom", &bottom.x), ("bottom_value", &bottom_value)])?
    }];
    if (3..=5).contains(&points.len()) {
        let items = points
            .iter()
            .filter(|point| !std::ptr::eq(*point, top) && !std::ptr::eq(*point, bottom))
            .map(|point| say("summary.other_item", None, &[("name", &point.x), ("value", &paint(point.value)?)]))
            .collect::<Result<Vec<_>, _>>()?;
        sentences.push(say("summary.others", None, &[("list", &items.join(&say("summary.list_separator", None, &[])?))])?);
    }
    sentences.push(scope);
    Ok(sentences)
}

fn comparison(facts: &Facts, many: &[Series], kind: &str, paint: Paint<'_>) -> Result<Vec<String>, Diagnostic> {
    // An ordered chart ranks the series by where each ends, a chart of categories by each one's total.
    let scores: Vec<f64> = many
        .iter()
        .map(|series| match facts.ordered {
            true => series.points.last().map_or(f64::NAN, |point| point.value),
            false => series.points.iter().map(|point| point.value).sum(),
        })
        .collect();
    let top = scores.iter().enumerate().fold(0, |best, (at, score)| if *score > scores[best] { at } else { best });
    let bottom = scores.iter().enumerate().rev().fold(scores.len() - 1, |best, (at, score)| if *score < scores[best] { at } else { best });
    let (top_value, bottom_value) = (paint(scores[top])?, paint(scores[bottom])?);
    let takeaway = say(
        if facts.ordered { "summary.series_end" } else { "summary.series_total" },
        None,
        &[("top", &many[top].name), ("top_value", &top_value), ("bottom", &many[bottom].name), ("bottom_value", &bottom_value)],
    )?;
    let values = many.iter().flat_map(|series| series.points.iter().map(|point| point.value));
    let (min, max) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), value| (min.min(value), max.max(value)));
    let mut sentences = vec![takeaway];
    if min != max {
        sentences.push(say("summary.range_all", None, &[("min", &paint(min)?), ("max", &paint(max)?)])?);
    }
    let mut xs: Vec<&str> = many.iter().flat_map(|series| series.points.iter().map(|point| point.x.as_str())).collect();
    xs.sort_unstable();
    xs.dedup();
    let series = say("summary.series", Some(many.len() as u64), &[])?;
    let points = say(if facts.ordered { "summary.points" } else { "summary.categories" }, Some(xs.len() as u64), &[])?;
    sentences.push(say("summary.scope_series", None, &[("type", kind), ("series", &series), ("points", &points)])?);
    Ok(sentences)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series(name: &str, points: &[(&str, f64)]) -> Series {
        Series { name: name.to_string(), points: points.iter().map(|(x, value)| Point { x: x.to_string(), value: *value }).collect() }
    }

    fn facts(kind: Kind, ordered: bool, series: Vec<Series>) -> Facts {
        Facts { kind, ordered, measure: "Revenue".to_string(), series }
    }

    fn text(context: &crate::context::Context, facts: &Facts) -> String {
        describe(context, facts, &|value| Ok(format!("{value}"))).unwrap().unwrap()
    }

    fn line(context: &crate::context::Context, points: &[(&str, f64)]) -> String {
        text(context, &facts(Kind::Line, true, vec![series("Revenue", points)]))
    }

    #[test]
    fn a_line_that_rose_leads_with_the_percent_then_extremes_then_scope() {
    let context = &crate::context::Context::default();
        assert_eq!(
            line(context, &[("Jan", 100.0), ("Feb", 150.0), ("Mar", 120.0), ("Apr", 200.0)]),
            "Revenue rose 100 percent from 100 in Jan to 200 in Apr. It peaked at 200 in Apr and was lowest at 100 in Jan. \
             Line chart of 4 points, Jan to Apr."
        );
    }

    #[test]
    fn a_line_that_fell_says_fell_and_a_small_move_keeps_its_tenth() {
    let context = &crate::context::Context::default();
        assert!(line(context, &[("Jan", 100.0), ("Feb", 50.0)]).starts_with("Revenue fell 50 percent from 100 in Jan to 50 in Feb."));
        assert!(line(context, &[("Jan", 100.0), ("Feb", 97.5)]).starts_with("Revenue fell 2.5 percent from 100 in Jan to 97.5 in Feb."));
    }

    #[test]
    fn a_move_under_one_percent_is_flat() {
    let context = &crate::context::Context::default();
        assert!(line(context, &[("Jan", 100.0), ("Feb", 100.5)]).starts_with("Revenue was flat, from 100 in Jan to 100.5 in Feb."));
    }

    #[test]
    fn a_zero_first_value_or_a_sign_change_names_no_percent() {
    let context = &crate::context::Context::default();
        assert!(line(context, &[("Jan", 0.0), ("Feb", 5.0)]).starts_with("Revenue rose from 0 in Jan to 5 in Feb."));
        assert!(line(context, &[("Jan", -5.0), ("Feb", 5.0)]).starts_with("Revenue rose from -5 in Jan to 5 in Feb."));
        assert!(line(context, &[("Jan", 5.0), ("Feb", -5.0)]).starts_with("Revenue fell from 5 in Jan to -5 in Feb."));
    }

    #[test]
    fn equal_values_name_no_extremes() {
    let context = &crate::context::Context::default();
        assert_eq!(line(context, &[("Jan", 7.0), ("Feb", 7.0)]), "Revenue was flat, from 7 in Jan to 7 in Feb. Line chart of 2 points, Jan to Feb.");
    }

    #[test]
    fn bars_over_categories_name_the_largest_share_and_the_smallest() {
    let context = &crate::context::Context::default();
        let bars = facts(Kind::Bar, false, vec![series("Revenue", &[("North", 50.0), ("South", 30.0), ("East", 20.0), ("West", 100.0), ("Core", 0.0), ("Edge", 100.0)])]);
        assert_eq!(
            text(context, &bars),
            "West is the largest at 100, 33 percent of the 300 total; Core is the smallest at 0. Bar chart of 6 categories."
        );
    }

    #[test]
    fn five_categories_or_fewer_list_the_values_between() {
    let context = &crate::context::Context::default();
        let pie = facts(Kind::Pie, false, vec![series("Revenue", &[("A", 10.0), ("B", 60.0), ("C", 30.0)])]);
        assert_eq!(
            text(context, &pie),
            "B is the largest at 60, 60 percent of the 100 total; A is the smallest at 10. The others are C at 30. Pie chart of 3 categories."
        );
    }

    #[test]
    fn a_negative_value_names_no_share() {
    let context = &crate::context::Context::default();
        let bars = facts(Kind::Bar, false, vec![series("Revenue", &[("A", 10.0), ("B", -4.0)])]);
        assert_eq!(text(context, &bars), "A is the largest at 10; B is the smallest at -4. Bar chart of 2 categories.");
    }

    #[test]
    fn equal_categories_say_so_once() {
    let context = &crate::context::Context::default();
        let bars = facts(Kind::Bar, false, vec![series("Revenue", &[("A", 5.0), ("B", 5.0), ("C", 5.0)])]);
        assert_eq!(text(context, &bars), "Every category is at 5. Bar chart of 3 categories.");
    }

    #[test]
    fn several_series_over_time_name_who_ends_highest_and_lowest() {
    let context = &crate::context::Context::default();
        let lines = facts(Kind::Line, true, vec![series("Ann", &[("Jan", 1.0), ("Feb", 9.0)]), series("Bo", &[("Jan", 5.0), ("Feb", 2.0)]), series("Cy", &[("Jan", 3.0), ("Feb", 4.0)])]);
        assert_eq!(
            text(context, &lines),
            "Ann ends highest at 9; Bo ends lowest at 2. Values range from 1 to 9. Line chart of 3 series over 2 points."
        );
    }

    #[test]
    fn several_series_over_categories_name_the_largest_and_smallest_total() {
    let context = &crate::context::Context::default();
        let bars = facts(Kind::Bar, false, vec![series("Ann", &[("N", 1.0), ("S", 9.0)]), series("Bo", &[("N", 5.0), ("S", 2.0)])]);
        assert_eq!(
            text(context, &bars),
            "Ann has the largest total at 10; Bo has the smallest at 7. Values range from 1 to 9. Bar chart of 2 series over 2 categories."
        );
    }

    #[test]
    fn a_chart_of_one_point_has_no_summary() {
    let context = &crate::context::Context::default();
        let one = facts(Kind::Line, true, vec![series("Revenue", &[("Jan", 1.0)])]);
        assert_eq!(describe(context, &one, &|value| Ok(value.to_string())).unwrap(), None);
    }
}
