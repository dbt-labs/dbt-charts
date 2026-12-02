//! An axis slot's priority list: which style layers speak for an axis, in what
//! order, picked by the channel type the data gave it. Mirrors `_axis_layers` /
//! `_merge_axis_cascade` (`resolve/style/axis_cascade.py`) read top down:
//!
//! ```text
//! chart.<type>, chart.<axis>, chart.axis, <column's declared format>,
//! family.<type>, family.<axis>, family.axis, board.<type>, board.<axis>, board.axis
//! ```
//!
//! `<type>` is `axis_quantitative` for a quantitative channel, `axis_band` for a
//! nominal one and absent for a temporal one; `<axis>` is `axis_x` or `axis_y`. Only
//! `board.axis` is total; it ends the list. The computed `RulerFont` rung joins when a
//! font leaf is walked.

use board_model::primitives::{AffixRepeat, FormatConfig, Notation, SignPlacement, NumberTimeFormatSpec};
use board_model::rule::Auto;
use board_model::style::axis::{
    FillMode, LabelDates, AxisXStyle, AxisYStyle, BandAxisStyle, BaseAxisStyle, BaseScaleStyle, DomainBound, QuantitativeAxisStyle, ScaleType, TickValue, TimeUnit, XAxisType,
};
use diagnostic::{diag, refuse, Diagnostic};
use crate::bound::{TickCadence, ValueScale};
use crate::plot::zero::Setting;
use model_core::{Engine, Leaf, Patch, Spell, Tri};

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
/// without their nulls (`_full_model_as_overlay`), so a `null` there inherits.
pub(super) struct Layer<'a> {
    pub(super) rung: AxisRung<'a>,
    pub(super) overlay: bool,
    /// The chart's own tier: the rungs a restated key can be authored on.
    pub(super) own: bool,
}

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

    fn read<'s, T>(&'s self, leaf: impl FnOnce(&'s AxisRung<'a>) -> Tri<&'s T>) -> Tri<&'s T> {
        match leaf(&self.rung) {
            Tri::Null if self.overlay => Tri::Unset,
            read => read,
        }
    }

    fn format(&self) -> Tri<&NumberTimeFormatSpec> {
        self.read(AxisRung::labels_format)
    }

    /// One field of a block format. A block merges field by field over the blocks below
    /// it (`merge_onto_base` recurses into models); a name or a `null` below ends every
    /// field, since a block laid over a bare name replaces it whole.
    fn format_field<T>(&self, select: impl FnOnce(&Block) -> &Tri<T>) -> Tri<&T> {
        let format = self.format();
        let block = matches!(format, Tri::Value(NumberTimeFormatSpec::Block(_)));
        match crate::formats::block_leaf(format, select) {
            // The overlay's nulls are dropped at every depth, in a block's fields too.
            Tri::Null if self.overlay && block => Tri::Unset,
            field => field,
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

    fn labels_format(&self) -> Tri<&NumberTimeFormatSpec> {
        match self {
            AxisRung::Axis(p) => p.labels.format.as_ref(),
            AxisRung::X(p) => p.labels.label.format.as_ref(),
            AxisRung::Y(p) => p.labels.label.format.as_ref(),
            AxisRung::Quantitative(p) => p.base.labels.format.as_ref(),
            AxisRung::Band(p) => p.base.labels.format.as_ref(),
            AxisRung::Total(t) => absent(&t.labels.format),
            AxisRung::Column(f) => Tri::Value(f.as_ref()),
        }
    }

    fn labels_expr(&self) -> Tri<&String> {
        match self {
            AxisRung::Axis(p) => p.labels.expr.as_ref(),
            AxisRung::X(p) => p.labels.label.expr.as_ref(),
            AxisRung::Y(p) => p.labels.label.expr.as_ref(),
            AxisRung::Quantitative(p) => p.base.labels.expr.as_ref(),
            AxisRung::Band(p) => p.base.labels.expr.as_ref(),
            AxisRung::Total(t) => absent(&t.labels.expr),
            AxisRung::Column(_) => Tri::Unset,
        }
    }

    fn labels_tilt(&self) -> Tri<&board_model::style::axis::TiltIncrements> {
        match self {
            AxisRung::X(p) => p.labels.tilt_increments.as_ref(),
            _ => Tri::Unset,
        }
    }

    fn labels_clock(&self) -> Tri<&u32> {
        match self {
            AxisRung::X(p) => p.labels.clock.as_ref(),
            _ => Tri::Unset,
        }
    }

    fn labels_visible(&self) -> Tri<&Engine<bool, Auto>> {
        match self {
            AxisRung::Axis(p) => sparse(&p.labels.visible),
            AxisRung::X(p) => sparse(&p.labels.label.visible),
            AxisRung::Y(p) => sparse(&p.labels.label.visible),
            AxisRung::Quantitative(p) => sparse(&p.base.labels.visible),
            AxisRung::Band(p) => sparse(&p.base.labels.visible),
            AxisRung::Total(t) => Tri::Value(&t.labels.visible),
            AxisRung::Column(_) => Tri::Unset,
        }
    }

    fn title_visible(&self) -> Tri<&Engine<bool, Auto>> {
        match self {
            AxisRung::Axis(p) => sparse(&p.title.visible),
            AxisRung::X(p) => sparse(&p.title.visible),
            AxisRung::Y(p) => sparse(&p.title.visible),
            AxisRung::Quantitative(p) => sparse(&p.base.title.visible),
            AxisRung::Band(p) => sparse(&p.base.title.visible),
            AxisRung::Total(t) => Tri::Value(&t.title.visible),
            AxisRung::Column(_) => Tri::Unset,
        }
    }

    /// The rung's tick visibility: only an x axis's own slot holds the `auto` rule.
    fn ticks_visible(&self) -> Tri<&TicksShown> {
        let shown = |visible: &bool| -> &'static TicksShown { if *visible { &TicksShown::Yes } else { &TicksShown::No } };
        match self {
            AxisRung::Axis(p) => map(sparse(&p.ticks.visible), shown),
            AxisRung::X(p) => match sparse(&p.ticks.visible) {
                Tri::Value(Engine::Value(visible)) => Tri::Value(shown(visible)),
                Tri::Value(Engine::Rule(_)) => Tri::Value(&TicksShown::Auto),
                Tri::Null => Tri::Null,
                Tri::Unset => Tri::Unset,
            },
            AxisRung::Y(p) => map(sparse(&p.ticks.visible), shown),
            AxisRung::Quantitative(p) => map(sparse(&p.base.ticks.visible), shown),
            AxisRung::Band(p) => map(sparse(&p.base.ticks.visible), shown),
            AxisRung::Total(t) => Tri::Value(shown(&t.ticks.visible)),
            AxisRung::Column(_) => Tri::Unset,
        }
    }

    fn grid_visible(&self) -> Tri<&bool> {
        match self {
            AxisRung::Axis(p) => sparse(&p.grid.visible),
            AxisRung::X(p) => sparse(&p.grid.visible),
            AxisRung::Y(p) => sparse(&p.grid.visible),
            AxisRung::Quantitative(p) => sparse(&p.base.grid.visible),
            AxisRung::Band(p) => sparse(&p.base.grid.visible),
            AxisRung::Total(t) => Tri::Value(&t.grid.visible),
            AxisRung::Column(_) => Tri::Unset,
        }
    }

    fn threshold_visible(&self) -> Tri<&bool> {
        match self {
            AxisRung::Axis(p) => sparse(&p.grid.threshold.visible),
            AxisRung::X(p) => sparse(&p.grid.threshold.visible),
            AxisRung::Y(p) => sparse(&p.grid.threshold.visible),
            AxisRung::Quantitative(p) => sparse(&p.base.grid.threshold.visible),
            AxisRung::Band(p) => sparse(&p.base.grid.threshold.visible),
            AxisRung::Total(t) => Tri::Value(&t.grid.threshold.visible),
            AxisRung::Column(_) => Tri::Unset,
        }
    }

    /// The rung's `scale` block, with an x scale's own `x_reverse`.
    fn scale(&self) -> Tri<Scale<'_>> {
        fn patch(scale: &Tri<Patch<BaseScaleStyle>>) -> Tri<Scale<'_>> {
            map(scale.as_ref(), |base| Scale::Patch(base, None))
        }
        match self {
            AxisRung::Axis(p) => patch(&p.scale),
            AxisRung::X(p) => map(p.scale.as_ref(), |x| Scale::Patch(&x.base, Some(&x.x_reverse))),
            AxisRung::Y(p) => patch(&p.scale),
            AxisRung::Quantitative(p) => patch(&p.base.scale),
            AxisRung::Band(p) => patch(&p.base.scale),
            AxisRung::Total(t) => map(absent(&t.scale), Scale::Total),
            AxisRung::Column(_) => Tri::Unset,
        }
    }

    fn ticks_count(&self) -> Tri<&Engine<i64, Auto>> {
        match self {
            AxisRung::Axis(p) => p.ticks.rest.count.as_ref(),
            AxisRung::X(p) => p.ticks.rest.count.as_ref(),
            AxisRung::Y(p) => p.ticks.rest.count.as_ref(),
            AxisRung::Quantitative(p) => p.base.ticks.rest.count.as_ref(),
            AxisRung::Band(p) => p.base.ticks.rest.count.as_ref(),
            AxisRung::Total(t) => absent(&t.ticks.rest.count),
            AxisRung::Column(_) => Tri::Unset,
        }
    }

    fn x_type(&self) -> Tri<&Engine<XAxisType, Auto>> {
        match self {
            AxisRung::X(p) => p.r#type.as_ref(),
            _ => Tri::Unset,
        }
    }

    fn time_unit(&self) -> Tri<&Engine<TimeUnit, Auto>> {
        match self {
            AxisRung::X(p) => p.time_unit.as_ref(),
            _ => Tri::Unset,
        }
    }

    fn fiscal_start(&self) -> Tri<&u32> {
        match self {
            AxisRung::X(p) => p.fiscal_year_start_month.as_ref().map_or(Tri::Unset, Tri::Value),
            _ => Tri::Unset,
        }
    }

    fn fill(&self) -> Tri<&FillMode> {
        match self {
            AxisRung::X(p) => p.fill.as_ref().map_or(Tri::Unset, Tri::Value),
            _ => Tri::Unset,
        }
    }

    fn ticks_time_unit(&self) -> Tri<&Engine<TimeUnit, Auto>> {
        match self {
            AxisRung::X(p) => p.ticks.time_unit.as_ref(),
            _ => Tri::Unset,
        }
    }

    fn ticks_step(&self) -> Tri<&i64> {
        match self {
            AxisRung::X(p) => p.ticks.rest.step.as_ref(),
            _ => Tri::Unset,
        }
    }

    fn labels_time_unit(&self) -> Tri<&Engine<TimeUnit, Auto>> {
        match self {
            AxisRung::X(p) => p.labels.time_unit.as_ref(),
            _ => Tri::Unset,
        }
    }

    fn labels_values(&self) -> Tri<&LabelDates> {
        match self {
            AxisRung::X(p) => p.labels.values.as_ref(),
            _ => Tri::Unset,
        }
    }

    /// An x leaf that decides a time or ordinal x ahead of the data (production's x-type law
    /// reads `type` and `time_unit`), or labels one. A forced `nominal` type is never read: no bind draws it yet. A `time_unit` of `none` is read
    /// ([`AxisLadder::time_unit_none`]), so it is not unwalked.
    fn x_type_leaf(&self, reads_x_type: bool, reads_time_leaves: bool) -> Option<&'static str> {
        let AxisRung::X(p) = self else { return None };
        [
            ("type", !reads_x_type && !matches!(p.r#type, Tri::Unset)),
            ("ticks.time_unit", !reads_time_leaves && !matches!(p.ticks.time_unit, Tri::Unset)),
            ("labels.time_unit", !reads_time_leaves && !matches!(p.labels.time_unit, Tri::Unset)),
            ("labels.values", !reads_time_leaves && !matches!(p.labels.values, Tri::Unset)),
        ]
        .into_iter()
        .find_map(|(name, set)| set.then_some(name))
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

    /// `_axis_layers`'s band position reads `is not None`: an authored `null` falls
    /// through to the next band slot, where a patch's `null` ends every other leaf's walk.
    fn band_position(&self) -> Tri<&f64> {
        match self {
            AxisRung::Band(p) => match &p.band_position {
                Tri::Value(v) => Tri::Value(v),
                Tri::Null | Tri::Unset => Tri::Unset,
            },
            _ => Tri::Unset,
        }
    }
}

fn map<T, U>(tri: Tri<T>, f: impl FnOnce(T) -> U) -> Tri<U> {
    match tri {
        Tri::Value(value) => Tri::Value(f(value)),
        Tri::Null => Tri::Null,
        Tri::Unset => Tri::Unset,
    }
}

/// A rung's `scale` block: a tier's patch or the total's value.
enum Scale<'a> {
    Patch(&'a Patch<BaseScaleStyle>, Option<&'a Tri<bool>>),
    Total(&'a BaseScaleStyle),
}

impl<'a> Scale<'a> {
    fn headroom(&self) -> Tri<&'a f64> {
        match self {
            Scale::Patch(p, _) => p.headroom.as_ref(),
            Scale::Total(t) => absent(&t.headroom),
        }
    }

    /// `scale.round` as this rung sets it.
    fn round(&self) -> Tri<&'a bool> {
        match self {
            Scale::Patch(p, _) => p.round.as_ref(),
            Scale::Total(t) => absent(&t.round),
        }
    }

    /// An x scale's `x_reverse` as this rung sets it.
    fn x_reverse(&self) -> Tri<&'a bool> {
        match self {
            Scale::Patch(_, Some(x_reverse)) => x_reverse.as_ref(),
            Scale::Patch(_, None) | Scale::Total(_) => Tri::Unset,
        }
    }

    /// `scale.nice` as this rung sets it.
    fn nice(&self) -> Tri<&'a bool> {
        match self {
            Scale::Patch(p, _) => p.nice.as_ref(),
            Scale::Total(t) => absent(&t.nice),
        }
    }

    /// `scale.values` as this rung sets it.
    fn values(&self) -> Tri<&'a Vec<TickValue>> {
        match self {
            Scale::Patch(p, _) => p.values.as_ref(),
            Scale::Total(t) => absent(&t.values),
        }
    }

    /// The unified `scale.padding` as this rung sets it.
    fn padding(&self) -> Tri<&'a f64> {
        match self {
            Scale::Patch(p, _) => p.padding.as_ref(),
            Scale::Total(t) => absent(&t.padding),
        }
    }

    /// `scale.continuous.zero` as this rung sets it.
    fn zero(&self) -> Tri<&'a Engine<bool, Auto>> {
        match self {
            Scale::Patch(p, _) => match &p.continuous {
                Tri::Value(c) => c.zero.as_ref(),
                Tri::Null => Tri::Null,
                Tri::Unset => Tri::Unset,
            },
            Scale::Total(t) => t.continuous.as_ref().map_or(Tri::Unset, |c| absent(&c.zero)),
        }
    }

    /// One end of `scale.continuous.domain` as this rung sets it: the ends merge one by one.
    fn domain_end(&self, max: bool) -> Tri<&'a DomainBound> {
        match self {
            Scale::Patch(p, _) => match &p.continuous {
                Tri::Value(c) => match &c.domain {
                    Tri::Value(d) => (if max { &d.max } else { &d.min }).as_ref(),
                    Tri::Null => Tri::Null,
                    Tri::Unset => Tri::Unset,
                },
                Tri::Null => Tri::Null,
                Tri::Unset => Tri::Unset,
            },
            Scale::Total(t) => t
                .continuous
                .as_ref()
                .and_then(|c| c.domain.as_ref())
                .map_or(Tri::Unset, |d| absent(if max { &d.max } else { &d.min })),
        }
    }

    /// `scale.continuous.type` as this rung sets it.
    fn continuous_type(&self) -> Tri<&'a ScaleType> {
        match self {
            Scale::Patch(p, _) => match &p.continuous {
                Tri::Value(c) => c.r#type.as_ref(),
                Tri::Null => Tri::Null,
                Tri::Unset => Tri::Unset,
            },
            Scale::Total(t) => t.continuous.as_ref().map_or(Tri::Unset, |c| absent(&c.r#type)),
        }
    }

    /// `scale.continuous.log.base` as this rung sets it.
    fn log_base(&self) -> Tri<&'a f64> {
        match self {
            Scale::Patch(p, _) => match &p.continuous {
                Tri::Value(c) => match &c.log {
                    Tri::Value(log) => log.base.as_ref(),
                    Tri::Null => Tri::Null,
                    Tri::Unset => Tri::Unset,
                },
                Tri::Null => Tri::Null,
                Tri::Unset => Tri::Unset,
            },
            Scale::Total(t) => t.continuous.as_ref().and_then(|c| c.log.as_ref()).map_or(Tri::Unset, |log| absent(&log.base)),
        }
    }

    /// `scale.continuous.pow.exponent` as this rung sets it.
    fn pow_exponent(&self) -> Tri<&'a f64> {
        match self {
            Scale::Patch(p, _) => match &p.continuous {
                Tri::Value(c) => match &c.pow {
                    Tri::Value(pow) => pow.exponent.as_ref(),
                    Tri::Null => Tri::Null,
                    Tri::Unset => Tri::Unset,
                },
                Tri::Null => Tri::Null,
                Tri::Unset => Tri::Unset,
            },
            Scale::Total(t) => t.continuous.as_ref().and_then(|c| c.pow.as_ref()).map_or(Tri::Unset, |pow| absent(&pow.exponent)),
        }
    }

    /// `scale.continuous.symlog.constant` as this rung sets it.
    fn symlog_constant(&self) -> Tri<&'a f64> {
        match self {
            Scale::Patch(p, _) => match &p.continuous {
                Tri::Value(c) => match &c.symlog {
                    Tri::Value(symlog) => symlog.constant.as_ref(),
                    Tri::Null => Tri::Null,
                    Tri::Unset => Tri::Unset,
                },
                Tri::Null => Tri::Null,
                Tri::Unset => Tri::Unset,
            },
            Scale::Total(t) => t.continuous.as_ref().and_then(|c| c.symlog.as_ref()).map_or(Tri::Unset, |symlog| absent(&symlog.constant)),
        }
    }

    /// The `scale.continuous` leaf no walk reads yet; `reads_value_leaves` says whether this axis's
    /// family reads `zero`, `domain` and the scale type (a y axis, and a quantitative x).
    fn unwalked_continuous(&self, reads_value_leaves: bool, reads_dates: bool) -> Option<&'static str> {
        match self {
            Scale::Patch(p, _) => match &p.continuous {
                Tri::Unset => None,
                Tri::Null => Some("scale.continuous"),
                Tri::Value(c) => [
                    ("scale.continuous.domain", matches!(&c.domain, Tri::Value(d) if !reads_value_leaves && !reads_dates || tri_value(d.min.as_ref()).is_some() != tri_value(d.max.as_ref()).is_some()) || matches!(c.domain, Tri::Null)),
                ]
                .into_iter()
                .find_map(|(name, set)| set.then_some(name)),
            },
            Scale::Total(t) => t.continuous.as_ref().and_then(|c| {
                [
                    ("scale.continuous.domain", c.domain.as_ref().is_some_and(|d| !reads_value_leaves && !reads_dates || d.min.is_some() != d.max.is_some())),
                ]
                .into_iter()
                .find_map(|(name, set)| set.then_some(name))
            }),
        }
    }

    fn unwalked_leaf(&self, reads_value_leaves: bool, reads_values: bool, reads_dates: bool, reads_padding: bool) -> Option<&'static str> {
        let padded = |padding: Option<&f64>| !reads_padding && padding.is_some_and(|p| *p != 0.0);
        match self {
            Scale::Patch(p, _) => [
                ("scale.padding", padded(match &p.padding {
                    Tri::Value(padding) => Some(padding),
                    Tri::Null | Tri::Unset => None,
                })),
                ("scale.values", !reads_values && !matches!(p.values, Tri::Unset)),
            ],
            Scale::Total(t) => [
                ("scale.padding", padded(t.padding.as_ref())),
                ("scale.values", !reads_values && t.values.is_some()),
            ],
        }
        .into_iter()
        .find_map(|(name, set)| set.then_some(name))
        .or_else(|| self.unwalked_continuous(reads_value_leaves, reads_dates))
    }
}

/// A time unit setting's name as authored: a grain, `none` or a time part, or `auto`.
fn engine_unit_name(unit: &Engine<TimeUnit, Auto>) -> String {
    match unit {
        Engine::Value(unit) => unit.as_str().to_string(),
        Engine::Rule(_) => "auto".to_string(),
    }
}

/// A domain's bounds when both are numbers: production's `numeric_domain_bounds`. An open end
/// has no number yet, so a one-sided domain is not numeric.
fn numeric(min: Option<&DomainBound>, max: Option<&DomainBound>) -> Option<(f64, f64)> {
    match (min, max) {
        (Some(DomainBound::Number(low)), Some(DomainBound::Number(high))) => Some((*low, *high)),
        _ => None,
    }
}

/// Whether a chart's own `axis_y` pins a numeric `scale.continuous.domain` that runs backwards (`domain: [6, 1]`, a
/// rank where 1 is best): `_runs_backwards`.
pub fn runs_backwards(axis_y: Option<&Patch<AxisYStyle>>) -> bool {
    let Some(Tri::Value(scale)) = axis_y.map(|axis| &axis.scale) else { return false };
    let Tri::Value(continuous) = &scale.continuous else { return false };
    let Tri::Value(domain) = &continuous.domain else { return false };
    numeric(tri_value(domain.min.as_ref()), tri_value(domain.max.as_ref())).is_some_and(|(low, high)| low > high)
}

fn tri_value<T>(tri: Tri<T>) -> Option<T> {
    match tri {
        Tri::Value(v) => Some(v),
        Tri::Null | Tri::Unset => None,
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
    /// The axis draws its labels and tick marks whatever their `visible` says (a hidden tick set is zero long): a faceted
    /// heatmap's y axis never reads it.
    pub(super) ignores_visibility: bool,
    /// The axis belongs to a horizontal bar, whose category axis (`axis_x`) stands on a left or right edge and whose value axis
    /// (`axis_y`) runs along the top or bottom.
    pub(crate) horizontal_bar: bool,
    /// The domain an outlier's tear bakes onto the axis (`_bake_measure_domain`): it seats only the ends the author left open.
    baked_domain: Option<[DomainBound; 2]>,
}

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
        let rungs = tier(&tiers.own)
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
        Ok(Self {
            axis,
            channel,
            rungs: Ladder::new(rungs),
            ignores_visibility: false,
            horizontal_bar: false,
            baked_domain: None,
        })
    }

    fn field<T>(&self, select: impl Fn(&Block) -> &Tri<T>) -> Option<&T> {
        self.rungs.walk(|layer| layer.format_field(&select))
    }

    /// The format the chart's own `axis_x` or `axis_y` sets, alone: `auto` is the default, not a choice, and no
    /// other rung of the cascade speaks (`_measure_tooltip_format` reads `primary.axis_y`).
    pub fn own_axis_format(axis: AxisName, tiers: &Tiers<'a>) -> Option<AuthoredFormat> {
        let rung = match axis {
            AxisName::X => AxisRung::X(tiers.own.axis_x?),
            AxisName::Y => AxisRung::Y(tiers.own.axis_y?),
        };
        let only = Self {
            axis,
            channel: ChannelType::Quantitative,
            rungs: Ladder::new(vec![Layer::patch(rung).owned()]),
            ignores_visibility: false,
            horizontal_bar: false,
            baked_domain: None,
        };
        match only.rungs.walk(Layer::format)? {
            NumberTimeFormatSpec::Name(name) if name.as_str() == "auto" => None,
            _ => only.labels_format(),
        }
    }

    /// The authored `labels.expr`, as walked: the first rung that sets one.
    pub fn labels_expr(&self) -> Option<&String> {
        self.rungs.walk(|layer| layer.read(AxisRung::labels_expr))
    }

    /// The tick label format: the first rung that sets one. A name or bare spec is one
    /// value; a block is walked field by field. `auto` is decided here from the channel
    /// type: the bounded SI `number` on a quantitative axis, no format on any other, whose
    /// labels name themselves.
    pub fn labels_format(&self) -> Option<AuthoredFormat> {
        Some(match self.rungs.walk(Layer::format)? {
            NumberTimeFormatSpec::Name(name) if name.as_str() == "auto" => {
                return (self.channel == ChannelType::Quantitative)
                    .then(|| AuthoredFormat::named("number"));
            }
            NumberTimeFormatSpec::Name(name) => AuthoredFormat::named(name.as_str()),
            NumberTimeFormatSpec::Block(_) => AuthoredFormat {
                spec: self
                    .field(|b| &b.spec)
                    .cloned()
                    .filter(|spec| !spec.is_empty()),
                prefix: self.field(|b| &b.prefix).cloned(),
                suffix: self.field(|b| &b.suffix).cloned(),
                notation: self.field(|b| &b.notation).map(|n| match n {
                    Notation::Analytic => formats::Notation::Analytic,
                    Notation::Narrative => formats::Notation::Narrative,
                }),
                sign_placement: self.field(|b| &b.sign_placement).map(|p| match p {
                    SignPlacement::AfterPrefix => formats::SignPlacement::AfterPrefix,
                    SignPlacement::BeforePrefix => formats::SignPlacement::BeforePrefix,
                }),
                repeat: self.field(|b| &b.repeat).map(|r| match r {
                    AffixRepeat::Anchor => formats::Repeat::Anchor,
                    AffixRepeat::Every => formats::Repeat::Every,
                }),
            },
        })
    }

    /// Whether the walked `labels.format` is authored: anything but `auto`, which the range frame's end labels replace with their own rule.
    pub fn labels_format_authored(&self) -> bool {
        match self.rungs.walk(Layer::format) {
            None => false,
            Some(NumberTimeFormatSpec::Name(name)) => name.as_str() != "auto",
            Some(NumberTimeFormatSpec::Block(_)) => true,
        }
    }

    /// Whether the labels show, as walked: `auto` stays `Engine::Rule`, which Python's
    /// `unset_autos` (part of `_finalize_style`'s derived tail) turns into unset later.
    pub fn labels_visible(&self) -> Option<&Engine<bool, Auto>> {
        self.rungs
            .walk(|layer| layer.read(AxisRung::labels_visible))
    }

    /// Whether the ticks draw, as walked: `auto` on an x axis stays the rule.
    pub fn ticks_shown(&self) -> Option<TicksShown> {
        self.rungs.walk(|layer| layer.read(AxisRung::ticks_visible)).copied()
    }

    /// Whether the grid draws, and with it the zero and unity threshold rules.
    pub fn grid_visible(&self) -> Option<bool> {
        self.rungs.walk(|layer| layer.read(AxisRung::grid_visible)).copied()
    }

    /// Whether the grid's threshold rule draws where the axis crosses zero or one.
    pub fn threshold_visible(&self) -> Option<bool> {
        self.rungs
            .walk(|layer| layer.read(AxisRung::threshold_visible))
            .copied()
    }

    /// `scale.headroom`, as walked.
    pub fn headroom(&self) -> Option<f64> {
        self.rungs
            .walk(|layer| layer.read(|rung| match rung.scale() {
                Tri::Value(scale) => scale.headroom(),
                Tri::Null => Tri::Null,
                Tri::Unset => Tri::Unset,
            }))
            .copied()
    }

    /// `scale.round`, as walked: whether the scale rounds each position it yields to a pixel.
    pub fn round(&self) -> bool {
        self.rungs
            .walk(|layer| layer.read(|rung| match rung.scale() {
                Tri::Value(scale) => scale.round(),
                Tri::Null => Tri::Null,
                Tri::Unset => Tri::Unset,
            }))
            .is_some_and(|round| *round)
    }

    /// `scale.x_reverse`, as walked: a horizontal bar's value axis runs from its high end (`horizontal.rs`); every other family draws it as if unset.
    pub fn x_reverse(&self) -> bool {
        self.rungs
            .walk(|layer| layer.read(|rung| match rung.scale() {
                Tri::Value(scale) => scale.x_reverse(),
                Tri::Null => Tri::Null,
                Tri::Unset => Tri::Unset,
            }))
            .is_some_and(|reversed| *reversed)
    }

    /// `scale.nice`, as walked: an authored bool forces the scale's rounding on or off.
    pub fn nice(&self) -> Option<bool> {
        self.rungs
            .walk(|layer| layer.read(|rung| match rung.scale() {
                Tri::Value(scale) => scale.nice(),
                Tri::Null => Tri::Null,
                Tri::Unset => Tri::Unset,
            }))
            .copied()
    }

    /// `scale.values`, as walked: the authored ladder, read as floats (`_authored_tick_ladder`'s `float(v)`:
    /// numbers, booleans and numeric text).
    pub fn values(&self) -> Result<Option<Vec<f64>>, Diagnostic> {
        let walked = self.rungs.walk(|layer| layer.read(|rung| match rung.scale() {
            Tri::Value(scale) => scale.values(),
            Tri::Null => Tri::Null,
            Tri::Unset => Tri::Unset,
        }));
        walked
            .map(|values| {
                values
                    .iter()
                    .map(|value| match value.as_json() {
                        serde_json::Value::Number(n) => Ok(n.as_f64().expect("serde_json numbers read as f64 without arbitrary precision")),
                        serde_json::Value::Bool(b) => Ok(f64::from(u8::from(*b))),
                        serde_json::Value::String(text) => text
                            .trim()
                            .parse()
                            .map_err(|_| Diagnostic::raised_by_resolve(format!("ValueError: could not convert string to float: {}", diagnostic::py_str_repr(text)))),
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

    /// `scale.padding`, as walked: the share of a step a point scale keeps outside its first and
    /// last category. Only a 0 ever reaches here, as [`Self::unwalked_leaf`] refuses any other.
    pub fn padding(&self) -> Option<f64> {
        self.rungs
            .walk(|layer| layer.read(|rung| match rung.scale() {
                Tri::Value(scale) => scale.padding(),
                Tri::Null => Tri::Null,
                Tri::Unset => Tri::Unset,
            }))
            .copied()
    }

    /// The walked `labels.tilt_increments`: the angles the tilt remedy walks, `None` where no rung sets them.
    pub(crate) fn tilt_increments(&self) -> Option<Vec<f64>> {
        self.rungs.walk(|layer| layer.read(AxisRung::labels_tilt)).map(|angles| angles.0.clone())
    }

    /// Whether the walked `labels.clock` is 24: a sub-day axis words its clock in 24-hour numerals.
    pub fn hours24(&self) -> bool {
        self.rungs.walk(|layer| layer.read(AxisRung::labels_clock)) == Some(&24)
    }

    /// Whether the walked `time_unit` is `none`: production's continuous temporal axis, authored.
    pub fn time_unit_none(&self) -> bool {
        self.time_unit() == Some("none")
    }

    /// The walked `time_unit` as the x-type law reads it (`XAxis::time_unit`): the authored grain, a time part or `none`.
    /// `auto` is no authored unit.
    pub fn time_unit(&self) -> Option<&'static str> {
        match self.rungs.walk(|layer| layer.read(AxisRung::time_unit)) {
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

    /// The walked `type`, as the x-type law reads it (`XAxis::raw_type`): `auto` is authored.
    pub fn x_type(&self) -> Option<&'static str> {
        let walked = self.rungs.walk(|layer| layer.read(AxisRung::x_type));
        let authored = walked.map(|walked| match walked {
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

    /// How the walked `fill` synthesizes a missing time bucket: `null` unless the axis sets it.
    pub fn fill_mode(&self) -> FillMode {
        self.rungs.walk(|layer| layer.read(AxisRung::fill)).copied().unwrap_or(FillMode::Null)
    }

    /// The walked `fiscal_year_start_month`: the month a fiscal year opens in, `None` for a calendar year.
    pub fn fiscal_start(&self) -> Option<crate::bound::Month> {
        let walked = self.rungs.walk(|layer| layer.read(AxisRung::fiscal_start))?;
        let month = crate::bound::Month::new(u8::try_from(*walked).expect("the model bounds the fiscal start month to 1..=12")).expect("the model bounds the fiscal start month to 1..=12");
        (month.get() != 1).then_some(month)
    }

    /// Whether a `time_unit` is walked at all, `none` and `auto` included: `bar.py`'s
    /// `ax_merged.time_unit is not None`, which buckets a bar's x and keeps it vertical.
    pub fn time_unit_set(&self) -> bool {
        self.rungs.walk(|layer| layer.read(AxisRung::time_unit)).is_some()
    }

    /// `scale.continuous.zero`, as walked: `auto` is authored, absent is `None`.
    pub fn zero_setting(&self) -> Option<Setting> {
        let walked = self.rungs.walk(|layer| layer.read(|rung| match rung.scale() {
            Tri::Value(scale) => scale.zero(),
            Tri::Null => Tri::Null,
            Tri::Unset => Tri::Unset,
        }));
        walked.map(|zero| match zero {
            Engine::Value(value) => Setting::Value(*value),
            Engine::Rule(_) => Setting::Auto,
        })
    }

    /// Whether the walked `scale.continuous.domain` has a bound that is not a number. A family that reads
    /// the domain as Vega's scale does (a bound through JS `Number`) cannot draw it; the others read it as
    /// unset, as production's `numeric_domain_bounds` does.
    pub fn domain_has_text(&self) -> bool {
        [false, true].into_iter().any(|max| matches!(self.domain_end(max), Some(DomainBound::Text(_))))
    }

    /// The walked `scale.continuous.domain` as authored, `[low, high]`, with an unset end as `null`.
    pub fn domain_text(&self) -> String {
        let end = |max| match self.domain_end(max) {
            Some(DomainBound::Number(number)) => number.to_string(),
            Some(DomainBound::Text(text)) => text.clone(),
            None => "null".to_string(),
        };
        format!("[{}, {}]", end(false), end(true))
    }

    /// Whether any `scale.continuous.domain` end is walked: production's gate on the x axis' scale reads it set.
    pub fn domain_set(&self) -> bool {
        self.domain_end(false).is_some() || self.domain_end(true).is_some()
    }

    /// Whether the walked `scale.continuous.domain` pins one end and leaves the other open.
    pub fn domain_open_end(&self) -> bool {
        self.domain_end(false).is_some() != self.domain_end(true).is_some()
    }

    /// One end of the walked `scale.continuous.domain`: the ends merge one by one.
    fn domain_end(&self, max: bool) -> Option<&DomainBound> {
        let walked = self.rungs.walk(|layer| layer.read(|rung| match rung.scale() {
            Tri::Value(scale) => scale.domain_end(max),
            Tri::Null => Tri::Null,
            Tri::Unset => Tri::Unset,
        }));
        walked.or_else(|| self.baked_domain.as_ref().map(|baked| &baked[usize::from(max)]))
    }

    /// Bakes `(low, high)` onto the axis where the author left an end open (`_bake_measure_domain`).
    pub fn bake_domain(&mut self, (low, high): (f64, f64)) {
        self.baked_domain = Some([DomainBound::Number(low), DomainBound::Number(high)]);
    }

    /// The authored numeric `scale.continuous.domain`, as walked; a bound that is not a number reads as
    /// no domain.
    pub fn domain(&self) -> Option<(f64, f64)> {
        numeric(self.domain_end(false), self.domain_end(true))
    }

    /// The walked `scale.continuous.domain` of a temporal x axis as its two ends in days (`authored_day_domain`): a number
    /// is milliseconds, a text an ISO date. `family` heads the error a text that names no date raises.
    pub fn day_domain(&self, family: &str) -> Result<Option<(f64, f64)>, Diagnostic> {
        let day = |bound: &DomainBound| match bound {
            DomainBound::Number(ms) => Ok(ms / 864e5),
            DomainBound::Text(text) => crate::time_axis::date_text_day(text).ok_or_else(|| Diagnostic::refused(refuse!("a {family} x axis whose `scale.continuous.domain` names no ISO date is not supported"))),
        };
        match (self.domain_end(false), self.domain_end(true)) {
            (Some(low), Some(high)) => Ok(Some((day(low)?, day(high)?))),
            (None, None) => Ok(None),
            _ => Err(diag::err_internal(format!("a {family} x axis reached `day_domain` with a one-sided `scale.continuous.domain`, which `unwalked_leaf` refuses first"))),
        }
    }

    /// The continuous scale type of a value axis, `scale.continuous.type` walked with the parameter its
    /// type reads (`log.base`, `pow.exponent`, `symlog.constant`) beside it. An unset parameter takes
    /// d3-scale's default (`scaleLog` base 10, `scalePow` exponent 1, `scaleSymlog` constant 1), as
    /// production does (`AxisStyle::transform`, `log_base`). A `temporal` type is an x axis's, not a
    /// value scale.
    pub fn value_scale(&self) -> Result<ValueScale, Diagnostic> {
        macro_rules! walked {
            ($leaf:ident) => {
                self.rungs.walk(|layer| {
                    layer.read(|rung| match rung.scale() {
                        Tri::Value(scale) => scale.$leaf(),
                        Tri::Null => Tri::Null,
                        Tri::Unset => Tri::Unset,
                    })
                })
            };
        }
        Ok(match walked!(continuous_type) {
            None | Some(ScaleType::Linear) => ValueScale::Linear,
            Some(ScaleType::Log) => ValueScale::Log { base: walked!(log_base).copied().unwrap_or(10.0) },
            Some(ScaleType::Pow) => ValueScale::Pow { exponent: walked!(pow_exponent).copied().unwrap_or(1.0) },
            Some(ScaleType::Sqrt) => ValueScale::Sqrt,
            Some(ScaleType::Symlog) => ValueScale::Symlog { constant: walked!(symlog_constant).copied().unwrap_or(1.0) },
            Some(ScaleType::Temporal) => return Err(Diagnostic::refused(refuse!("a value axis with `scale.continuous.type: temporal` is not supported"))),
        })
    }

    /// The walked `scale.continuous.type`, by name; none where no rung sets it.
    pub fn continuous_scale(&self) -> Option<&'static str> {
        let walked = self.rungs.walk(|layer| {
            layer.read(|rung| match rung.scale() {
                Tri::Value(scale) => scale.continuous_type(),
                Tri::Null => Tri::Null,
                Tri::Unset => Tri::Unset,
            })
        });
        walked.map(|kind| match kind {
            ScaleType::Linear => "linear",
            ScaleType::Log => "log",
            ScaleType::Pow => "pow",
            ScaleType::Sqrt => "sqrt",
            ScaleType::Symlog => "symlog",
            ScaleType::Temporal => "temporal",
        })
    }

    /// `ticks.count`, as walked: `auto` stays the rule.
    pub fn ticks_count(&self) -> Option<&Engine<i64, Auto>> {
        self.rungs.walk(|layer| layer.read(AxisRung::ticks_count))
    }

    /// The walked `ticks.time_unit` by name (`auto` included) with the walked `ticks.step`.
    pub fn tick_cadence(&self) -> Option<TickCadence> {
        let unit = self.rungs.walk(|layer| layer.read(AxisRung::ticks_time_unit))?;
        let step = self.rungs.walk(|layer| layer.read(AxisRung::ticks_step)).map(|&step| step as f64);
        Some(TickCadence { unit: engine_unit_name(unit), step })
    }

    /// Whether any rung sets `ticks.step`, the `axis` and `axis_y` rungs a measure axis rejects included.
    pub fn any_ticks_step(&self) -> bool {
        self.rungs.find_map(|layer| layer.rung.sets_ticks_step().then_some(())).is_some()
    }

    /// The walked `ticks.step` as Vega's `tickMinStep`: the floor a quantitative x's tick step never falls under.
    pub fn min_step(&self) -> Option<f64> {
        self.rungs.walk(|layer| layer.read(AxisRung::ticks_step)).map(|step| *step as f64)
    }

    /// Whether the walked `ticks.step` is set.
    pub fn ticks_step_set(&self) -> bool {
        self.rungs.walk(|layer| layer.read(AxisRung::ticks_step)).is_some()
    }

    /// The walked `labels.time_unit` by name, `auto` included.
    pub fn label_unit(&self) -> Option<String> {
        self.rungs.walk(|layer| layer.read(AxisRung::labels_time_unit)).map(engine_unit_name)
    }

    /// The walked `labels.values`: the dates a label keeps.
    pub fn label_values(&self) -> Option<Vec<serde_json::Value>> {
        self.rungs.walk(|layer| layer.read(AxisRung::labels_values)).map(|dates| dates.0.iter().map(|date| date.as_json().clone()).collect())
    }

    /// The first `scale` leaf other than `headroom` that a rung sets, by name, or `ticks.step`,
    /// or an x leaf of a time or ordinal axis (`type`, `time_unit`, the tick and
    /// label grains, `labels.values`).
    /// No walk reads them yet, so a family that reads the axis refuses a chart that sets one.
    /// A `padding` of 0 pads nothing on any scale, so it is not counted.
    pub fn unwalked_leaf(&self, reads_value_leaves: bool, reads_x_type: bool, reads_step: bool, reads_dates: bool, reads_padding: bool) -> Option<&'static str> {
        self.rungs.find_map(|layer| {
            // A non-numeric x axis of a family that runs the x gates reads its tick step and grains
            // (`check_x`): a step without its unit, a grain on an axis that has none, are production's errors.
            let reads_time_leaves = self.axis == AxisName::X;
            if layer.rung.sets_ticks_step() && !(reads_time_leaves && reads_step && matches!(layer.rung, AxisRung::X(_))) {
                return Some("ticks.step");
            }
            if let Some(leaf) = layer.rung.x_type_leaf(reads_x_type, reads_time_leaves) {
                return Some(leaf);
            }
            match layer.rung.scale() {
                Tri::Value(scale) => scale.unwalked_leaf(reads_value_leaves, self.axis == AxisName::X || reads_value_leaves, reads_dates && self.axis == AxisName::X, self.axis != AxisName::X || reads_padding),
                Tri::Null | Tri::Unset => None,
            }
        })
    }

    /// The own keys redundant against what the other rungs answer: for each leaf an own rung sets,
    /// the same walk with that rung dropped. Where the fallback is an `auto` rule, the leaf is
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
        self.redundant("labels.format", Layer::format, auto_number, &mut out);
        self.redundant("labels.visible", |l| l.read(AxisRung::labels_visible), auto_shown, &mut out);
        self.redundant("grid.visible", |l| l.read(AxisRung::grid_visible), equal, &mut out);
        self.redundant("grid.threshold.visible", |l| l.read(AxisRung::threshold_visible), equal, &mut out);
        self.redundant("ticks.count", |l| l.read(AxisRung::ticks_count), equal, &mut out);
        self.redundant("band_position", |l| l.read(AxisRung::band_position), equal, &mut out);
        self.redundant(
            "scale.headroom",
            |l| {
                l.read(|rung| match rung.scale() {
                    Tri::Value(scale) => scale.headroom(),
                    Tri::Null => Tri::Null,
                    Tri::Unset => Tri::Unset,
                })
            },
            equal,
            &mut out,
        );
        out
    }

    fn redundant<T: Spell>(
        &self,
        leaf: &'static str,
        read: impl for<'l> Fn(&'l Layer<'a>) -> Tri<&'l T>,
        same: impl Fn(&T, Option<&T>) -> bool,
        out: &mut Vec<Restated>,
    ) {
        for (i, layer) in self.rungs.rungs().enumerate().filter(|(_, l)| l.own) {
            let Tri::Value(own) = read(layer) else { continue };
            if same(own, self.rungs.walk_without(i, &read)) {
                out.push(Restated { slot: layer.rung.slot(), leaf, value: own.spell() });
            }
        }
    }

    /// The axis title's `title.visible` as the rungs walk it.
    pub fn title_visible(&self) -> Option<&Engine<bool, Auto>> {
        self.rungs.walk(|layer| layer.read(AxisRung::title_visible))
    }

    /// The chart's own `style.<slot>.title.visible: false`, as what `title.visible` walks to without it; `None` where that
    /// slot does not hide the title.
    pub fn title_hidden_by(&self, slot: &str) -> Option<Option<&Engine<bool, Auto>>> {
        fn read<'l>(layer: &'l Layer<'_>) -> Tri<&'l Engine<bool, Auto>> {
            layer.read(AxisRung::title_visible)
        }
        let (i, _) = self.rungs.rungs().enumerate().find(|(_, l)| l.own && l.rung.slot() == slot && read(l) == Tri::Value(&Engine::Value(false)))?;
        Some(self.rungs.walk_without(i, read))
    }

    /// Where a band sits within its step (0 to 1).
    pub fn band_position(&self) -> Option<f64> {
        self.rungs
            .walk(|layer| layer.read(AxisRung::band_position))
            .copied()
    }
}
