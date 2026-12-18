//! The per-mark-type styles shared by every chart family.
//!
//! A `None` that only means "not set at this tier" is a total field here: the
//! patch twin carries unset. A `stroke: StrokeStyle | None` whose `None` is the absent
//! state `no stroke` is `Option<StrokeStyle>` with `absent`. A `format` field is
//! a [`FormatSpec`]; the CSS border shorthand waits for struct alternates in `accept`. Jinja syntax of `template` and `where` is the
//! template pass's check (spec § 8), not a newtype's.

use crate::facet::{Color, FontFamily, FontFeature, FontWeightValue, LabelWhere};
use crate::primitives::{
    BorderStyle, Curve, FontColorStrokeStyle, LineCap, NumberTimeFormatSpec, StrokeDasharray, StrokeStyle,
};
use crate::rule::Auto;
use crate::string_enum;
use crate::style::font::{FontSlant, FontStyle, LetterCase, SymbolShape, TextDecoration};
use crate::unit::{Fraction, Px};
use model_core::{
    Cx, Engine, FromNode, Leaf, Merge, Node, Patch, ReadScalar, Scalar, Spell, TypeExpr,
};
use model_derive::Model;

string_enum!(
    /// A color keyword that paints each label in its series' color.
    Series { Series = "series" }
);
string_enum!(
    /// Which marks of a series a value label names.
    LabelAnchor { First = "first", Last = "last", Min = "min", Max = "max", Turns = "turns" }
);
string_enum!(
    /// Where a bar's value label sits against its bar.
    BarLabelPosition {
        Above = "above",
        Top = "top",
        Middle = "middle",
        MiddleAligned = "middle_aligned",
        Bottom = "bottom",
    }
);
string_enum!(
    /// Where a point or line label sits against its point.
    PointLabelPosition {
        Top = "top",
        Bottom = "bottom",
        Left = "left",
        Right = "right",
        Middle = "middle",
    }
);

/// `labels.visible`: off, every mark, or the listed anchors. `last` alone
/// reads as `[last]`; the list is non-empty and repeats no anchor.
#[derive(Debug, Clone, PartialEq)]
pub enum LabelVisible {
    Off,
    All,
    Anchors(Vec<LabelAnchor>),
}

impl LabelVisible {
    /// The anchors the value names; empty when it names none.
    pub fn anchors(&self) -> &[LabelAnchor] {
        match self {
            Self::Anchors(a) => a,
            _ => &[],
        }
    }

    fn from_anchors(anchors: Vec<LabelAnchor>) -> Result<Self, String> {
        if anchors.is_empty() {
            return Err("List should have at least 1 item after validation, not 0".into());
        }
        let mut seen: Vec<LabelAnchor> = Vec::new();
        for a in &anchors {
            if seen.contains(a) {
                let names: Vec<String> = anchors
                    .iter()
                    .map(|a| format!("'{}'", a.as_str()))
                    .collect();
                return Err(format!(
                    "Value error, labels.visible repeats an anchor: [{}]",
                    names.join(", ")
                ));
            }
            seen.push(*a);
        }
        Ok(Self::Anchors(anchors))
    }
}

impl ReadScalar for LabelVisible {
    fn read(node: &Node, cx: &mut Cx) -> Option<Self> {
        if let Ok(Some(b)) = cx.attempt(|cx| bool::read(node, cx)) {
            return Some(if b { Self::All } else { Self::Off });
        }
        if let Ok(Some(s)) = cx.attempt(|cx| String::read(node, cx)) {
            if s == "last" {
                return Some(Self::Anchors(vec![LabelAnchor::Last]));
            }
            cx.invalid(
                node.span,
                "Input should be a boolean, 'last' or a list of anchors",
            );
            return None;
        }
        let list = <Vec<LabelAnchor> as FromNode>::whole(node, cx)?;
        match Self::from_anchors(list) {
            Ok(v) => Some(v),
            Err(e) => {
                cx.invalid(node.span, e);
                None
            }
        }
    }
}

impl Spell for LabelVisible {
    fn spell(&self) -> serde_json::Value {
        match self {
            Self::Off => false.into(),
            Self::All => true.into(),
            Self::Anchors(a) if a.as_slice() == [LabelAnchor::Last] => "last".into(),
            Self::Anchors(a) => a.spell(),
        }
    }
}

impl FromNode for LabelVisible {
    fn patch(node: &Node, cx: &mut Cx) -> Self::Patch {
        Self::read(node, cx)
    }
    fn whole(node: &Node, cx: &mut Cx) -> Option<Self::Whole> {
        Self::read(node, cx)
    }
}

impl Leaf for LabelVisible {
    type Whole = LabelVisible;
    type Patch = Option<LabelVisible>;
    const MERGE: Merge = Merge::Override;
    const EXPR: TypeExpr = TypeExpr::Keyed(
        &model_core::Keywords::at_least_items(1),
        &TypeExpr::Either(
            &TypeExpr::OneOf(&["last"]),
            &TypeExpr::Either(
                &TypeExpr::Scalar(Scalar::Bool),
                &TypeExpr::List(&TypeExpr::OneOf(LabelAnchor::VALUES)),
            ),
        ),
    );
}
model_core::build_leaf!(LabelVisible);

/// Whether a `labels.visible` value labels marks: `auto` and `false` draw none.
pub fn labels_drawn(visible: &Engine<LabelVisible, Auto>) -> bool {
    !matches!(visible, Engine::Rule(_) | Engine::Value(LabelVisible::Off))
}

/// Text mark font and alignment.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct TextMarkStyle {
    /// Text mark font style overrides.
    #[model(inherit_slot = "Style.charts.font")]
    pub font: FontStyle,
    /// Horizontal text alignment for text marks.
    #[model(fill = "center")]
    pub align: String,
}

/// The part of [`BorderStyle`] a conditional rule may set.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct BorderStyleConditional {
    /// Border width in pixels.
    #[model(absent = "the bar's own border width")]
    pub width: Option<f64>,
    /// Border color as a CSS color string.
    #[model(absent = "the bar's own border color")]
    pub color: Option<Color>,
}

/// The part of [`FontStyle`] a conditional rule may set.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(shorthand = "extends")]
pub struct FontStyleConditional {
    /// Name of a `style.fonts` entry this slot starts from; the fields set beside it override that entry.
    #[model(absent = "no named font")]
    pub extends: Option<String>,
    /// Text color as a CSS color string.
    #[model(absent = "the text's own color")]
    pub color: Option<Color>,
    /// How heavy the type is drawn (e.g., 'bold', 400, 700).
    #[model(absent = "the text's own weight")]
    pub weight: Option<FontWeightValue>,
}

/// The part of [`BarMarkStyle`] a conditional rule may set.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct BarMarkStyleConditional {
    /// Bar fill color when the chart has no `color:` channel; over `single_series_palette` and the palette.
    #[model(absent = "the bar's own color")]
    pub color: Option<Color>,
    /// Bar border style (color/width also serve as the bar stroke).
    #[model(absent = "the bar's own border")]
    pub border: Option<BorderStyleConditional>,
    /// Bar fill opacity (0 to 1).
    #[model(absent = "the bar's own opacity")]
    pub opacity: Option<f64>,
}

/// The part of [`PointMarkStyle`] a conditional rule may set.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct PointMarkStyleConditional {
    /// Point size in square pixels; 0 disables points on line charts.
    #[model(absent = "the point's own size")]
    pub size: Option<f64>,
    /// Point color. On a single-series scatter or point map it recolors the dots, over `single_series_palette` and the palette.
    #[model(absent = "the point's own color")]
    pub color: Option<Color>,
    /// Point shape (e.g. 'circle', 'square').
    #[model(absent = "the point's own shape")]
    pub shape: Option<SymbolShape>,
    /// Point opacity, 0 to 1.
    #[model(absent = "the point's own opacity")]
    pub opacity: Option<f64>,
    /// Whether points are filled.
    #[model(absent = "the point's own filled state")]
    pub filled: Option<bool>,
    /// Point interior fill color; only applied when filled=false.
    #[model(absent = "the point's own fill")]
    pub fill: Option<Color>,
    /// Stroke width in pixels for hollow point rings.
    #[model(absent = "the point's own stroke width")]
    pub stroke_width: Option<f64>,
}

/// The part of [`StrokeStyle`] a conditional rule may set.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct StrokeStyleConditional {
    /// Stroke color as a CSS color string.
    #[model(absent = "the stroke's own color")]
    pub color: Option<Color>,
    /// Stroke width in pixels.
    #[model(absent = "the stroke's own width")]
    pub width: Option<Px>,
    /// Lengths of the dashes and the blanks between them (e.g. '4 2').
    #[model(absent = "solid line")]
    pub dasharray: Option<StrokeDasharray>,
}

/// The part of [`LineMarkStyle`] a conditional rule may set.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct LineMarkStyleConditional {
    /// Line stroke style.
    #[model(absent = "the line's own stroke")]
    pub stroke: Option<StrokeStyleConditional>,
}

/// The part of [`AreaMarkStyle`] a conditional rule may set.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct AreaMarkStyleConditional {
    /// Area fill color when the chart has no `color:` channel; over `single_series_palette` and the palette.
    #[model(absent = "the area's own color")]
    pub color: Option<Color>,
    /// Area fill opacity (0 to 1).
    #[model(absent = "the area's own opacity")]
    pub opacity: Option<Fraction>,
}

/// The part of [`AreaLineStyle`](crate::style::area::AreaLineStyle) a conditional rule may set.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct AreaLineStyleConditional {
    /// Area top-edge line stroke style.
    #[model(absent = "the edge's own stroke")]
    pub stroke: Option<StrokeStyleConditional>,
}

/// The part of [`TextMarkStyle`] a conditional rule may set.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct TextMarkStyleConditional {
    /// Text mark font style overrides.
    #[model(absent = "the text's own font")]
    pub font: Option<FontStyleConditional>,
}

/// The part of [`SliceMarkStyle`] a conditional rule may set.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct SliceMarkStyleConditional {
    /// Slice fill color.
    #[model(absent = "the slice's own color")]
    pub color: Option<Color>,
    /// Arc slice opacity (0 to 1).
    #[model(absent = "the slice's own opacity")]
    pub opacity: Option<f64>,
    /// Arc slice stroke style.
    #[model(absent = "the slice's own stroke")]
    pub stroke: Option<StrokeStyleConditional>,
}

/// The part of [`RectMarkStyle`] a conditional rule may set.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct RectMarkStyleConditional {
    /// Rect fill color.
    #[model(absent = "the rect's own color")]
    pub color: Option<Color>,
    /// Mark opacity (0 to 1).
    #[model(absent = "the rect's own opacity")]
    pub opacity: Option<Fraction>,
    /// Mark stroke style.
    #[model(absent = "no stroke")]
    pub stroke: Option<StrokeStyleConditional>,
}

/// The part of [`GeoshapeMarkStyle`] a conditional rule may set.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct GeoshapeMarkStyleConditional {
    /// Geoshape fill color.
    #[model(absent = "the region's own fill")]
    pub fill: Option<Color>,
    /// Geoshape boundary stroke style.
    #[model(absent = "no stroke")]
    pub stroke: Option<StrokeStyleConditional>,
}

/// Series-label typography with a compact width-tier size.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(shorthand = "extends")]
pub struct SeriesLabelFontStyle {
    #[flatten]
    pub font: FontStyle,
    /// Series-label font size in pixels on tiny and narrow cards.
    #[model(local)]
    pub compact_size: f64,
    /// Series-label font weight on tiny and narrow cards.
    #[model(local)]
    pub compact_weight: FontWeightValue,
}

/// Theme slot for one text element of the donut center total.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct TotalSlotStyle {
    /// Donut center total element font style overrides.
    #[model(inherit_slot = "Style.charts.font")]
    pub font: FontStyle,
}

/// Theme slot for the donut center value (the number): paint plus its format.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct TotalValueSlotStyle {
    #[flatten]
    pub slot: TotalSlotStyle,
    /// How the donut center value is written: a D3 spec or a preset name.
    #[model(absent = "a donut-shape default")]
    pub format: Option<NumberTimeFormatSpec>,
}

/// Donut center total paint: value (the number) and label (the caption).
#[derive(Debug, Clone, PartialEq, Model)]
pub struct TotalStyle {
    /// Style for the donut center value (the number), including its format.
    pub value: TotalValueSlotStyle,
    /// Style for the donut center label (the caption).
    pub label: TotalSlotStyle,
}

/// Default Jinja templates for per-slice pie/donut labels.
///
/// Applied when the chart omits `labels:` on a pie or donut with `theta:`; the
/// resolver picks `with_color` or `no_color` by whether the chart has a color
/// channel. `{value_line}` stands for the slice value in the tooltip's format.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct LabelsDefaultTemplate {
    /// Default per-slice label template when the chart has a color binding.
    pub with_color: String,
    /// Default per-slice label template when the chart has no color binding.
    pub no_color: String,
}

/// The pie slice label font. `color` also takes `auto`.
///
/// A copy of `FontStyle` with one retyped field: a flatten cannot override.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(shorthand = "extends")]
#[model(constraint(range(size, gt = 0)))]
pub struct SliceLabelFontStyle {
    /// Name of a `style.fonts` entry this slot starts from.
    #[model(absent = "no named font")]
    pub extends: Option<String>,
    /// Font family or CSS stack.
    pub family: FontFamily,
    /// OpenType features to turn on, as four-letter tags (tnum, onum).
    pub features: Vec<FontFeature>,
    /// Text color. 'auto' paints each label in the dark ink of its wedge's color.
    pub color: Engine<Color, Auto>,
    /// Font size in pixels.
    pub size: f64,
    /// How heavy the type is drawn (e.g., 'bold', 400, 700).
    pub weight: FontWeightValue,
    /// Upright or slanted type (normal or italic).
    pub style: FontSlant,
    /// Line drawn on the text (underline, line-through, or none).
    pub decoration: TextDecoration,
    /// Letter-case transform applied at render time.
    pub case: LetterCase,
    /// Line height as a unitless multiple of font size.
    pub line_height: f64,
}

/// Pie labels: typography and positioning offsets for per-slice text.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct SliceLabelsStyle {
    /// Radial offset of slice labels from the arc in pixels.
    pub offset: f64,
    /// Line height for slice labels in pixels, per rendered line.
    pub line_height: f64,
    /// Slice label font style overrides; `color` only applies to single-series pies.
    #[model(inherit_slot = "Style.charts.font")]
    pub font: SliceLabelFontStyle,
    /// Default Jinja templates for per-slice labels when template is not authored.
    pub default_template: LabelsDefaultTemplate,
    /// Jinja2 label template. Overrides default_template when authored.
    #[model(absent = "the default template")]
    pub template: Option<String>,
    /// Jinja2 boolean filter; labels only render on rows where this is truthy.
    #[model(absent = "every row labeled")]
    pub r#where: Option<LabelWhere>,
}

/// The colors of the regions a point map draws behind its points; the regions are the chart's `geo_source`.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct BasemapStyle {
    /// Region fill.
    #[model(inherit = "Style.charts.marks.geoshape.fill")]
    pub fill: Color,
    /// Region outline.
    #[model(absent = "no outline")]
    pub stroke: Option<Color>,
}

/// The value label font. `color` also takes `series`.
///
/// A copy of `FontStyle` with one retyped field: a flatten cannot override.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(shorthand = "extends")]
#[model(constraint(range(size, gt = 0)))]
pub struct ValueLabelFontStyle {
    /// Name of a `style.fonts` entry this slot starts from.
    #[model(absent = "no named font")]
    pub extends: Option<String>,
    /// Font family or CSS stack.
    #[model(omit = "the font cascade's value")]
    pub family: Option<FontFamily>,
    /// OpenType features to turn on, as four-letter tags (tnum, onum).
    #[model(omit = "the font cascade's value")]
    pub features: Option<Vec<FontFeature>>,
    /// Text color as a CSS color string; `series` takes each label's series color.
    #[model(fill = "chrome[7]")]
    pub color: Engine<Color, Series>,
    /// Font size in pixels.
    #[model(omit = "the font cascade's value")]
    pub size: Option<f64>,
    /// How heavy the type is drawn (e.g., 'bold', 400, 700).
    #[model(omit = "the font cascade's value")]
    pub weight: Option<FontWeightValue>,
    /// Upright or slanted type (normal or italic).
    #[model(omit = "the font cascade's value")]
    pub style: Option<FontSlant>,
    /// Line drawn on the text (underline, line-through, or none).
    #[model(omit = "the font cascade's value")]
    pub decoration: Option<TextDecoration>,
    /// Letter-case transform applied at render time.
    #[model(omit = "the font cascade's value")]
    pub case: Option<LetterCase>,
    /// Line height as a unitless multiple of font size.
    #[model(omit = "the font cascade's value")]
    pub line_height: Option<f64>,
}

/// The value-label fields every mark shares, before its font.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct MarkLabelsBase {
    /// Show numeric value labels on every mark or on listed anchors: `first`,
    /// `last`, `min`, `max`, per series; a tie labels every tied mark.
    #[model(fill = false)]
    pub visible: Engine<LabelVisible, Auto>,
    /// Column whose text labels each mark; `''` where unlabeled, never NULL.
    #[model(absent = "the chart's y-field")]
    pub field: Option<String>,
    /// Value label format: a name or d3 spec.
    #[model(absent = "the measure axis format")]
    pub format: Option<NumberTimeFormatSpec>,
    /// Horizontal pixel offset for value labels; 'auto' uses the position default.
    #[model(fill = "auto")]
    pub dx: Engine<i32, Auto>,
    /// Vertical pixel offset for value labels; 'auto' uses the position default.
    #[model(fill = "auto")]
    pub dy: Engine<i32, Auto>,
}

/// Shared value-label config for bar/line/point marks.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct MarkLabelsStyle {
    #[flatten]
    pub base: MarkLabelsBase,
    /// Value label font style (color, size, family, etc.). Absent: the labels take
    /// the chart's font (`style.charts.font`) when the chart is resolved.
    #[model(absent = "the labels take the chart's font (style.charts.font)")]
    pub font: Option<FontStyle>,
}

/// Stack total label style for bar marks.
///
/// Draws one label past the topmost segment of each stack, showing its sum.
/// Only takes effect on stacked bar charts.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct BarTotalLabelStyle {
    /// Show stack total labels above each bar stack; 'auto' hides them.
    #[model(fill = "auto")]
    pub visible: Engine<bool, Auto>,
    /// Number format string for stack total labels.
    #[model(absent = "the measure axis format")]
    pub format: Option<NumberTimeFormatSpec>,
    /// Horizontal pixel offset for stack total labels; 'auto' uses the default.
    #[model(fill = "auto")]
    pub dx: Engine<i32, Auto>,
    /// Vertical pixel offset for stack total labels; 'auto' uses the default.
    #[model(fill = "auto")]
    pub dy: Engine<i32, Auto>,
    /// Stack total label font style overrides; cascade fills missing fields from charts.font.
    #[model(inherit_slot = "Style.charts.font")]
    pub font: FontStyle,
}

/// Bar mark value-label config: shared labels plus bar positions.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct BarLabelsStyle {
    #[flatten]
    pub labels: MarkLabelsStyle,
    /// Label position: `above` (past the bar's end), `top` (inside the end),
    /// `middle`, `middle_aligned` (all at one height), `bottom` (inside the start).
    #[model(fill = "top")]
    pub position: BarLabelPosition,
    /// Label each segment of a stacked bar; 'auto' labels them.
    #[model(fill = "auto")]
    pub stacked: Engine<bool, Auto>,
    /// The anchors per series whose labels `visible: auto` keeps, past each bar's end,
    /// when the labels do not fit their columns; a label that collides drops, the last
    /// anchor listed first. With it set, `auto` labels every bar.
    #[model(absent = "auto labels no bar")]
    pub preferred: Option<Vec<LabelAnchor>>,
    /// Jinja2 label template, like a pie's. Its names are the row's columns and `value`,
    /// the bar's measure; on bars joined by ribbons `percent_of_first` is the value as a
    /// share of the first stage's and `percent_of_previous` as a share of the stage before's
    /// (the first stage's own). `value` and the percents replace a same-named column.
    #[model(absent = "the value, formatted")]
    pub template: Option<String>,
}

static EVERY_LABEL: Engine<LabelVisible, Auto> = Engine::Value(LabelVisible::All);

impl BarLabelsStyle {
    /// The labels drawn: `auto` draws every one where `preferred` names those to keep, else none.
    pub fn visible(&self) -> &Engine<LabelVisible, Auto> {
        match (&self.labels.base.visible, &self.preferred) {
            (Engine::Rule(_), Some(_)) => &EVERY_LABEL,
            (visible, _) => visible,
        }
    }

    /// The anchors kept where the labels crowd: `preferred`, read under `auto` alone.
    pub fn preferred(&self) -> Option<&[LabelAnchor]> {
        match self.labels.base.visible {
            Engine::Rule(_) => self.preferred.as_deref(),
            Engine::Value(_) => None,
        }
    }
}

/// Point and line mark value-label config.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct PointLabelsStyle {
    #[flatten]
    pub base: MarkLabelsBase,
    /// Value label font style (color, size, family, etc.). Absent: the labels take
    /// the chart's font (`style.charts.font`) when the chart is resolved.
    #[model(absent = "the labels take the chart's font (style.charts.font)")]
    pub font: Option<Patch<ValueLabelFontStyle>>,
    /// Label position relative to the point; 'auto' leaves the spot to the renderer.
    #[model(fill = "auto")]
    pub position: Engine<PointLabelPosition, Auto>,
}

/// Labels on a funnel's ribbons: the change from the stage above to the stage below.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct RibbonLabelsStyle {
    /// Label each ribbon. Funnel only; any other chart refuses it.
    #[model(fill = false)]
    pub visible: bool,
    /// Jinja2 label template, like a pie's. Its names are the columns of the row the
    /// ribbon flows into, `change`, that stage's value less the one above's (negative for a
    /// loss), `change_of_previous`, that change over the one above's value (a fraction),
    /// and `change_of_first_points`, the later stage's share of the first stage less the
    /// earlier's, in whole points. `change` and the others replace a same-named column; a
    /// bar's `value`, `percent_of_previous` and `percent_of_first` name a stage, not a
    /// change: loading migrates a ribbon template's old names, and one that still names
    /// them is refused. The label uses the bar value
    /// labels' font.
    #[model(absent = "no label text")]
    pub template: Option<String>,
}

/// Ribbons joining each bar, or stacked segment, to the next category's.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct BarRibbonsStyle {
    /// Join each bar or segment to its series in the next category.
    #[model(fill = false)]
    pub visible: bool,
    /// Labels on the ribbons. Funnel only.
    pub labels: RibbonLabelsStyle,
}

/// Bar mark geometry and stroke. Chart-level bar fields live on the bar chart style.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct BarMarkStyle {
    /// Bar fill color when the chart has no `color:` channel; over `single_series_palette` and the palette. 'auto' takes the palette color.
    #[model(fill = "auto")]
    pub color: Engine<Color, Auto>,

    /// Bar border style (color/width also serve as the bar stroke).
    pub border: BorderStyle,
    /// Padding around bar marks in pixels.
    #[model(fill = 0.0)]
    pub padding: f64,
    /// Bar width in pixels; overrides all other sizing.
    #[model(absent = "sized by the band or gap ladder")]
    pub size: Option<f64>,
    /// Bar width as a fraction of the band step (0 to 1).
    #[model(fill = 0.8)]
    pub band_width: f64,
    /// Target pixel gap between adjacent bars on a continuous scale. On a category axis, patterned bars whose gap would be narrower touch instead.
    #[model(fill = 3.0)]
    pub gap: f64,
    /// Narrowest a computed bar width may shrink to on a continuous scale.
    #[model(fill = 4.0)]
    pub min_size: f64,
    /// Thickest a bar may be, in pixels.
    #[model(absent = "uncapped")]
    pub max_size: Option<f64>,
    /// Bar fill opacity (0 to 1); 'auto' uses VL default.
    #[model(fill = "auto")]
    pub opacity: Engine<f64, Auto>,
    /// Value label style for bar marks. `font.color` also takes `series`.
    #[model(
        fill_at(to = "visible", value = "auto"),
        color_keywords_at(to = "font.color", with = "crate::palette::is_series_keyword")
    )]
    pub labels: BarLabelsStyle,
    /// Stack total label style. Only takes effect on stacked bar charts.
    #[model(cascade)]
    pub total_label: BarTotalLabelStyle,
    /// Ribbons joining each bar, or stacked segment, to the next.
    pub ribbons: BarRibbonsStyle,
}

/// Line mark stroke, interpolation, and halo. The point mark is `PointMarkStyle`.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(constraint(range(disconnected_width, gt = 0, le = 1), range(halo_pad, ge = 0)))]
pub struct LineMarkStyle {
    /// Line stroke style.
    #[model(
        fill_at(to = "color", value = "auto"),
        fill_at(to = "width", value = "auto")
    )]
    pub stroke: StrokeStyle,
    /// Line interpolation curve, one of a fixed set.
    #[model(fill = "linear")]
    pub curve: Curve,
    /// Whether the line joins every point: on a date or numeric x-axis it breaks
    /// across a large gap unless true. For curve='step' on a categorical x-axis,
    /// whether adjacent band plateaus are joined by vertical jumps or left as
    /// disconnected segments.
    #[model(fill = "auto")]
    pub connect: Engine<bool, Auto>,
    /// Stroke line cap for the sub-paths of a disconnected band-step.
    #[model(fill = "butt")]
    pub disconnected_cap: LineCap,
    /// Share of the band width a disconnected band-step plateau spans.
    #[model(fill = 0.9)]
    pub disconnected_width: f64,
    /// Pixels the halo adds to the stroke's width, half on each side; 0 draws no halo.
    #[model(fill = 3.0)]
    pub halo_pad: f64,
    /// Value label style for line marks.
    pub labels: PointLabelsStyle,
}

/// Stacked and streamgraph area recipe: solid fill plus perimeter stroke.
///
/// A model of its own, not a recursive `AreaMarkStyle`.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(constraint(range(halo_pad, ge = 0)))]
pub struct AreaStackedMarkStyle {
    /// Area fill opacity (0 to 1) for the stacked recipe.
    #[model(fill = 1.0)]
    pub opacity: f64,
    /// Perimeter stroke style for the stacked recipe.
    pub stroke: StrokeStyle,
    /// Pixels the halo adds to the stroke's width, half on each side; 0 draws no halo.
    #[model(fill = 0.0)]
    pub halo_pad: f64,
}

/// Stack total label style for area marks.
///
/// Prints the sum of every series at an x. Only a `zero` stack takes one.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct AreaTotalLabelStyle {
    /// Where stack totals print: `true` at every x, a list of anchors (`first`, `last`,
    /// `min`, `max`) at those, `false` or 'auto' nowhere. Of totals tied for the highest or
    /// lowest, the earliest prints, and a later one only far enough after it.
    #[model(fill = "auto")]
    pub visible: Engine<LabelVisible, Auto>,
    /// Number format string for stack total labels.
    #[model(absent = "the measure axis format")]
    pub format: Option<NumberTimeFormatSpec>,
    /// Horizontal pixel offset for stack total labels; 'auto' uses the default.
    #[model(fill = "auto")]
    pub dx: Engine<i32, Auto>,
    /// Vertical pixel offset for stack total labels; 'auto' uses the default.
    #[model(fill = "auto")]
    pub dy: Engine<i32, Auto>,
    /// Stack total label font style overrides; cascade fills missing fields from charts.font.
    #[model(inherit_slot = "Style.charts.font")]
    pub font: FontStyle,
}

/// Area mark fill opacity and shape. The edge line is `LineMarkStyle`.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct AreaMarkStyle {
    /// Area fill color when the chart has no `color:` channel; over `single_series_palette` and the palette. 'auto' takes the palette color.
    #[model(fill = "auto")]
    pub color: Engine<Color, Auto>,

    /// Area fill opacity (0 to 1).
    #[model(fill = 0.16)]
    pub opacity: Fraction,
    /// Area interpolation curve, applied to both the fill and its edge line.
    #[model(fill = "auto")]
    pub curve: Engine<Curve, Auto>,
    /// Whether to paint an opaque fill backdrop behind the area.
    #[model(fill = true)]
    pub backdrop: bool,
    /// Recipe override applied when the chart is stacked or has a single series.
    pub stacked: AreaStackedMarkStyle,
    /// Stack total label style. Only a `zero` stack takes one.
    #[model(cascade)]
    pub total_label: AreaTotalLabelStyle,
}

/// Point mark style (data-point markers on scatter, point, line and area charts).
#[derive(Debug, Clone, PartialEq, Model)]
pub struct PointMarkStyle {
    /// Point size in square pixels; 0 disables points on line charts.
    pub size: Engine<f64, Auto>,
    /// Point color. On a single-series scatter or point map it recolors the dots, over `single_series_palette` and the palette; 'auto' inherits the series color.
    #[model(fill = "auto")]
    pub color: Engine<Color, Auto>,
    /// Point shape (e.g. 'circle', 'square'); 'auto' uses VL default.
    #[model(fill = "auto")]
    pub shape: Engine<SymbolShape, Auto>,
    /// Point opacity, 0 to 1.
    #[model(fill = 1.0)]
    pub opacity: f64,
    /// Whether points are filled.
    #[model(fill = true)]
    pub filled: bool,
    /// Point interior fill color; only applied when filled=false.
    #[model(fill = "theme.background")]
    pub fill: Color,
    /// Stroke width in pixels for hollow point rings; 'auto' uses VL default.
    pub stroke_width: Engine<f64, Auto>,
    /// Value label style for point marks.
    pub labels: PointLabelsStyle,
}

/// The part of [`RingedPointMarkStyle`] a conditional rule may set.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct RingedPointMarkStyleConditional {
    #[flatten]
    pub point: PointMarkStyleConditional,
}

/// Point mark style of a family that draws a canvas ring around each point.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(constraint(range(halo, ge = 0)))]
pub struct RingedPointMarkStyle {
    #[flatten]
    pub point: PointMarkStyle,
    /// Width of the canvas-color ring that keeps overlapping solid points apart; a translucent or hollow point draws none.
    #[model(absent = "no ring", local)]
    pub halo: Option<f64>,
}

/// Pie/donut slice mark: paint and layout only.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct SliceMarkStyle {
    /// Slice fill color when the chart has no `color:` channel; over `single_series_palette` and the palette. 'auto' takes the palette color.
    #[model(fill = "auto")]
    pub color: Engine<Color, Auto>,

    /// Arc slice opacity (0 to 1); 'auto' uses the board opacity.
    #[model(fill = "auto")]
    pub opacity: Engine<f64, Auto>,
    /// Angular gap between slices in radians.
    #[model(fill = 0.0)]
    pub gap: f64,
    /// Corner radius of arc slices in pixels.
    #[model(fill = 3.0)]
    pub corner_radius: f64,
    /// Arc slice stroke style.
    pub stroke: StrokeStyle,
    /// Per-slice label style.
    #[model(cascade)]
    pub labels: SliceLabelsStyle,
}

/// Rule (reference line) mark opacity and stroke.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct RuleMarkStyle {
    /// Mark opacity (0 to 1); 'auto' uses the board opacity.
    #[model(fill = "auto")]
    pub opacity: Engine<Fraction, Auto>,
    /// Mark stroke style.
    pub stroke: FontColorStrokeStyle,
}

/// Rect mark opacity, stroke and value labels.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct RectMarkStyle {
    /// Rect fill color when the chart has no `color:` channel; over `single_series_palette` and the palette. 'auto' takes the palette color.
    #[model(fill = "auto")]
    pub color: Engine<Color, Auto>,

    /// Mark opacity (0 to 1); 'auto' uses the board opacity.
    #[model(fill = "auto")]
    pub opacity: Engine<Fraction, Auto>,
    /// Mark stroke style.
    #[model(
        absent = "no stroke",
        fill_at(to = "color", value = "auto"),
        fill_at(to = "width", value = "auto")
    )]
    pub stroke: Option<StrokeStyle>,
    /// Value label style for rect marks (heatmap cells).
    #[model(default_empty)]
    pub labels: MarkLabelsStyle,
}

/// Circle mark opacity and stroke.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct CircleMarkStyle {
    /// Mark opacity (0 to 1); 'auto' uses the board opacity.
    #[model(fill = 1.0)]
    pub opacity: Engine<Fraction, Auto>,
    /// Mark stroke style.
    #[model(
        local,
        absent = "no stroke",
        fill_at(to = "color", value = "auto"),
        fill_at(to = "width", value = "auto")
    )]
    pub stroke: Option<StrokeStyle>,
}

/// Geoshape (choropleth) mark fill and boundary stroke.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct GeoshapeMarkStyle {
    /// Neutral geoshape fill color.
    pub fill: Color,
    /// Geoshape boundary stroke style.
    #[model(absent = "no stroke")]
    pub stroke: Option<StrokeStyle>,
}

/// Global mark defaults: one style per Vega-Lite mark type (`text` is the renamed `label`).
#[derive(Debug, Clone, PartialEq, Model)]
pub struct GlobalMarksStyle {
    /// Global bar mark defaults. Value labels with no font of their own paint in the text mark's:
    /// family, color, size and weight are what Vega-Lite's text config reads there; style,
    /// decoration, case and line height are read by no bar-label consumer today and follow the
    /// same font for consistency. `BarMarkStyle` is also the family mounts', which take this one.
    #[model(link_at(to = "labels.font", from = "Style.charts.marks.text.font"))]
    pub bar: BarMarkStyle,
    /// Global line mark defaults.
    pub line: LineMarkStyle,
    /// Global area mark defaults.
    pub area: AreaMarkStyle,
    /// Global point mark defaults.
    pub point: PointMarkStyle,
    /// Global slice (arc/pie) mark defaults.
    pub slice: SliceMarkStyle,
    /// Global text mark defaults.
    pub text: TextMarkStyle,
    /// Global rule mark defaults.
    pub rule: RuleMarkStyle,
    /// Global rect mark defaults.
    pub rect: RectMarkStyle,
    /// Global circle mark defaults.
    pub circle: CircleMarkStyle,
    /// Global geoshape mark defaults.
    pub geoshape: GeoshapeMarkStyle,
}

/// Subtitle font style for chart subtitles (table, spark_bar).
#[derive(Debug, Clone, PartialEq, Model)]
pub struct SubtitleStyle {
    /// Subtitle font style; theme populates font.size directly.
    #[model(absent = "the enclosing text font applies")]
    pub font: Option<Patch<FontStyle>>,
}
