//! The spacing overlay: a see-through box over every margin, padding and gap the layout adds, titled
//! with the setting and its pixels. Boxes are recorded as the board draws, from the values it lays out with.

use diagnostic::{diag, Diagnostic};
use measure::shaped::{Font, FontBook};
use scene::{Attrs, Chars, Child, Element, Escape, Node};

const LABEL_SIZE: f64 = 9.0;
const LABEL_HEIGHT: f64 = 11.0;
const LABEL_SLACK: f64 = 4.0;
const PILL_PAD: f64 = 3.0;
const VEIL_OPACITY: f64 = 0.6;

pub(crate) use layout::spacing::{Space, SpaceBox};

/// The devtools colors: margin orange, padding green, and gap purple.
fn fill(kind: Space) -> &'static str {
    match kind {
        Space::Margin => "rgba(246,178,107,0.4)",
        Space::Padding => "rgba(147,196,125,0.4)",
        Space::Gap => "rgba(180,140,220,0.4)",
    }
}

/// The fill over white, opaque, under a label too big for its box.
fn pill(kind: Space) -> &'static str {
    match kind {
        Space::Margin => "rgb(251,224,196)",
        Space::Padding => "rgb(212,231,203)",
        Space::Gap => "rgb(225,209,241)",
    }
}

fn element(tag: &str, attrs: Attrs, children: Vec<Child>) -> Element {
    Element { tag: tag.to_string(), attrs, children }
}

/// The overlay group, drawn last so it sits on top of a veil that fades the `(width, height)` page behind it. Every box is labeled: across it where the label
/// fits, upward along a tall thin one, else centered on an opaque pill kept on the page, drawn after
/// every box so no neighbor covers it.
pub(crate) fn draw(boxes: &[SpaceBox], (width, height): (f64, f64), family: &str, book: &FontBook) -> Result<Node, Diagnostic> {
    let font = Font { family, size: LABEL_SIZE, weight: Some(400.0), italic: false, features: &[] };
    let veil = Attrs::new()
        .set("class", "dbt-debug-spacing-veil")
        .geom("x", 0.0)
        .geom("y", 0.0)
        .geom("width", width)
        .geom("height", height)
        .set("fill", "#fff")
        .num("opacity", VEIL_OPACITY);
    let mut children = vec![Child::Element(element("rect", veil, Vec::new()))];
    let mut labels = Vec::new();
    let mut pills: Vec<(f64, f64, f64, f64)> = Vec::new();
    let page = boxes.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), b| (lo.min(b.rect.0), hi.max(b.rect.0 + b.rect.2)));
    for SpaceBox { kind, setting, px, rect: (x, y, w, h) } in boxes {
        let label = if px.fract() == 0.0 { format!("{setting} {px}") } else { format!("{setting} {px:.2}") };
        let title = element("title", Attrs::new(), vec![Child::Text(Chars::new(&label, Escape::Attr))]);
        let rect = Attrs::new().geom("x", *x).geom("y", *y).geom("width", *w).geom("height", *h).set("fill", fill(*kind));
        children.push(Child::Element(element("rect", rect, vec![Child::Element(title)])));
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let fits = |text: &str| -> Result<(bool, bool, f64), Diagnostic> {
            let advance = book.run(text, &font).map(|run| run.advance).map_err(diag::err_internal)?;
            let across = *w >= advance + LABEL_SLACK && *h >= LABEL_HEIGHT;
            Ok((across, !across && *h >= advance + LABEL_SLACK && *w >= LABEL_HEIGHT, advance))
        };
        // A short side band too small for the setting's name shows its pixels; the hover names the setting.
        let short = px_str(*px);
        let (text, (across, upward, advance)) = match fits(&label)? {
            (false, false, _) if matches!(fits(&short)?, (true, _, _) | (_, true, _)) => (short.clone(), fits(&short)?),
            fitted => (label.clone(), fitted),
        };
        let (mut cx, mut cy, mut text) = (cx, cy, text);
        if !across && !upward {
            // A box narrower than its name pills its pixels alone, so the pill stays near the box's size.
            let advance = if *w < advance {
                text = short;
                book.run(&text, &font).map(|run| run.advance).map_err(diag::err_internal)?
            } else {
                advance
            };
            let pw = advance + 2.0 * PILL_PAD;
            cx = cx.clamp(page.0 + pw / 2.0, (page.1 - pw / 2.0).max(page.0 + pw / 2.0));
            let (left, right) = (cx - pw / 2.0, cx + pw / 2.0);
            // A pill that would cover one already placed moves down below it.
            while let Some(&(_, _, _, below)) = pills.iter().find(|&&(l, r, top, bottom)| left < r && l < right && cy - LABEL_HEIGHT / 2.0 < bottom && top < cy + LABEL_HEIGHT / 2.0) {
                cy = below + 1.0 + LABEL_HEIGHT / 2.0;
            }
            pills.push((left, right, cy - LABEL_HEIGHT / 2.0, cy + LABEL_HEIGHT / 2.0));
            let pill = Attrs::new()
                .set("class", "dbt-debug-spacing-pill")
                .geom("x", left)
                .geom("y", cy - LABEL_HEIGHT / 2.0)
                .geom("width", pw)
                .geom("height", LABEL_HEIGHT)
                .num("rx", 2.0)
                .set("fill", pill(*kind));
            labels.push(Child::Element(element("rect", pill, Vec::new())));
        }
        let at = Attrs::new()
            .geom("x", cx)
            .geom("y", cy)
            .set_if(upward, "transform", format!("rotate(-90 {} {})", px_str(cx), px_str(cy)))
            .set("text-anchor", "middle")
            .set("dominant-baseline", "central")
            .num("font-size", LABEL_SIZE)
            .set("font-family", family)
            .set("fill", "#222");
        labels.push(Child::Element(element("text", at, vec![Child::Text(Chars::new(&text, Escape::Attr))])));
    }
    children.extend(labels);
    let group = Attrs::new().set("class", "dbt-debug-spacing").set("pointer-events", "none");
    Ok(Node::element(element("g", group, children)))
}

fn px_str(v: f64) -> String {
    let rounded = (v * 100.0).round() / 100.0;
    if rounded.fract() == 0.0 { format!("{rounded:.0}") } else { format!("{rounded}") }
}
