//! What a layout saw of each chart that its nodes do not say: the y ladder a chart's value axis drew, which a host that words the chart's
//! range (the text document) labels as the axis does. Collected for the duration of one render, as bind's locale scopes are held.

use std::cell::RefCell;
use std::collections::BTreeMap;

thread_local! {
    static SEEN: RefCell<Option<BTreeMap<String, Vec<f64>>>> = const { RefCell::new(None) };
}

/// Runs `render`, collecting the y ladders its layouts report, by the id of the chart each belongs to. A chart laid out more than once
/// (a natural pass, then a fill) reports its last; a panic leaves the outer collection back in place.
pub fn collecting<T>(render: impl FnOnce() -> T) -> (T, BTreeMap<String, Vec<f64>>) {
    struct Restore(Option<Option<BTreeMap<String, Vec<f64>>>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(outer) = self.0.take() {
                SEEN.with(|seen| *seen.borrow_mut() = outer);
            }
        }
    }
    let mut restore = Restore(Some(SEEN.with(|seen| seen.replace(Some(BTreeMap::new())))));
    let out = render();
    let outer = restore.0.take().unwrap_or_default();
    let seen = SEEN.with(|seen| seen.replace(outer)).unwrap_or_default();
    (out, seen)
}

/// Forgets what the attempt so far reported: a layout that was refused drew no axis.
pub fn restart() {
    SEEN.with(|seen| {
        if let Some(seen) = seen.borrow_mut().as_mut() {
            seen.clear();
        }
    });
}

/// The rungs `chart`'s value axis drew.
pub(crate) fn y_rungs(chart: &str, rungs: Vec<f64>) {
    SEEN.with(|seen| {
        if let Some(seen) = seen.borrow_mut().as_mut() {
            seen.insert(chart.to_string(), rungs);
        }
    });
}
