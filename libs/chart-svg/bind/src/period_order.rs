//! `period_order`: `WARN-PERIOD-ORDER` for a category axis of weekday or month names that is neither in calendar order, its
//! reverse, nor a rotation of either (a fiscal year opening in July is a rotation). Informational: the axis keeps the order
//! the query gave it. The names are the board's time locale's, long or short, in any case.

use diagnostic::{diag, Diagnostic};

use crate::bound::{self, BandDomain, Cartesian, Family, Key, ScaleKind};
use crate::derived::Placed;

/// Fewer distinct names cannot say which order the author meant.
const MIN_NAMES: usize = 3;

/// The warning for the category axis of `chart`, when it holds period names out of order.
pub(crate) fn of(placed: &Placed, chart: &bound::Chart) -> Result<Option<Diagnostic>, Diagnostic> {
    let Ok(Family::Cartesian(Cartesian::Plane(plane))) = &chart.family else { return Ok(None) };
    let (ScaleKind::Band(domain) | ScaleKind::Point { domain, .. } | ScaleKind::Plateau { domain, .. }) = &plane.x().kind else { return Ok(None) };
    let Some(column) = crate::positional::cartesian(placed.chart).and_then(|fields| fields.x.as_ref()) else { return Ok(None) };
    let Some(names) = texts(domain) else { return Ok(None) };
    if names.len() < MIN_NAMES {
        return Ok(None);
    }
    let locale = &placed.context.time_locale;
    let sets = [("weekday", &locale.days[..], &locale.short_days[..]), ("month", &locale.months[..], &locale.short_months[..])];
    for (kind, long, short) in sets {
        let Some(places) = names.iter().map(|name| place(name, long, short)).collect::<Option<Vec<_>>>() else { continue };
        let distinct = places.iter().collect::<std::collections::BTreeSet<_>>().len();
        if distinct == places.len() && !calendar_order(&places) {
            return Ok(Some(diag::warn_period_order(placed.public_id, column.as_str(), kind, names.join(", "))));
        }
    }
    Ok(None)
}

fn texts(domain: &BandDomain) -> Option<Vec<&str>> {
    domain.keys().iter().map(|key| if let Key::Text(text) = key { Some(text.as_str()) } else { None }).collect()
}

/// Where `name` stands among `long` and `short`, which list the same periods in the same order.
fn place(name: &str, long: &[String], short: &[String]) -> Option<usize> {
    let name = name.to_lowercase();
    long.iter().chain(short).position(|candidate| candidate.to_lowercase() == name).map(|at| at % long.len())
}

/// Whether `places` run up or down the calendar's cycle: one wrap-around step is the only turn back.
fn calendar_order(places: &[usize]) -> bool {
    let pairs = places.iter().zip(places.iter().cycle().skip(1));
    let (falls, rises) = pairs.fold((0, 0), |(falls, rises), (from, to)| if to < from { (falls + 1, rises) } else { (falls, rises + 1) });
    falls == 1 || rises == 1
}
