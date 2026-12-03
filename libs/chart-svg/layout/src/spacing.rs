//! The spacing overlay's boxes: each margin, padding and gap a layout applies, recorded as it applies it so the
//! overlay reads the layout's own values. The sink is open only while the engine draws the overlay; closed, a record
//! is a no-op. Each `restart` drops what an earlier pass recorded, so the pass that draws is the one that stays.

use std::cell::RefCell;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Space {
    Margin,
    Padding,
    Gap,
}

/// One setting's space: `rect` is `(x, y, width, height)` in the coordinates of the card being laid out.
#[derive(Clone, Debug, PartialEq)]
pub struct SpaceBox {
    pub kind: Space,
    pub setting: String,
    pub px: f64,
    pub rect: (f64, f64, f64, f64),
}

thread_local! {
    static SINK: RefCell<Option<Vec<SpaceBox>>> = const { RefCell::new(None) };
}

/// Closes the sink when dropped.
pub struct Open;

impl Drop for Open {
    fn drop(&mut self) {
        SINK.with(|sink| sink.replace(None));
    }
}

/// Opens the sink until the guard drops.
pub fn open() -> Open {
    SINK.with(|sink| sink.replace(Some(Vec::new())));
    Open
}

/// Whether a record would be kept: a layout builds its boxes only then.
pub fn recording() -> bool {
    SINK.with(|sink| sink.borrow().is_some())
}

/// Drops what the sink holds: a layout pass that will draw starts here.
pub fn restart() {
    SINK.with(|sink| sink.borrow_mut().as_mut().map(Vec::clear));
}

/// [`restart`], then keeps `boxes`: a plan that measured its own spacing hands it to the pass that draws it.
pub fn restart_with(boxes: &[SpaceBox]) {
    restart();
    for found in boxes {
        record(found.kind, &found.setting, found.px, found.rect);
    }
}

/// Keeps a box with an area, once: a layout that draws a part twice records it twice.
pub fn record(kind: Space, setting: &str, px: f64, rect: (f64, f64, f64, f64)) {
    if rect.2 <= 0.0 || rect.3 <= 0.0 {
        return;
    }
    SINK.with(|sink| {
        if let Some(open) = sink.borrow_mut().as_mut() {
            let found = SpaceBox { kind, setting: setting.to_string(), px, rect };
            if !open.contains(&found) {
                open.push(found);
            }
        }
    });
}

/// The boxes recorded since the last `restart`, leaving the sink empty.
pub fn take() -> Vec<SpaceBox> {
    SINK.with(|sink| sink.borrow_mut().as_mut().map(std::mem::take).unwrap_or_default())
}
