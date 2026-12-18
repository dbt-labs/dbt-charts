//! The resolved annotation payload: `resolved.annotations[i]`, written by
//! Python resolve with every leaf set. `libs/chart-svg/fixtures/annotations/contract.json`
//! pins its shape for both readers.

use serde::Deserialize;
use serde_json::Value;

use diagnostic::codes;
use diagnostic::Diagnostic;
use bind::time_axis::date_text_day;

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Plane {
    Background,
    Foreground,
}

/// A number, or an ISO date (`YYYY-MM-DD[THH:MM[:SS]]`). Dates are never numbers.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum Scalar {
    Number(f64),
    Date(String),
}

impl Scalar {
    /// The date as days since the epoch, the families' own reader.
    pub fn days(&self) -> Option<f64> {
        match self {
            Scalar::Date(text) => date_text_day(text),
            Scalar::Number(_) => None,
        }
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Scalar::Number(n) => Some(*n),
            Scalar::Date(_) => None,
        }
    }

    /// The scalar as written, for the aria label.
    pub fn text(&self) -> String {
        match self {
            Scalar::Number(n) => bind::time_axis::number_text(*n),
            Scalar::Date(text) => text.clone(),
        }
    }

    /// Days for a date, the number itself otherwise: the one ordering a
    /// trend's x values are checked against.
    fn ordinal(&self) -> Option<f64> {
        match self {
            Scalar::Number(n) => Some(*n),
            Scalar::Date(_) => self.days(),
        }
    }
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Anchor {
    Value { value: Scalar },
    /// A `None` bound extends to the domain edge.
    Range { from: Option<Scalar>, to: Option<Scalar> },
    Category { value: String },
}

impl Anchor {
    /// A rule's or note's anchor: one value, or one category's slot center.
    pub fn is_point(&self) -> bool {
        !matches!(self, Anchor::Range { .. })
    }

    fn text(&self) -> String {
        match self {
            Anchor::Value { value } => value.text(),
            Anchor::Range { from, to } => {
                let bound = |b: &Option<Scalar>| b.as_ref().map_or("edge".to_string(), Scalar::text);
                format!("{} to {}", bound(from), bound(to))
            }
            Anchor::Category { value } => value.clone(),
        }
    }
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Rule,
    Band,
    Note,
    Trend,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Rule => "rule",
            Kind::Band => "band",
            Kind::Note => "note",
            Kind::Trend => "trend",
        }
    }
}

/// Which y scale the y anchor reads: the base axis or a `layers:` entry's.
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum YAxis {
    Base,
    Layer(usize),
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Connector {
    None,
    Line,
    Arrow,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Enclose {
    Circle,
    Rect,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Trend {
    /// `(x, y)` samples, x ascending.
    pub line: Vec<(Scalar, f64)>,
    /// `(x, lo, hi)` at the same x values as `line`.
    pub interval: Option<Vec<(Scalar, f64, f64)>>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Stroke {
    pub color: String,
    pub width: f64,
    /// A dash pattern in px, or none for solid.
    pub dasharray: Option<String>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RuleStyle {
    pub opacity: f64,
    /// A stroke color of `auto` is picked from `ladder`.
    pub stroke: Stroke,
    /// Grays an `auto` stroke and label pick from, canvas end first; empty on a fixed stroke.
    pub ladder: Vec<String>,
    /// Gridline colors an `auto` pick keeps clear of.
    pub avoid: Vec<String>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RectStyle {
    pub opacity: f64,
    pub fill: String,
    pub stroke: Option<Stroke>,
    /// Enclosure inset around a note's text box, px; a band has none.
    pub padding: Option<f64>,
    /// Whether the fill paints as a halftone.
    pub halftone: bool,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Curve {
    Linear,
    Natural,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LineStyle {
    pub opacity: f64,
    pub curve: Curve,
    pub stroke: Stroke,
    /// A connected note's anchor-to-text distance, px; a trend has none.
    pub length: Option<f64>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AreaStyle {
    pub opacity: f64,
    pub fill: String,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CircleStyle {
    pub opacity: f64,
    pub radius: f64,
    /// Outer radius of the point marks a connector clears, halo and stroke included, px; 0 when none.
    pub point_radius: f64,
    pub stroke: Stroke,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FontStyle {
    Normal,
    Italic,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Font {
    pub family: Vec<String>,
    #[serde(default)]
    pub features: Vec<String>,
    pub size: f64,
    pub weight: f64,
    pub style: FontStyle,
    /// Advance between wrapped lines, as a multiple of `size`.
    pub line_height: f64,
    pub color: String,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BoxStroke {
    pub color: String,
    pub width: f64,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BoxStyle {
    pub visible: bool,
    pub fill: String,
    pub opacity: f64,
    pub padding: f64,
    pub radius: f64,
    pub stroke: Option<BoxStroke>,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Start,
    Center,
    End,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Position {
    pub edge: Edge,
    pub align: Align,
    pub overlay: bool,
    /// The edge came from `auto`: placement may move the text to another side.
    pub auto_edge: bool,
    /// The align came from `auto`: placement may move the text along an edge's spots.
    pub auto_align: bool,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TextStyle {
    pub font: Font,
    /// Canvas-colored stroke width behind the text, px; 0 = none.
    pub halo: f64,
    /// Opacity of the halo as a whole, 0 to 1.
    pub halo_opacity: f64,
    /// Draw the halo only on text that overlaps a bar, point or area fill.
    pub halo_over_marks: bool,
    #[serde(rename = "box")]
    pub frame: BoxStyle,
    pub position: Position,
    pub dx: f64,
    pub dy: f64,
    /// Wrap width of a frame note's, band's or trend's text, px, kept inside the plot; `None` keeps a note's or
    /// trend's text on one line and wraps a band's to the band.
    pub max_width: Option<f64>,
    /// A trend's text takes at most this share of the plot's width beside the
    /// plot; the wrap measure shrinks to fit. `None` caps nothing.
    pub max_share: Option<f64>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Style {
    pub rule: Option<RuleStyle>,
    pub rect: Option<RectStyle>,
    pub line: Option<LineStyle>,
    pub area: Option<AreaStyle>,
    pub circle: Option<CircleStyle>,
    pub text: TextStyle,
}

/// The marks each kind draws; `validate` refuses any other set, so the
/// accessors below only read marks the kind owns.
const DRAWN: [(Kind, [bool; 5]); 4] = [
    // rule, rect, line, area, circle
    (Kind::Rule, [true, false, false, false, false]),
    (Kind::Band, [false, true, false, false, false]),
    (Kind::Note, [false, true, true, false, true]),
    (Kind::Trend, [false, false, true, true, false]),
];

impl Style {
    pub fn rule(&self) -> &RuleStyle {
        self.rule.as_ref().expect("a rule carries the rule mark")
    }

    pub fn rect(&self) -> &RectStyle {
        self.rect.as_ref().expect("a band or note carries the rect mark")
    }

    pub fn line(&self) -> &LineStyle {
        self.line.as_ref().expect("a note or trend carries the line mark")
    }

    pub fn area(&self) -> &AreaStyle {
        self.area.as_ref().expect("a trend carries the area mark")
    }

    pub fn circle(&self) -> &CircleStyle {
        self.circle.as_ref().expect("a note carries the circle mark")
    }

    fn present(&self) -> [bool; 5] {
        [
            self.rule.is_some(),
            self.rect.is_some(),
            self.line.is_some(),
            self.area.is_some(),
            self.circle.is_some(),
        ]
    }
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Annotation {
    /// Position in the authored list, the `index` of every diagnostic.
    pub index: usize,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub plane: Plane,
    /// `None` draws on every panel; else the canonical panel key.
    pub panel: Option<String>,
    /// The series a `series: each` expansion made this for; aria only.
    pub series: Option<String>,
    pub y_axis: YAxis,
    pub x: Option<Anchor>,
    pub y: Option<Anchor>,
    pub text: Option<String>,
    pub connector: Connector,
    pub enclose: Option<Enclose>,
    pub trend: Option<Trend>,
    pub style: Style,
    /// The anchors (x, y) its hover tip names when they are another annotation's (`bound::Annotation::tip`).
    #[serde(skip)]
    pub tip: Option<[Option<Anchor>; 2]>,
    /// Set when a layout must reserve the numbered-rules key from the start.
    #[serde(skip)]
    pub numbered: std::sync::OnceLock<()>,
}

impl Annotation {
    /// `ERR-ANNOTATION-PAYLOAD` for this annotation.
    pub fn payload_error(&self, chart_id: &str, reason: impl Into<String>) -> Diagnostic {
        payload_error(chart_id, self.index, reason)
    }

    /// Re-checks the per-type anchor table resolve already enforced, so a
    /// resolve bug is refused here instead of drawn.
    pub fn validate(&self, chart_id: &str) -> Result<(), Diagnostic> {
        let fail = |reason: &str| Err(self.payload_error(chart_id, reason));
        let is_point = |a: &Option<Anchor>| a.as_ref().is_some_and(Anchor::is_point);
        let is_range = |a: &Option<Anchor>| matches!(a, Some(Anchor::Range { .. }));
        if self.text.as_deref().is_some_and(|t| t.contains('\n')) {
            return fail("text is single-line; it holds a line break");
        }
        let frame_note = self.kind == Kind::Note && self.x.is_none();
        if self.style.text.max_width.is_some() && !(frame_note || matches!(self.kind, Kind::Trend | Kind::Band)) {
            return fail("only a frame note, a band or a trend sets its wrap width");
        }
        if self.style.text.max_share.is_some() && self.kind != Kind::Trend {
            return fail("only a trend caps its text by a share of the plot");
        }
        if self.kind != Kind::Note && (self.connector != Connector::None || self.enclose.is_some()) {
            return fail("connector and enclose are note-only");
        }
        if self.kind != Kind::Trend && self.trend.is_some() {
            return fail("trend geometry on a non-trend annotation");
        }
        let drawn = DRAWN.iter().find(|(kind, _)| *kind == self.kind).map(|(_, marks)| *marks);
        if drawn != Some(self.style.present()) {
            return fail("style marks differ from the marks this type draws");
        }
        if let Some(rule) = &self.style.rule {
            if (rule.stroke.color == "auto") != !rule.ladder.is_empty() {
                return fail("a rule's gray ladder goes with an `auto` stroke color and no other");
            }
        }
        let auto_rule = self.style.rule.as_ref().is_some_and(|r| r.stroke.color == "auto");
        if self.style.text.font.color == "auto" && !auto_rule {
            return fail("an `auto` label color is resolved to its rule's line color");
        }
        if self.kind == Kind::Note && self.style.rect().padding.is_none() {
            return fail("a note's rect style needs a padding");
        }
        if self.kind == Kind::Note && self.style.line().length.is_none() {
            return fail("a note's line style needs a length");
        }
        match self.kind {
            Kind::Rule => {
                let ok = (is_point(&self.y) && (self.x.is_none() || is_range(&self.x)))
                    || (is_point(&self.x) && (self.y.is_none() || is_range(&self.y)));
                if !ok {
                    return fail("a rule takes one value or category anchor, the other axis a range or nothing");
                }
            }
            Kind::Band => {
                if self.x.is_none() && self.y.is_none() {
                    return fail("a band needs an x or a y anchor");
                }
            }
            Kind::Note => {
                let anchored = match (&self.x, &self.y) {
                    (None, None) => false,
                    (x, y) if is_point(x) && is_point(y) => true,
                    _ => return fail("a note takes value or category anchors on both x and y, or neither"),
                };
                if !anchored && (self.connector != Connector::None || self.enclose.is_some()) {
                    return fail("a frame note takes no connector or enclose");
                }
            }
            Kind::Trend => {
                if self.x.is_some() && !is_range(&self.x) || self.y.is_some() {
                    return fail("a trend takes an x range limiting its span, and no other anchor");
                }
                let Some(trend) = &self.trend else { return fail("a trend needs samples") };
                validate_trend(trend).map_err(|reason| self.payload_error(chart_id, reason))?;
            }
        }
        Ok(())
    }

    fn x_scalars(&self) -> impl Iterator<Item = &Scalar> + '_ {
        let anchor: Vec<&Scalar> = match &self.x {
            Some(Anchor::Value { value }) => vec![value],
            Some(Anchor::Range { from, to }) => [from, to].into_iter().flatten().collect(),
            Some(Anchor::Category { .. }) | None => Vec::new(),
        };
        let trend = self.trend.iter().flat_map(|t| t.line.iter().map(|(x, _)| x));
        anchor.into_iter().chain(trend)
    }

    /// Days of every date it places on x: its anchor, range bounds and trend samples.
    pub fn x_days(&self) -> impl Iterator<Item = f64> + '_ {
        self.x_scalars().filter_map(Scalar::days)
    }

    /// Days it pins x at over data spanning `data` (days): a point, a trend's samples, and a range's
    /// [`bind::annotation::range_pin`] over the days it covers. A range is `[from, to)`: `to` is excluded, so its
    /// last covered day is the last whole day before it.
    pub fn x_pin_days(&self, data: (f64, f64)) -> Vec<f64> {
        let anchor = match &self.x {
            Some(Anchor::Value { value }) => value.days(),
            Some(Anchor::Range { from, to }) => {
                let to = to.as_ref().and_then(Scalar::days).map(|d| d.ceil() - 1.0);
                bind::annotation::range_pin(data, from.as_ref().and_then(Scalar::days), to)
            }
            Some(Anchor::Category { .. }) | None => None,
        };
        let trend = self.trend.iter().flat_map(|t| t.line.iter().filter_map(|(x, _)| x.days()));
        anchor.into_iter().chain(trend).collect()
    }

    /// Every number it pins the `axis` y scale at over data spanning `data`: its anchor, a range's
    /// [`bind::annotation::range_pin`], trend samples and interval bounds; none when it reads another scale.
    pub fn y_pins(&self, axis: YAxis, data: (f64, f64)) -> Vec<f64> {
        if self.y_axis != axis {
            return Vec::new();
        }
        let anchor = match &self.y {
            Some(Anchor::Value { value }) => value.number(),
            Some(Anchor::Range { from, to }) => bind::annotation::range_pin(data, from.as_ref().and_then(Scalar::number), to.as_ref().and_then(Scalar::number)),
            _ => None,
        };
        let trend = self.trend.iter().flat_map(|t| {
            let interval = t.interval.iter().flatten().flat_map(|&(_, lo, hi)| [lo, hi]);
            t.line.iter().map(|&(_, y)| y).chain(interval)
        });
        anchor.into_iter().chain(trend).collect()
    }

    /// Every number it places on x, the quantitative counterpart of `x_days`.
    pub fn x_numbers(&self) -> impl Iterator<Item = f64> + '_ {
        self.x_scalars().filter_map(Scalar::number)
    }

    /// Every number it pins a number x at over data spanning `data`: a point, a range's
    /// [`bind::annotation::range_pin`] and a trend's samples.
    pub fn x_pin_numbers(&self, data: (f64, f64)) -> Vec<f64> {
        let anchor = match &self.x {
            Some(Anchor::Value { value }) => value.number(),
            Some(Anchor::Range { from, to }) => bind::annotation::range_pin(data, from.as_ref().and_then(Scalar::number), to.as_ref().and_then(Scalar::number)),
            Some(Anchor::Category { .. }) | None => None,
        };
        let trend = self.trend.iter().flat_map(|t| t.line.iter().filter_map(|(x, _)| x.number()));
        anchor.into_iter().chain(trend).collect()
    }

    /// The accessible name: the text, else the type and its anchors.
    pub fn label(&self) -> String {
        if let Some(text) = &self.text {
            return text.clone();
        }
        let anchors = self.anchor_text();
        if anchors.is_empty() {
            self.kind.name().to_string()
        } else {
            format!("{} at {anchors}", self.kind.name())
        }
    }

    /// The anchors as authored, comma-joined; empty when it has none.
    pub fn anchor_text(&self) -> String {
        [&self.x, &self.y].into_iter().flatten().map(Anchor::text).collect::<Vec<_>>().join(", ")
    }

    /// The anchors its hover tip names: [`Annotation::anchor_text`], or the tip's own where another annotation's anchors are named.
    pub fn tip_text(&self) -> String {
        match &self.tip {
            Some(anchors) => anchors.iter().flatten().map(Anchor::text).collect::<Vec<_>>().join(", "),
            None => self.anchor_text(),
        }
    }
}

fn validate_trend(trend: &Trend) -> Result<(), String> {
    if trend.line.len() < 2 {
        return Err("a trend needs at least two samples".into());
    }
    let xs = trend
        .line
        .iter()
        .map(|(x, _)| x.ordinal().ok_or_else(|| format!("trend x {:?} is not a date", x.text())))
        .collect::<Result<Vec<f64>, String>>()?;
    let numbers = trend.line.iter().filter(|(x, _)| matches!(x, Scalar::Number(_))).count();
    if numbers != 0 && numbers != xs.len() {
        return Err("trend x values mix numbers and dates".into());
    }
    if xs.windows(2).any(|w| w[0] >= w[1]) {
        return Err("trend x values are not strictly ascending".into());
    }
    if let Some(interval) = &trend.interval {
        let same_x = interval.len() == trend.line.len()
            && interval.iter().zip(&trend.line).all(|((xi, _, _), (xl, _))| xi == xl);
        if !same_x {
            return Err("the trend interval's x values differ from its line's".into());
        }
    }
    Ok(())
}

pub fn payload_error(chart_id: &str, index: usize, reason: impl Into<String>) -> Diagnostic {
    Diagnostic::new(
        &codes::ERR_ANNOTATION_PAYLOAD,
        [
            ("chart_id", Value::String(chart_id.to_string())),
            ("index", Value::from(index)),
            ("reason", Value::String(reason.into())),
        ],
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const CONTRACT: &str = include_str!("../../../../fixtures/annotations/contract.json");

    pub(crate) fn contract() -> Vec<Annotation> {
        serde_json::from_str(CONTRACT).expect("the contract fixture deserializes")
    }

    fn contract_json() -> Vec<Value> {
        serde_json::from_str(CONTRACT).unwrap()
    }

    fn parse(v: Value) -> Result<Annotation, serde_json::Error> {
        serde_json::from_value(v)
    }

    #[test]
    fn the_contract_fixture_deserializes_and_validates() {
        let all = contract();
        assert_eq!(all.len(), 13);
        for a in &all {
            a.validate("c").unwrap_or_else(|d| panic!("annotation {}: {d}", a.index));
        }
        assert!(all.iter().any(|a| a.kind == Kind::Trend && a.y_axis == YAxis::Layer(0)));
        assert_eq!(all[2].x, Some(Anchor::Range { from: Some(Scalar::Date("2024-10-01".into())), to: None }));
        assert_eq!(all[0].y, Some(Anchor::Value { value: Scalar::Number(25_000_000.0) }));
    }

    /// One unknown key per `deny_unknown_fields` struct, each refused.
    #[test]
    fn every_struct_refuses_an_unknown_key() {
        // (annotation index, path): each mark is read off an annotation that draws it.
        let paths: &[(usize, &[&str])] = &[
            (0, &[]),
            (0, &["style"]),
            (0, &["style", "rule"]),
            (0, &["style", "rule", "stroke"]),
            (3, &["style", "rect"]),
            (11, &["style", "line"]),
            (11, &["style", "area"]),
            (7, &["style", "circle"]),
            (0, &["style", "text"]),
            (0, &["style", "text", "font"]),
            (0, &["style", "text", "box"]),
            (0, &["style", "text", "position"]),
            (0, &["y"]),
            (11, &["trend"]),
        ];
        for (index, path) in paths {
            let mut v = contract_json()[*index].clone();
            let mut node = &mut v;
            for key in *path {
                node = &mut node[*key];
            }
            node.as_object_mut().expect("an object").insert("bogus".into(), Value::Bool(true));
            assert!(parse(v).is_err(), "{path:?} accepted an unknown key");
        }
        let mut v = contract_json()[9].clone();
        v["style"]["text"]["box"]["stroke"]["bogus"] = Value::Bool(true);
        assert!(parse(v).is_err(), "box stroke accepted an unknown key");
    }

    /// The payload is fully resolved, so a leaf left out is refused instead of defaulted.
    #[test]
    fn every_leaf_is_required() {
        let mut v = contract_json()[0].clone();
        v["style"]["text"].as_object_mut().expect("an object").remove("font");
        assert!(parse(v).is_err(), "a text style without its font was accepted");
        let mut v = contract_json()[0].clone();
        v["style"].as_object_mut().expect("an object").remove("text");
        assert!(parse(v).is_err(), "a style without its text was accepted");
    }

    fn with(i: usize, edit: impl FnOnce(&mut Value)) -> Annotation {
        let mut v = contract_json()[i].clone();
        edit(&mut v);
        parse(v).expect("still well-formed")
    }

    fn refused(a: Annotation) -> String {
        let d = a.validate("c").expect_err("validate refuses it");
        assert_eq!(d.code, "ERR-ANNOTATION-PAYLOAD");
        assert_eq!(d.params["chart_id"], "c");
        assert_eq!(d.params["index"], a.index);
        d.params["reason"].as_str().unwrap().to_string()
    }

    #[test]
    fn validate_rejects_each_anchor_shape_violation() {
        fn value() -> Value {
            serde_json::json!({"kind": "value", "value": 1})
        }
        fn range() -> Value {
            serde_json::json!({"kind": "range", "from": 1, "to": 2})
        }
        fn category() -> Value {
            serde_json::json!({"kind": "category", "value": "East"})
        }
        let cases: Vec<(usize, Box<dyn FnOnce(&mut Value)>)> = vec![
            // rule: both value
            (0, Box::new(|v: &mut Value| v["x"] = value())),
            // rule: neither value
            (0, Box::new(|v: &mut Value| v["y"] = range())),
            // rule: category
            (0, Box::new(|v: &mut Value| v["x"] = category())),
            // rule: no anchors
            (0, Box::new(|v: &mut Value| v["y"] = Value::Null)),
            // band: no anchors
            (4, Box::new(|v: &mut Value| v["y"] = Value::Null)),
            // note: one anchor
            (8, Box::new(|v: &mut Value| v["y"] = Value::Null)),
            // note: a range
            (8, Box::new(|v: &mut Value| v["y"] = range())),
            // frame note: connector
            (10, Box::new(|v: &mut Value| v["connector"] = "arrow".into())),
            // frame note: enclose
            (10, Box::new(|v: &mut Value| v["enclose"] = "circle".into())),
            // connector off a note
            (0, Box::new(|v: &mut Value| v["connector"] = "line".into())),
            // trend: anchors
            (12, Box::new(|v: &mut Value| v["x"] = value())),
            // trend: no samples
            (12, Box::new(|v: &mut Value| v["trend"] = Value::Null)),
            // trend geometry on a rule
            (0, Box::new(|v: &mut Value| v["trend"] = serde_json::json!({"line": [[0, 1], [1, 2]], "interval": null}))),
            // trend: one sample
            (12, Box::new(|v: &mut Value| v["trend"]["line"] = serde_json::json!([[0, 1]]))),
            // trend: descending
            (12, Box::new(|v: &mut Value| v["trend"]["line"] = serde_json::json!([[2, 1], [1, 2]]))),
            // trend: mixed
            (12, Box::new(|v: &mut Value| v["trend"]["line"] = serde_json::json!([[2, 1], ["2024-01-01", 2]]))),
            // trend: interval x differ
            (11, Box::new(|v: &mut Value| v["trend"]["interval"][1][0] = "2024-02-02".into())),
            // text with a line break
            (0, Box::new(|v: &mut Value| v["text"] = "two\nlines".into())),
            // a mark the type never draws
            (0, Box::new(|v: &mut Value| v["style"]["area"] = serde_json::json!({"opacity": 1, "fill": "red"}))),
            (11, Box::new(|v: &mut Value| v["style"]["rect"] = serde_json::json!({"opacity": 1, "fill": "red", "stroke": null, "padding": null, "halftone": false}))),
            (3, Box::new(|v: &mut Value| v["style"]["rule"] = serde_json::json!({"opacity": 1, "stroke": {"color": "red", "width": 1, "dasharray": null}, "ladder": [], "avoid": []}))),
            // an `auto` stroke with no ladder to pick from
            (0, Box::new(|v: &mut Value| v["style"]["rule"]["ladder"] = serde_json::json!([]))),
            // a ladder on a fixed stroke
            (1, Box::new(|v: &mut Value| v["style"]["rule"]["ladder"] = serde_json::json!(["#888888"]))),
            // an `auto` label that was never resolved to a line color
            (1, Box::new(|v: &mut Value| v["style"]["text"]["font"]["color"] = "auto".into())),
            // an `auto` label on a band, which has no rule to take a color from
            (5, Box::new(|v: &mut Value| v["style"]["text"]["font"]["color"] = "auto".into())),
            (3, Box::new(|v: &mut Value| v["style"]["rect"] = Value::Null)),
            // a note without the rect inset
            (7, Box::new(|v: &mut Value| v["style"]["rect"]["padding"] = Value::Null)),
            // a note without the connector length
            (7, Box::new(|v: &mut Value| v["style"]["line"]["length"] = Value::Null)),
        ];
        for (n, (i, edit)) in cases.into_iter().enumerate() {
            let reason = refused(with(i, edit));
            assert!(!reason.is_empty(), "case {n}");
        }
    }

    #[test]
    fn a_trend_takes_an_x_range_but_no_value_or_y_anchor() {
        let range = serde_json::json!({"kind": "range", "from": 1, "to": 2});
        with(12, |v| v["x"] = range.clone()).validate("c").unwrap();
        refused(with(12, |v| v["y"] = range));
    }

    #[test]
    fn the_label_is_the_text_else_the_type_and_raw_anchors() {
        let all = contract();
        assert_eq!(all[0].label(), "FY24 goal");
        assert_eq!(all[5].label(), "band at East");
        assert_eq!(all[12].label(), "trend");
        let rule = with(2, |v| v["text"] = Value::Null);
        assert_eq!(rule.label(), "rule at 2024-10-01 to edge, 21000000.5");
    }
}
