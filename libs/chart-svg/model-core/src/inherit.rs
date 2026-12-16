//! Inherit as straight-line code (spec § 10, D-12). [`emit`] reads the field
//! tables below a root model and writes the link table: one closure per link
//! that fills an unset leaf of the root's patch from its parent, parents first.
//! The output is committed and drift-tested; the compiler type-checks every
//! link, so a link between leaves of different types does not build. A node is
//! data: its authored path and its field indices, which the per-model path ops
//! the `Model` derive writes (`Leaf::copy_at`, `unset_at`, `rebuild_at`) follow.
//!
//! Inputs, per field of a model reachable from the root:
//! - `inherit = "path"`: an unset leaf takes `path`.
//! - `inherit_slot = "path"` with `links(leaf = "path")`: every leaf of the
//!   field mirrors the same relative leaf under `path`; a linked leaf takes its
//!   own path instead. A slot nested in a slot applies at the outer slot's
//!   derived path.
//! - `local`: outside the enclosing slot's mirroring, and the slots below it do not expand (leaf
//!   `inherit` links still do). `cascade` on a field below one expands them again at their own sources.
//! - an absent nested model (`Option<Inner>` with `absent`, D-23): an unset
//!   container mirrors its source as a whole, then leaf by leaf.
//!
//! The emitted code carries the named font and the color pass. A model with `extends` beside
//! `family` is a font slot unless it declares `font_registry = ".."`, which makes it the registry
//! (the fields it lists are what an entry gives a slot); a slot with no registry is refused. The
//! registry is expanded by the emitted `expand`. A leaf whose type is the `color` facet (or a map
//! of them, such as a category's value-to-color assignments), and the fields a model lists in
//! `palettes = ".."`, are resolved by the emitted `resolve_colors` through a hook module the
//! caller names (its context type is the hook's `Ctx`). Each font's `family` (a model with `family` beside `weight`) goes through the fonts hook's
//! `family` in the emitted `resolve_families` (`FAMILY_FROM` names the leaves its context reads).
//!
//! Paths are authored keys from the root model's name (`Style.charts.font`);
//! `#[flatten]` fields add no segment.

use crate::{Engine, Field, ModelInfo, ModelKind, Tri, TypeExpr};
use indexmap::{IndexMap, IndexSet};
use std::fmt::Write;

/// A font slot that names a registry font takes the fields the entry sets under its own, and drops
/// the name; an unknown name is refused. One expansion per slot in the emitted `expand`.
const EXPAND_FONT: &str = r#"macro_rules! expand_font {
    ($fonts:ident, $refused:ident, $at:expr, $p:literal, [$($f:ident),*]) => {
        let named = if let ::model_core::Tri::Value(n) = &$at.extends { Some(n.clone()) } else { None };
        if let Some(name) = named {
            match $fonts.get(&name) {
                Some(reg) => {
                    $at.extends = ::model_core::Tri::Unset;
                    $(if let Err(why) = ::model_core::FillTry::fill_try(&mut $at.$f, &reg.$f) { $refused.push(::model_core::Refused::other(concat!($p, ".", stringify!($f)), why)); })*
                }
                None => {
                    let mut known = $fonts.keys().cloned().collect::<Vec<_>>();
                    known.sort();
                    let known = known.join(", ");
                    $refused.push(::model_core::Refused::other($p, format!(concat!("Unknown font '{}' at style.", $p, ". Known fonts: {}."), name, known)));
                }
            }
        }
    };
}
"#;

/// How many color sites one emitted `resolve_colors_<n>` holds.
const COLOR_SITES_PER_FN: usize = 64;

/// A slot that takes its parent's value while it is unset.
pub trait FillFrom<S = Self> {
    fn fill_from(&mut self, from: &S);
}

impl<T: Clone> FillFrom for Option<T> {
    fn fill_from(&mut self, from: &Option<T>) {
        if self.is_none() {
            self.clone_from(from);
        }
    }
}

impl<T: Clone> FillFrom for Tri<T> {
    /// A leaf fills whenever it reads `None`, which is both unset and an authored
    /// `null`: either takes the parent's state, an absent
    /// parent's included.
    fn fill_from(&mut self, from: &Tri<T>) {
        if matches!(self, Tri::Unset | Tri::Null) {
            self.clone_from(from);
        }
    }
}

impl<T: Clone> FillFrom<T> for Tri<T> {
    /// A model that is always set fills an absent one whole; its leaves fill the set one's.
    fn fill_from(&mut self, from: &T) {
        if matches!(self, Tri::Unset | Tri::Null) {
            *self = Tri::Value(from.clone());
        }
    }
}

impl<T: Clone, R: Clone> FillFrom<Option<T>> for Option<Engine<T, R>> {
    /// A value fills an engine-decided slot as its own value.
    fn fill_from(&mut self, from: &Option<T>) {
        if let (None, Some(v)) = (&*self, from) {
            *self = Some(Engine::Value(v.clone()));
        }
    }
}

impl<T: Clone, R: Clone> FillFrom<Option<Engine<T, R>>> for Option<T> {
    /// Only a value fills a total leaf: a rule is the engine's to decide later, so the leaf stays
    /// unset and the build names it.
    fn fill_from(&mut self, from: &Option<Engine<T, R>>) {
        if let (None, Some(Engine::Value(v))) = (&*self, from) {
            *self = Some(v.clone());
        }
    }
}

impl<T: Clone> FillFrom<Option<T>> for Tri<T> {
    fn fill_from(&mut self, from: &Option<T>) {
        if let (Tri::Unset | Tri::Null, Some(v)) = (&*self, from) {
            *self = Tri::Value(v.clone());
        }
    }
}

/// A leaf slot that takes its `fill` literal when nothing set it: `Some(true)` when it did,
/// `Some(false)` when the slot was set already, `None` when its type refuses the literal.
pub trait FillDefault {
    fn fill_default(&mut self, v: crate::Value) -> Option<bool>;
}

/// `v` read as a `T`, as a theme would write it. A literal its type refuses is `None`: the Style
/// tree's generated `fill` reports it, and anywhere else the build leaves the slot unset.
pub fn fill_literal<T: crate::FromNode<Patch = Option<T>>>(v: crate::Value) -> Option<T> {
    let value = match v {
        crate::Value::Null => crate::ScalarValue::Null,
        crate::Value::Bool(b) => crate::ScalarValue::Bool(b),
        crate::Value::Int(i) => crate::ScalarValue::Number(i.into()),
        crate::Value::Float(f) => crate::ScalarValue::Number(serde_json::Number::from_f64(f)?),
        crate::Value::Str(s) => crate::ScalarValue::Str(s.to_string()),
    };
    let span = crate::Span {
        start: 0,
        end: 0,
        line: 1,
        column: 1,
    };
    let node = crate::Node {
        span,
        kind: crate::Kind::Scalar(value),
    };
    T::patch(&node, &mut crate::Cx::new::<T>(None))
}

impl<T: crate::FromNode<Patch = Option<T>>> FillDefault for Option<T> {
    fn fill_default(&mut self, v: crate::Value) -> Option<bool> {
        if self.is_some() {
            return Some(false);
        }
        *self = fill_literal::<T>(v);
        self.is_some().then_some(true)
    }
}

impl<T: crate::FromNode<Patch = Option<T>>> FillDefault for Tri<T> {
    /// Unset takes the literal; an authored null stays null.
    fn fill_default(&mut self, v: crate::Value) -> Option<bool> {
        if !matches!(self, Tri::Unset) {
            return Some(false);
        }
        *self = Tri::Value(fill_literal::<T>(v)?);
        Some(true)
    }
}

/// Why a color slot's text does not resolve. `word` is the unknown-word refusal:
/// a field that holds a color, set to a word that is no color, token or
/// role. Otherwise the text is a token no palette resolves, or a resolved color its slot refuses.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorRefusal {
    pub word: bool,
    pub text: String,
    pub reason: String,
    /// The path below the slot to the refused text, outermost first: a map key, a list index, a
    /// block's own field.
    pub below: Vec<String>,
}

impl ColorRefusal {
    pub fn under(mut self, step: impl ToString) -> Self {
        self.below.insert(0, step.to_string());
        self
    }
}

/// A color slot's resolver: its text to the resolved color, `None` to keep it as written.
pub type Resolve<'a> = dyn FnMut(&str) -> Result<Option<String>, ColorRefusal> + 'a;

/// A union leaf with a block of settings that holds colors (a column's `spark:`): it resolves the
/// colors of its block, which are not fields the walk reaches, and names the refused leaf in
/// [`ColorRefusal::below`].
pub trait TokenBlock {
    fn resolve_block(&mut self, f: &mut Resolve<'_>) -> Result<(), ColorRefusal>;
    /// Whether [`TokenBlock::resolve_block`] may change it or refuse: a site borrows its slot mutably
    /// (copying each shared patch on the way) only when it may.
    fn changes(&self, f: &mut Resolve<'_>) -> bool;
}

impl<T: TokenBlock> TokenBlock for Option<T> {
    fn resolve_block(&mut self, f: &mut Resolve<'_>) -> Result<(), ColorRefusal> {
        self.as_mut().map_or(Ok(()), |t| t.resolve_block(f))
    }
    fn changes(&self, f: &mut Resolve<'_>) -> bool {
        self.as_ref().is_some_and(|t| t.changes(f))
    }
}

impl<T: TokenBlock> TokenBlock for Tri<T> {
    fn resolve_block(&mut self, f: &mut Resolve<'_>) -> Result<(), ColorRefusal> {
        match self {
            Tri::Value(t) => t.resolve_block(f),
            Tri::Unset | Tri::Null => Ok(()),
        }
    }
    fn changes(&self, f: &mut Resolve<'_>) -> bool {
        matches!(self, Tri::Value(t) if t.changes(f))
    }
}

/// A list of colors; a different trait from [`TokenSlot`] only because `Option<Vec<C>>` overlaps
/// `Option<C>` for the compiler.
pub trait TokenListSlot {
    fn resolve_tokens(&mut self, f: &mut Resolve<'_>) -> Result<(), ColorRefusal>;
    /// As [`TokenSlot::changes`].
    fn changes(&self, f: &mut Resolve<'_>) -> bool;
}

/// A color slot whose tokens (`dbt-grays.8`, `chrome[11]`) become the colors they name. The
/// resolver answers `None` for a string that is not a token, which stays as written.
pub trait TokenSlot {
    fn resolve_tokens(&mut self, f: &mut Resolve<'_>) -> Result<(), ColorRefusal>;
    /// Whether [`TokenSlot::resolve_tokens`] would change it or refuse: a site borrows its slot
    /// mutably (copying each shared patch on the way) only when it would.
    fn changes(&self, f: &mut Resolve<'_>) -> bool;
}

/// A color or family slot's value built from the text its resolver returned: owned, so a type that already holds the text
/// in its final form takes it without a copy. The error is the reason and the text.
pub trait ResolvedFrom: Sized {
    fn resolved_from(text: String) -> Result<Self, (String, String)>;
}

/// [`ResolvedFrom`] for a type that parses from a `&str` and holds the text it was given as written or normalized.
#[macro_export]
macro_rules! resolved_from_str {
    ($($t:ty),+ $(,)?) => {$(
        impl $crate::ResolvedFrom for $t {
            fn resolved_from(text: String) -> Result<Self, (String, String)> {
                <$t as TryFrom<&str>>::try_from(text.as_str()).map_err(|e| (e.to_string(), text))
            }
        }
    )+};
}

impl ResolvedFrom for String {
    fn resolved_from(text: String) -> Result<Self, (String, String)> {
        Ok(text)
    }
}

/// Whether [`resolve_one`] would write `c` or refuse it.
fn changes_one<C: AsRef<str>>(c: &C, f: &mut Resolve<'_>) -> bool {
    !matches!(f(c.as_ref()), Ok(None))
}

fn resolve_one<C>(c: &mut C, f: &mut Resolve<'_>) -> Result<(), ColorRefusal>
where
    C: AsRef<str> + ResolvedFrom,
{
    if let Some(resolved) = f(c.as_ref())? {
        *c = C::resolved_from(resolved).map_err(|(reason, text)| ColorRefusal { word: false, reason, text, below: Vec::new() })?;
    }
    Ok(())
}

impl<C: AsRef<str> + ResolvedFrom> TokenSlot for Option<C>
where
{
    fn resolve_tokens(&mut self, f: &mut Resolve<'_>) -> Result<(), ColorRefusal> {
        self.as_mut().map_or(Ok(()), |c| resolve_one(c, f))
    }
    fn changes(&self, f: &mut Resolve<'_>) -> bool {
        self.as_ref().is_some_and(|c| changes_one(c, f))
    }
}

/// A map of color leaves (a category's value-to-color assignments): each value is a token slot.
impl<C: AsRef<str> + ResolvedFrom> TokenSlot for indexmap::IndexMap<String, Option<C>>
where
{
    fn resolve_tokens(&mut self, f: &mut Resolve<'_>) -> Result<(), ColorRefusal> {
        self.iter_mut().try_for_each(|(key, c)| {
            c.as_mut()
                .map_or(Ok(()), |c| resolve_one(c, f))
                .map_err(|e| e.under(key))
        })
    }
    fn changes(&self, f: &mut Resolve<'_>) -> bool {
        self.values().flatten().any(|c| changes_one(c, f))
    }
}

impl<C: AsRef<str> + ResolvedFrom> TokenSlot for Tri<C>
where
{
    fn resolve_tokens(&mut self, f: &mut Resolve<'_>) -> Result<(), ColorRefusal> {
        match self {
            Tri::Value(c) => resolve_one(c, f),
            _ => Ok(()),
        }
    }
    fn changes(&self, f: &mut Resolve<'_>) -> bool {
        matches!(self, Tri::Value(c) if changes_one(c, f))
    }
}

impl<C: AsRef<str> + ResolvedFrom, R> TokenSlot for Option<Engine<C, R>>
where
{
    fn resolve_tokens(&mut self, f: &mut Resolve<'_>) -> Result<(), ColorRefusal> {
        match self {
            Some(Engine::Value(c)) => resolve_one(c, f),
            _ => Ok(()),
        }
    }
    fn changes(&self, f: &mut Resolve<'_>) -> bool {
        matches!(self, Some(Engine::Value(c)) if changes_one(c, f))
    }
}

impl<C: AsRef<str> + ResolvedFrom, R> TokenSlot for Tri<Engine<C, R>>
where
{
    fn resolve_tokens(&mut self, f: &mut Resolve<'_>) -> Result<(), ColorRefusal> {
        match self {
            Tri::Value(Engine::Value(c)) => resolve_one(c, f),
            _ => Ok(()),
        }
    }
    fn changes(&self, f: &mut Resolve<'_>) -> bool {
        matches!(self, Tri::Value(Engine::Value(c)) if changes_one(c, f))
    }
}

impl<C: AsRef<str> + ResolvedFrom> TokenListSlot for Option<Vec<C>>
where
{
    fn resolve_tokens(&mut self, f: &mut Resolve<'_>) -> Result<(), ColorRefusal> {
        for (i, c) in self.iter_mut().flatten().enumerate() {
            resolve_one(c, f).map_err(|e| e.under(i))?;
        }
        Ok(())
    }
    fn changes(&self, f: &mut Resolve<'_>) -> bool {
        self.iter().flatten().any(|c| changes_one(c, f))
    }
}

/// A slot that takes its parent's value through a conversion, where the two leaves differ in type
/// (`T: TryFrom<S>`). A value the target refuses is an error naming the reason.
pub trait FillTry<S> {
    fn fill_try(&mut self, from: &S) -> Result<(), String>;
}

impl<S: Clone, T: TryFrom<S>> FillTry<Option<S>> for Option<T>
where
    T::Error: std::fmt::Display,
{
    fn fill_try(&mut self, from: &Option<S>) -> Result<(), String> {
        if let (None, Some(v)) = (&*self, from) {
            *self = Some(T::try_from(v.clone()).map_err(|e| e.to_string())?);
        }
        Ok(())
    }
}

impl<S: Clone, T: TryFrom<S>> FillTry<Tri<S>> for Option<T>
where
    T::Error: std::fmt::Display,
{
    /// A named font's absent-able field fills a total slot's leaf: only a value fills it.
    fn fill_try(&mut self, from: &Tri<S>) -> Result<(), String> {
        if let (None, Tri::Value(v)) = (&*self, from) {
            *self = Some(T::try_from(v.clone()).map_err(|e| e.to_string())?);
        }
        Ok(())
    }
}

impl<S: Clone, T: TryFrom<S>> FillTry<Tri<S>> for Tri<T>
where
    T::Error: std::fmt::Display,
{
    fn fill_try(&mut self, from: &Tri<S>) -> Result<(), String> {
        if matches!(self, Tri::Unset | Tri::Null) {
            match from {
                Tri::Unset => *self = Tri::Unset,
                Tri::Null => *self = Tri::Null,
                Tri::Value(v) => {
                    *self = Tri::Value(T::try_from(v.clone()).map_err(|e| e.to_string())?)
                }
            }
        }
        Ok(())
    }
}

/// A target the cascade could not fill or resolve.
#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    /// The authored path of the target. A color slot's names the keys and indices of the values it
    /// sits under; any other's keeps `*` for them.
    pub at: String,
    pub why: Why,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    Color(ColorRefusal),
    Other(String),
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Color(c) => f.write_str(&c.reason),
            Self::Other(why) => f.write_str(why),
        }
    }
}

impl Refused {
    pub fn other(at: impl Into<String>, why: impl Into<String>) -> Self {
        Self {
            at: at.into(),
            why: Why::Other(why.into()),
        }
    }

    /// A color slot's refusal at the slot `at`, with the path below it joined on.
    pub fn color(at: String, why: ColorRefusal) -> Self {
        let at = std::iter::once(at).chain(why.below.iter().cloned()).collect::<Vec<_>>().join(".");
        Self {
            at,
            why: Why::Color(why),
        }
    }
}

/// Why no inherit function can be written.
#[derive(Debug, Clone, PartialEq)]
pub enum InheritError {
    /// A link names a path the model tree does not have.
    UnknownPath { at: String, path: String },
    /// A link joins a container to a leaf.
    KindMismatch { at: String, path: String },
    /// The links form a cycle through these paths.
    Cycle(Vec<String>),
    /// A converted target is not an inherit target.
    UnknownConvert(String),
    /// `links(leaf = ..)` names a leaf the slot's model does not have.
    UnknownLink { at: String, leaf: String },
    /// A mirrored leaf has no source and is not listed as one that may have none.
    NoSource { at: String, path: String },
    /// A listed no-source target has a source after all, or is not mirrored.
    UnknownOrphan(String),
    /// A font slot (`extends` beside `family`) with no model declaring `font_registry`.
    NoFontRegistry { at: String },
}

impl std::fmt::Display for InheritError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownPath { at, path } => {
                write!(f, "{at} inherits {path}, which is not in the model")
            }
            Self::KindMismatch { at, path } => write!(
                f,
                "{at} inherits {path}: a container and a leaf do not link"
            ),
            Self::Cycle(p) => write!(f, "inherit cycle: {}", p.join(" -> ")),
            Self::UnknownConvert(p) => write!(f, "{p} is converted but has no inherit link"),
            Self::UnknownLink { at, leaf } => {
                write!(f, "{at} links {leaf}, which its model does not have")
            }
            Self::NoSource { at, path } => {
                write!(f, "{at} mirrors {path}, which is not in the model")
            }
            Self::UnknownOrphan(p) => write!(f, "{p} is listed as having no source but has one"),
            Self::NoFontRegistry { at } => write!(
                f,
                "{at} names a font with `extends`, but no model declares `font_registry`"
            ),
        }
    }
}

impl std::error::Error for InheritError {}

/// One step of a Rust path to a field: the field, and whether it is a `Tri` container.
#[derive(Debug, Clone)]
struct Step {
    field: String,
    /// The field's position in its model: what the derived path ops (`Leaf::copy_at`) read.
    index: u16,
    tri: bool,
    /// A map of models: the walk goes through every value.
    map: bool,
    /// A list of models (a table column's `conditional` rules), or with `map` a map whose values are
    /// lists of models (`style.conditional`'s rules per column): the walk goes through every item.
    list: bool,
    /// The authored path up to and including this step.
    logical: String,
}

#[derive(Debug, Clone)]
struct Node {
    access: Vec<Step>,
    /// An absent nested model: a `Tri` holding a patch.
    container: bool,
    /// A model that is not absent: its leaves are the nodes that change.
    is_struct: bool,
    /// The leaf's `fill` literal: what a total value holds where nothing set it.
    fill: Option<crate::Value>,
    /// Below a `Patch<_>` slot: the path (as `access`) to each plain struct on the way. A patch
    /// holds such a struct as `None` until a layer writes it, and fills nothing through a `None`,
    /// so a link into the node runs only where each of them is already non-empty.
    gates: Vec<Vec<Step>>,
}

struct Ctx<'a> {
    /// The slot being mirrored: where it sits and the path it mirrors.
    slot: Option<(&'a [String], &'a [String])>,
    links: &'static [(&'static str, &'static str)],
    skip: bool,
    /// Inside a `Patch<_>` slot: its leaves are link targets only.
    patch: bool,
}

struct Mount {
    at: String,
    links: &'static [(&'static str, &'static str)],
    fills: &'static [(&'static str, crate::Value)],
}

struct MapFill {
    path: String,
    access: Vec<Step>,
    value: crate::Value,
}

#[derive(Default)]
struct Plan {
    nodes: IndexMap<String, Node>,
    /// The leaves below a `Patch<_>` slot: link endpoints only, never built, merged or rebuilt.
    patch_nodes: IndexMap<String, Node>,
    /// The path to each plain struct the walk is inside, below the innermost `Patch<_>` slot.
    gates: Vec<Vec<Step>>,
    graph: IndexMap<String, String>,
    /// Targets of the graph that a slot mirrors (not named by `inherit` or `links`).
    mirrored: IndexSet<String>,
    /// Slot sources that must exist as a model path, with the link that names them.
    slot_sources: Vec<(String, String)>,
    /// Models with a named-font `extends` beside the font fields: where each sits and which of the
    /// registry's fields it shares.
    font_slots: Vec<FontSlot>,
    /// Every font's `family` leaf (a model with `family` beside `weight`), the root's and
    /// the registry entries' included.
    family_sites: Vec<FontSlot>,
    /// The registry entries' own shared fields (the model that declares `font_registry`).
    registry_fields: Vec<&'static str>,
    /// Sparse slots a font slot sits in or at: an upper layer that sets one may carry an `extends`
    /// the set paths cannot show.
    opaque_fonts: IndexSet<String>,
    /// Every leaf that holds a color (a facet named `color`), maps of models walked through.
    color_sites: Vec<ColorSite>,
    /// Every `fill` leaf below a map of models: the entries are not nodes, so each is filled where
    /// it stands.
    map_fills: Vec<MapFill>,
    /// `link_at` / `fill_at` below a field: one shared type mounted at different tiers.
    mounts: Vec<Mount>,
    /// `color_keywords_at`: the `fn(&str) -> bool` of the color leaf at each path.
    keywords_at: IndexMap<String, &'static str>,
    /// The `palette` and `single_series_palette` of a categorical color style: a palette name
    /// (or a theme role) becomes its stops.
    palette_sites: Vec<PaletteSite>,
    errors: Vec<InheritError>,
}

struct PaletteSite {
    path: String,
    access: Vec<Step>,
    /// A gradient's or a scale's palette: the name is baked later, so only a role is replaced.
    name_only: bool,
}

struct ColorSite {
    path: String,
    access: Vec<Step>,
    list: bool,
    /// A field that may hold a query column's name instead of a color.
    column: bool,
    /// A union leaf with a block of settings that holds colors: it resolves its own.
    block: bool,
    /// A category-to-color binding: its colors are checked at parse, never as unknown names.
    binding: bool,
    /// `color_keywords`: the `fn(&str) -> bool` naming the words the field takes besides a color.
    keywords: Option<&'static str>,
    /// A free-text leaf (a plain string, outside a map or list): a token-shaped string there is a
    /// token too, as the walk reads every string; any other is text.
    text: bool,
}

fn is_column_ref(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Facet(name, _) => *name == "color_or_column",
        TypeExpr::Keyed(_, inner)
        | TypeExpr::Option(inner)
        | TypeExpr::Patch(inner)
        | TypeExpr::List(inner)
        | TypeExpr::Engine(inner, _) => is_column_ref(inner),
        _ => false,
    }
}

fn is_binding(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Facet(name, _) => *name == "category_color",
        TypeExpr::Keyed(_, inner)
        | TypeExpr::Option(inner)
        | TypeExpr::Patch(inner)
        | TypeExpr::List(inner)
        | TypeExpr::Map(inner)
        | TypeExpr::Engine(inner, _) => is_binding(inner),
        TypeExpr::Either(a, b) => is_binding(a) || is_binding(b),
        _ => false,
    }
}

fn is_list(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::List(_) => true,
        TypeExpr::Keyed(_, inner) | TypeExpr::Option(inner) | TypeExpr::Patch(inner) => {
            is_list(inner)
        }
        _ => false,
    }
}

/// Whether a leaf type is free text: a plain string, bare or under `Option`, `Patch`, `Engine` or
/// a keyword wrapper (a facet names what its string is, so it is not free text).
fn is_text_leaf(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Scalar(crate::Scalar::Str) => true,
        TypeExpr::Keyed(_, inner) | TypeExpr::Option(inner) | TypeExpr::Patch(inner) | TypeExpr::Engine(inner, _) => {
            is_text_leaf(inner)
        }
        _ => false,
    }
}

/// Whether a leaf type holds a color: the `color` facet, bare or under `Option`, `Patch`,
/// `Engine`, `List` or a keyword wrapper.
fn is_color_leaf(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Facet(name, _) => {
            matches!(*name, "color" | "color_or_column" | "category_color")
        }
        TypeExpr::Keyed(_, inner)
        | TypeExpr::Option(inner)
        | TypeExpr::Patch(inner)
        | TypeExpr::List(inner)
        | TypeExpr::Engine(inner, _) => is_color_leaf(inner),
        TypeExpr::Either(a, b) => is_color_leaf(a) || is_color_leaf(b),
        _ => false,
    }
}

/// Whether a leaf is a union with a block that holds colors (a model read whole, such as a column's
/// `spark:`: a chart type alone, or a block of settings): the colors inside the block are not fields the walk
/// reaches, so the leaf resolves its own, through `TokenBlock`. So does a union of one color and a list of colors
/// (`style.fill_between.color`): neither `TokenSlot` nor `TokenListSlot` holds both arms.
fn is_block_leaf(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Keyed(_, inner) | TypeExpr::Option(inner) | TypeExpr::Patch(inner) => {
            is_block_leaf(inner)
        }
        TypeExpr::Either(a, b) => {
            [a, b].iter().any(|t| {
                matches!(t, TypeExpr::Ref(_, info)
                    if info().kind == ModelKind::Struct
                        && info().fields.iter().any(|f| is_color_leaf(f.ty)))
            }) || (is_color_leaf(a) && is_color_leaf(b) && is_color_list(a) != is_color_list(b))
        }
        _ => false,
    }
}

/// Whether a leaf type is a list of colors, bare or under `Option`, `Patch` or a keyword wrapper.
fn is_color_list(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Keyed(_, inner) | TypeExpr::Option(inner) | TypeExpr::Patch(inner) => is_color_list(inner),
        TypeExpr::List(inner) => is_color_leaf(inner),
        _ => false,
    }
}

struct FontSlot {
    path: String,
    access: Vec<Step>,
    model: &'static ModelInfo,
}

fn model_of(f: &Field) -> Option<(&'static ModelInfo, bool)> {
    let (ty, tri) = match f.ty {
        TypeExpr::Option(inner) if f.attrs.absent.is_some() || f.attrs.omit.is_some() => {
            (*inner, true)
        }
        ty => (ty, false),
    };
    match ty {
        TypeExpr::Ref(_, info) if info().kind == ModelKind::Struct => Some((info(), tri)),
        _ => None,
    }
}

fn has_field(info: &'static ModelInfo, name: &str) -> bool {
    info.fields
        .iter()
        .any(|f| match (f.attrs.flatten, model_of(f)) {
            (true, Some((inner, _))) => has_field(inner, name),
            _ => f.name == name,
        })
}

fn index(k: usize) -> u16 {
    u16::try_from(k).unwrap_or(u16::MAX)
}

fn index_of(info: &ModelInfo, name: &str) -> u16 {
    index(info.fields.iter().position(|f| f.name == name).unwrap_or(usize::MAX))
}

fn dotted(p: &[String]) -> String {
    p.join(".")
}

/// `Style.charts.axis_x` as the authored path `charts.axis_x`.
fn below_path(p: &str) -> String {
    p.split_once('.').map_or(p, |(_, rest)| rest).to_string()
}

/// Every model below `info`, a sparse `Patch` slot included, that names a font with `extends`.
fn font_walk(
    info: &'static ModelInfo,
    logical: &mut Vec<String>,
    access: &mut Vec<Step>,
    opaque: Option<&str>,
    seen: &mut Vec<&'static str>,
    plan: &mut Plan,
) {
    if seen.contains(&info.name) {
        return;
    }
    seen.push(info.name);
    let has = |n: &str| info.fields.iter().any(|f| f.name == n);
    if has("family") && has("weight") {
        let mut at = access.clone();
        at.push(Step {
            index: index_of(info, "family"),
            field: "family".to_string(),
            tri: false,
            map: false,
            list: false,
            logical: String::new(),
        });
        logical.push("family".to_string());
        plan.family_sites.push(FontSlot {
            path: dotted(logical),
            access: at,
            model: info,
        });
        logical.pop();
    }
    if has("extends") && has("family") {
        if !info.font_registry.is_empty() {
            plan.registry_fields = info.font_registry.to_vec();
        } else {
            if let Some(o) = opaque {
                plan.opaque_fonts.insert(below_path(o));
            }
            plan.font_slots.push(FontSlot {
                path: dotted(logical),
                access: access.clone(),
                model: info,
            });
        }
    }
    for (k, f) in info.fields.iter().enumerate() {
        let patch = matches!(
            f.ty,
            TypeExpr::Patch(_) | TypeExpr::Option(TypeExpr::Patch(_))
        );
        let (ty, tri) = match f.ty {
            TypeExpr::Option(inner) if f.attrs.absent.is_some() || f.attrs.omit.is_some() => {
                (*inner, true)
            }
            ty => (ty, false),
        };
        let (ty, tri) = match ty {
            TypeExpr::Patch(inner) => (*inner, true),
            TypeExpr::Option(TypeExpr::Patch(inner)) => (*inner, true),
            ty => (ty, tri),
        };
        let under_scale = logical.iter().any(|s| s == "gradient" || s == "scale");
        if f.name == "palette" && under_scale
            || info.palettes.contains(&f.name)
        {
            let mut at = access.clone();
            at.push(Step {
                index: index(k),
                field: f.name.to_string(),
                tri: false,
                map: false,
                list: false,
                logical: String::new(),
            });
            logical.push(f.name.to_string());
            plan.palette_sites.push(PaletteSite {
                path: dotted(logical),
                access: at,
                name_only: !info.palettes.contains(&f.name),
            });
            logical.pop();
            continue;
        }
        if let Some(value) = f.attrs.fill_value {
            if access.iter().any(|s| s.map) {
                let mut at = access.clone();
                at.push(Step {
                    index: index(k),
                    field: f.name.to_string(),
                    tri: false,
                    map: false,
                    list: false,
                    logical: String::new(),
                });
                logical.push(f.name.to_string());
                plan.map_fills.push(MapFill {
                    path: dotted(logical),
                    access: at,
                    value,
                });
                logical.pop();
                // A list of models still holds color leaves below its fill (a table column's `conditional` rules).
                if !matches!(ty, TypeExpr::List(TypeExpr::Ref(_, entry)) if entry().kind == ModelKind::Struct) {
                    continue;
                }
            }
        }
        let color_map = matches!(ty, TypeExpr::Map(inner) if is_color_leaf(inner));
        if is_color_leaf(f.ty) || color_map || is_block_leaf(f.ty) {
            let mut at = access.clone();
            at.push(Step {
                index: index(k),
                field: f.name.to_string(),
                tri: false,
                map: false,
                list: false,
                logical: String::new(),
            });
            logical.push(f.name.to_string());
            plan.color_sites.push(ColorSite {
                path: dotted(logical),
                access: at,
                list: is_list(f.ty),
                column: is_column_ref(f.ty),
                block: is_block_leaf(f.ty),
                binding: is_binding(f.ty),
                keywords: f.attrs.color_keywords.or_else(|| plan.keywords_at.get(&dotted(logical)).copied()),
                text: false,
            });
            logical.pop();
            continue;
        }
        if is_text_leaf(f.ty) && !access.iter().any(|s| s.map || s.list) {
            let mut at = access.clone();
            at.push(Step {
                index: index(k),
                field: f.name.to_string(),
                tri: false,
                map: false,
                list: false,
                logical: String::new(),
            });
            logical.push(f.name.to_string());
            plan.color_sites.push(ColorSite {
                path: dotted(logical),
                access: at,
                list: false,
                column: false,
                block: false,
                binding: false,
                keywords: None,
                text: true,
            });
            logical.pop();
            continue;
        }
        if let TypeExpr::Map(TypeExpr::Ref(_, entry)) = ty {
            let entry = entry();
            if entry.kind == ModelKind::Struct {
                let slots_before = plan.font_slots.len();
                logical.push(format!("{}.*", f.name));
                access.push(Step {
                    index: index(k),
                    field: f.name.to_string(),
                    tri: false,
                    map: true,
                    list: false,
                    logical: dotted(logical),
                });
                font_walk(entry, logical, access, opaque, seen, plan);
                access.pop();
                logical.pop();
                if plan.font_slots.len() > slots_before && entry.font_registry.is_empty() {
                    // A layer sets such a map by its entries' keys, which show no `extends`.
                    logical.push(f.name.to_string());
                    plan.opaque_fonts.insert(below_path(&dotted(logical)));
                    logical.pop();
                }
            }
            continue;
        }
        if let TypeExpr::Map(TypeExpr::List(TypeExpr::Ref(_, entry))) = ty {
            let entry = entry();
            if entry.kind == ModelKind::Struct {
                logical.push(format!("{}.*.*", f.name));
                access.push(Step {
                    index: index(k),
                    field: f.name.to_string(),
                    tri: false,
                    map: true,
                    list: true,
                    logical: dotted(logical),
                });
                font_walk(entry, logical, access, opaque, seen, plan);
                access.pop();
                logical.pop();
            }
            continue;
        }
        if let TypeExpr::List(TypeExpr::Ref(_, entry)) = ty {
            let entry = entry();
            if entry.kind == ModelKind::Struct {
                logical.push(format!("{}.*", f.name));
                access.push(Step {
                    index: index(k),
                    field: f.name.to_string(),
                    tri: false,
                    map: false,
                    list: true,
                    logical: dotted(logical),
                });
                font_walk(entry, logical, access, opaque, seen, plan);
                access.pop();
                logical.pop();
            }
            continue;
        }
        let TypeExpr::Ref(_, inner) = ty else {
            continue;
        };
        let inner = inner();
        if inner.kind != ModelKind::Struct {
            continue;
        }
        if f.attrs.flatten {
            access.push(Step {
                index: index(k),
                field: f.name.to_string(),
                tri: false,
                map: false,
                list: false,
                logical: dotted(logical),
            });
            font_walk(inner, logical, access, opaque, seen, plan);
        } else {
            logical.push(f.name.to_string());
            access.push(Step {
                index: index(k),
                field: f.name.to_string(),
                tri,
                map: false,
                list: false,
                logical: dotted(logical),
            });
            let here = dotted(logical);
            let inside = opaque.map(str::to_string).or_else(|| patch.then_some(here));
            font_walk(inner, logical, access, inside.as_deref(), seen, plan);
            logical.pop();
        }
        access.pop();
    }
    seen.pop();
}

fn walk(
    info: &'static ModelInfo,
    logical: &mut Vec<String>,
    access: &mut Vec<Step>,
    ctx: &Ctx,
    seen: &mut Vec<&'static str>,
    plan: &mut Plan,
) {
    if seen.contains(&info.name) {
        return;
    }
    seen.push(info.name);
    for (k, f) in info.fields.iter().enumerate() {
        let nested = model_of(f);
        if f.attrs.flatten {
            if let Some((inner, _)) = nested {
                access.push(Step {
                    index: index(k),
                    field: f.name.to_string(),
                    tri: false,
                    map: false,
                    list: false,
                    logical: dotted(logical),
                });
                walk(inner, logical, access, ctx, seen, plan);
                access.pop();
            }
            continue;
        }
        logical.push(f.name.to_string());
        let here = dotted(logical);
        access.push(Step {
            index: index(k),
            field: f.name.to_string(),
            tri: nested.is_some_and(|n| n.1),
            map: false,
            list: false,
            logical: here.clone(),
        });
        let nodes = if ctx.patch {
            &mut plan.patch_nodes
        } else {
            &mut plan.nodes
        };
        nodes.insert(
            here.clone(),
            Node {
                access: access.clone(),
                container: nested.is_some_and(|n| n.1),
                is_struct: nested.is_some_and(|n| !n.1),
                fill: f.attrs.fill_value,
                gates: plan.gates.clone(),
            },
        );
        for (to, keywords) in f.attrs.color_keywords_at {
            plan.keywords_at.insert(format!("{here}.{to}"), keywords);
        }
        if !ctx.patch && (!f.attrs.links_at.is_empty() || !f.attrs.fills_at.is_empty()) {
            plan.mounts.push(Mount {
                at: here.clone(),
                links: f.attrs.links_at,
                fills: f.attrs.fills_at,
            });
        }
        // A `Patch<_>` slot is walked only where nothing mirrors it whole: under `local`, or outside a
        // slot. Inside a slot it is one opaque container the mirror copies (D-23).
        let patch_inner = match f.ty {
            TypeExpr::Patch(TypeExpr::Ref(_, info))
            | TypeExpr::Option(TypeExpr::Patch(TypeExpr::Ref(_, info)))
                if f.attrs.local || ctx.slot.is_none() =>
            {
                Some(info())
            }
            _ => None,
        };
        let patch_slot = patch_inner.is_some();
        let descend = nested.or(patch_inner.map(|info| (info, true)));
        if patch_slot {
            if let Some(step) = access.last_mut() {
                step.tri = true;
            }
        }
        let gate = ctx.patch
            && ctx.slot.is_none()
            && (f.attrs.inherit_slot.is_none() || ctx.skip)
            && descend.is_some_and(|(_, tri)| !tri);
        if gate {
            plan.gates.push(access.clone());
        }
        match descend {
            Some((inner, tri)) => {
                let mirrored = |slot: (&[String], &[String])| {
                    let mut to = slot.1.to_vec();
                    to.extend(logical.iter().skip(slot.0.len()).cloned());
                    dotted(&to)
                };
                if f.attrs.local {
                    let sub = Ctx {
                        slot: None,
                        links: &[],
                        skip: true,
                        patch: ctx.patch || patch_slot,
                    };
                    walk(inner, logical, access, &sub, seen, plan);
                } else if let (Some(from), false) = (f.attrs.inherit_slot, ctx.skip) {
                    if let Some(slot) = ctx.slot {
                        if tri {
                            plan.mirrored.insert(here.clone());
                            plan.graph.insert(here.clone(), mirrored(slot));
                        }
                        walk(inner, logical, access, ctx, seen, plan);
                    } else {
                        let source: Vec<String> = from.split('.').map(str::to_string).collect();
                        if tri {
                            plan.graph.insert(here.clone(), from.to_string());
                        }
                        plan.slot_sources.push((here.clone(), from.to_string()));
                        for (leaf, _) in f.attrs.links {
                            if !has_field(inner, leaf) {
                                plan.errors.push(InheritError::UnknownLink {
                                    at: here.clone(),
                                    leaf: leaf.to_string(),
                                });
                            }
                        }
                        let at = logical.clone();
                        let sub = Ctx {
                            slot: Some((&at, &source)),
                            links: f.attrs.links,
                            skip: false,
                            patch: ctx.patch,
                        };
                        walk(inner, logical, access, &sub, seen, plan);
                    }
                } else {
                    if let (true, Some(slot), false) = (tri, ctx.slot, ctx.skip) {
                        plan.mirrored.insert(here.clone());
                        plan.graph.insert(here.clone(), mirrored(slot));
                    }
                    let below = Ctx {
                        slot: ctx.slot,
                        links: ctx.links,
                        skip: ctx.skip && !f.attrs.cascade,
                        patch: ctx.patch || patch_slot,
                    };
                    walk(inner, logical, access, &below, seen, plan);
                }
            }
            None => {
                if let Some((_, to)) = ctx.links.iter().find(|(leaf, _)| *leaf == f.name) {
                    plan.graph.insert(here, to.to_string());
                } else if let (Some(slot), false, false) = (ctx.slot, f.attrs.local, ctx.skip) {
                    let mut from = slot.1.to_vec();
                    from.extend(logical.iter().skip(slot.0.len()).cloned());
                    plan.mirrored.insert(here.clone());
                    plan.graph.insert(here, dotted(&from));
                } else if let Some(from) = f.attrs.inherit {
                    if from != here {
                        plan.graph.insert(here, from.to_string());
                    }
                }
            }
        }
        if gate {
            plan.gates.pop();
        }
        access.pop();
        logical.pop();
    }
    seen.pop();
}

/// The Rust expression for `step`s below `root`, with the `if let` lines that unwrap each
/// `Tri` container on the way (all but a container that is itself the end of the path).
fn access(
    root: &str,
    steps: &[Step],
    own_container: bool,
    mutable: bool,
    tag: &str,
    opens: &mut Vec<String>,
) -> String {
    let mut expr = root.to_string();
    let borrow = if mutable { "&mut " } else { "&" };
    let last = steps.len().saturating_sub(1);
    for (i, s) in steps.iter().enumerate() {
        let _ = write!(expr, ".{}", ident(&s.field));
        if s.map {
            let var = format!("{tag}{}", opens.len());
            let values = if mutable { "values_mut" } else { "values" };
            let items = if s.list { ".flatten().flatten()" } else { "" };
            opens.push(format!("for {var} in {expr}.{values}(){items} {{"));
            expr = var;
        } else if s.list {
            let var = format!("{tag}{}", opens.len());
            let iter = if mutable { "iter_mut" } else { "iter" };
            opens.push(format!("for {var} in {expr}.{iter}().flatten() {{"));
            expr = var;
        } else if s.tri && !(i == last && own_container) {
            let var = format!("{tag}{}", opens.len());
            opens.push(format!(
                "if let ::model_core::Tri::Value({var}) = {borrow}{expr} {{"
            ));
            expr = var;
        }
    }
    expr
}

/// As [`access`], mutable and through a container's own slot, for a color site: each map loop
/// binds its key and each list loop its index, pushed on `keys` in path order, so a refusal names
/// the concrete path.
fn keyed_access(root: &str, steps: &[Step], opens: &mut Vec<String>, keys: &mut Vec<String>) -> String {
    let mut expr = root.to_string();
    let last = steps.len().saturating_sub(1);
    for (i, s) in steps.iter().enumerate() {
        let _ = write!(expr, ".{}", ident(&s.field));
        if s.map {
            let n = opens.len();
            let (key, var) = (format!("k{n}"), format!("c{n}"));
            if s.list {
                let (index, items) = (format!("i{n}"), format!("l{n}"));
                opens.push(format!("for ({key}, {items}) in {expr}.iter_mut() {{"));
                opens.push(format!("for ({index}, {var}) in {items}.iter_mut().flatten().enumerate() {{"));
                keys.extend([key, index]);
            } else {
                opens.push(format!("for ({key}, {var}) in {expr}.iter_mut() {{"));
                keys.push(key);
            }
            expr = var;
        } else if s.list {
            let n = opens.len();
            let (index, var) = (format!("i{n}"), format!("c{n}"));
            opens.push(format!("for ({index}, {var}) in {expr}.iter_mut().flatten().enumerate() {{"));
            keys.push(index);
            expr = var;
        } else if s.tri && i != last {
            let var = format!("c{}", opens.len());
            opens.push(format!("if let ::model_core::Tri::Value({var}) = &mut {expr} {{"));
            expr = var;
        }
    }
    expr
}

fn ident(name: &str) -> String {
    const KEYWORDS: &[&str] = &[
        "as", "break", "const", "continue", "crate", "else", "enum", "extern", "false", "fn",
        "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
        "return", "self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use",
        "where", "while", "async", "await", "dyn", "abstract", "become", "box", "do", "final",
        "macro", "override", "priv", "typeof", "unsized", "virtual", "yield", "try",
    ];
    if KEYWORDS.contains(&name) {
        format!("r#{name}")
    } else {
        name.to_string()
    }
}

/// The `link_at` and `fill_at` of each mount: the same links an `inherit_slot` states, but for a
/// leaf or container below a field that is not a slot, because the type is shared by mounts at
/// other tiers that must not take them. A container takes its source whole and then leaf by leaf.
fn apply_mounts(plan: &mut Plan) {
    for mount in std::mem::take(&mut plan.mounts) {
        for (rel, from) in mount.links {
            let at = format!("{}.{rel}", mount.at);
            let Some(node) = plan.nodes.get(&at) else {
                plan.errors.push(InheritError::UnknownPath {
                    at: mount.at.clone(),
                    path: at,
                });
                continue;
            };
            if node.container {
                plan.slot_sources.push((at.clone(), from.to_string()));
            }
            plan.graph.insert(at.clone(), from.to_string());
            if node.container {
                let below = format!("{at}.");
                let kids: Vec<String> = plan
                    .nodes
                    .iter()
                    .filter(|(k, n)| k.starts_with(&below) && !n.is_struct)
                    .map(|(k, _)| k.clone())
                    .collect();
                for kid in kids {
                    let source = format!("{from}.{}", &kid[below.len()..]);
                    plan.graph.entry(kid.clone()).or_insert(source);
                    plan.mirrored.insert(kid);
                }
            }
        }
        for (rel, value) in mount.fills {
            let at = format!("{}.{rel}", mount.at);
            match plan.nodes.get_mut(&at) {
                Some(node) => node.fill = Some(*value),
                None => plan.errors.push(InheritError::UnknownPath {
                    at: mount.at.clone(),
                    path: at,
                }),
            }
        }
    }
}

/// Parents before children: a node follows its source, and every container above it or
/// above its source that is itself filled (so the container holds a value when read or written).
fn order(plan: &Plan) -> Result<Vec<String>, InheritError> {
    fn visit(
        n: &str,
        plan: &Plan,
        done: &mut IndexSet<String>,
        stack: &mut Vec<String>,
    ) -> Result<(), InheritError> {
        if done.contains(n) {
            return Ok(());
        }
        if stack.iter().any(|s| s == n) {
            let mut cycle = stack.clone();
            cycle.push(n.to_string());
            return Err(InheritError::Cycle(cycle));
        }
        stack.push(n.to_string());
        let mut deps: Vec<String> = Vec::new();
        for p in [Some(n), plan.graph.get(n).map(String::as_str)]
            .into_iter()
            .flatten()
        {
            let mut prefix = String::new();
            let segs: Vec<&str> = p.split('.').collect();
            for (i, seg) in segs.iter().enumerate() {
                if !prefix.is_empty() {
                    prefix.push('.');
                }
                prefix.push_str(seg);
                if i + 1 < segs.len() && plan.graph.contains_key(&prefix) {
                    deps.push(prefix.clone());
                }
            }
        }
        if let Some(from) = plan.graph.get(n) {
            deps.push(from.clone());
        }
        for d in deps {
            if d != n {
                visit(&d, plan, done, stack)?;
            }
        }
        stack.pop();
        if plan.graph.contains_key(n) {
            done.insert(n.to_string());
        }
        Ok(())
    }
    let mut done = IndexSet::new();
    for n in plan.graph.keys() {
        visit(n, plan, &mut done, &mut Vec::new())?;
    }
    Ok(done.into_iter().collect())
}

/// The inherit function for `root`'s patch, as Rust source. `patch_ty` is the root patch type
/// and `total_ty` the root model, as the generated file names them (`super::StylePatch`, `super::Style`). `convert` lists the `(target, reason)` links whose
/// two leaves are different types: they fill through `TryFrom` ([`FillTry`]) and are named in the output.
pub fn emit(
    root: &'static ModelInfo,
    patch_ty: &str,
    total_ty: &str,
    convert: &[(&str, &str)],
    no_source: &[&str],
    colors: Option<&str>,
    fonts: Option<&str>,
) -> Result<String, InheritError> {
    let mut plan = Plan::default();
    let mut logical = vec![root.name.to_string()];
    let ctx = Ctx {
        slot: None,
        links: &[],
        skip: false,
        patch: false,
    };
    walk(
        root,
        &mut logical,
        &mut Vec::new(),
        &ctx,
        &mut Vec::new(),
        &mut plan,
    );
    font_walk(
        root,
        &mut vec![root.name.to_string()],
        &mut Vec::new(),
        None,
        &mut Vec::new(),
        &mut plan,
    );
    apply_mounts(&mut plan);
    if let Some(e) = plan.errors.first() {
        return Err(e.clone());
    }
    if let (Some(slot), true) = (plan.font_slots.first(), plan.registry_fields.is_empty()) {
        return Err(InheritError::NoFontRegistry {
            at: slot.path.clone(),
        });
    }
    let nodes = &plan.nodes;
    let exists =
        |p: &str| nodes.contains_key(p) || nodes.keys().any(|k| k.starts_with(&format!("{p}.")));
    for (at, from) in &plan.slot_sources {
        if !exists(from) {
            return Err(InheritError::UnknownPath {
                at: at.clone(),
                path: from.clone(),
            });
        }
    }
    // A leaf a slot mirrors but its source lacks has nothing to take (a model folded from two
    // Python classes can hold more leaves than the slot it sits in); it is listed in the output.
    for (target, _) in convert {
        if !plan.graph.contains_key(*target) {
            return Err(InheritError::UnknownConvert(target.to_string()));
        }
    }
    let mut orphans = Vec::new();
    let mut unlisted = None;
    plan.graph.retain(|to, from| {
        let orphan = plan.mirrored.contains(to) && !nodes.contains_key(from);
        if orphan {
            if !no_source.contains(&to.as_str()) {
                unlisted.get_or_insert_with(|| InheritError::NoSource {
                    at: to.clone(),
                    path: from.clone(),
                });
            }
            orphans.push((to.clone(), from.clone()));
        }
        !orphan
    });
    if let Some(e) = unlisted {
        return Err(e);
    }
    if let Some(stale) = no_source
        .iter()
        .find(|t| !orphans.iter().any(|(o, _)| o == *t))
    {
        return Err(InheritError::UnknownOrphan(stale.to_string()));
    }
    for (to, from) in &plan.graph {
        let (Some(t), Some(s)) = (plan.patch_nodes.get(to).or_else(|| nodes.get(to)), nodes.get(from)) else {
            return Err(InheritError::UnknownPath {
                at: to.clone(),
                path: from.clone(),
            });
        };
        // An absent model may take a model that is always set (`Tri` from a plain struct).
        if t.container != s.container && !(t.container && s.is_struct) {
            return Err(InheritError::KindMismatch {
                at: to.clone(),
                path: from.clone(),
            });
        }
    }
    let mut out = String::new();
    let _ = writeln!(
        out,
        "//! Generated by `model_core::inherit::emit` from the field tables of `{}`; do not edit.",
        root.name
    );
    let _ = writeln!(out, "//! Parents first; the compiler checks every link.");
    if !orphans.is_empty() {
        let _ = writeln!(
            out,
            "//!\n//! Mirrored leaves whose slot source has no such leaf (nothing to take):"
        );
        for (to, from) in &orphans {
            let _ = writeln!(out, "//! - {to} <- {from}");
        }
    }
    if !convert.is_empty() {
        let _ = writeln!(
            out,
            "//!\n//! Converted through `TryFrom` (the leaves differ in type):"
        );
        for (t, why) in convert {
            let _ = writeln!(out, "//! - {t}: {why}");
        }
    }
    out.push('\n');
    let _ = writeln!(out, "#![allow(clippy::all)]\n");
    let import = if convert.is_empty() {
        "FillFrom"
    } else {
        "{FillFrom, FillTry}"
    };
    let _ = writeln!(out, "use ::model_core::{import};\nuse ::model_core::cascade::NONE;\n");
    // One closure per link (a row of `LINKS`), so the stack a call needs does not grow with the style
    // tree: a single function holding every link's bindings outgrows a thread's stack in a debug build.
    let mut links = Vec::new();
    for to in order(&plan)? {
        let (Some(from), Some(t)) = (plan.graph.get(&to), plan.patch_nodes.get(&to).or_else(|| nodes.get(&to))) else {
            continue;
        };
        let Some(s) = nodes.get(from) else { continue };
        // The source is read out before the target is borrowed: both may sit below one `Shared` subtree, which a
        // write borrows whole.
        let mut reads = Vec::new();
        let source = access("style", &s.access, s.container, false, "s", &mut reads);
        let mut opens = Vec::new();
        let target = access("style", &t.access, t.container, true, "t", &mut opens);
        let fallible = convert.iter().any(|(t, _)| *t == to);
        let mut body = if reads.is_empty() {
            format!("let from = {source}.clone(); ")
        } else {
            format!("let mut read = None; {} read = Some({source}.clone());{} let Some(from) = read else {{ return }}; ", reads.join(" "), " }".repeat(reads.len()))
        };
        body.push_str(&opens.join(" "));
        for g in &t.gates {
            let mut unused = Vec::new();
            let gate = access("style", g, false, false, "t", &mut unused);
            let _ = write!(body, " if ::model_core::Empty::is_empty(&{gate}) {{ return; }}");
        }
        let run = if fallible {
            format!(" if let Err(why) = {target}.fill_try(&from) {{ refused.push(::model_core::Refused::other(\"{to}\", why)); }}")
        } else {
            format!(" {target}.fill_from(&from);")
        };
        body.push_str(&run);
        body.push_str(&" }".repeat(opens.len()));
        let refused = if fallible { "refused" } else { "_" };
        links.push((from.clone(), to.clone(), format!("|style, {refused}| {{ {} }}", body.trim())));
    }
    // Named fonts: the registry folds its own `extends` chain, then each slot that names a font
    // takes the fields the entry sets under its own. Runs on the folded patch before the inherit.
    // One closure per slot, in `expand`, over a snapshot of the folded registry: a slot inside a map
    // of models is expanded value by value.
    let mut expands = String::new();
    for slot in &plan.font_slots {
        let mut write = Vec::new();
        let at = access("style", &slot.access, false, true, "t", &mut write);
        let p = below(root.name, &slot.path);
        let fields = plan
            .registry_fields
            .iter()
            .filter(|f| slot.model.fields.iter().any(|own| own.name == **f))
            .map(|f| ident(f))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(
            expands,
            "    (|style: &mut {patch_ty}, refused: &mut Vec<::model_core::Refused>| {{ {}expand_font!(fonts, refused, {at}, \"{p}\", [{fields}]);{} }})(style, &mut refused);",
            write.iter().map(|o| format!("{o} ")).collect::<String>(),
            " }".repeat(write.len())
        );
    }
    if !expands.is_empty() {
        expands.insert_str(0, "    let fonts = style.fonts.clone();\n");
    }
    // Whether a patch names a font in any slot, a sparse one included: what an apply restarts for.
    let mut names = String::new();
    for slot in &plan.font_slots {
        let mut opens = Vec::new();
        let at = access("style", &slot.access, false, false, "t", &mut opens);
        let _ = writeln!(
            names,
            "    {}if matches!({at}.extends, ::model_core::Tri::Value(_)) {{ return true; }}{}",
            opens.iter().map(|o| format!("{o} ")).collect::<String>(),
            " }".repeat(opens.len())
        );
    }
    // Color tokens: every color leaf goes through the hook's resolver, in a block of its own.
    match colors {
        None => {
            let _ = writeln!(
                out,
                "pub fn resolve_colors(_: &mut {patch_ty}, _: Option<&{patch_ty}>, _: Option<&str>, _: &str, _: Option<&::model_core::cascade::Memo>) -> Result<(), Vec<::model_core::Refused>> {{\n    Ok(())\n}}\n"
            );
        }
        Some(hook) => {
            let mut body = String::new();
            for site in &plan.color_sites {
                let mut opens = Vec::new();
                let mut keys = Vec::new();
                let at = keyed_access("style", &site.access, &mut opens, &mut keys);
                let p = below(root.name, &site.path);
                // A binding's colors sit under the binding by value, named
                // by path (`category_colors.<name>.<value>`), not under its `values` field.
                let named = if site.binding {
                    p.rsplit_once('.').map_or(p.as_str(), |(head, _)| head)
                } else {
                    p.as_str()
                };
                let path = format!("format!(\"{}\"{})", named.replace('*', "{}"), keys.iter().map(|k| format!(", {k}")).collect::<String>());
                let (tr, method) = if site.block {
                    ("TokenBlock", "resolve_block")
                } else if site.list {
                    ("TokenListSlot", "resolve_tokens")
                } else {
                    ("TokenSlot", "resolve_tokens")
                };
                let in_annotations = p.split('.').any(|seg| seg == "annotations");
                let call = if site.text {
                    let law = if in_annotations { "resolve_annotation_text" } else { "resolve_column" };
                    format!("{hook}::{law}(&ctx, s)")
                } else if site.column {
                    format!("{hook}::resolve_column(&ctx, s)")
                } else if site.binding {
                    format!("{hook}::resolve_binding(&ctx, s)")
                } else if let Some(keywords) = site.keywords {
                    format!("{hook}::resolve_except(&ctx, {keywords}, s)")
                } else if in_annotations {
                    format!("{hook}::resolve_annotation(&ctx, s)")
                } else {
                    format!("{hook}::resolve(&ctx, s)")
                };
                let run = format!("if let Err(why) = ::model_core::{tr}::{method}(&mut {at}, &mut |s| {call}) {{ refused.push(::model_core::Refused::color({path}, why)); }}");
                // Read first: a mutable path copies every shared patch it passes, which a slot the resolver leaves as it is never needs.
                let mut reads = Vec::new();
                let read = access("style", &site.access, true, false, "r", &mut reads);
                let holds = format!(
                    "'changes: {{ {}if ::model_core::{tr}::changes(&{read}, &mut |s| {call}) {{ break 'changes true; }}{} false }}",
                    reads.iter().map(|o| format!("{o} ")).collect::<String>(),
                    " }".repeat(reads.len())
                );
                let _ = writeln!(body, "{}", site_line(&p, &[format!("if {holds} {{")], &site_line_inner(&opens, &run)));
            }
            for site in &plan.palette_sites {
                let mut opens = Vec::new();
                let at = access("style", &site.access, true, true, "c", &mut opens);
                let p = below(root.name, &site.path);
                let leaf = if site.name_only {
                    "palette_name_leaf"
                } else {
                    "palette_leaf"
                };
                // A palette of colors reads its owner's `gray_series` beside it, then the same field of the style it resolves
                // over: a chart family may set its own, and a chart's own palette answers to its family's.
                let call = match at.rsplit_once('.') {
                    Some((owner, _)) if !site.name_only => {
                        let steps = site.access.split_last().map_or(&[][..], |(_, steps)| steps);
                        let reach = if steps.iter().any(|s| s.map || s.list) {
                            "None".to_string()
                        } else {
                            let mut walk = String::from("(|| { let x = with?;");
                            for s in steps {
                                let _ = write!(walk, " let x = &x.{};", ident(&s.field));
                                if s.tri {
                                    walk.push_str(" let ::model_core::Tri::Value(x) = x else { return None };");
                                }
                            }
                            walk.push_str(" x.gray_series.clone() })()");
                            walk
                        };
                        format!("{hook}::{leaf}(&ctx, &{owner}.gray_series, {reach}, &mut {at})")
                    }
                    _ => format!("{hook}::{leaf}(&ctx, &mut {at})"),
                };
                let run = format!("if let Err(why) = {call} {{ refused.push(::model_core::Refused::other(\"{p}\", why)); }}");
                let _ = writeln!(body, "{}", site_line(&p, &opens, &run));
            }
            // One line per site; a function holds a run of them, so no one frame grows with the model
            // (a debug build gives every closure its slot).
            let sites: Vec<String> = body.lines().map(|line| format!("{line}\n")).collect();
            let mut calls = String::new();
            for (i, run) in sites.chunks(COLOR_SITES_PER_FN).enumerate() {
                let run: String = run.concat();
                let with = if run.contains("with?") { "with" } else { "_with" };
                let _ = writeln!(
                    out,
                    "#[rustfmt::skip]\nfn resolve_colors_{i}(style: &mut {patch_ty}, {with}: Option<&{patch_ty}>, ctx: &{hook}::Ctx, under: &str, refused: &mut Vec<::model_core::Refused>) {{\n{run}}}\n"
                );
                let _ = writeln!(calls, "    resolve_colors_{i}(style, with, ctx, under, &mut refused);");
            }
            let _ = writeln!(
                out,
                "#[rustfmt::skip]\npub fn resolve_colors(style: &mut {patch_ty}, with: Option<&{patch_ty}>, canvas: Option<&str>, under: &str, memo: Option<&::model_core::cascade::Memo>) -> Result<(), Vec<::model_core::Refused>> {{\n    let mut fresh = None;\n    let ctx = {hook}::ctx_in(memo, with.unwrap_or(style), canvas, &mut fresh);\n    let mut refused = Vec::new();\n{calls}    if refused.is_empty() {{\n        Ok(())\n    }} else {{\n        Err(refused)\n    }}\n}}\n"
            );
        }
    }
    let registry = if plan.registry_fields.is_empty() {
        String::new()
    } else {
        let fills: String = plan
            .registry_fields
            .iter()
            .map(|f| {
                let f = ident(f);
                format!("            entry.{f}.fill_from(&parent.{f});\n")
            })
            .collect();
        let ramp = fonts.map_or(String::new(), |hook| {
            format!("    {hook}::registry(&style.fonts, &extended, &mut refused);\n")
        });
        format!(
            "    let names: Vec<String> = style.fonts.keys().cloned().collect();\n    let extended: Vec<(String, String)> = style.fonts.iter().filter_map(|(n, e)| match &e.extends {{ ::model_core::Tri::Value(from) => Some((n.clone(), from.clone())), _ => None }}).collect();\n    for _ in 0..=names.len() {{\n        for name in &names {{\n            let Some(::model_core::Tri::Value(from)) = style.fonts.get(name).map(|e| e.extends.clone()) else {{ continue }};\n            let Some(parent) = style.fonts.get(&from).cloned() else {{\n                let mut sorted = names.clone();\n                sorted.sort();\n                let known = sorted.join(\", \");\n                refused.push(::model_core::Refused::other(\"fonts\", format!(\"Unknown font '{{from}}' at style.fonts.{{name}}. Known fonts: {{known}}.\")));\n                if let Some(entry) = style.fonts.get_mut(name) {{ entry.extends = ::model_core::Tri::Unset; }}\n                continue;\n            }};\n            if matches!(parent.extends, ::model_core::Tri::Value(_)) {{ continue }}\n            if let Some(entry) = style.fonts.get_mut(name) {{\n{fills}                entry.extends = ::model_core::Tri::Unset;\n            }}\n        }}\n    }}\n    if style.fonts.values().any(|e| matches!(e.extends, ::model_core::Tri::Value(_))) {{\n        let parents: ::std::collections::BTreeMap<&str, &str> = extended.iter().map(|(n, f)| (n.as_str(), f.as_str())).collect();\n        let cycle = names.iter().find_map(|name| {{\n            let mut chain = vec![name.as_str()];\n            while let Some(next) = chain.last().and_then(|last| parents.get(last)).copied() {{\n                if let Some(at) = chain.iter().position(|seen| *seen == next) {{\n                    chain.push(next);\n                    return chain.get(at..).map(|cycle| cycle.join(\" -> \"));\n                }}\n                chain.push(next);\n            }}\n            None\n        }});\n        let message = match cycle {{ Some(cycle) => format!(\"Fonts extend in a cycle at style.fonts: {{cycle}}.\"), None => \"Fonts extend in a cycle at style.fonts.\".to_string() }};\n        refused.push(::model_core::Refused::other(\"fonts\", message));\n    }}\n{ramp}"
        )
    };
    let opaque: Vec<String> = plan.opaque_fonts.iter().map(|p| format!("{p:?}")).collect();
    let _ = writeln!(
        out,
        "pub static OPAQUE_FONTS: [&str; {}] = [{}];\n",
        opaque.len(),
        opaque.join(", ")
    );
    if !expands.is_empty() {
        let _ = writeln!(out, "{EXPAND_FONT}");
    }
    if expands.is_empty() && registry.is_empty() {
        let _ = writeln!(
            out,
            "pub fn expand(_: &mut {patch_ty}) -> Result<(), Vec<::model_core::Refused>> {{\n    Ok(())\n}}\n"
        );
    } else {
        let _ = writeln!(
        out,
        "#[rustfmt::skip]\npub fn expand(style: &mut {patch_ty}) -> Result<(), Vec<::model_core::Refused>> {{\n    let mut refused = Vec::new();\n{registry}{expands}    if refused.is_empty() {{\n        Ok(())\n    }} else {{\n        Err(refused)\n    }}\n}}\n"
    );
    }
    let _ = writeln!(
        out,
        "#[rustfmt::skip]\npub fn names_fonts({}: &{patch_ty}) -> bool {{\n{names}    false\n}}\n",
        if names.is_empty() { "_" } else { "style" }
    );
    // Font stacks: every font's family goes through the fonts hook, which rewrites a stack as it
    // paints (the board's emoji family).
    let mut families = String::new();
    if let Some(hook) = fonts {
        for site in &plan.family_sites {
            let mut opens = Vec::new();
            let mut keys = Vec::new();
            let at = keyed_access("style", &site.access, &mut opens, &mut keys);
            let p = below(root.name, &site.path);
            let path = format!("format!(\"{}\"{})", p.replace('*', "{}"), keys.iter().map(|k| format!(", {k}")).collect::<String>());
            let _ = writeln!(
                families,
                "    {}if let Err(why) = ::model_core::TokenSlot::resolve_tokens(&mut {at}, &mut |s| Ok({hook}::family(&ctx, s))) {{ refused.push(::model_core::Refused::other({path}, why.reason)); }}{}",
                opens.iter().map(|o| format!("{o} ")).collect::<String>(),
                " }".repeat(opens.len())
            );
        }
    }
    match fonts {
        Some(hook) if !families.is_empty() => {
            let _ = writeln!(
                out,
                "pub static FAMILY_FROM: &[&str] = {hook}::FAMILY_FROM;\n\n#[rustfmt::skip]\npub fn resolve_families(style: &mut {patch_ty}) -> Result<(), Vec<::model_core::Refused>> {{\n    let Some(ctx) = {hook}::family_ctx(style) else {{ return Ok(()) }};\n    let mut refused = Vec::new();\n{families}    if refused.is_empty() {{\n        Ok(())\n    }} else {{\n        Err(refused)\n    }}\n}}\n"
            );
        }
        _ => {
            let _ = writeln!(
                out,
                "pub static FAMILY_FROM: &[&str] = &[];\n\npub fn resolve_families(_: &mut {patch_ty}) -> Result<(), Vec<::model_core::Refused>> {{\n    Ok(())\n}}\n"
            );
        }
    }
    // One closure per fill (a row of `FILLS`), so no one frame grows with the model.
    let fill_row = |target: &str, opens: &[String], v: crate::Value, path: &str| {
        let p = below(root.name, path);
        format!(
            "    |style, filled, refused| {{ {}match ::model_core::FillDefault::fill_default(&mut {target}, ::model_core::Value::{v:?}) {{ Some(true) => filled(\"{p}\"), Some(false) => {{}}, None => refused.push(::model_core::Refused::other(\"{p}\", \"the fill literal is refused by its type\")) }}{} }},\n",
            opens.iter().map(|o| format!("{o} ")).collect::<String>(),
            " }".repeat(opens.len())
        )
    };
    let mut fills = Vec::new();
    for (path, n) in nodes {
        let Some(v) = n.fill else { continue };
        let mut opens = Vec::new();
        let target = access("style", &n.access, n.container, true, "t", &mut opens);
        fills.push(fill_row(&target, &opens, v, path));
    }
    for site in &plan.map_fills {
        let mut opens = Vec::new();
        let target = access("style", &site.access, false, true, "t", &mut opens);
        fills.push(fill_row(&target, &opens, site.value, &site.path));
    }
    let _ = writeln!(
        out,
        "#[rustfmt::skip]\nstatic FILLS: [fn(&mut {patch_ty}, &mut dyn FnMut(&str), &mut Vec<::model_core::Refused>); {}] = [\n{}];\n",
        fills.len(),
        fills.concat()
    );
    let _ = writeln!(
        out,
        "pub fn fill(style: &mut {patch_ty}, filled: &mut dyn FnMut(&str)) -> Result<(), Vec<::model_core::Refused>> {{\n    let mut refused = Vec::new();\n    for run in &FILLS {{\n        run(style, filled, &mut refused);\n    }}\n    if refused.is_empty() {{\n        Ok(())\n    }} else {{\n        Err(refused)\n    }}\n}}\n"
    );
    let _ = writeln!(
        out,
        "pub fn inherit(style: &mut {patch_ty}) -> Result<(), Vec<::model_core::Refused>> {{\n    let mut refused = Vec::new();\n    for (_, _, run) in LINKS.iter().take({}) {{\n        run(style, &mut refused);\n    }}\n    if refused.is_empty() {{\n        Ok(())\n    }} else {{\n        Err(refused)\n    }}\n}}\n",
        links.len()
    );
    tables(&mut out, root, &plan, &links, patch_ty, total_ty);
    Ok(out)
}

/// A color site on one line: the path test, the `if let` / `for` lines that reach the slot, `run`.
fn site_line(path: &str, opens: &[String], run: &str) -> String {
    format!("    if under.is_empty() || {path:?}.starts_with(under) {{ {} }}", site_line_inner(opens, run))
}

/// `run` under the `if let` / `for` lines that reach its slot.
fn site_line_inner(opens: &[String], run: &str) -> String {
    let mut line = String::new();
    for o in opens {
        line.push_str(o);
        line.push(' ');
    }
    line.push_str(run);
    line.push_str(&" }".repeat(opens.len()));
    line
}

/// The authored path below the root: `Style.charts.font` is `charts.font`.
fn below(root: &str, path: &str) -> String {
    path.strip_prefix(root)
        .and_then(|p| p.strip_prefix('.'))
        .unwrap_or(path)
        .to_string()
}

/// The cascade tables: node ids by sorted authored path, each node's field-index path (the derived
/// `Leaf` path ops read it), and the link table in topological order.
fn tables(
    out: &mut String,
    root: &ModelInfo,
    plan: &Plan,
    links: &[(String, String, String)],
    patch_ty: &str,
    total_ty: &str,
) {
    // A leaf below a `Patch<_>` slot is a node only where a link fills it, with the structs above it.
    let mut inside: IndexSet<&str> = IndexSet::new();
    for (_, to, _) in links {
        let mut at = to.as_str();
        while plan.patch_nodes.contains_key(at) && inside.insert(at) {
            at = at.rsplit_once('.').map_or("", |(head, _)| head);
        }
    }
    let mut ids: Vec<(String, &Node)> = plan
        .nodes
        .iter()
        .chain(plan.patch_nodes.iter().filter(|(p, _)| inside.contains(p.as_str())))
        .map(|(p, n)| (below(root.name, p), n))
        .collect();
    ids.sort_by(|a, b| a.0.cmp(&b.0));
    let id_of = |logical: &str| -> usize {
        let key = below(root.name, logical);
        ids.binary_search_by(|(p, _)| p.as_str().cmp(&key))
            .unwrap_or(0)
    };
    let parent_of = |path: &str| -> String {
        match path.rsplit_once('.') {
            Some((p, _)) => p.to_string(),
            None => String::new(),
        }
    };
    let mut paths = String::new();
    let (mut parents, mut owners, mut null_unset, mut steps) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (id, (path, node)) in ids.iter().enumerate() {
        let _ = writeln!(paths, "    \"{path}\",");
        let parent = parent_of(path);
        let pid = if parent.is_empty() {
            None
        } else {
            ids.binary_search_by(|(p, _)| p.as_str().cmp(&parent)).ok()
        };
        parents.push(pid);
        // The value that is rebuilt: the outermost absent container this node sits in, else the node.
        let outer = node
            .access
            .iter()
            .find(|s| s.tri)
            .map(|s| s.logical.clone());
        owners.push(match (&outer, node.is_struct) {
            (Some(l), _) => Some(id_of(l)),
            (None, true) => None,
            (None, false) => Some(id),
        });
        // An absent container's `null` refills from its source, as an unset one does (`FillFrom for Tri`).
        null_unset.push(node.access.last().is_some_and(|s| s.tri));
        steps.push(node.access.iter().map(|s| usize::from(s.index)).collect::<Vec<_>>());
    }
    let n = ids.len();
    let ids_or_none = |v: &[Option<usize>]| v.iter().map(|i| i.map_or("NONE".to_string(), |i| i.to_string())).collect::<Vec<_>>().join(", ");
    let _ = writeln!(out, "static PATHS: [&str; {n}] = [\n{paths}];\n");
    let _ = writeln!(out, "#[rustfmt::skip]\nstatic PARENT: [u16; {n}] = [{}];\n", ids_or_none(&parents));
    let _ = writeln!(out, "#[rustfmt::skip]\nstatic OWNER: [u16; {n}] = [{}];\n", ids_or_none(&owners));
    let _ = writeln!(
        out,
        "#[rustfmt::skip]\nstatic NULL_UNSET: [bool; {n}] = [{}];\n",
        null_unset.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
    );
    csr(out, "STEPS", &steps);
    // A link into a gated node also reads its outermost gate: a layer that writes the struct changes
    // whether the link fills, so the link runs again from there.
    let mut table: Vec<(usize, usize, &str)> = links
        .iter()
        .map(|(from, to, run)| (id_of(from), id_of(to), run.as_str()))
        .collect();
    for (_, to, run) in links {
        if let Some(gate) = plan.patch_nodes.get(to).and_then(|n| n.gates.first().and_then(|g| g.last())) {
            table.push((id_of(&gate.logical), id_of(to), run.as_str()));
        }
    }
    let mut rows = String::new();
    for (from, to, run) in &table {
        let _ = writeln!(rows, "    ({from}, {to}, {run}),");
    }
    let _ = writeln!(
        out,
        "#[rustfmt::skip]\ntype Link = (u16, u16, fn(&mut {patch_ty}, &mut Vec<::model_core::Refused>));\n\n#[rustfmt::skip]\nstatic LINKS: [Link; {}] = [\n{rows}];\n",
        table.len()
    );
    let mut by_from: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut by_to: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (k, (from, to, _)) in table.iter().enumerate() {
        by_from.get_mut(*from).into_iter().for_each(|v| v.push(k));
        by_to.get_mut(*to).into_iter().for_each(|v| v.push(k));
    }
    for (id, (path, _)) in ids.iter().enumerate() {
        if let Ok(p) = ids.binary_search_by(|(q, _)| q.as_str().cmp(&parent_of(path))) {
            children.get_mut(p).into_iter().for_each(|v| v.push(id));
        }
    }
    csr(out, "BY_FROM", &by_from);
    csr(out, "BY_TO", &by_to);
    csr(out, "CHILDREN", &children);
    let _ = writeln!(
        out,
        "#[rustfmt::skip]\npub static TABLES: ::model_core::Tables<{total_ty}> = ::model_core::Tables {{\n    paths: &PATHS,\n    parent: &PARENT,\n    steps: ::model_core::cascade::Csr {{ start: &STEPS_START, items: &STEPS_ITEMS }},\n    null_unset: &NULL_UNSET,\n    by_from: ::model_core::cascade::Csr {{ start: &BY_FROM_START, items: &BY_FROM_ITEMS }},\n    by_to: ::model_core::cascade::Csr {{ start: &BY_TO_START, items: &BY_TO_ITEMS }},\n    children: ::model_core::cascade::Csr {{ start: &CHILDREN_START, items: &CHILDREN_ITEMS }},\n    owner: &OWNER,\n    links: &LINKS,\n    inherit,\n    fill,\n    expand,\n    names_fonts,\n    opaque_fonts: &OPAQUE_FONTS,\n    resolve_colors,\n    resolve_families,\n    family_from: FAMILY_FROM,\n}};"
    );
}

/// A list of ids per node as two flat arrays (`<name>_START`, `<name>_ITEMS`).
fn csr(out: &mut String, name: &str, lists: &[Vec<usize>]) {
    let mut start = 0;
    let mut starts = vec![0usize];
    let mut items = Vec::new();
    for l in lists {
        items.extend(l.iter().map(ToString::to_string));
        start += l.len();
        starts.push(start);
    }
    let _ = writeln!(
        out,
        "#[rustfmt::skip]\nstatic {name}_START: [u32; {}] = [{}];\n#[rustfmt::skip]\nstatic {name}_ITEMS: [u16; {}] = [{}];\n",
        starts.len(),
        starts.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "),
        items.len(),
        items.join(", ")
    );
}
