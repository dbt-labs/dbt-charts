//! The cascade of a resolved style, whole and incremental (spec § 10, D-32).
//!
//! A [`Resolved`] holds the folded patch (what the layers set), the inherited patch (every leaf
//! filled) and the total value. [`Resolved::apply`] resolves a patch over it by running only the
//! links whose source changed and rebuilding only the values a changed leaf sits in; the result is
//! the one a full recompute gives. The tables come from `inherit::emit`; nothing here knows a model.
//!
//! `Resolved::base` first resolves every color token and categorical palette name in the folded
//! patch (`Tables.resolve_colors`: a color leaf is a facet named `color`, `theme.background`
//! stays for the board's canvas; a gradient's or scale's palette keeps its name, with a role
//! replaced, and its colors resolve; a board's `palettes:`/`roles:` rebind the theme's tokens,
//! which the theme loads under) and then expands the named fonts over the folded patch
//! (`Tables.expand`: the `style.fonts` registry folds its own `extends` chain, then each slot that
//! names a font, a sparse `Patch` slot included, takes the fields the entry sets under its own and
//! drops the name; an unknown name is a `Refused`), keeping the unexpanded layers as
//! `Resolved.raw`. `apply` starts again from `raw` when an upper layer touches `fonts`, an
//! `extends`, or a sparse slot that holds a font (`Tables.opaque_fonts`) and names one. Both finish
//! the inherited patch with the generated `fill` (each `fill` literal, once the inherit has run,
//! where its container is set and the leaf is not; `Tables.fill`) and then write every font stack
//! as it paints (`Tables.resolve_families`), so a reader of a family takes it as it stands.

use crate::{Build, Empty, Leaf, Lift, Refused, SetLeaves, Share, Slot, Tri, Unset};
use std::fmt;
use std::sync::Arc;

/// Lists of node or link ids per node, flat: the items of node `n` are `items[start[n]..start[n + 1]]`.
pub struct Csr {
    pub start: &'static [u32],
    pub items: &'static [u16],
}

impl Csr {
    pub fn get(&self, id: u16) -> &'static [u16] {
        let i = usize::from(id);
        match (self.start.get(i), self.start.get(i + 1)) {
            (Some(&a), Some(&b)) => self.items.get(a as usize..b as usize).unwrap_or(&[]),
            _ => &[],
        }
    }
}

/// A link: its source node, its target node and the function that runs it.
pub type Link<T> = (u16, u16, fn(&mut <T as Leaf>::Patch, &mut Vec<Refused>));

/// Called with the authored path of each leaf a fill set.
pub type Filled<'a> = &'a mut dyn FnMut(&str);

/// The color pass: the patch to resolve, the patch whose palette bindings and roles apply (`None`:
/// the first patch's own, as it stands before the pass), when the card canvas is known that canvas
/// (with it the pass only replaces the canvas token, leaving every other token for the pass that
/// resolves them), and the path prefix of the leaves it visits (`""` for every leaf).
pub type ResolveColors<T> =
    fn(&mut <T as Leaf>::Patch, Option<&<T as Leaf>::Patch>, Option<&str>, &str, Option<&Memo>) -> Result<(), Vec<Refused>>;

/// What a color pass keeps between calls: the hook's context for the palettes and roles it was built
/// from, which a style applied many times would otherwise rebuild per call. The hook owns the type.
pub type Memo = std::sync::OnceLock<Box<dyn std::any::Any + Send + Sync>>;

/// One generated cascade for a root model `T`.
pub struct Tables<T: Leaf + 'static> {
    /// Every field of the tree by authored path below the root, sorted; a node's id is its index.
    pub paths: &'static [&'static str],
    /// Each node's parent node, `NONE` at the top.
    pub parent: &'static [u16],
    /// The node whose value is rebuilt when this node changes: the node itself, or the outermost
    /// absent container it sits in.
    pub owner: &'static [u16],
    /// The links whose source is the node.
    pub by_from: Csr,
    /// The links whose target is the node.
    pub by_to: Csr,
    /// The nodes directly below the node.
    pub children: Csr,
    /// Each node's field indices below the root: the path the derived `Leaf` path ops take.
    pub steps: Csr,
    /// Whether a node's `null` reads as unset (an absent container: a link refills it).
    pub null_unset: &'static [bool],
    /// `(source, target, run)` in topological order, `run` being the full pass's own link.
    pub links: &'static [Link<T>],
    /// The full inherit pass: the reference the incremental one must equal.
    pub inherit: fn(&mut T::Patch) -> Result<(), Vec<Refused>>,
    /// Set each leaf's `fill` literal where the inherited patch has its container and not the leaf,
    /// reporting the authored path of each.
    pub fill: fn(&mut T::Patch, Filled<'_>) -> Result<(), Vec<Refused>>,
    /// Expand the named fonts of a folded patch: each slot that `extends` one takes the fields the
    /// font sets under its own, and the name is dropped.
    pub expand: fn(&mut T::Patch) -> Result<(), Vec<Refused>>,
    /// Whether a patch names a font (`extends`) in any font slot, a sparse slot's included.
    pub names_fonts: fn(&T::Patch) -> bool,
    /// Sparse slots that hold a font slot: setting one may bring an `extends` the set paths do not show, so a layer
    /// that sets one restarts when it [names a font](Tables::names_fonts).
    pub opaque_fonts: &'static [&'static str],
    /// Replace each color token in the first patch with the color it names, in the palette and
    /// role context of the second.
    pub resolve_colors: ResolveColors<T>,
    /// Write each font's family as the stack it paints: run on the inherited patch once it is filled,
    /// so every reader of a family holds the painted one.
    pub resolve_families: fn(&mut T::Patch) -> Result<(), Vec<Refused>>,
    /// The leaves `resolve_families` reads: an upper layer that sets one starts again from `raw`.
    pub family_from: &'static [&'static str],
}

/// No parent.
pub const NONE: u16 = u16::MAX;

impl<T: Leaf + 'static> Tables<T> {
    /// Set a node of the inherited patch to the folded patch's value (unset where it has none).
    fn copy(&self, id: u16, folded: &T::Patch, inherited: &mut T::Patch) {
        T::copy_at(inherited, Some(folded), self.steps.get(id));
    }

    /// Whether the folded patch leaves a node unset.
    fn unset(&self, id: u16, folded: &T::Patch) -> bool {
        let null_unset = self.null_unset.get(usize::from(id)).copied().unwrap_or(false);
        T::unset_at(folded, self.steps.get(id), null_unset)
    }

    /// Rebuild a node's value in the total from the inherited patch.
    fn rebuild(&self, id: u16, total: &mut T, inherited: &T::Patch, unset: &mut Vec<String>) {
        let at = self.paths.get(usize::from(id)).copied().unwrap_or_default();
        total.rebuild_at(inherited, self.steps.get(id), at, unset);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CascadeError {
    /// A converted link's source value was refused by its target.
    Refused(Vec<Refused>),
    /// The total value could not be built.
    Unset(Unset),
}

impl fmt::Display for CascadeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(r) => {
                let each: Vec<String> = r.iter().map(|r| format!("{}: {}", r.at, r.why)).collect();
                write!(f, "{}", each.join("; "))
            }
            Self::Unset(u) => u.fmt(f),
        }
    }
}

impl std::error::Error for CascadeError {}

/// The categorical palette: part of a color pass's context, beside the palettes and roles.
const CATEGORICAL: &str = "charts.color.categorical";

/// Whether the leaf at `path` is one a color pass's context reads from the categorical palette: the board's categorical
/// leaves, and a chart family's `gray_series`, which its own palette's tokens resolve under.
fn reads_context(path: &str) -> bool {
    path.starts_with(CATEGORICAL) || path.ends_with(".color.categorical.gray_series")
}

/// Whether the leaf at `path` rebinds a palette or a role, which a color pass's context reads.
fn rebinds(path: &str) -> bool {
    path == "palettes"
        || path.starts_with("palettes.")
        || path == "roles"
        || path.starts_with("roles.")
}

/// How many layers `apply` defers merging into `raw` before it merges them.
const MAX_PENDING: usize = 8;

/// A resolved style with the patches it came from. Shared: a style patch is tens of kilobytes, and
/// a compile holds a scope's style for every chart in it, so a clone is four reference counts, and a
/// style derived from another ([`Resolved::apply`], [`Resolved::on_canvas`]) holds its own copy only
/// of the [`crate::Shared`] subtrees it changes.
pub struct Resolved<T: Leaf + 'static> {
    tables: &'static Tables<T>,
    /// What the cascade's layers set; inherit's record of which leaves were set anywhere.
    pub folded: Arc<T::Patch>,
    /// The layers as merged, named fonts unexpanded, less the `pending` layers: what a font change has to start
    /// again from. Read it through [`Resolved::raw`].
    raw: Arc<T::Patch>,
    /// The layers `apply` has put over `raw` and not yet merged into it: a layer that sets no palette, role,
    /// font or categorical palette leaves what a color pass reads from `raw` as it was, so merging it is
    /// deferred to the first reader that needs the whole.
    pending: Arc<Vec<Arc<T::Patch>>>,
    /// `folded` with every inherited leaf filled.
    pub inherited: Arc<T::Patch>,
    pub total: Arc<T>,
    /// The card canvas the canvas tokens of the layers were replaced with, when they were
    /// ([`Resolved::on_canvas`]): a pass that starts again from `raw` replaces them again.
    canvas: Option<Arc<str>>,
    /// The color pass's context for `raw`, built on the first apply and shared by every style that keeps `raw`.
    colors: Arc<Memo>,
}

impl<T: Leaf + 'static> Tables<T>
where
    T::Patch: Clone,
{
    /// `patch` with every canvas token replaced by `canvas`, its other tokens left as written.
    fn canvas_into(&self, patch: &mut T::Patch, canvas: &str) -> Result<(), CascadeError> {
        self.canvas_under(patch, "", canvas)
    }

    /// [`Tables::canvas_into`] for the leaves whose path starts with `under` alone.
    fn canvas_under(&self, patch: &mut T::Patch, under: &str, canvas: &str) -> Result<(), CascadeError> {
        (self.resolve_colors)(patch, None, Some(canvas), under, None).map_err(CascadeError::Refused)
    }
}

/// A set of node ids.
struct Bits(Vec<u64>);

impl Bits {
    fn new(n: usize) -> Self {
        Self(vec![0; n.div_ceil(64)])
    }
    fn has(&self, id: u16) -> bool {
        let i = usize::from(id);
        self.0.get(i / 64).is_some_and(|w| w & (1 << (i % 64)) != 0)
    }
    /// Add `id`; whether it was new.
    fn add(&mut self, id: u16) -> bool {
        let i = usize::from(id);
        match self.0.get_mut(i / 64) {
            Some(w) => {
                let new = *w & (1 << (i % 64)) == 0;
                *w |= 1 << (i % 64);
                new
            }
            None => false,
        }
    }
}

/// The node a set path names, or the nearest one above it (a map key names its map).
fn node_of(paths: &[&str], path: &str) -> Option<u16> {
    let mut p = path;
    loop {
        if let Ok(i) = paths.binary_search(&p) {
            return u16::try_from(i).ok();
        }
        p = p.rsplit_once('.')?.0;
    }
}

/// One incremental pass: which nodes changed, which were reset to the folded patch's value, and the
/// links still to run, lowest (topologically first) first.
struct Pass<'t, T: Leaf + 'static> {
    t: &'t Tables<T>,
    dirty: Bits,
    reset: Bits,
    queued: Bits,
    todo: std::collections::BinaryHeap<std::cmp::Reverse<u16>>,
}

impl<'t, T: Leaf + 'static> Pass<'t, T> {
    fn queue(&mut self, links: &[u16]) {
        for &l in links {
            if self.queued.add(l) {
                self.todo.push(std::cmp::Reverse(l));
            }
        }
    }

    /// `id` and every container above it changed: the links reading them may have to run.
    fn changed(&mut self, id: u16) {
        let mut at = id;
        while at != NONE && self.dirty.add(at) {
            self.queue(self.t.by_from.get(at));
            at = self.t.parent.get(usize::from(at)).copied().unwrap_or(NONE);
        }
    }

    /// `id` was reset to the folded patch's value: every link filling a node below it must run
    /// again, and every link reading one (a container nulled or replaced changes its leaves).
    fn reset(&mut self, id: u16) {
        self.reset.add(id);
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            self.queue(self.t.by_to.get(n));
            if n != id && self.dirty.add(n) {
                self.queue(self.t.by_from.get(n));
            }
            stack.extend_from_slice(self.t.children.get(n));
        }
    }

    fn under_reset(&self, id: u16) -> bool {
        let mut at = id;
        while at != NONE {
            if self.reset.has(at) {
                return true;
            }
            at = self.t.parent.get(usize::from(at)).copied().unwrap_or(NONE);
        }
        false
    }
}

impl<T: Leaf + 'static> Resolved<T> {
    /// Whether some layer of this style's lineage, its theme included, set the leaf `leaf` reaches:
    /// read off the folded patch before inherit fills it.
    pub fn authored<A: crate::IsAuthored>(&self, leaf: impl FnOnce(&T::Patch) -> &A) -> bool {
        leaf(&self.folded).is_authored()
    }
}

impl<T: Leaf + 'static> Clone for Resolved<T>
where
    T: Clone,
    T::Patch: Clone,
{
    fn clone(&self) -> Self {
        Self {
            tables: self.tables,
            folded: self.folded.clone(),
            raw: self.raw.clone(),
            pending: self.pending.clone(),
            inherited: self.inherited.clone(),
            total: self.total.clone(),
            canvas: self.canvas.clone(),
            colors: self.colors.clone(),
        }
    }
}

impl<T: Leaf + 'static> PartialEq for Resolved<T>
where
    T: PartialEq + Build + Clone + Share,
    T::Patch: PartialEq + Clone + Slot + SetLeaves + Empty + Share,
{
    fn eq(&self, other: &Self) -> bool {
        self.folded == other.folded
            && self.raw() == other.raw()
            && self.inherited == other.inherited
            && self.total == other.total
    }
}

impl<T: Leaf + 'static> fmt::Debug for Resolved<T>
where
    T: fmt::Debug,
    T::Patch: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Resolved")
            .field("folded", &self.folded)
            .field("inherited", &self.inherited)
            .field("total", &self.total)
            .finish()
    }
}

impl<T: Leaf + 'static> Resolved<T>
where
    T: Build + Clone + Share,
    T::Patch: Clone + Slot + SetLeaves + Empty + Share,
{
    /// Resolve a folded patch from scratch: the full pass. Its color tokens resolve in the context
    /// of the folded patch itself.
    pub fn base(tables: &'static Tables<T>, folded: T::Patch) -> Result<Self, CascadeError> {
        Self::built(tables, folded, None)
    }

    /// As [`Resolved::base`], with the color tokens resolved in the palette and role context of
    /// `with`: a host whose tokens bind to a layer other than the folded whole names it.
    pub fn base_in(
        tables: &'static Tables<T>,
        folded: T::Patch,
        with: &T::Patch,
    ) -> Result<Self, CascadeError> {
        Self::built(tables, folded, Some(with))
    }

    fn built(
        tables: &'static Tables<T>,
        folded: T::Patch,
        with: Option<&T::Patch>,
    ) -> Result<Self, CascadeError> {
        let raw = Arc::new(folded.clone());
        let mut folded = folded;
        (tables.resolve_colors)(&mut folded, Some(with.unwrap_or(&raw)), None, "", None).map_err(CascadeError::Refused)?;
        (tables.expand)(&mut folded).map_err(CascadeError::Refused)?;
        let mut inherited = folded.clone();
        (tables.inherit)(&mut inherited).map_err(CascadeError::Refused)?;
        (tables.fill)(&mut inherited, &mut |_| {}).map_err(CascadeError::Refused)?;
        (tables.resolve_families)(&mut inherited).map_err(CascadeError::Refused)?;
        let total = T::build(inherited.clone(), &crate::At::ROOT).map_err(CascadeError::Unset)?;
        Ok(Self {
            tables,
            folded: Arc::new(folded),
            raw,
            pending: Arc::default(),
            inherited: Arc::new(inherited),
            total: Arc::new(total),
            canvas: None,
            colors: Arc::default(),
        })
    }

    /// This style with every subtree equal to `old`'s taken from `old`: a style's passes write whole trees, so a
    /// style derived from another copies every subtree, changed or not, and one built beside it (the same scope
    /// on another canvas) holds equal ones.
    pub fn shared_with(mut self, old: &Self) -> Self {
        for (new, old) in [(&mut self.folded, &old.folded), (&mut self.inherited, &old.inherited)] {
            if let Some(new) = Arc::get_mut(new) {
                new.share(old);
            }
        }
        if let Some(total) = Arc::get_mut(&mut self.total) {
            total.share(&old.total);
        }
        self
    }

    /// `folded` inherited and filled as [`Resolved::base`] does, through only the links `link`
    /// admits (by target path, then source path) and with only the fills `fill` admits (by the
    /// filled leaf's path): this cascade's own pass read the way another implementation of it shapes
    /// the result, never a second cascade. Admitting everything gives `inherited`.
    pub fn view(&self, link: impl Fn(&str, &str) -> bool, fill: impl Fn(&str) -> bool) -> Result<T::Patch, CascadeError> {
        let path = |id: u16| self.tables.paths.get(usize::from(id)).copied().unwrap_or_default();
        let mut view = (*self.folded).clone();
        let mut refused = Vec::new();
        for (from, to, run) in self.tables.links {
            if link(path(*to), path(*from)) {
                run(&mut view, &mut refused);
            }
        }
        if !refused.is_empty() {
            return Err(CascadeError::Refused(refused));
        }
        let linked = view.clone();
        let mut held = Vec::new();
        (self.tables.fill)(&mut view, &mut |at| {
            if !fill(at) {
                held.push(at.to_string());
            }
        })
        .map_err(CascadeError::Refused)?;
        for at in held {
            let id = self.tables.paths.binary_search(&at.as_str()).ok().and_then(|id| u16::try_from(id).ok());
            let Some(id) = id else { return Err(CascadeError::Refused(vec![Refused::other(at, "a filled leaf has no node")])) };
            self.tables.copy(id, &linked, &mut view);
        }
        (self.tables.resolve_families)(&mut view).map_err(CascadeError::Refused)?;
        Ok(view)
    }

    /// This style on the card `canvas` its tokens name: every canvas token, wherever it sits in the
    /// folded tree, becomes the canvas and the cascade runs again over the result (one walk over
    /// the whole style tree, after the palette tokens resolved).
    pub fn on_canvas(&self, canvas: &str) -> Result<Self, CascadeError> {
        let t = self.tables;
        let mut folded = (*self.folded).clone();
        t.canvas_into(&mut folded, canvas)?;
        let mut inherited = folded.clone();
        (t.inherit)(&mut inherited).map_err(CascadeError::Refused)?;
        (t.fill)(&mut inherited, &mut |_| {}).map_err(CascadeError::Refused)?;
        (t.resolve_families)(&mut inherited).map_err(CascadeError::Refused)?;
        t.canvas_into(&mut inherited, canvas)?;
        let total = T::build(inherited.clone(), &crate::At::ROOT).map_err(CascadeError::Unset)?;
        Ok(Self {
            tables: t,
            folded: Arc::new(folded),
            raw: self.raw.clone(),
            pending: self.pending.clone(),
            inherited: Arc::new(inherited),
            total: Arc::new(total),
            canvas: Some(canvas.into()),
            colors: self.colors.clone(),
        }
        .shared_with(self))
    }

    /// This style, which still holds its canvas tokens, with those of the leaves below any of `unders` on `own` and every other
    /// on `canvas`, after the inherit: a patched family inherits from the
    /// token-bearing `canvas_token_charts` and then the chart's own canvas is substituted in it.
    pub fn on_canvases(&self, (unders, own): (&[&str], &str), canvas: &str) -> Result<Self, CascadeError> {
        if self.canvas.is_some() {
            return Err(CascadeError::Refused(vec![Refused::other(unders.first().copied().unwrap_or(""), "a style already on its canvas holds no canvas token to place")]));
        }
        let t = self.tables;
        let mut folded = (*self.folded).clone();
        let mut inherited = (*self.inherited).clone();
        for patch in [&mut folded, &mut inherited] {
            for under in unders {
                t.canvas_under(patch, under, own)?;
            }
            t.canvas_into(patch, canvas)?;
        }
        let total = T::build(inherited.clone(), &crate::At::ROOT).map_err(CascadeError::Unset)?;
        Ok(Self {
            tables: t,
            folded: Arc::new(folded),
            raw: self.raw.clone(),
            pending: self.pending.clone(),
            inherited: Arc::new(inherited),
            total: Arc::new(total),
            canvas: Some(canvas.into()),
            colors: self.colors.clone(),
        }
        .shared_with(self))
    }

    /// `layer` with its canvas tokens replaced by `canvas` and its other tokens left as written.
    pub fn canvas_layer(&self, layer: &T::Patch, canvas: &str) -> Result<T::Patch, CascadeError> {
        let mut layer = layer.clone();
        self.tables.canvas_into(&mut layer, canvas)?;
        Ok(layer)
    }

    /// The authored path of the source of each inherit link into the node at `path`; empty where it has none.
    pub fn link_sources(&self, path: &str) -> Vec<&'static str> {
        let t = self.tables;
        let Some(id) = t.paths.binary_search(&path).ok().and_then(|id| u16::try_from(id).ok()) else { return Vec::new() };
        t.by_to
            .get(id)
            .iter()
            .filter_map(|&link| t.links.get(usize::from(link)))
            .filter_map(|(from, _, _)| t.paths.get(usize::from(*from)).copied())
            .collect()
    }

    /// Whether `other` is this very style: every part shared, so any layer laid over either resolves the same.
    pub fn is(&self, other: &Self) -> bool {
        std::ptr::eq(self.tables, other.tables)
            && Arc::ptr_eq(&self.folded, &other.folded)
            && Arc::ptr_eq(&self.raw, &other.raw)
            && Arc::ptr_eq(&self.pending, &other.pending)
            && Arc::ptr_eq(&self.inherited, &other.inherited)
            && Arc::ptr_eq(&self.total, &other.total)
            && self.canvas == other.canvas
            && Arc::ptr_eq(&self.colors, &other.colors)
    }

    /// The layers as merged, named fonts unexpanded: what a font change has to start again from.
    pub fn raw(&self) -> std::borrow::Cow<'_, T::Patch> {
        if self.pending.is_empty() {
            return std::borrow::Cow::Borrowed(&*self.raw);
        }
        let mut raw = (*self.raw).clone();
        for layer in self.pending.iter() {
            raw.merge((**layer).clone());
        }
        std::borrow::Cow::Owned(raw)
    }

    /// `upper` with its color tokens resolved as [`Resolved::apply`] resolves them: against this
    /// style's layers under `upper`. The layer on its own, for a host that ranks it above the tiers
    /// below it. Color tokens only: named fonts (`extends`) are not expanded here, as `apply`
    /// expands them on its way to the total.
    pub fn resolved_layer(&self, upper: &T::Patch) -> Result<T::Patch, CascadeError> {
        // A layer that sets nothing a color pass's context reads resolves in the context `raw` holds: `pending` sets none.
        let mut recontexts = false;
        upper.set_leaves("", &mut |path| {
            recontexts |= rebinds(path) || reads_context(path)
        });
        if !recontexts {
            return self.resolve_tokens(&self.raw, upper);
        }
        let mut raw = self.raw().into_owned();
        raw.merge(upper.clone());
        self.resolve_tokens(&raw, upper)
    }

    /// The one law: `upper`'s color tokens resolve against `raw`, the layers with `upper` over them.
    fn resolve_tokens(&self, raw: &T::Patch, upper: &T::Patch) -> Result<T::Patch, CascadeError> {
        let mut upper = upper.clone();
        (self.tables.resolve_colors)(&mut upper, Some(raw), None, "", Some(&self.colors)).map_err(CascadeError::Refused)?;
        Ok(upper)
    }

    /// Resolve `upper` over this style: what a full recompute of `folded` merged with `upper`
    /// gives, at the cost of what `upper` changes.
    pub fn apply(&self, upper: &T::Patch) -> Result<Self, CascadeError> {
        self.apply_on(upper, None)
    }

    /// [`Resolved::apply`] with the canvas tokens of `upper` replaced by `canvas` as its other
    /// tokens resolve: a layer that sits on a card canvas of its own (a chart's style over its board's).
    pub fn apply_on(&self, upper: &T::Patch, canvas: Option<&str>) -> Result<Self, CascadeError> {
        self.laid(upper, canvas, true)
    }

    /// [`Resolved::apply`] with the font stacks `upper` sets, and those they reach, left as written: a
    /// reader that lays its own tiers over the resolved style (a chart's axis merges over the
    /// cascade after its emoji pass).
    pub fn apply_as_written(&self, upper: &T::Patch) -> Result<Self, CascadeError> {
        self.laid(upper, None, false)
    }

    /// Whether `upper` changes what the slots took or what a color pass reads, as `(renames, recontexts)`: a font registry
    /// entry, a slot's `extends`, a palette, a role or a leaf the family pass reads starts again from the layers; the
    /// categorical palette is part of a color pass's context and merges at once.
    fn restarts(&self, upper: &T::Patch) -> (bool, bool) {
        let t = self.tables;
        let mut renames = false;
        let mut recontexts = false;
        let mut opaque = false;
        upper.set_leaves("", &mut |path| {
            recontexts |= reads_context(path);
            renames |= rebinds(path)
                || path == "fonts"
                || path.starts_with("fonts.")
                || path.ends_with(".extends")
                || t.family_from.contains(&path);
            opaque |= t
                .opaque_fonts
                .iter()
                .any(|o| path == *o || path.strip_prefix(o).is_some_and(|r| r.starts_with('.')));
        });
        (renames || (opaque && (t.names_fonts)(upper)), recontexts)
    }

    /// Whether [`Resolved::apply`] of `upper` is incremental: it touches no palette, role, font, `extends` or categorical
    /// palette, so its color tokens resolve in the context this style already holds.
    pub fn applies_incrementally(&self, upper: &T::Patch) -> bool {
        let (renames, recontexts) = self.restarts(upper);
        !renames && !recontexts
    }

    fn laid(&self, upper: &T::Patch, canvas: Option<&str>, families: bool) -> Result<Self, CascadeError> {
        if canvas.is_none() && upper.is_empty() {
            return Ok(self.clone());
        }
        let t = self.tables;
        let (renames, recontexts) = self.restarts(upper);
        if renames {
            let mut layer = upper.clone();
            if let Some(canvas) = canvas {
                t.canvas_into(&mut layer, canvas)?;
            }
            let mut raw = self.raw().into_owned();
            raw.merge(layer);
            let rebuilt = Self::base(t, raw)?;
            return match &self.canvas {
                Some(own) => rebuilt.on_canvas(own),
                None => Ok(rebuilt),
            }
            .map(|rebuilt| rebuilt.shared_with(self));
        }
        let authored = upper;
        // A layer deferred in `pending` is one whose color context is `raw`'s; one that sets what the context reads
        // (the categorical palette; `palettes` and `roles` restarted above) merges now.
        let merged = (recontexts || self.pending.len() >= MAX_PENDING).then(|| {
            let mut raw = self.raw().into_owned();
            raw.merge(authored.clone());
            raw
        });
        let mut upper = self.resolve_tokens(merged.as_ref().unwrap_or(&self.raw), upper)?;
        if let Some(canvas) = canvas {
            t.canvas_into(&mut upper, canvas)?;
        }
        let mut set = Vec::new();
        upper.set_leaves("", &mut |path| {
            if let Some(id) = node_of(t.paths, path) {
                set.push(id);
            }
        });
        let mut folded = (*self.folded).clone();
        folded.merge(upper);
        let mut inherited = (*self.inherited).clone();
        let mut total = (*self.total).clone();

        let n = t.paths.len();
        let mut pass = Pass::<T> {
            t,
            dirty: Bits::new(n),
            reset: Bits::new(n),
            queued: Bits::new(t.links.len()),
            todo: std::collections::BinaryHeap::new(),
        };
        for id in set {
            if !pass.reset.has(id) {
                t.copy(id, &folded, &mut inherited);
                pass.reset(id);
                pass.changed(id);
            }
        }
        let mut refused = Vec::new();
        while let Some(std::cmp::Reverse(l)) = pass.todo.pop() {
            let Some(&(from, to, run)) = t.links.get(usize::from(l)) else {
                continue;
            };
            if (pass.dirty.has(from) || pass.under_reset(to)) && t.unset(to, &folded) {
                t.copy(to, &folded, &mut inherited);
                run(&mut inherited, &mut refused);
                pass.reset(to);
                pass.changed(to);
            }
        }
        if !refused.is_empty() {
            return Err(CascadeError::Refused(refused));
        }
        let mut filled = Vec::new();
        (t.fill)(&mut inherited, &mut |path| filled.push(path.to_string()))
            .map_err(CascadeError::Refused)?;
        for id in filled.iter().filter_map(|path| node_of(t.paths, path)) {
            pass.changed(id);
        }
        // Only a leaf this pass reset or filled holds a family as written; the others already paint.
        if families {
            (t.resolve_families)(&mut inherited).map_err(CascadeError::Refused)?;
        }
        // What a fill wrote is a color token too: it takes the canvas the layer sits on.
        if let Some(canvas) = canvas.or(self.canvas.as_deref()) {
            t.canvas_into(&mut inherited, canvas)?;
        }
        let mut unset = Vec::new();
        let mut rebuilt = Bits::new(n);
        for id in 0..n {
            let id = u16::try_from(id).unwrap_or(NONE);
            if !pass.dirty.has(id) {
                continue;
            }
            let owner = t.owner.get(usize::from(id)).copied().unwrap_or(NONE);
            if owner != NONE && rebuilt.add(owner) {
                t.rebuild(owner, &mut total, &inherited, &mut unset);
            }
        }
        if !unset.is_empty() {
            return Err(CascadeError::Unset(Unset { paths: unset }));
        }
        // A deferred layer leaves what the color context reads as it was, so its memo carries over.
        let (raw, pending, colors) = match merged {
            Some(merged) => (Arc::new(merged), Arc::default(), Arc::default()),
            None => {
                let mut pending = (*self.pending).clone();
                pending.push(Arc::new(authored.clone()));
                (self.raw.clone(), Arc::new(pending), self.colors.clone())
            }
        };
        Ok(Self {
            tables: t,
            folded: Arc::new(folded),
            raw,
            pending,
            inherited: Arc::new(inherited),
            total: Arc::new(total),
            canvas: self.canvas.clone(),
            colors,
        }
        .shared_with(self))
    }
}

/// Rebuild an `Option<T>` field with `absent` from its slot.
pub fn rebuild_nullable<T: Build>(
    slot: &Tri<<T::Patch as Lift>::Value>,
    at: &str,
    out: &mut Option<T>,
    unset: &mut Vec<String>,
) where
    T::Patch: Lift + crate::Empty,
    <T::Patch as Lift>::Value: Clone,
{
    if let Some(v) = crate::build_nullable::<T>(slot.clone(), &crate::At::of(at), unset) {
        *out = v;
    }
}

/// Rebuild a `Patch<_>` field: unset is the empty patch, `null` has no total value.
pub fn rebuild_slot<P: Clone + Default>(
    slot: &Tri<P>,
    at: &str,
    out: &mut P,
    unset: &mut Vec<String>,
) {
    match slot {
        Tri::Value(v) => *out = v.clone(),
        Tri::Unset => *out = P::default(),
        Tri::Null => unset.push(at.to_string()),
    }
}

/// Rebuild an `Option<Patch<_>>` field with `absent`: unset and `null` are the absent state.
pub fn rebuild_optional_slot<P: Clone>(
    slot: &Tri<P>,
    _at: &str,
    out: &mut Option<P>,
    _unset: &mut Vec<String>,
) {
    *out = match slot {
        Tri::Value(v) => Some(v.clone()),
        Tri::Unset | Tri::Null => None,
    };
}

/// Rebuild an `omit` field from its slot: unset is `None`.
pub fn rebuild_omitted<T: Build>(
    slot: &T::Patch,
    at: &str,
    out: &mut Option<T>,
    unset: &mut Vec<String>,
) where
    T::Patch: Clone + crate::Empty,
{
    if slot.is_empty() {
        *out = None;
    } else if let Some(v) = crate::build_field::<T>(slot.clone(), &crate::At::of(at), unset) {
        *out = Some(v);
    }
}

/// Rebuild a `default_empty` field from its slot: unset is the empty value.
pub fn rebuild_defaulted<T: Build + Default>(
    slot: &T::Patch,
    at: &str,
    out: &mut T,
    unset: &mut Vec<String>,
) where
    T::Patch: Clone + crate::Empty,
{
    if slot.is_empty() {
        *out = T::default();
    } else if let Some(v) = crate::build_field::<T>(slot.clone(), &crate::At::of(at), unset) {
        *out = v;
    }
}

/// Rebuild a `merge = override` field from its slot, the whole value as parsed.
pub fn rebuild_whole<T: Build>(slot: &Option<T::Whole>, at: &str, out: &mut T, unset: &mut Vec<String>)
where
    T::Patch: Lift<Value = T::Whole>,
    T::Whole: Clone,
{
    if let Some(v) = crate::build_whole::<T>(slot.clone(), &crate::At::of(at), unset) {
        *out = v;
    }
}

/// Rebuild a field from its slot.
pub fn rebuild_field<T: Build>(slot: &T::Patch, at: &str, out: &mut T, unset: &mut Vec<String>)
where
    T::Patch: Clone,
{
    if let Some(v) = crate::build_field::<T>(slot.clone(), &crate::At::of(at), unset) {
        *out = v;
    }
}
