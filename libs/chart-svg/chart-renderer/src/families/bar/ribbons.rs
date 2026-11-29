//! Ribbons: the quadrilateral joining each bar, or stacked segment, to the same series in the next category.

use ::bind::label_template::{owned_by, RowScope, Template};
use ::bind::rows::{row_num, row_str};
use measure::FontBook;
use scene::{Attrs, Node, Role};
use serde::Deserialize;
use serde_json::{Map, Value};

use super::labels::LabelFont;
use ::layout::plot::ribbons::{label_node, LabelFace, Rect, RibbonBar, RibbonDraft as Quads};


/// `style.marks.bar.ribbons`, resolved.
#[derive(Deserialize, Default)]
pub(crate) struct Ribbons {
    visible: bool,
    #[serde(default)]
    labels: RibbonLabelStyle,
}

/// `style.marks.bar.ribbons.labels`, resolved.
#[derive(Deserialize, Default)]
struct RibbonLabelStyle {
    #[serde(default)]
    visible: bool,
    #[serde(default)]
    template: Option<String>,
}

impl Ribbons {
    /// Whether the ribbons carry labels, which `RibbonDraft::new` needs a `RibbonLabelCtx` for.
    pub(super) fn labeled(&self) -> bool {
        self.visible && self.labels.visible
    }
}

/// What a ribbon's label reads: the chart's rows and fields, and the bar value labels' font.
pub(super) struct RibbonLabelCtx<'a> {
    pub(super) rows: &'a [Map<String, Value>],
    pub(super) cat_field: &'a str,
    pub(super) val_field: &'a str,
    pub(super) color_field: Option<&'a str>,
    pub(super) font: LabelFont,
    pub(super) fonts: &'a FontBook,
}

struct LabelPlan<'a> {
    template: Template,
    ctx: RibbonLabelCtx<'a>,
}

impl Ribbons {
    pub(crate) fn visible(&self) -> bool {
        self.visible
    }
}

/// The bars a panel draws, kept while it draws them so the ribbons between them can be painted under.
pub(super) struct RibbonDraft<'a> {
    visible: bool,
    quads: Quads,
    labels: Option<LabelPlan<'a>>,
}

impl<'a> RibbonDraft<'a> {
    /// `grouped` is an unstacked multi-series bar, which has no one bar to join a ribbon to;
    /// `by_category` a bar whose color is 1:1 with its category. Labels are drawn between horizontal
    /// bars: `labels` is that bar's context, `None` elsewhere.
    pub(super) fn new(ribbons: &Ribbons, grouped: bool, by_category: bool, labels: Option<RibbonLabelCtx<'a>>) -> Result<Self, String> {
        if ribbons.visible && grouped {
            return Err(diagnostic::refuse!("bar: ribbons on grouped bars are not supported; stack the series or draw one"));
        }
        let labels = match (ribbons.labeled(), labels) {
            (false, _) => None,
            (true, None) => return Err("bar: ribbon labels need horizontal bars".into()),
            (true, Some(ctx)) => {
                let source = ribbons.labels.template.as_deref().ok_or("bar: ribbons.labels.template absent (a visible ribbon label needs a template)")?;
                Some(LabelPlan { template: Template::parse(source).map_err(|e| owned_by("bar", e))?, ctx })
            }
        };
        Ok(Self { visible: ribbons.visible, quads: Quads::new(by_category), labels })
    }

    /// Notes the bar at `key`, `(category, series)`, in `color` (the series' base color, never a pattern).
    /// `aria` is the bar's `aria-label` and `legend_key` its series' legend key, `None` for one series.
    pub(super) fn record(&mut self, key: &(String, String), rect: Rect, aria: Option<&str>, legend_key: Option<String>, color: impl FnOnce() -> Result<String, String>) -> Result<(), String> {
        if self.visible {
            self.quads.record(key, rect, aria, legend_key, color()?, None);
        }
        Ok(())
    }

    /// Paints the ribbons into `plot` at `at`, under the bars drawn from there.
    /// Returns the labels' group, which the caller adds above the bars.
    pub(super) fn paint(self, plot: &mut Vec<Node>, at: usize, horizontal: bool, cats: &[String], canvas: &str) -> Result<Option<Node>, String> {
        if !self.visible {
            return Ok(None);
        }
        let mut labels = Vec::new();
        self.quads.paint(plot, at, horizontal, cats, canvas, |bars, flow, fill| {
            if let Some(plan) = &self.labels {
                labels.push(plan.node(bars, flow, fill, canvas)?);
            }
            Ok(())
        })?;
        let group = Attrs::new().set("class", "role-ribbon-label").set("data-dct-role", "ribbon-label");
        Ok((!labels.is_empty()).then(|| Node::group(Role::Chrome, group, labels)))
    }
}

impl LabelPlan<'_> {
    /// The label of the ribbon from `from`'s bar to `to`'s: what the stage lost, in the template's
    /// terms. `first` is the series' bar at the first stage, if it has one; `flow` is the two bars' boxes, the
    /// nearer one first.
    fn node(&self, (first, from, to): (Option<&RibbonBar>, &RibbonBar, &RibbonBar), flow: (Rect, Rect), fill: &str, canvas: &str) -> Result<Node, String> {
        let ctx = &self.ctx;
        let stage = |bar: &RibbonBar| -> Result<(&Map<String, Value>, f64), String> {
            let row = ctx
                .rows
                .iter()
                .find(|row| row_str(row, ctx.cat_field) == bar.cat && ctx.color_field.is_none_or(|color| row_str(row, color) == bar.series))
                .ok_or_else(|| format!("bar: no row for the ribbon's stage {:?}", bar.cat))?;
            let value = row_num(row, ctx.val_field).ok_or_else(|| format!("bar: the ribbon's stage {:?} has no value", bar.cat))?;
            Ok((row, value))
        };
        let ((_, before), (row, after)) = (stage(from)?, stage(to)?);
        let names = ::bind::value_labels::ribbon_names(before, after, first.and_then(|bar| stage(bar).ok()).map(|(_, start)| start));
        let lines = self
            .template
            .render(&RowScope { row, names: &names })
            .map_err(|e| owned_by("bar", e))?;
        let [text] = lines.as_slice() else {
            return Err(format!("bar: a ribbon label is one line; its template printed {}", lines.len()));
        };
        let width = ctx.fonts.measure(text, &ctx.font.family, ctx.font.size)?;
        let face = LabelFace { family: &ctx.font.family, size: ctx.font.size, weight: &ctx.font.weight, color: ctx.font.color.as_deref(), neutral: &ctx.font.ink, board_ink: ctx.font.board_ink.as_deref() };
        label_node(&face, text, width, (from, to), flow, fill, canvas)
    }
}
