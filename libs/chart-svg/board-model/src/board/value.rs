//! The values a board field takes that are not one scalar: sizes, a visibility
//! condition, and the `extends` list.
//!
//! Each reads as Python's `str | int` or `bool | str | probe` unions do, and a value
//! none of the arms takes is an error at the node. A size must be positive.

use crate::unit::Px;
use indexmap::IndexMap;
use model_core::{
    build_leaf, merge_map_deep, Build, Cx, DropNulls, Empty, FromNode, Leaf, LeafValues, Lift,
    Merge, Node, ReadScalar, Scalar, SetLeaves, Slot, Spell, TypeExpr, Unset,
    Walk,
};
use model_derive::Model;
use yaml::{Kind, Value};

/// Implements `FromNode` for a scalar-shaped union leaf that already has `ReadScalar`.
macro_rules! scalar_leaf {
    ($t:ty, $expr:expr) => {
        impl Leaf for $t {
            type Whole = $t;
            type Patch = Option<$t>;
            const MERGE: Merge = Merge::Override;
            const EXPR: TypeExpr = $expr;
        }
        build_leaf!($t);
        impl FromNode for $t {
            fn patch(node: &Node, cx: &mut Cx) -> Self::Patch {
                <$t as ReadScalar>::read(node, cx)
            }
            fn whole(node: &Node, cx: &mut Cx) -> Option<Self::Whole> {
                <$t as ReadScalar>::read(node, cx)
            }
        }
    };
}

/// A size written as a number of pixels, `"400"`, `"400px"` or `"50%"`.
fn dimension(node: &Node) -> Option<Result<(f64, bool), String>> {
    let Kind::Scalar(v) = &node.kind else {
        return None;
    };
    let text = match v {
        Value::Number(n) => return n.as_f64().map(|f| Ok((f, false))),
        Value::Str(s) => s.trim(),
        _ => return None,
    };
    let (digits, percent) = match (text.strip_suffix('%'), text.strip_suffix("px")) {
        (Some(d), _) => (d, true),
        (None, Some(d)) => (d, false),
        (None, None) => (text, false),
    };
    Some(match digits.trim().parse::<f64>() {
        Ok(f) if f.is_finite() => Ok((f, percent)),
        _ => Err(format!(
            "{text:?} is not a valid dimension (use e.g. '400', '400px' or '50%')"
        )),
    })
}

/// A size on a board nested in a parent's layout: pixels, or a share of the parent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Length {
    Px(Px),
    /// A percentage of the parent: `50` is half.
    Percent(f64),
}

impl ReadScalar for Length {
    fn read(node: &Node, cx: &mut Cx) -> Option<Self> {
        let Some(read) = dimension(node) else {
            cx.mismatch(node, "a number of pixels or a size such as '50%'");
            return None;
        };
        let (value, percent) = match read {
            Ok(v) => v,
            Err(e) => {
                cx.invalid(node.span, e);
                return None;
            }
        };
        if value <= 0.0 {
            cx.invalid(node.span, format!("{value} must be positive"));
            return None;
        }
        if percent {
            return Some(Self::Percent(value));
        }
        Px::try_from(value)
            .map(Self::Px)
            .map_err(|e| cx.invalid(node.span, e))
            .ok()
    }
}
impl Spell for Length {
    fn spell(&self) -> serde_json::Value {
        match self {
            Self::Px(px) => px.spell(),
            Self::Percent(p) => format!("{p}%").into(),
        }
    }
}
scalar_leaf!(
    Length,
    TypeExpr::Either(
        &TypeExpr::Scalar(Scalar::Float),
        &TypeExpr::Scalar(Scalar::Str)
    )
);

/// How wide a column may be (`style.charts.bar.max_thickness.vertical`): a [`Length`] of the
/// plot's height, or `none` for uncapped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VerticalCap {
    Capped(Length),
    Uncapped,
}

impl ReadScalar for VerticalCap {
    fn read(node: &Node, cx: &mut Cx) -> Option<Self> {
        if matches!(&node.kind, Kind::Scalar(Value::Str(s)) if s == "none") {
            return Some(Self::Uncapped);
        }
        Length::read(node, cx).map(Self::Capped)
    }
}
impl Spell for VerticalCap {
    fn spell(&self) -> serde_json::Value {
        match self {
            Self::Capped(length) => length.spell(),
            Self::Uncapped => "none".into(),
        }
    }
}
scalar_leaf!(
    VerticalCap,
    TypeExpr::Either(
        &TypeExpr::Scalar(Scalar::Float),
        &TypeExpr::Keyed(
            &model_core::Keywords::pattern(r"^(\d+(\.\d+)?%|none)$").in_arm(),
            &TypeExpr::Scalar(Scalar::Str)
        )
    )
);

/// How thick a horizontal bar may be (`style.charts.bar.max_thickness.horizontal`): a
/// [`Length`] of the plot's width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HorizontalCap(pub Length);

impl ReadScalar for HorizontalCap {
    fn read(node: &Node, cx: &mut Cx) -> Option<Self> {
        Length::read(node, cx).map(Self)
    }
}
impl Spell for HorizontalCap {
    fn spell(&self) -> serde_json::Value {
        self.0.spell()
    }
}
scalar_leaf!(
    HorizontalCap,
    TypeExpr::Either(
        &TypeExpr::Scalar(Scalar::Float),
        &TypeExpr::Keyed(
            &model_core::Keywords::pattern(r"^\d+(\.\d+)?%$").in_arm(),
            &TypeExpr::Scalar(Scalar::Str)
        )
    )
);

/// A root board's own exact width in pixels, past `style.frame.max_width` if it says so.
/// There is no parent to take a share of, so a percentage is refused.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Width(f64);

impl Width {
    pub fn px(self) -> f64 {
        self.0
    }
}

impl TryFrom<f64> for Width {
    type Error = String;
    fn try_from(v: f64) -> Result<Self, String> {
        if v > 0.0 && v.is_finite() {
            Ok(Self(v))
        } else {
            Err(format!("{v} must be positive"))
        }
    }
}

impl ReadScalar for Width {
    fn read(node: &Node, cx: &mut Cx) -> Option<Self> {
        let Some(read) = dimension(node) else {
            cx.mismatch(node, "a number of pixels such as '900' or '900px'");
            return None;
        };
        let made = match read {
            Ok((_, true)) => Err(
                "cannot be a percentage on the root board: there is no parent to size it \
                 relative to. Use pixels (e.g. '900' or '900px')."
                    .to_string(),
            ),
            Ok((v, false)) => Self::try_from(v),
            Err(e) => Err(e),
        };
        made.map_err(|e| cx.invalid(node.span, e)).ok()
    }
}
impl Spell for Width {
    fn spell(&self) -> serde_json::Value {
        self.0.spell()
    }
}
scalar_leaf!(
    Width,
    TypeExpr::Either(
        &TypeExpr::Scalar(Scalar::Float),
        &TypeExpr::Scalar(Scalar::Str)
    )
);

/// The boards a board inherits from: built-in theme names and `./` file paths, the last
/// winning. One name or a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extends(pub Vec<String>);

impl ReadScalar for Extends {
    fn read(node: &Node, cx: &mut Cx) -> Option<Self> {
        match &node.kind {
            Kind::Scalar(Value::Str(s)) => Some(Self(vec![s.clone()])),
            Kind::Seq(_) => <Vec<String> as FromNode>::whole(node, cx).map(Self),
            _ => {
                cx.mismatch(node, "a theme or board name, or a list of them");
                None
            }
        }
    }
}
impl Spell for Extends {
    fn spell(&self) -> serde_json::Value {
        self.0.spell()
    }
}
scalar_leaf!(
    Extends,
    TypeExpr::Either(
        &TypeExpr::Scalar(Scalar::Str),
        &TypeExpr::List(&TypeExpr::Scalar(Scalar::Str))
    )
);

/// A query read for one boolean cell: the single row of `query` and its `column`.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct SingleRowBoolProbe {
    /// Name of the query to execute.
    pub query: String,
    /// Column in the single result row holding the boolean value.
    pub column: String,
}

/// Whether a layout item is drawn: always, never, a variable or Jinja expression read at
/// render time, or a single-row boolean probe.
#[derive(Debug, Clone, PartialEq)]
pub enum Visible {
    Flag(bool),
    /// A variable name (truthy check) or a Jinja boolean expression.
    Expression(String),
    Probe(SingleRowBoolProbe),
}

/// `Visible` as parsed: the probe is its patch.
#[derive(Debug, Clone, PartialEq)]
pub enum VisiblePatch {
    Flag(bool),
    Expression(String),
    Probe(<SingleRowBoolProbe as Leaf>::Whole),
}

impl Spell for VisiblePatch {
    fn spell(&self) -> serde_json::Value {
        match self {
            Self::Flag(b) => b.spell(),
            Self::Expression(e) => e.spell(),
            Self::Probe(p) => p.spell(),
        }
    }
}

impl Leaf for Visible {
    type Whole = VisiblePatch;
    type Patch = Option<VisiblePatch>;
    const MERGE: Merge = Merge::Override;
    const EXPR: TypeExpr = TypeExpr::Either(
        &<SingleRowBoolProbe as Leaf>::EXPR,
        &TypeExpr::Either(
            &TypeExpr::Scalar(Scalar::Bool),
            &TypeExpr::Scalar(Scalar::Str),
        ),
    );
}

impl Build for Visible {
    fn build(slot: Self::Patch, at: &model_core::At<'_>) -> Result<Self, Unset> {
        match slot {
            None => Err(Unset {
                paths: vec![at.to_string()],
            }),
            Some(VisiblePatch::Flag(b)) => Ok(Self::Flag(b)),
            Some(VisiblePatch::Expression(s)) => Ok(Self::Expression(s)),
            Some(VisiblePatch::Probe(p)) => {
                model_core::build_payload::<SingleRowBoolProbe>(p, at).map(Self::Probe)
            }
        }
    }
}

impl FromNode for Visible {
    fn patch(node: &Node, cx: &mut Cx) -> Self::Patch {
        Self::whole(node, cx)
    }
    fn whole(node: &Node, cx: &mut Cx) -> Option<Self::Whole> {
        match &node.kind {
            Kind::Scalar(Value::Bool(b)) => Some(VisiblePatch::Flag(*b)),
            Kind::Scalar(Value::Str(s)) => Some(VisiblePatch::Expression(s.clone())),
            Kind::Map(_) => {
                <SingleRowBoolProbe as FromNode>::whole(node, cx).map(VisiblePatch::Probe)
            }
            _ => {
                cx.mismatch(node, "a boolean, a variable name or expression, or a probe");
                None
            }
        }
    }
    fn walk(w: &mut model_core::Walk) {
        <SingleRowBoolProbe as FromNode>::walk(w);
    }
}

/// A board's `variables:`. A mapping declares variables; a list names variables declared elsewhere
/// on the board and draws their controls (normalize refuses one on the root). A read fills one form,
/// and a layer of the other form replaces it whole, so at most one is ever non-empty.
#[derive(Debug, Clone, PartialEq)]
pub struct Variables<V> {
    pub declared: IndexMap<String, V>,
    pub listed: Vec<String>,
}

impl<V> Default for Variables<V> {
    fn default() -> Self {
        Self {
            declared: IndexMap::new(),
            listed: Vec::new(),
        }
    }
}

impl<V: Leaf> Leaf for Variables<V> {
    type Whole = Variables<V::Whole>;
    type Patch = Variables<V::Patch>;
    const MERGE: Merge = Merge::Deep;
    const EXPR: TypeExpr = TypeExpr::Either(
        &TypeExpr::Map(&V::EXPR),
        &TypeExpr::List(&TypeExpr::Scalar(Scalar::Str)),
    );
}

impl<V> Empty for Variables<V> {
    fn is_empty(&self) -> bool {
        self.declared.is_empty() && self.listed.is_empty()
    }
}

impl<V> SetLeaves for Variables<V> {
    fn set_leaves(&self, at: &str, f: &mut dyn FnMut(&str)) {
        self.declared.set_leaves(at, f);
        if !self.listed.is_empty() {
            f(at);
        }
    }
}

impl<V: LeafValues> LeafValues for Variables<V> {
    fn leaf_values(&self, at: &str, f: &mut dyn FnMut(&str, &dyn Spell)) {
        self.declared.leaf_values(at, f);
        if !self.listed.is_empty() {
            f(at, &self.listed);
        }
    }
}

impl<V: Spell> Spell for Variables<V> {
    fn spell(&self) -> serde_json::Value {
        match self.listed.is_empty() {
            true => self.declared.spell(),
            false => self.listed.spell(),
        }
    }
}

impl<V: Slot> Slot for Variables<V> {
    /// Two mappings merge by name, each entry field by field; a layer of the other form replaces.
    fn merge(&mut self, upper: Self) {
        if upper.is_empty() {
            return;
        }
        if upper.listed.is_empty() && self.listed.is_empty() {
            merge_map_deep(&mut self.declared, upper.declared);
        } else {
            *self = upper;
        }
    }
}

impl<V> Lift for Variables<V> {
    type Value = Self;
    fn lift(self) -> Option<Self> {
        Some(self)
    }
    fn put(v: Self) -> Self {
        v
    }
    fn leaves(v: &Self, at: &str, f: &mut dyn FnMut(&str)) {
        v.set_leaves(at, f);
    }
}

impl<P: DropNulls> DropNulls for Variables<P> {
    fn drop_nulls(&mut self) {
        self.declared.drop_nulls();
    }
}

impl<V: Build> Build for Variables<V> {
    fn build(slot: Self::Patch, at: &model_core::At<'_>) -> Result<Self, Unset> {
        Ok(Self {
            declared: <IndexMap<String, V> as Build>::build(slot.declared, at)?,
            listed: slot.listed,
        })
    }
}

/// A list reads as names; anything else as the mapping, which refuses what is not one.
fn read_variables<M>(
    node: &Node,
    cx: &mut Cx,
    map: impl FnOnce(&Node, &mut Cx) -> Option<IndexMap<String, M>>,
) -> Option<Variables<M>> {
    Some(match &node.kind {
        Kind::Seq(_) => Variables {
            declared: IndexMap::new(),
            listed: <Vec<String> as FromNode>::whole(node, cx)?,
        },
        _ => Variables {
            declared: map(node, cx)?,
            listed: Vec::new(),
        },
    })
}

impl<V: FromNode> FromNode for Variables<V> {
    fn patch(node: &Node, cx: &mut Cx) -> Self::Patch {
        read_variables(node, cx, |n, cx| Some(IndexMap::<String, V>::patch(n, cx)))
            .unwrap_or_default()
    }
    fn whole(node: &Node, cx: &mut Cx) -> Option<Self::Whole> {
        read_variables(node, cx, IndexMap::<String, V>::whole)
    }
    fn walk(w: &mut Walk) {
        IndexMap::<String, V>::walk(w);
    }
}
