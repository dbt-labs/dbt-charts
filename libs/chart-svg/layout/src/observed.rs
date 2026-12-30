//! What a layout saw of each chart that its nodes do not say: the y ladder a chart's value axis drew, which a host that words the chart's
//! range (the text document) labels as the axis does, and the facts a family noted while it drew (a custom chart's `color_for` calls,
//! which its template's output paints but never names). Collected for the duration of one render, as bind's locale scopes are held.

use std::cell::RefCell;
use std::collections::BTreeMap;

use serde_json::{Map, Value};

/// What one render's layouts reported, by the id of the chart each belongs to.
#[derive(Debug, Default)]
pub struct Seen {
    pub y_rungs: BTreeMap<String, Vec<f64>>,
    /// Each chart's noted facts, by key, for the text document's record of what it drew.
    pub notes: BTreeMap<String, Map<String, Value>>,
    /// What each chart's value axes decided, by chart id.
    pub axes: BTreeMap<String, Vec<crate::plot::value_axis::AxisRecord>>,
    /// The board text the caller asked for, as it was placed.
    pub edited_text: Option<Box<crate::board::prose::Placed>>,
}

thread_local! {
    static SEEN: RefCell<Option<Seen>> = const { RefCell::new(None) };
}

/// Runs `render`, collecting what its layouts report. A chart laid out more than once (a natural pass, then a fill) reports its last;
/// a panic leaves the outer collection back in place.
pub fn collecting<T>(render: impl FnOnce() -> T) -> (T, Seen) {
    struct Restore(Option<Option<Seen>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(outer) = self.0.take() {
                SEEN.with(|seen| *seen.borrow_mut() = outer);
            }
        }
    }
    let mut restore = Restore(Some(SEEN.with(|seen| seen.replace(Some(Seen::default())))));
    let out = render();
    let outer = restore.0.take().unwrap_or_default();
    let seen = SEEN.with(|seen| seen.replace(outer)).unwrap_or_default();
    (out, seen)
}

/// Forgets what the attempt so far reported: a layout that was refused drew nothing.
pub fn restart() {
    SEEN.with(|seen| {
        if let Some(seen) = seen.borrow_mut().as_mut() {
            *seen = Seen::default();
        }
    });
}

/// The rungs `chart`'s value axis drew.
pub(crate) fn y_rungs(chart: &str, rungs: Vec<f64>) {
    SEEN.with(|seen| {
        if let Some(seen) = seen.borrow_mut().as_mut() {
            seen.y_rungs.insert(chart.to_string(), rungs);
        }
    });
}

/// What `chart`'s value axes decided.
pub(crate) fn axes(chart: &str, records: Vec<crate::plot::value_axis::AxisRecord>) {
    SEEN.with(|seen| {
        if let Some(seen) = seen.borrow_mut().as_mut() {
            seen.axes.insert(chart.to_string(), records);
        }
    });
}

/// What panel `index` of `chart`'s value axes decided: a facet lays its panels out in order, so panel 0 starts the chart's list.
pub(crate) fn panel_axes(chart: &str, index: usize, records: Vec<crate::plot::value_axis::AxisRecord>) {
    SEEN.with(|seen| {
        if let Some(seen) = seen.borrow_mut().as_mut() {
            let axes = seen.axes.entry(chart.to_string()).or_default();
            if index == 0 {
                axes.clear();
            }
            axes.extend(records);
        }
    });
}

/// Notes `value` under `key` for `chart`'s record of what it drew.
pub fn note(chart: &str, key: &str, value: Value) {
    SEEN.with(|seen| {
        if let Some(seen) = seen.borrow_mut().as_mut() {
            seen.notes.entry(chart.to_string()).or_default().insert(key.to_string(), value);
        }
    });
}

/// The placement of the board text the caller asked for.
pub fn edited_text(placed: Box<crate::board::prose::Placed>) {
    SEEN.with(|seen| {
        if let Some(seen) = seen.borrow_mut().as_mut() {
            seen.edited_text = Some(placed);
        }
    });
}
