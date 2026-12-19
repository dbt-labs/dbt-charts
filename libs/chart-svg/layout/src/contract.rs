//! The front-end SVG contract's builders (D-34) every family's painter shares: the `.role-mark` group a
//! mark set sits in ([`mark_group`], [`value_label_group`]), and the `aria-label` / `data-dct-role`
//! attributes of a mark's items ([`ItemRole`], [`aria_attrs`]).
//! `chart_interactivity.js` reads both off a rendered chart. See `docs/laws-shared.md#front-end-contract`.

use d3rs::format::{format, parse_parts, vega_tick_format, Locale};
use display_text::language::tr;
use bind::legend_view::Press;
use board_model::primitives::LinkOpen;
use scene::{Attrs, Node, PathData, Role, Shape, Transform};

/// A Vega mark-set's `.role-mark` group, holding `children`: `chart_interactivity.js`'s
/// `isDataMark` classifies an element by its NEAREST ancestor carrying
/// `role-mark`/`role-axis`/`role-legend`/`role-title`, so wrapping the datum here is what makes
/// its own `aria-label` readable as a data mark.
/// `kind` is Vega's own mark tag ("rect", "rule"); `name` is cosmetic -- the extractor never
/// reads the group's third class token.
pub fn mark_group(kind: &str, name: &str, children: Vec<Node>) -> Result<Node, String> {
    Ok(Node::group(Role::Chrome, mark_group_attrs(kind, name, false)?, children))
}

/// A mark set hidden from the accessibility tree: its marks carry no description, so a hit on one
/// resolves to the nearest labeled mark.
pub fn hidden_mark_group(kind: &str, name: &str, children: Vec<Node>) -> Node {
    Node::group(Role::Chrome, Attrs::new().set("class", mark_class(kind, name)).set("aria-hidden", "true"), children)
}

/// The `.role-mark` group of a connected mark (`line`, `area`). The path carries no description, so
/// the group is bare, as Vega leaves it.
pub fn connected_group(kind: &str, name: &str, children: Vec<Node>) -> Node {
    Node::group(Role::Chrome, Attrs::new().set("class", mark_class(kind, name)), children)
}

pub fn value_label_group(name: &str, children: Vec<Node>) -> Result<Node, String> {
    Ok(Node::group(Role::Chrome, mark_group_attrs("text", name, true)?, children))
}

fn mark_class(kind: &str, name: &str) -> String {
    format!("mark-{kind} role-mark {name}")
}

pub fn mark_group_attrs(kind: &str, name: &str, value_label: bool) -> Result<Attrs, String> {
    let container = tr(&format!("aria.container_{kind}"), None, &[])?;
    Ok(Attrs::new()
        .set("class", mark_class(kind, name))
        .set_if(value_label, "data-dbt-value-label", "true")
        .set("role", "graphics-object")
        .set("aria-roledescription", container))
}

/// `.role-axis` around the axis's coordinate frame, `key` its `data-dct-role` (`x-axis` or
/// `y-axis`), and the second `<g>` that undoes the frame's translate: items are drawn in plot
/// coordinates, and the runtime reads the frame's origin as the axis baseline.
pub fn axis_frame(key: &str, label: &str, (ox, oy): (f64, f64), children: Vec<Node>) -> Node {
    let attrs = Attrs::new()
        .set("class", "mark-group role-axis")
        .set("data-dct-role", key)
        .set("role", "graphics-symbol")
        .set("aria-roledescription", "axis")
        .set("aria-label", label);
    let undo = Node::group(Role::Axis, Attrs::new(), children).translate(-ox, -oy);
    let frame = Node::group(Role::Axis, Attrs::new(), vec![undo]).translate(ox, oy);
    Node::group(Role::Axis, attrs, vec![frame])
}

/// One datum of a mirrored chart's ghost layer: the invisible rule `axis_y.mirror` adds over the same y
/// encoding, so the datum's description stands twice in the chart's marks, as Vega-Lite draws it
/// (`mirror_axis.py`).
pub struct GhostRule<'a> {
    pub aria: Option<&'a str>,
    pub x: f64,
    pub y: f64,
    pub stroke: &'a str,
}

/// How far a ghost rule runs from its datum.
#[derive(Clone, Copy)]
pub enum GhostRun {
    /// A column chart's rule drops to the plot floor, this far down from the top.
    Down(f64),
    /// A horizontal bar's rule runs back to the plot's left edge.
    ToLeftEdge,
    /// A heatmap cell's rule runs back to the plot's origin.
    ToOrigin,
}

/// A ghost rule: placed by a translation, as Vega places a rule (the runtime reads a datum's position off the
/// CTM), and wrapped by the caller in the datum's link where it has one.
pub fn ghost_rule(rule: &GhostRule, run: GhostRun) -> Result<Node, String> {
    let (x2, y2) = match run {
        GhostRun::Down(floor) => (0.0, floor - rule.y),
        GhostRun::ToLeftEdge => (-rule.x, 0.0),
        GhostRun::ToOrigin => (-rule.x, -rule.y),
    };
    let attrs = Attrs::new().set("stroke", rule.stroke).num("opacity", 0.0).extend(aria_attrs(rule.aria, ItemRole::RuleMark)?);
    Ok(Node::line(Role::Chrome, (0.0, 0.0), (x2, y2), attrs).translate(rule.x, rule.y))
}

/// The group of a chart's ghost rules.
pub fn ghost_layer(rules: Vec<Node>) -> Result<Node, String> {
    mark_group("rule", "ghost_marks", rules)
}

/// The area of the point Vega-Lite gives a mirror's ghost rule under a shape channel, at each datum.
pub const RULE_POINT_AREA: f64 = 30.0;

/// The point a mirror's rule layer draws at a datum under a shape channel: the datum's `glyph` at
/// [`RULE_POINT_AREA`], in the point's own `fill`, stroked at 2, described as the datum is. Placed by a
/// translation and wrapped by the caller in the datum's link where it has one.
pub fn ghost_symbol(glyph: PathData, (x, y): (f64, f64), fill: &str, aria: &str) -> Result<Node, String> {
    let attrs = Attrs::new().set("fill", fill).num("stroke-width", 2.0).num("opacity", 1.0).extend(aria_attrs(Some(aria), ItemRole::Point)?);
    Ok(Node::path(Role::Chrome, glyph, attrs).translate(x, y))
}

/// The group of a chart's ghost symbols.
pub fn ghost_symbol_layer(symbols: Vec<Node>) -> Result<Node, String> {
    mark_group("symbol", "ghost_symbol_marks", symbols)
}

/// The group Vega draws around an axis's gridlines, holding `children`.
pub fn grid_group(children: Vec<Node>) -> Node {
    Node::group(Role::Grid, Attrs::new().set("class", "mark-rule role-axis-grid").set("aria-hidden", "true"), children)
}

/// The attributes of the group Vega draws around an axis title, stamped with the authored key it
/// edits (`x_label` or `y_label`) when the chart's channels pin it unambiguously.
pub fn axis_title_attrs(authored: Option<&str>) -> Attrs {
    let attrs = Attrs::new().set("class", "mark-text role-axis-title").set("pointer-events", "none");
    match authored {
        Some(kind) => attrs.set("data-authored-kind", kind),
        None => attrs,
    }
}

/// Which of Vega's two axis channels a group describes. `chart_interactivity.js`
/// finds an axis by its group's `data-dct-role` (`x-axis` / `y-axis`); the
/// `aria-label` beside it is a label, never a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxisChannel {
    X,
    Y,
}

pub fn rule(role: Role, from: (f64, f64), to: (f64, f64), stroke: &str, width: f64) -> Node {
    Node::line(role, from, to, Attrs::new().set("stroke", stroke).num("stroke-width", width))
}

/// The authored label an axis title edits: the key a click-to-edit writes back.
/// An axis carries one only when the chart's channels pin it unambiguously (a
/// facet's panels do not, and a dual axis's secondary title never does).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelKey {
    X,
    Y,
}

impl LabelKey {
    /// The `data-authored-kind` the key stamps.
    pub fn kind(self) -> &'static str {
        match self {
            LabelKey::X => "x_label",
            LabelKey::Y => "y_label",
        }
    }
}

/// The role of a mark's items. `aria-roledescription` carries Vega's
/// description (a label); `data-dct-role` carries the machine key. The runtime
/// reads the key: `chart_interactivity.js`'s `RECEDE_ROLES` (`bar`, `arc`,
/// `rect`) decide which marks recede on hover, and `point` at `opacity="0"`
/// marks a line/area/scatter hover target -- so a wrong key here silently
/// turns the hover treatment off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemRole {
    /// A bar (`mark: bar`); Vega-Lite names it explicitly.
    Bar,
    /// A pie/donut slice (`mark: arc`), Vega's default `<type> mark`.
    ArcMark,
    /// A heatmap cell (`mark: rect`), Vega's default `<type> mark`.
    RectMark,
    /// A point/circle symbol; Vega-Lite names it explicitly.
    Point,
    RuleMark,
    TextMark,
    /// A sankey ribbon, Vega's default `<type> mark` naming.
    PathMark,
    /// An authored annotation (rule, band, note or trend).
    Annotation,
}

impl ItemRole {
    /// `(catalog id of the aria-roledescription, data-dct-role)`.
    fn description_id_and_key(self) -> (&'static str, &'static str) {
        match self {
            ItemRole::Bar => ("aria.role_bar", "bar"),
            ItemRole::ArcMark => ("aria.role_arc", "arc"),
            ItemRole::RectMark => ("aria.role_rect", "rect"),
            ItemRole::Point => ("aria.role_point", "point"),
            ItemRole::RuleMark => ("aria.role_rule", "rule"),
            ItemRole::TextMark => ("aria.role_text", "text"),
            ItemRole::PathMark => ("aria.role_path", "path"),
            ItemRole::Annotation => ("aria.role_annotation", "annotation"),
        }
    }
}

/// The attributes a datum's first drawn element carries: its `aria-label` plus the
/// `role="graphics-symbol"` / `aria-roledescription` pair Vega stamps on every item that has a
/// description. Empty when the shape wires no label (an unlabeled mark is bare, never an approximation).
pub fn aria_attrs(label: Option<&str>, role: ItemRole) -> Result<Attrs, String> {
    let Some(label) = label else { return Ok(Attrs::new()) };
    let (description_id, key) = role.description_id_and_key();
    Ok(Attrs::new()
        .set("data-dct-role", key)
        .set("aria-label", label)
        .set("role", "graphics-symbol")
        .set("aria-roledescription", tr(description_id, None, &[])?))
}

/// The attributes a support-table cell carries; a cell nobody described stays bare.
pub fn cell_label_attrs(label: &str) -> Result<Attrs, String> {
    aria_attrs((!label.is_empty()).then_some(label), ItemRole::TextMark)
}

/// The exact tooltip-role codepoints -- `chart_interactivity.js` mirrors these; keep the two in sync.
pub use bind::bound::ROLE_HEADER;
pub const ROLE_HEADER_SWATCHED: char = '\u{2064}'; // INVISIBLE PLUS -- header IS the color dim (pie)
pub const ROLE_SERIES: char = '\u{2062}'; // INVISIBLE TIMES
/// Prefixes a tooltip row that renders at the low-contrast label color rather than the loud value color.
pub const MUTED: char = '\u{2060}'; // WORD JOINER

/// The mark a datum's label belongs to: the header and series its own description names, as the
/// `data-dbt-category` and `data-dbt-series` the hover runtime lights and fades the label by. A
/// description with neither (a native facet label) stamps nothing.
pub fn owner_attrs(aria: Option<&str>) -> Attrs {
    let Some(label) = aria else { return Attrs::new() };
    let part = |markers: &[char]| {
        label.split(';').map(str::trim).find_map(|row| markers.iter().find_map(|marker| row.strip_prefix(*marker)))
    };
    let category = part(&[ROLE_HEADER, ROLE_HEADER_SWATCHED]).map(|text| (CATEGORY_KEY, text));
    let series = part(&[ROLE_SERIES]).map(|text| (SERIES_KEY, text.strip_prefix(bind::bound::SWATCH).and_then(|rest| rest.split_once(bind::bound::SWATCH)).map_or(text, |(_, name)| name)));
    category.into_iter().chain(series).fold(Attrs::new(), |attrs, (key, value)| attrs.set(key, value))
}

/// The attributes a series-label rail text carries: Vega's default
/// description of a text mark bound to a nominal field, the raw `field: value`
/// pair (never the truncated display text).
pub fn series_label_attrs(color_field: &str, series: &str) -> Result<Attrs, String> {
    aria_attrs(Some(&format!("{color_field}: {series}")), ItemRole::TextMark)
}

/// A layer's point marker, the one a line layer's point overlay and a
/// scatter layer's points share: a filled circle in `color`, or with a `ring` (`filled: false`) its interior
/// fill under a stroke of `color` and the ring's width. `label` is the datum's description, which also stamps
/// the opacity Vega writes beside one.
///
/// The circle is centered on its own origin and placed by a translation, the way Vega places a symbol:
/// `chart_interactivity.js` reads a datum's position off the element's screen CTM, so `cx`/`cy` would put every
/// marker at the group origin.
pub fn layer_point(layer: usize, ring: Option<(&str, f64)>, (px, py): (f64, f64), radius: f64, color: &str, label: Option<&str>) -> Result<Node, String> {
    let attrs = match ring {
        None => Attrs::new().set("fill", color),
        Some((interior, width)) => Attrs::new().set("fill", interior).set("stroke", color).num("stroke-width", width),
    };
    let attrs = attrs.set_if(label.is_some(), "opacity", "1").extend(aria_attrs(label, ItemRole::Point)?);
    Ok(Node::circle(Role::Mark { layer, series: None, datum: None }, (0.0, 0.0), radius, attrs).translate(px, py))
}

/// A layer dot of `radius` at `at`, with the canvas ring of width `halo` it stands on (`marks.point.halo`) first: the scatter
/// point's ring ([`crate::plot::points::canvas_ring`]), and like it none under [`crate::plot::points::RING_MIN_AREA`].
pub fn haloed(dot: Node, at: (f64, f64), radius: f64, halo: Option<f64>, canvas: &str) -> Vec<Node> {
    use crate::plot::points::{RING_MIN_AREA, canvas_ring, disc};
    let ring = halo.filter(|halo| *halo > 0.0 && 4.0 * radius * radius >= RING_MIN_AREA).map(|halo| canvas_ring(&disc(radius), canvas, halo, at));
    ring.into_iter().chain([dot]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use print::print;

    #[test]
    fn value_label_group_carries_the_stamp_between_class_and_role() {
        let svg = print(&[value_label_group("layer_2_marks", Vec::new()).unwrap()]);
        assert_eq!(
            svg,
            "<g class=\"mark-text role-mark layer_2_marks\" data-dbt-value-label=\"true\" \
             role=\"graphics-object\" aria-roledescription=\"text mark container\"></g>"
        );
    }

    /// The description strings Vega/Vega-Lite write on the reference corpus's
    /// marks, and the machine key `chart_interactivity.js` matches instead.
    #[test]
    fn item_roles_spell_the_description_and_the_key() {
        for (role, description, key) in [
            (ItemRole::Bar, "bar", "bar"),
            (ItemRole::ArcMark, "arc mark", "arc"),
            (ItemRole::RectMark, "rect mark", "rect"),
            (ItemRole::Point, "point", "point"),
            (ItemRole::RuleMark, "rule mark", "rule"),
            (ItemRole::TextMark, "text mark", "text"),
            (ItemRole::PathMark, "path mark", "path"),
        ] {
            assert_eq!(
                print::attributes(&aria_attrs(Some("x"), role).unwrap()),
                format!(
                    " data-dct-role=\"{key}\" aria-label=\"x\" role=\"graphics-symbol\" \
                     aria-roledescription=\"{description}\""
                ),
                "{role:?}"
            );
        }
    }
}

/// Vega's description of an axis (`axisCaption`), in English whatever the board's language:
/// `channel` is `X` or `Y`, `kind` the scale's type and `domain` what the scale holds.
pub fn axis_description(channel: &str, title: Option<&str>, kind: &str, domain: &str) -> String {
    let titled = title.map(|t| format!(" titled '{t}'")).unwrap_or_default();
    format!("{channel}-axis{titled} for a {kind} scale with {domain}")
}

/// A continuous domain's description: its two ends, already printed.
pub fn span_description(from: &str, to: &str) -> String {
    format!("values from {from} to {to}")
}

/// A value of a linear scale over `domain` as its description prints it: a spec with a precision
/// prints as written; otherwise the precision follows the step of five ticks, as vega-format's
/// `formatSpan` derives it.
pub fn linear_value_text(locale: &Locale, spec: Option<&str>, domain: (f64, f64), value: f64) -> Result<String, String> {
    if let Some(spec) = spec.filter(|spec| parse_parts(spec).is_ok_and(|parts| parts.precision.is_some())) {
        return format(locale, spec, value);
    }
    vega_tick_format(locale, spec, domain.0, domain.1, 5, value)
}

/// Vega's symbol-legend group (`role-legend`): the thumbnail strips it and
/// the hover runtime skips a cursor inside it. It holds the title and the
/// entries group.
///
/// `aria` is the legend's own label, set where the entries' names are ambiguous.
pub fn legend_attrs(aria: Option<&str>) -> Attrs {
    let attrs = Attrs::new().set("class", "mark-group role-legend");
    match aria {
        Some(label) => attrs.set("role", "graphics-symbol").set("aria-roledescription", "legend").set("aria-label", label),
        None => attrs,
    }
}

/// A legend's title group (`role-legend-title`).
pub fn legend_title_attrs() -> Attrs {
    Attrs::new().set("class", "mark-text role-legend-title").set("pointer-events", "none")
}

/// The one group holding every legend entry (`role-legend-entry`).
pub fn legend_entries_attrs() -> Attrs {
    Attrs::new().set("class", "mark-group role-legend-entry")
}

/// One entry's swatch group (`role-legend-symbol`); a `linked` entry takes the pointer so its
/// `<a>` receives the click.
pub fn legend_symbol_attrs(linked: bool) -> Attrs {
    Attrs::new().set("class", "mark-symbol role-legend-symbol").set_if(!linked, "pointer-events", "none")
}

const LEGEND_LABEL_CLASS: &str = "mark-text role-legend-label";

/// `attrs` of a legend entry or direct label made a button: the param a click sets, the value it sets, and
/// the mark of a hidden series (`bind::legend_view::Press`).
pub fn press_attrs(attrs: Attrs, press: &Press) -> Attrs {
    attrs
        .set("data-dbt-legend-var", press.param.as_str())
        .set("data-dbt-legend-next", press.next.as_str())
        .set_if(press.hidden, "data-dbt-legend-hidden", "true")
}

/// The series a legend entry, a direct label, or a line or area's own ink belongs to.
pub const SERIES_KEY: &str = "data-dbt-series";

/// The series a "+N more" entry stands for, as a JSON list of `{name, ink, value}`: what its hover lists.
pub const MORE_SERIES: &str = "data-dbt-more-series";

/// A series a "+N more" entry (a folded rail's or legend's) stands for: its name, its ink, and the value its label
/// would lead with (none for a legend entry).
#[derive(Clone, Debug, PartialEq)]
pub struct MoreSeries {
    pub name: String,
    pub ink: String,
    pub value: Option<String>,
}

/// `attrs` of a "+N more" entry standing for `hidden`: the [`MORE_SERIES`] list its hover reads, and pointer events back
/// on, as a legend's label group turns them off for the entries it does not link.
pub fn more_series_attrs(attrs: Attrs, hidden: &[MoreSeries]) -> Attrs {
    let listed: Vec<serde_json::Value> = hidden.iter().map(|s| serde_json::json!({"name": s.name, "ink": s.ink, "value": s.value})).collect();
    attrs.set(MORE_SERIES, serde_json::Value::Array(listed).to_string()).set("pointer-events", "visiblePainted")
}

/// The category (the x value, or a ring slice's color value) a label or mark belongs to.
pub const CATEGORY_KEY: &str = "data-dbt-category";

/// The group Vega draws around legend label text (`role-legend-label`): the
/// runtime reads a legend's labels from it. A gradient legend has one for all
/// its tick labels, a symbol legend one per entry. `series_key` is the
/// `data-dbt-series` join key, `None` when none is baked.
pub fn legend_label_attrs(series_key: Option<&str>, linked: bool) -> Attrs {
    let attrs = Attrs::new().set("class", LEGEND_LABEL_CLASS).set_if(!linked, "pointer-events", "none");
    match series_key {
        Some(key) => attrs.set(SERIES_KEY, key),
        None => attrs,
    }
}

/// `node` inside its datum's `<a>` (`href::linked`), or alone when the datum carries no link.
pub fn linked(href: Option<&bind::bound::Href>, open: LinkOpen, node: Node) -> Node {
    match href {
        Some(href) => link(Attrs::new().quick("href", href.as_str()), open, vec![node]),
        None => node,
    }
}

/// [`linked`] for a mark the board's selection may not name: `paints` of a receded mark are mixed toward the canvas, once,
/// inside its `<a>`, which then carries `data-dbt-receded` (`href::linked`; `Anchor::attrs` writes it after how the link opens).
pub fn linked_receded(href: Option<&bind::bound::Href>, open: LinkOpen, recede: Option<crate::selected::Recede>, paints: &[&str], node: Node) -> Node {
    match (href, recede) {
        (Some(_), Some(recede)) => {
            let mut node = linked(href, open, node.map_attrs(&|attrs| recede.recede_attrs(attrs, paints)));
            node.attrs = node.attrs.set("data-dbt-receded", "true");
            node
        }
        _ => linked(href, open, node),
    }
}

/// An `<a>` around `children`: its `attrs` (the href, a table
/// row's label), how it opens (a page link says nothing) and the `_blank` target of a new tab.
pub fn link(attrs: Attrs, open: LinkOpen, children: Vec<Node>) -> Node {
    let (opens, target) = match open {
        LinkOpen::Page => (None, None),
        LinkOpen::Modal => (Some("modal"), None),
        LinkOpen::Preview => (Some("preview"), None),
        LinkOpen::NewTab => (Some("new_tab"), Some("_blank")),
    };
    let attrs = opens.map_or(attrs.clone(), |value| attrs.quick("data-dbt-link-open", value));
    let attrs = target.map_or(attrs.clone(), |value| attrs.quick("target", value));
    Node::new(Role::Chrome, attrs, Shape::Link(children))
}

/// A drawn datum or series: a line, a point, a bar. A line's canvas halo is `Role::Chrome` and an
/// area's fill sits in the contract's `mark-area` group, so the stubs paint over both, as the
/// baseline rule does.
fn holds_marks(node: &Node) -> bool {
    let area_fill = node.attrs.get("class").is_some_and(|class| class.split_whitespace().any(|c| c == "mark-area"));
    !area_fill && (matches!(node.role, Role::Mark { .. }) || node.children().iter().any(holds_marks))
}

fn is_axis(node: &Node) -> bool {
    node.role == Role::Axis
}

/// `node` parted into what stays with the labels and its tick stubs. A stub leaves the groups that
/// held it, so their transforms (`chain`, outermost first) fold into it and it draws where it did.
fn part_stubs(node: Node, chain: &[Transform]) -> (Option<Node>, Vec<Node>) {
    match node.shape {
        Shape::Line { x1, y1, x2, y2 } if node.role == Role::Axis => {
            let transform = [chain, &node.transform].concat();
            let shift = transform.iter().try_fold((0.0, 0.0), |(dx, dy), t| match t {
                Transform::Translate { x, y } => Some((dx + x, dy + y)),
                _ => None,
            });
            let stub = match shift {
                Some((dx, dy)) => Node { transform: Vec::new(), shape: Shape::Line { x1: x1 + dx, y1: y1 + dy, x2: x2 + dx, y2: y2 + dy }, ..node },
                None => Node { transform, shape: Shape::Line { x1, y1, x2, y2 }, ..node },
            };
            (None, vec![stub])
        }
        Shape::Group(children) => {
            let inner = [chain, &node.transform].concat();
            let (mut kept, mut stubs) = (Vec::new(), Vec::new());
            for child in children {
                let (k, s) = part_stubs(child, &inner);
                kept.extend(k);
                stubs.extend(s);
            }
            (Some(Node { shape: Shape::Group(kept), ..node }), stubs)
        }
        _ => (Some(node), Vec::new()),
    }
}

/// Every axis's tick stubs moved beneath the marks it measures, onto the baseline layer, while
/// its labels and title stay over the marks. Each level holding both an axis and marks gathers
/// its stubs into one `role-axis-tick` group; nested levels (a facet panel) are their own.
pub fn tick_stubs_under_marks(nodes: Vec<Node>) -> Vec<Node> {
    let nodes: Vec<Node> = nodes.into_iter().map(|node| if is_axis(&node) { node } else { nested(node) }).collect();
    let Some(first_marks) = nodes.iter().position(holds_marks) else { return nodes };
    if !nodes.iter().any(is_axis) {
        return nodes;
    }
    let (mut out, mut stubs, mut at) = (Vec::new(), Vec::new(), None);
    for (i, node) in nodes.into_iter().enumerate() {
        if i == first_marks {
            at = Some(out.len());
        }
        if is_axis(&node) {
            let (kept, lifted) = part_stubs(node, &[]);
            out.extend(kept);
            stubs.extend(lifted);
        } else {
            out.push(node);
        }
    }
    if let (Some(at), false) = (at, stubs.is_empty()) {
        out.insert(at, Node::group(Role::Grid, Attrs::new().set("class", "mark-rule role-axis-tick").set("aria-hidden", "true"), stubs));
    }
    out
}

/// `nodes` with the tick stubs group [`tick_stubs_under_marks`] made led by the gridlines.
pub fn tick_stubs_first(mut nodes: Vec<Node>) -> Vec<Node> {
    let is_stubs = |node: &Node| node.attrs.get("class").is_some_and(|class| class == "mark-rule role-axis-tick");
    if let Some(at) = nodes.iter().position(is_stubs) {
        let stubs = nodes.remove(at);
        nodes.insert(0, stubs);
    }
    nodes
}

fn nested(mut node: Node) -> Node {
    node.shape = match node.shape {
        Shape::Group(children) => Shape::Group(tick_stubs_under_marks(children)),
        Shape::Svg { extent, children } => Shape::Svg { extent, children: tick_stubs_under_marks(children) },
        other => other,
    };
    node
}
