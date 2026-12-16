//! An axis slot's priority list: which style layers speak for an axis, in what
//! order, picked by the channel type the data gave it, and the axis's own style they merge to. Read top down:
//!
//! ```text
//! chart.<type>, chart.<axis>, chart.axis, <column's declared format>,
//! family.<type>, family.<axis>, family.axis, board.<type>, board.<axis>, board.axis
//! ```
//!
//! `<type>` is `axis_quantitative` for a quantitative channel, `axis_band` for a
//! nominal one and absent for a temporal one; `<axis>` is `axis_x` or `axis_y`. Only
//! `board.axis` is total; it ends the list. Every rung is lifted to the axis's own shape (`axis_x` or `axis_y`) and
//! merged lowest first into [`Merged`], which every leaf reads; the board's overlays merge without their nulls. Only what
//! asks which rung authored a key reads the rungs one by one.

use board_model::primitives::{AffixRepeat, FormatConfig, Notation, SignPlacement, NumberTimeFormatSpec};
use board_model::rule::Auto;
use board_model::style::axis::{
    AxisDomain, AxisLabelStyle, AxisTitleStyle, AxisXStyle, AxisYStyle, BandAxisStyle, BaseAxisGridStyle, BaseAxisStyle, BaseAxisStylePatch, BaseScaleStyle, DomainBound, FillMode, LabelDates,
    QuantitativeAxisStyle, ScaleContinuousStyle, ScaleLogStyle, ScalePowStyle, ScaleSymlogStyle, ScaleType, TickValue, TicksRest, TimeUnit, XAxisPosition, XAxisType, XScaleStylePatch, YScaleStylePatch,
};
use diagnostic::{diag, Diagnostic};
use crate::bound::{TickCadence, ValueScale};
use crate::plot::zero::Setting;
use model_core::{DropNulls, Engine, Leaf, Patch, Slot, Spell, Tri};

use super::{Tier, Tiers};
use crate::column_kind::ChannelType;
use crate::formats::{self, AuthoredFormat};
use crate::walk::{absent, sparse, Ladder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxisName {
    X,
    Y,
}

/// A `format:` block as the board model holds it.
type Block = <FormatConfig as Leaf>::Whole;

/// How an axis shows its tick marks: authored, or an x axis's `auto`, which shows them only where the
/// y gridline cannot reach the labels on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TicksShown {
    Yes,
    No,
    Auto,
}

/// One layer of an axis's priority list.
pub enum AxisRung<'a> {
    Axis(&'a Patch<BaseAxisStyle>),
    X(&'a Patch<AxisXStyle>),
    Y(&'a Patch<AxisYStyle>),
    Quantitative(&'a Patch<QuantitativeAxisStyle>),
    Band(&'a Patch<BandAxisStyle>),
    /// `board.axis`, the total slot.
    Total(&'a BaseAxisStyle),
    /// The format the axis column's query declares.
    Column(std::borrow::Cow<'a, NumberTimeFormatSpec>),
}

/// A rung and how it reads `null`. The chart's and the family's patches state it: a `null`
/// clears every layer below. The board's `charts.axis_*` slots are overlays Python rebuilds
/// without their nulls, so a `null` there inherits.
pub(super) struct Layer<'a> {
    pub(super) rung: AxisRung<'a>,
    pub(super) overlay: bool,
    /// The chart's own tier: the rungs a restated key can be authored on.
    pub(super) own: bool,
}

/// The low and high ends of an authored date domain in days, an unset end `None`.
pub type DayEnds = (Option<f64>, Option<f64>);

impl<'a> Layer<'a> {
    fn patch(rung: AxisRung<'a>) -> Self {
        Self {
            rung,
            overlay: false,
            own: false,
        }
    }

    fn owned(self) -> Self {
        Self { own: true, ..self }
    }

    fn overlay(rung: AxisRung<'a>) -> Self {
        Self {
            rung,
            overlay: true,
            own: false,
        }
    }
}

impl<'a> AxisRung<'a> {
    /// The authored key of the slot: `style.<slot>.…`.
    fn slot(&self) -> &'static str {
        match self {
            AxisRung::Axis(_) | AxisRung::Total(_) => "axis",
            AxisRung::X(_) => "axis_x",
            AxisRung::Y(_) => "axis_y",
            AxisRung::Quantitative(_) => "axis_quantitative",
            AxisRung::Band(_) => "axis_band",
            AxisRung::Column(_) => "column",
        }
    }

    fn sets_ticks_step(&self) -> bool {
        match self {
            AxisRung::Axis(p) => !matches!(p.ticks.rest.step, Tri::Unset),
            AxisRung::X(p) => !matches!(p.ticks.rest.step, Tri::Unset),
            AxisRung::Y(p) => !matches!(p.ticks.rest.step, Tri::Unset),
            AxisRung::Quantitative(p) => !matches!(p.base.ticks.rest.step, Tri::Unset),
            AxisRung::Band(p) => !matches!(p.base.ticks.rest.step, Tri::Unset),
            AxisRung::Total(t) => t.ticks.rest.step.is_some(),
            AxisRung::Column(_) => false,
        }
    }

    /// The rung in `axis`'s own shape with its `band_position`, `None` for the total, which [`Merged`] seeds as its
    /// lowest layer. The band position reads `is not None`: an authored `null` falls through to the next band slot.
    fn lifted(&self, axis: AxisName) -> Option<(AxisPatch, Option<f64>)> {
        let base = match self {
            AxisRung::X(p) => return Some((AxisPatch::X((*p).clone()), None)),
            AxisRung::Y(p) => return Some((AxisPatch::Y((*p).clone()), None)),
            AxisRung::Total(_) => return None,
            AxisRung::Axis(p) => (*p).clone(),
            AxisRung::Quantitative(p) => p.base.clone(),
            AxisRung::Band(p) => p.base.clone(),
            AxisRung::Column(format) => {
                let mut base = Patch::<BaseAxisStyle>::default();
                base.labels.format = Tri::Value(format.clone().into_owned());
                base
            }
        };
        let band = match self {
            AxisRung::Band(p) => tri_value(p.band_position.as_ref()).copied(),
            _ => None,
        };
        Some((AxisPatch::lift(axis, base), band))
    }
}

/// An axis's style in its own shape: an x axis's or a y axis's patch.
pub(super) enum AxisPatch {
    X(Patch<AxisXStyle>),
    Y(Patch<AxisYStyle>),
}

impl AxisPatch {
    /// A shared rung in `axis`'s shape. An x axis's tick cadence reads its own `ticks.step` alone: a measure axis rejects
    /// one on `axis`.
    fn lift(axis: AxisName, base: Patch<BaseAxisStyle>) -> Self {
        let BaseAxisStylePatch { grid, line, ticks, labels, title, scale } = base;
        match axis {
            AxisName::X => {
                let mut x = Patch::<AxisXStyle>::default();
                (x.grid, x.line, x.title, x.labels.label) = (grid, line, title, labels);
                x.ticks.visible = ticks.visible.map(Engine::Value);
                x.ticks.rest = ticks.rest;
                x.ticks.rest.step = Tri::Unset;
                x.scale = map(scale, |base| XScaleStylePatch { base, ..Default::default() });
                AxisPatch::X(x)
            }
            AxisName::Y => {
                let mut y = Patch::<AxisYStyle>::default();
                (y.grid, y.line, y.ticks, y.title, y.labels.label) = (grid, line, ticks, title, labels);
                y.scale = map(scale, |base| YScaleStylePatch { base, ..Default::default() });
                AxisPatch::Y(y)
            }
        }
    }

    fn empty(axis: AxisName) -> Self {
        match axis {
            AxisName::X => AxisPatch::X(Patch::<AxisXStyle>::default()),
            AxisName::Y => AxisPatch::Y(Patch::<AxisYStyle>::default()),
        }
    }

    /// An overlay's nulls, dropped at every depth, a format block's fields too.
    fn drop_nulls(&mut self) {
        match self {
            AxisPatch::X(p) => p.drop_nulls(),
            AxisPatch::Y(p) => p.drop_nulls(),
        }
        if let Tri::Value(NumberTimeFormatSpec::Block(block)) = &mut self.labels_mut().format {
            fn unset<T>(leaf: &mut Tri<T>) {
                if matches!(leaf, Tri::Null) {
                    *leaf = Tri::Unset;
                }
            }
            let Block { spec, prefix, suffix, notation, sign_placement, repeat } = block;
            unset(spec);
            unset(prefix);
            unset(suffix);
            unset(notation);
            unset(sign_placement);
            unset(repeat);
        }
    }

    /// `upper` laid over this. A format block over a block merges field by field (nested models merge the same way),
    /// where the patch's whole-leaf merge would replace it.
    fn merge(&mut self, mut upper: Self) {
        // A block over a block merges field by field; over a name or a `null` its unset fields end there, so a lower rung
        // or the total cannot fill them.
        if let Tri::Value(NumberTimeFormatSpec::Block(block)) = &mut upper.labels_mut().format {
            let lower = match &self.labels().format {
                Tri::Value(NumberTimeFormatSpec::Block(lower)) => Some(lower),
                Tri::Unset => return self.merge_whole(upper),
                _ => None,
            };
            fn keep<T: Clone>(upper: &mut Tri<T>, lower: Option<&Tri<T>>) {
                if matches!(upper, Tri::Unset) {
                    *upper = lower.map_or(Tri::Null, Clone::clone);
                }
            }
            let Block { spec, prefix, suffix, notation, sign_placement, repeat } = block;
            keep(spec, lower.map(|l| &l.spec));
            keep(prefix, lower.map(|l| &l.prefix));
            keep(suffix, lower.map(|l| &l.suffix));
            keep(notation, lower.map(|l| &l.notation));
            keep(sign_placement, lower.map(|l| &l.sign_placement));
            keep(repeat, lower.map(|l| &l.repeat));
        }
        self.merge_whole(upper)
    }

    fn merge_whole(&mut self, upper: Self) {
        match (self, upper) {
            (AxisPatch::X(lower), AxisPatch::X(upper)) => lower.merge(upper),
            (AxisPatch::Y(lower), AxisPatch::Y(upper)) => lower.merge(upper),
            _ => unreachable!("an axis's rungs lift to its own shape"),
        }
    }

    fn labels(&self) -> &Patch<AxisLabelStyle> {
        match self {
            AxisPatch::X(p) => &p.labels.label,
            AxisPatch::Y(p) => &p.labels.label,
        }
    }

    fn labels_mut(&mut self) -> &mut Patch<AxisLabelStyle> {
        match self {
            AxisPatch::X(p) => &mut p.labels.label,
            AxisPatch::Y(p) => &mut p.labels.label,
        }
    }

    fn grid(&self) -> &Patch<BaseAxisGridStyle> {
        match self {
            AxisPatch::X(p) => &p.grid,
            AxisPatch::Y(p) => &p.grid,
        }
    }

    fn title(&self) -> &Patch<AxisTitleStyle> {
        match self {
            AxisPatch::X(p) => &p.title,
            AxisPatch::Y(p) => &p.title,
        }
    }

    fn ticks_rest(&self) -> &Patch<TicksRest> {
        match self {
            AxisPatch::X(p) => &p.ticks.rest,
            AxisPatch::Y(p) => &p.ticks.rest,
        }
    }

    pub(super) fn scale(&self) -> Tri<&Patch<BaseScaleStyle>> {
        match self {
            AxisPatch::X(p) => then(p.scale.as_ref(), |scale| Tri::Value(&scale.base)),
            AxisPatch::Y(p) => then(p.scale.as_ref(), |scale| Tri::Value(&scale.base)),
        }
    }
}

/// `leaf` of a slot's value: a `null` slot is the stated absence of every leaf under it.
fn then<'s, P, T>(slot: Tri<&'s P>, leaf: impl FnOnce(&'s P) -> Tri<&'s T>) -> Tri<&'s T> {
    match slot {
        Tri::Value(value) => leaf(value),
        Tri::Null => Tri::Null,
        Tri::Unset => Tri::Unset,
    }
}

/// An axis's rungs merged lowest first into its own shape, over the total seeded beneath every rung: a leaf is what the
/// highest rung that sets it says, a `null` its stated absence.
pub(super) struct Merged {
    axis: AxisPatch,
    band_position: Option<f64>,
}

impl Merged {
    /// `total` lies under every rung, so a rung's `null` clears its value too.
    fn of<'a: 'l, 'l>(axis: AxisName, lowest_first: impl IntoIterator<Item = &'l Layer<'a>>, total: Option<&BaseAxisStyle>) -> Self {
        let mut merged = Self { axis: total.map_or_else(|| AxisPatch::empty(axis), |total| AxisPatch::lift(axis, seed(total))), band_position: None };
        for layer in lowest_first {
            let Some((mut upper, band)) = layer.rung.lifted(axis) else { continue };
            if layer.overlay {
                upper.drop_nulls();
            }
            merged.axis.merge(upper);
            merged.band_position.merge(band);
        }
        merged
    }

    fn leaf<'s, T>(&'s self, leaf: impl FnOnce(&'s AxisPatch) -> Tri<&'s T>) -> Option<&'s T> {
        tri_value(leaf(&self.axis))
    }

    fn scaled<'s, T>(&'s self, leaf: impl FnOnce(&'s Patch<BaseScaleStyle>) -> Tri<&'s T>) -> Option<&'s T> {
        self.leaf(|axis| then(axis.scale(), leaf))
    }

    fn x<'s, T>(&'s self, leaf: impl FnOnce(&'s Patch<AxisXStyle>) -> Tri<&'s T>) -> Option<&'s T> {
        match &self.axis {
            AxisPatch::X(p) => tri_value(leaf(p)),
            AxisPatch::Y(_) => None,
        }
    }

    pub(super) fn y<'s, T>(&'s self, leaf: impl FnOnce(&'s Patch<AxisYStyle>) -> Tri<&'s T>) -> Option<&'s T> {
        match &self.axis {
            AxisPatch::Y(p) => tri_value(leaf(p)),
            AxisPatch::X(_) => None,
        }
    }

    fn format(&self) -> Option<&NumberTimeFormatSpec> {
        self.leaf(|a| a.labels().format.as_ref())
    }

    /// One field of a block format: a name or a `null` ends every field, since a block laid over a bare name replaces it whole.
    fn format_field<T>(&self, select: impl Fn(&Block) -> &Tri<T>) -> Option<&T> {
        tri_value(crate::formats::block_leaf(self.axis.labels().format.as_ref(), &select))
    }

    fn labels_expr(&self) -> Option<&String> {
        self.leaf(|a| a.labels().expr.as_ref())
    }

    fn labels_visible(&self) -> Option<&Engine<bool, Auto>> {
        self.leaf(|a| sparse(&a.labels().visible))
    }

    fn title_visible(&self) -> Option<&Engine<bool, Auto>> {
        self.leaf(|a| sparse(&a.title().visible))
    }

    /// Tick visibility: only an x axis's own shape holds the `auto` rule.
    fn ticks_shown(&self) -> Option<&TicksShown> {
        let shown = |visible: &bool| -> &'static TicksShown { if *visible { &TicksShown::Yes } else { &TicksShown::No } };
        self.leaf(|a| match a {
            AxisPatch::X(p) => match sparse(&p.ticks.visible) {
                Tri::Value(Engine::Value(visible)) => Tri::Value(shown(visible)),
                Tri::Value(Engine::Rule(_)) => Tri::Value(&TicksShown::Auto),
                Tri::Null => Tri::Null,
                Tri::Unset => Tri::Unset,
            },
            AxisPatch::Y(p) => map(sparse(&p.ticks.visible), shown),
        })
    }

    fn grid_visible(&self) -> Option<&bool> {
        self.leaf(|a| sparse(&a.grid().visible))
    }

    fn threshold_visible(&self) -> Option<&bool> {
        self.leaf(|a| sparse(&a.grid().threshold.visible))
    }

    fn ticks_count(&self) -> Option<&Engine<i64, Auto>> {
        self.leaf(|a| a.ticks_rest().count.as_ref())
    }

    fn headroom(&self) -> Option<&f64> {
        self.scaled(|s| s.headroom.as_ref())
    }

    fn round(&self) -> Option<&bool> {
        self.scaled(|s| s.round.as_ref())
    }

    fn nice(&self) -> Option<&bool> {
        self.scaled(|s| s.nice.as_ref())
    }

    fn values(&self) -> Option<&Vec<TickValue>> {
        self.scaled(|s| s.values.as_ref())
    }

    fn padding(&self) -> Option<&f64> {
        self.scaled(|s| s.padding.as_ref())
    }

    fn zero(&self) -> Option<&Engine<bool, Auto>> {
        self.scaled(|s| then(s.continuous.as_ref(), |c| c.zero.as_ref()))
    }

    /// One end of `scale.continuous.domain`: the ends merge one by one.
    fn domain_end(&self, max: bool) -> Option<&DomainBound> {
        self.scaled(|s| then(s.continuous.as_ref(), |c| then(c.domain.as_ref(), |d| if max { d.max.as_ref() } else { d.min.as_ref() })))
    }

    fn continuous_type(&self) -> Option<&ScaleType> {
        self.scaled(|s| then(s.continuous.as_ref(), |c| c.r#type.as_ref()))
    }

    fn log_base(&self) -> Option<&f64> {
        self.scaled(|s| then(s.continuous.as_ref(), |c| then(c.log.as_ref(), |log| log.base.as_ref())))
    }

    fn pow_exponent(&self) -> Option<&f64> {
        self.scaled(|s| then(s.continuous.as_ref(), |c| then(c.pow.as_ref(), |pow| pow.exponent.as_ref())))
    }

    fn symlog_constant(&self) -> Option<&f64> {
        self.scaled(|s| then(s.continuous.as_ref(), |c| then(c.symlog.as_ref(), |symlog| symlog.constant.as_ref())))
    }

    fn include(&self) -> Option<&Vec<f64>> {
        self.scaled(|s| s.include.as_ref())
    }

    /// The axis's own reversal: `x_reverse` on an x axis, `y_reverse` on a y axis.
    fn reverse(&self) -> Option<&bool> {
        match &self.axis {
            AxisPatch::X(p) => tri_value(then(p.scale.as_ref(), |s| s.x_reverse.as_ref())),
            AxisPatch::Y(p) => tri_value(then(p.scale.as_ref(), |s| s.y_reverse.as_ref())),
        }
    }

    pub(super) fn position_x(&self) -> Option<&XAxisPosition> {
        self.x(|p| p.position.as_ref())
    }

    fn time_unit(&self) -> Option<&Engine<TimeUnit, Auto>> {
        self.x(|p| p.time_unit.as_ref())
    }

    fn x_type(&self) -> Option<&Engine<XAxisType, Auto>> {
        self.x(|p| p.r#type.as_ref())
    }

    fn fill(&self) -> Option<&FillMode> {
        self.x(|p| sparse(&p.fill))
    }

    fn fiscal_start(&self) -> Option<&u32> {
        self.x(|p| p.fiscal_year_start_month.as_ref())
    }

    fn ticks_time_unit(&self) -> Option<&Engine<TimeUnit, Auto>> {
        self.x(|p| p.ticks.time_unit.as_ref())
    }

    fn ticks_step(&self) -> Option<&i64> {
        self.x(|p| p.ticks.rest.step.as_ref())
    }

    fn labels_time_unit(&self) -> Option<&Engine<TimeUnit, Auto>> {
        self.x(|p| p.labels.time_unit.as_ref())
    }

    fn labels_values(&self) -> Option<&LabelDates> {
        self.x(|p| p.labels.values.as_ref())
    }

    fn labels_tilt(&self) -> Option<&board_model::style::axis::TiltIncrements> {
        self.x(|p| p.labels.tilt_increments.as_ref())
    }

    fn labels_clock(&self) -> Option<&u32> {
        self.x(|p| p.labels.clock.as_ref())
    }
}

/// The total as the lowest layer, holding the leaves [`Merged`] reads: a `None` is its stated absent state.
fn seed(total: &BaseAxisStyle) -> Patch<BaseAxisStyle> {
    fn owned<T: Clone>(leaf: &Option<T>) -> Tri<T> {
        map(absent(leaf), Clone::clone)
    }
    fn nested<T, P: Default>(model: &Option<T>, fill: impl FnOnce(&T, &mut P)) -> Tri<P> {
        let Some(model) = model else { return Tri::Null };
        let mut patch = P::default();
        fill(model, &mut patch);
        Tri::Value(patch)
    }
    let mut patch = Patch::<BaseAxisStyle>::default();
    patch.labels.format = owned(&total.labels.format);
    patch.labels.expr = owned(&total.labels.expr);
    patch.labels.visible = Some(total.labels.visible.clone());
    patch.title.visible = Some(total.title.visible.clone());
    patch.ticks.visible = Some(total.ticks.visible);
    patch.ticks.rest.count = owned(&total.ticks.rest.count);
    patch.grid.visible = Some(total.grid.visible);
    patch.grid.threshold.visible = Some(total.grid.threshold.visible);
    patch.scale = nested(&total.scale, |s: &BaseScaleStyle, p: &mut Patch<BaseScaleStyle>| {
        p.headroom = owned(&s.headroom);
        p.round = owned(&s.round);
        p.nice = owned(&s.nice);
        p.values = owned(&s.values);
        p.padding = owned(&s.padding);
        p.include = owned(&s.include);
        p.continuous = nested(&s.continuous, |c: &ScaleContinuousStyle, p: &mut Patch<ScaleContinuousStyle>| {
            p.zero = owned(&c.zero);
            p.r#type = owned(&c.r#type);
            p.domain = nested(&c.domain, |d: &AxisDomain, p: &mut Patch<AxisDomain>| {
                p.min = owned(&d.min);
                p.max = owned(&d.max);
            });
            p.log = nested(&c.log, |l: &ScaleLogStyle, p: &mut Patch<ScaleLogStyle>| p.base = owned(&l.base));
            p.pow = nested(&c.pow, |l: &ScalePowStyle, p: &mut Patch<ScalePowStyle>| p.exponent = owned(&l.exponent));
            p.symlog = nested(&c.symlog, |l: &ScaleSymlogStyle, p: &mut Patch<ScaleSymlogStyle>| p.constant = owned(&l.constant));
        });
    });
    patch
}

fn map<T, U>(tri: Tri<T>, f: impl FnOnce(T) -> U) -> Tri<U> {
    match tri {
        Tri::Value(value) => Tri::Value(f(value)),
        Tri::Null => Tri::Null,
        Tri::Unset => Tri::Unset,
    }
}

/// A time unit setting's name as authored: a grain, `none` or a time part, or `auto`.
fn engine_unit_name(unit: &Engine<TimeUnit, Auto>) -> String {
    match unit {
        Engine::Value(unit) => unit.as_str().to_string(),
        Engine::Rule(_) => "auto".to_string(),
    }
}

/// A domain's bounds when both are numbers: the engine's `numeric_domain_bounds`. An open end
/// has no number yet, so a one-sided domain is not numeric.
fn numeric(min: Option<&DomainBound>, max: Option<&DomainBound>) -> Option<(f64, f64)> {
    match (min, max) {
        (Some(DomainBound::Number(low)), Some(DomainBound::Number(high))) => Some((*low, *high)),
        _ => None,
    }
}

/// Whether a chart's own `axis_y` pins a numeric `scale.continuous.domain` that runs backwards (`domain: [6, 1]`, a
/// rank where 1 is best).
pub fn runs_backwards(axis_y: Option<&Patch<AxisYStyle>>) -> bool {
    let Some(Tri::Value(scale)) = axis_y.map(|axis| &axis.scale) else { return false };
    let Tri::Value(continuous) = &scale.base.continuous else { return false };
    let Tri::Value(domain) = &continuous.domain else { return false };
    numeric(tri_value(domain.min.as_ref()), tri_value(domain.max.as_ref())).is_some_and(|(low, high)| low > high)
}

fn tri_value<T>(tri: Tri<T>) -> Option<T> {
    match tri {
        Tri::Value(v) => Some(v),
        Tri::Null | Tri::Unset => None,
    }
}

fn redundant<T: Spell>(
    own: &[(&'static str, Merged, Merged)],
    leaf: &'static str,
    read: impl for<'m> Fn(&'m Merged) -> Option<&'m T>,
    same: impl Fn(&T, Option<&T>) -> bool,
    out: &mut Vec<Restated>,
) {
    for (slot, alone, rest) in own {
        let Some(value) = read(alone) else { continue };
        if same(value, read(rest)) {
            out.push(Restated { slot, leaf, value: value.spell() });
        }
    }
}

fn equal<T: PartialEq>(own: &T, fallback: Option<&T>) -> bool {
    fallback == Some(own)
}

/// An own key whose removal leaves its leaf resolving to the same value.
#[derive(Debug, Clone, PartialEq)]
pub struct Restated {
    pub slot: &'static str,
    pub leaf: &'static str,
    pub value: serde_json::Value,
}

pub struct AxisLadder<'a> {
    pub(super) axis: AxisName,
    pub(super) channel: ChannelType,
    pub(super) rungs: Ladder<Layer<'a>>,
    /// The rungs merged into the axis's own style, which every leaf reads.
    pub(super) merged: Merged,
    /// `board.axis`, under every rung.
    total: Option<&'a BaseAxisStyle>,
    /// The axis draws its labels and tick marks whatever their `visible` says (a hidden tick set is zero long): a faceted
    /// heatmap's y axis never reads it.
    pub(super) ignores_visibility: bool,
    /// The axis belongs to a horizontal bar, whose category axis (`axis_x`) stands on a left or right edge and whose value axis
    /// (`axis_y`) runs along the top or bottom.
    pub(crate) horizontal_bar: bool,
    /// The domain an outlier's tear bakes onto the axis: it seats only the ends the author left open.
    baked_domain: Option<[DomainBound; 2]>,
    /// `scale.continuous.domain` once its templated ends are rendered (`render_domain`): an end that rendered empty is `None`,
    /// which follows the data.
    rendered_domain: Option<[Option<DomainBound>; 2]>,
    /// Which ends (low, high) of `rendered_domain` came from a template, whose run variable moved them.
    variable_ends: [bool; 2],
    /// The chart whose axis this is, which names it in the errors a one-sided domain raises.
    pub(crate) chart: String,
    /// Each scope the rungs were laid over, with the ruler flag, and what they made of it: a chart reads its axis's style
    /// several times over one scope, and each rung is a cascade pass.
    pub(super) laid: std::cell::RefCell<Vec<(Scope, bool, Scope)>>,
}

type Scope = model_core::Resolved<board_model::style::style::Style>;

impl<'a> AxisLadder<'a> {
    /// This axis drawing its labels and tick marks whatever their `visible` says.
    pub fn ignoring_visibility(self) -> Self {
        Self { ignores_visibility: true, ..self }
    }

    /// The list for `axis` carrying a `channel`-typed field. `column_format` is the
    /// format the axis column's query declares. `temporal_band` marks a band axis whose
    /// column is a date (a heatmap's nominal month axis): it skips the board's
    /// `axis_band` so time stays on the board's `axis` voice; a family's or chart's own
    /// `axis_band` still styles it.
    pub fn new(
        axis: AxisName,
        channel: ChannelType,
        tiers: &Tiers<'a>,
        column_format: Option<std::borrow::Cow<'a, NumberTimeFormatSpec>>,
        temporal_band: bool,
    ) -> Result<Self, Diagnostic> {
        Self::styled(axis, (channel, channel), tiers, column_format, temporal_band)
    }

    /// [`Self::new`] for an axis that behaves as `channel` but takes the face of `styled`'s typed axis: a number on a band
    /// crowds its labels as a band does and is painted as a quantitative channel is (`axis_quantitative`).
    pub fn styled(
        axis: AxisName,
        (channel, styled): (ChannelType, ChannelType),
        tiers: &Tiers<'a>,
        column_format: Option<std::borrow::Cow<'a, NumberTimeFormatSpec>>,
        temporal_band: bool,
    ) -> Result<Self, Diagnostic> {
        let board = &tiers.charts;
        let tier = |t: &Tier<'a>| {
            let by_type = match styled {
                ChannelType::Quantitative => t.axis_quantitative.map(AxisRung::Quantitative),
                ChannelType::Nominal => t.axis_band.map(AxisRung::Band),
                ChannelType::Temporal => None,
            };
            let by_axis = match axis {
                AxisName::X => t.axis_x.map(AxisRung::X),
                AxisName::Y => t.axis_y.map(AxisRung::Y),
            };
            [by_type, by_axis, t.axis.map(AxisRung::Axis)].map(|rung| rung.map(Layer::patch))
        };
        let board_type = match styled {
            ChannelType::Quantitative => Some(AxisRung::Quantitative(&board.axis_quantitative)),
            ChannelType::Nominal if !temporal_band => Some(AxisRung::Band(&board.axis_band)),
            ChannelType::Nominal | ChannelType::Temporal => None,
        };
        let board_axis = match axis {
            AxisName::X => AxisRung::X(&board.axis_x),
            AxisName::Y => AxisRung::Y(&board.axis_y),
        };
        let rungs: Vec<_> = tier(&tiers.own)
            .into_iter()
            .map(|layer| layer.map(Layer::owned))
            .chain([column_format.map(|f| Layer::patch(AxisRung::Column(f)))])
            .chain(tier(&tiers.family))
            .chain([
                board_type.map(Layer::overlay),
                Some(Layer::overlay(board_axis)),
                Some(Layer::patch(AxisRung::Total(&board.axis))),
            ])
            .flatten()
            .collect();
        Ok(Self::over(axis, channel, Ladder::new(rungs), Some(&board.axis)))
    }

    fn over(axis: AxisName, channel: ChannelType, rungs: Ladder<Layer<'a>>, total: Option<&'a BaseAxisStyle>) -> Self {
        let merged = Merged::of(axis, rungs.lowest_first(), total);
        Self {
            axis,
            channel,
            rungs,
            merged,
            total,
            ignores_visibility: false,
            horizontal_bar: false,
            baked_domain: None,
            rendered_domain: None,
            variable_ends: [false; 2],
            chart: String::new(),
            laid: Default::default(),
        }
    }

    /// The rungs merged without rung `skip`: what each leaf would read were it not authored.
    fn without(&self, skip: usize) -> Merged {
        let kept: Vec<_> = self.rungs.rungs().enumerate().filter(|(i, _)| *i != skip).map(|(_, layer)| layer).collect();
        Merged::of(self.axis, kept.into_iter().rev(), self.total)
    }

    /// Rung `layer` merged alone: what it states.
    fn alone(&self, layer: &Layer<'a>) -> Merged {
        Merged::of(self.axis, [layer], None)
    }

    /// The format the chart's own `axis_x` or `axis_y` sets, alone: `auto` is the default, not a choice, and no
    /// other rung of the cascade speaks (the measure tooltip format reads `primary.axis_y`).
    pub fn own_axis_format(axis: AxisName, tiers: &Tiers<'a>) -> Option<AuthoredFormat> {
        let rung = match axis {
            AxisName::X => AxisRung::X(tiers.own.axis_x?),
            AxisName::Y => AxisRung::Y(tiers.own.axis_y?),
        };
        let only = Self::over(axis, ChannelType::Quantitative, Ladder::new(vec![Layer::patch(rung).owned()]), None);
        match only.merged.format()? {
            NumberTimeFormatSpec::Name(name) if name.as_str() == "auto" => None,
            _ => only.labels_format(),
        }
    }

    /// The authored `labels.expr`: the highest rung that sets one.
    pub fn labels_expr(&self) -> Option<&String> {
        self.merged.labels_expr()
    }

    /// The tick label format: the highest rung that sets one. A name or bare spec is one
    /// value; a block is merged field by field. `auto` is decided here from the channel
    /// type: the bounded SI `number` on a quantitative axis, no format on any other, whose
    /// labels name themselves.
    pub fn labels_format(&self) -> Option<AuthoredFormat> {
        Some(match self.merged.format()? {
            NumberTimeFormatSpec::Name(name) if name.as_str() == "auto" => {
                return (self.channel == ChannelType::Quantitative)
                    .then(|| AuthoredFormat::named("number"));
            }
            NumberTimeFormatSpec::Name(name) => AuthoredFormat::named(name.as_str()),
            NumberTimeFormatSpec::Block(_) => AuthoredFormat {
                spec: self
                    .merged
                    .format_field(|b| &b.spec)
                    .cloned()
                    .filter(|spec| !spec.is_empty()),
                prefix: self.merged.format_field(|b| &b.prefix).cloned(),
                suffix: self.merged.format_field(|b| &b.suffix).cloned(),
                notation: self.merged.format_field(|b| &b.notation).map(|n| match n {
                    Notation::Analytic => formats::Notation::Analytic,
                    Notation::Narrative => formats::Notation::Narrative,
                }),
                sign_placement: self.merged.format_field(|b| &b.sign_placement).map(|p| match p {
                    SignPlacement::AfterPrefix => formats::SignPlacement::AfterPrefix,
                    SignPlacement::BeforePrefix => formats::SignPlacement::BeforePrefix,
                }),
                repeat: self.merged.format_field(|b| &b.repeat).map(|r| match r {
                    AffixRepeat::Anchor => formats::Repeat::Anchor,
                    AffixRepeat::Every => formats::Repeat::Every,
                }),
            },
        })
    }

    /// Whether the merged `labels.format` is authored: anything but `auto`, which the range frame's end labels replace with their own rule.
    pub fn labels_format_authored(&self) -> bool {
        match self.merged.format() {
            None => false,
            Some(NumberTimeFormatSpec::Name(name)) => name.as_str() != "auto",
            Some(NumberTimeFormatSpec::Block(_)) => true,
        }
    }

    /// Whether the labels show: `auto` stays `Engine::Rule`, which Python's
    /// `unset_autos` (part of the style finalization's derived tail) turns into unset later.
    pub fn labels_visible(&self) -> Option<&Engine<bool, Auto>> {
        self.merged.labels_visible()
    }

    /// Whether the ticks draw: `auto` on an x axis stays the rule.
    pub fn ticks_shown(&self) -> Option<TicksShown> {
        self.merged.ticks_shown().copied()
    }

    /// Whether the grid draws, and with it the zero and unity threshold rules.
    pub fn grid_visible(&self) -> Option<bool> {
        self.merged.grid_visible().copied()
    }

    /// Whether the grid's threshold rule draws where the axis crosses zero or one.
    pub fn threshold_visible(&self) -> Option<bool> {
        self.merged.threshold_visible().copied()
    }

    /// `scale.headroom`.
    pub fn headroom(&self) -> Option<f64> {
        self.merged.headroom().copied()
    }

    /// `scale.round`: whether the scale rounds each position it yields to a pixel.
    pub fn round(&self) -> bool {
        self.merged.round().is_some_and(|round| *round)
    }

    /// `scale.include`: the values the axis keeps in view beside the data's extent.
    pub fn include(&self) -> &[f64] {
        self.merged.include().map_or(&[], Vec::as_slice)
    }

    /// This axis's own `scale.x_reverse` or `scale.y_reverse`: the value axis runs from its high end.
    pub fn reverse(&self) -> bool {
        self.merged.reverse().is_some_and(|reversed| *reversed)
    }

    /// `scale.nice`: an authored bool forces the scale's rounding on or off.
    pub fn nice(&self) -> Option<bool> {
        self.merged.nice().copied()
    }

    /// `scale.values`: the authored ladder, read as floats (`float(v)`:
    /// numbers, booleans and numeric text).
    pub fn values(&self) -> Result<Option<Vec<f64>>, Diagnostic> {
        self.merged
            .values()
            .map(|values| {
                values
                    .iter()
                    .map(|value| match value.as_json() {
                        serde_json::Value::Number(n) => Ok(n.as_f64().expect("serde_json numbers read as f64 without arbitrary precision")),
                        serde_json::Value::Bool(b) => Ok(f64::from(u8::from(*b))),
                        serde_json::Value::String(text) => text
                            .trim()
                            .parse()
                            .map_err(|_| Diagnostic::raised_by_resolve(format!("ValueError: could not convert string to float: {}", pyrepr::py_str_repr(text)))),
                        other => {
                            let kind = match other {
                                serde_json::Value::Null => "NoneType",
                                serde_json::Value::Array(_) => "list",
                                _ => "dict",
                            };
                            Err(Diagnostic::raised_by_resolve(format!("TypeError: float() argument must be a string or a real number, not '{kind}'")))
                        }
                    })
                    .collect()
            })
            .transpose()
    }

    /// `scale.padding`: the share of a step a point scale keeps outside its first and
    /// last category. Only a 0 ever reaches here.
    pub fn padding(&self) -> Option<f64> {
        self.merged.padding().copied()
    }

    /// `labels.tilt_increments`: the angles the tilt remedy walks, `None` where no rung sets them.
    pub(crate) fn tilt_increments(&self) -> Option<Vec<f64>> {
        self.merged.labels_tilt().map(|angles| angles.0.clone())
    }

    /// Whether `labels.clock` is 24: a sub-day axis words its clock in 24-hour numerals.
    pub fn hours24(&self) -> bool {
        self.merged.labels_clock() == Some(&24)
    }

    /// Whether `time_unit` is `none`: the engine's continuous temporal axis, authored.
    pub fn time_unit_none(&self) -> bool {
        self.time_unit() == Some("none")
    }

    /// `time_unit` as the x-type law reads it (`XAxis::time_unit`): the authored grain, a time part or `none`.
    /// `auto` is no authored unit.
    pub fn time_unit(&self) -> Option<&'static str> {
        match self.merged.time_unit() {
            Some(Engine::Value(unit)) => Some(unit.as_str()),
            Some(Engine::Rule(_)) | None => None,
        }
    }

    /// Whether the x-type law reads a text x as dates (`resolve_cartesian_x_type` for a line, area or scatter): `type: nominal` never,
    /// `type: temporal` and a `time_unit` of `none` or a time part (`monthofyear`, `dayofweek`, `dayofmonth`, `dayofyear`,
    /// `hourofday`) always, `type: ordinal` otherwise not, and any other authored grain does.
    pub fn reads_text_as_time(&self) -> bool {
        let unit = self.time_unit();
        let always = matches!(unit, Some("none" | "monthofyear" | "dayofweek" | "dayofmonth" | "dayofyear" | "hourofday"));
        match self.x_type() {
            Some("nominal") => false,
            Some("temporal") => true,
            Some("ordinal") => always,
            _ => unit.is_some(),
        }
    }

    /// `type`, as the x-type law reads it (`XAxis::raw_type`): `auto` is authored.
    pub fn x_type(&self) -> Option<&'static str> {
        let authored = self.merged.x_type().map(|kind| match kind {
            Engine::Rule(_) => "auto",
            Engine::Value(XAxisType::Ordinal) => "ordinal",
            Engine::Value(XAxisType::Temporal) => "temporal",
            Engine::Value(XAxisType::Nominal) => "nominal",
        });
        // `resolve_authored_x_type`: `scale.continuous.type: temporal` is the same request as `type: temporal`,
        // and an authored `type` other than `auto` wins.
        match authored {
            None | Some("auto") if self.continuous_scale() == Some("temporal") => Some("temporal"),
            _ => authored,
        }
    }

    /// How `fill` synthesizes a missing time bucket: `null` unless the axis sets it.
    pub fn fill_mode(&self) -> FillMode {
        self.merged.fill().copied().unwrap_or(FillMode::Null)
    }

    /// `fiscal_year_start_month`: the month a fiscal year opens in, `None` for a calendar year. An axis that states none
    /// follows the board's `regional.fiscal_year_start_month`.
    pub fn fiscal_start(&self, context: &crate::context::Context) -> Option<crate::bound::Month> {
        let set = self.merged.fiscal_start().map_or(context.fiscal_year_start, |month| u8::try_from(*month).expect("the model bounds the fiscal start month to 1..=12"));
        let month = crate::bound::Month::new(set).expect("the model bounds the fiscal start month to 1..=12");
        (month.get() != 1).then_some(month)
    }

    /// Whether a `time_unit` is set at all, `none` and `auto` included: `bar.py`'s
    /// `ax_merged.time_unit is not None`, which buckets a bar's x and keeps it vertical.
    pub fn time_unit_set(&self) -> bool {
        self.merged.time_unit().is_some()
    }

    /// `scale.continuous.zero`: `auto` is authored, absent is `None`.
    pub fn zero_setting(&self) -> Option<Setting> {
        self.merged.zero().map(|zero| match zero {
            Engine::Value(value) => Setting::Value(*value),
            Engine::Rule(_) => Setting::Auto,
        })
    }

    /// Whether `scale.continuous.domain` has a bound that is not a number. A family that reads
    /// the domain as Vega's scale does (a bound through JS `Number`) cannot draw it; the others read it as
    /// unset, as the engine's `numeric_domain_bounds` does.
    pub fn domain_has_text(&self) -> bool {
        [false, true].into_iter().any(|max| matches!(self.domain_end(max), Some(DomainBound::Text(_))))
    }

    /// `scale.continuous.domain` as authored, `[low, high]`, with an unset end as `null`.
    pub fn domain_text(&self) -> String {
        let end = |max| match self.domain_end(max) {
            Some(DomainBound::Number(number)) => number.to_string(),
            Some(DomainBound::Text(text)) => text.clone(),
            None => "null".to_string(),
        };
        format!("[{}, {}]", end(false), end(true))
    }

    /// Whether any `scale.continuous.domain` end is set: the engine's gate on the x axis' scale reads it set.
    pub fn domain_set(&self) -> bool {
        self.domain_end(false).is_some() || self.domain_end(true).is_some()
    }

    /// The first rung that authors `scale.continuous.domain: null`, which the engine rejects where it reads the key: that rung's
    /// axis key, and whether it is the chart's own.
    pub fn null_domain(&self) -> Option<(&'static str, bool)> {
        self.rungs.find_map(|layer| {
            let (alone, _) = layer.rung.lifted(self.axis)?;
            let Tri::Value(scale) = alone.scale() else { return None };
            let Tri::Value(continuous) = &scale.continuous else { return None };
            matches!(continuous.domain, Tri::Null).then_some((layer.rung.slot(), layer.own))
        })
    }

    /// The number a one-sided `scale.continuous.domain` pins, and whether the low end is the open one.
    pub fn open_end(&self) -> Option<(f64, bool)> {
        match (self.domain_end(false), self.domain_end(true)) {
            (None, Some(DomainBound::Number(pin))) => Some((*pin, true)),
            (Some(DomainBound::Number(pin)), None) => Some((*pin, false)),
            _ => None,
        }
    }

    /// Whether `scale.continuous.domain` pins one end and leaves the other open.
    pub fn domain_open_end(&self) -> bool {
        self.domain_end(false).is_some() != self.domain_end(true).is_some()
    }

    /// One end of `scale.continuous.domain`, else the end a tear baked.
    fn domain_end(&self, max: bool) -> Option<&DomainBound> {
        if let Some(rendered) = &self.rendered_domain {
            return rendered[usize::from(max)].as_ref();
        }
        self.merged.domain_end(max).or_else(|| self.baked_domain.as_ref().map(|baked| &baked[usize::from(max)]))
    }

    /// Bakes `(low, high)` onto the axis where the author left an end open.
    pub fn bake_domain(&mut self, (low, high): (f64, f64)) {
        self.baked_domain = Some([DomainBound::Number(low), DomainBound::Number(high)]);
    }

    /// The authored numeric `scale.continuous.domain`; a bound that is not a number reads as
    /// no domain.
    pub fn domain(&self) -> Option<(f64, f64)> {
        numeric(self.domain_end(false), self.domain_end(true))
    }

    /// Renders each `{{ }}` end of `scale.continuous.domain` through `render` (the run's variables): an end that renders empty
    /// (or holds none) follows the data, any other must be an ISO date.
    pub fn render_domain(&mut self, render: impl Fn(&str) -> Result<String, Diagnostic>) -> Result<(), Diagnostic> {
        let template = |max| match self.domain_end(max) {
            Some(DomainBound::Text(text)) if text.contains("{{") => Some(text.clone()),
            _ => None,
        };
        let templates = [false, true].map(template);
        if templates.iter().all(Option::is_none) {
            return Ok(());
        }
        let mut ends = [false, true].map(|max| self.domain_end(max).cloned());
        for (end, template) in ends.iter_mut().zip(&templates) {
            let Some(template) = template else { continue };
            let rendered = render(template)?;
            let text = rendered.trim();
            *end = match text {
                // An end the variable holds none of prints as Python's `None`.
                "" | "None" => None,
                _ if crate::time_axis::date_text_day(text).is_some() => Some(DomainBound::Text(text.to_string())),
                _ => return Err(diag::err_axis_scale_invalid(format!("chart {}'s x axis domain {template:?} rendered {text:?}, which is not an ISO date", self.chart))),
            };
        }
        self.rendered_domain = Some(ends);
        self.variable_ends = templates.map(|template| template.is_some());
        Ok(())
    }

    /// Whether the axis carries a time field.
    pub fn is_temporal(&self) -> bool {
        self.channel == ChannelType::Temporal
    }

    /// Which ends (low, high) of `scale.continuous.domain` a run variable set.
    pub fn variable_ends(&self) -> [bool; 2] {
        self.variable_ends
    }

    /// `scale.continuous.domain` of a temporal x axis as its two ends in days (`authored_day_domain`), an unset end `None`: a number
    /// is milliseconds, a text an ISO date. `family` heads the error a text that names no date raises.
    pub fn day_domain(&self, family: &str) -> Result<Option<DayEnds>, Diagnostic> {
        // The engine's bar reads the authored domain through the scatter axis first, which names itself.
        let family = if family == "bar" { "scatter" } else { family };
        let day = |bound: &DomainBound| match bound {
            DomainBound::Number(ms) => Ok(ms / 864e5),
            DomainBound::Text(text) => crate::time_axis::date_text_day(text).ok_or_else(|| diag::err_axis_scale_invalid(format!("the {family} x axis's authored date domain value {text:?} is not an ISO date"))),
        };
        match (self.domain_end(false), self.domain_end(true)) {
            (None, None) => Ok(None),
            (low, high) => Ok(Some((low.map(day).transpose()?, high.map(day).transpose()?))),
        }
    }

    /// The continuous scale type of a value axis, `scale.continuous.type` with the parameter its
    /// type reads (`log.base`, `pow.exponent`, `symlog.constant`) beside it. An unset parameter takes
    /// d3-scale's default (`scaleLog` base 10, `scalePow` exponent 1, `scaleSymlog` constant 1), as
    /// the engine does (`AxisStyle::transform`, `log_base`). A `temporal` type is an x axis's, not a
    /// value scale.
    pub fn value_scale(&self) -> Result<ValueScale, Diagnostic> {
        Ok(match self.merged.continuous_type() {
            None | Some(ScaleType::Linear) => ValueScale::Linear,
            Some(ScaleType::Log) => ValueScale::Log { base: self.merged.log_base().copied().unwrap_or(10.0) },
            Some(ScaleType::Pow) => ValueScale::Pow { exponent: self.merged.pow_exponent().copied().unwrap_or(1.0) },
            Some(ScaleType::Sqrt) => ValueScale::Sqrt,
            Some(ScaleType::Symlog) => ValueScale::Symlog { constant: self.merged.symlog_constant().copied().unwrap_or(1.0) },
            Some(ScaleType::Temporal) => return Err(diag::err_axis_scale_invalid("`scale.continuous.type: temporal` is not a numeric scale, and a value axis takes one")),
        })
    }

    /// `scale.continuous.type`, by name; none where no rung sets it.
    pub fn continuous_scale(&self) -> Option<&'static str> {
        self.merged.continuous_type().map(|kind| match kind {
            ScaleType::Linear => "linear",
            ScaleType::Log => "log",
            ScaleType::Pow => "pow",
            ScaleType::Sqrt => "sqrt",
            ScaleType::Symlog => "symlog",
            ScaleType::Temporal => "temporal",
        })
    }

    /// `ticks.count`: `auto` stays the rule.
    pub fn ticks_count(&self) -> Option<&Engine<i64, Auto>> {
        self.merged.ticks_count()
    }

    /// `ticks.time_unit` by name (`auto` included) with `ticks.step`.
    pub fn tick_cadence(&self) -> Option<TickCadence> {
        let unit = self.merged.ticks_time_unit()?;
        let step = self.merged.ticks_step().map(|&step| step as f64);
        Some(TickCadence { unit: engine_unit_name(unit), step })
    }

    /// Whether any rung sets `ticks.step`, the `axis` and `axis_y` rungs a measure axis rejects included.
    pub fn any_ticks_step(&self) -> bool {
        self.rungs.find_map(|layer| layer.rung.sets_ticks_step().then_some(())).is_some()
    }

    /// `ticks.step` as Vega's `tickMinStep`: the floor a quantitative x's tick step never falls under.
    pub fn min_step(&self) -> Option<f64> {
        self.merged.ticks_step().map(|step| *step as f64)
    }

    /// Whether `ticks.step` is set.
    pub fn ticks_step_set(&self) -> bool {
        self.merged.ticks_step().is_some()
    }

    /// `labels.time_unit` by name, `auto` included.
    pub fn label_unit(&self) -> Option<String> {
        self.merged.labels_time_unit().map(engine_unit_name)
    }

    /// `labels.values`: the dates a label keeps.
    pub fn label_values(&self) -> Option<Vec<serde_json::Value>> {
        self.merged.labels_values().map(|dates| dates.0.iter().map(|date| date.as_json().clone()).collect())
    }

    /// The own keys redundant against what the other rungs answer: for each leaf an own rung sets,
    /// the merge with that rung dropped. Where the fallback is an `auto` rule, the leaf is
    /// restated when the rule decides the authored value: both rules the channel type decides
    /// (`labels.visible` draws, `labels.format` is `number` on a quantitative axis) need no data and no
    /// second bind. `ticks.count` and the other `auto` leaves are decided by the data, never equal to an authored one.
    pub fn restated(&self) -> Vec<Restated> {
        let mut out = Vec::new();
        let auto_number = |own: &NumberTimeFormatSpec, fallback: Option<&NumberTimeFormatSpec>| {
            fallback == Some(own)
                || self.channel == ChannelType::Quantitative
                    && matches!((own, fallback), (NumberTimeFormatSpec::Name(o), Some(NumberTimeFormatSpec::Name(f))) if o.as_str() == "number" && f.as_str() == "auto")
        };
        let auto_shown = |own: &Engine<bool, Auto>, fallback: Option<&Engine<bool, Auto>>| {
            fallback == Some(own) || matches!((own, fallback), (Engine::Value(true), Some(Engine::Rule(_))))
        };
        // Each own rung alone, and the rest merged without it.
        let own: Vec<_> = self.rungs.rungs().enumerate().filter(|(_, l)| l.own).map(|(i, l)| (l.rung.slot(), self.alone(l), self.without(i))).collect();
        redundant(&own, "labels.format", Merged::format, auto_number, &mut out);
        redundant(&own, "labels.visible", Merged::labels_visible, auto_shown, &mut out);
        redundant(&own, "grid.visible", Merged::grid_visible, equal, &mut out);
        redundant(&own, "grid.threshold.visible", Merged::threshold_visible, equal, &mut out);
        redundant(&own, "ticks.count", Merged::ticks_count, equal, &mut out);
        redundant(&own, "band_position", |m| m.band_position.as_ref(), equal, &mut out);
        redundant(&own, "scale.headroom", Merged::headroom, equal, &mut out);
        out
    }

    /// The axis title's `title.visible`.
    pub fn title_visible(&self) -> Option<&Engine<bool, Auto>> {
        self.merged.title_visible()
    }

    /// The chart's own `style.<slot>.title.visible: false`, as what `title.visible` merges to without it; `None` where that
    /// slot does not hide the title.
    pub fn title_hidden_by(&self, slot: &str) -> Option<Option<Engine<bool, Auto>>> {
        let (i, _) = self.rungs.rungs().enumerate().find(|(_, l)| l.own && l.rung.slot() == slot && self.alone(l).title_visible() == Some(&Engine::Value(false)))?;
        Some(self.without(i).title_visible().cloned())
    }

    /// Where a band sits within its step (0 to 1).
    pub fn band_position(&self) -> Option<f64> {
        self.merged.band_position
    }
}
