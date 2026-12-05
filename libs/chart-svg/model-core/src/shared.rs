//! [`Shared`]: a model subtree held by reference count and copied on write, so the styles a cascade
//! derives from one another share every subtree a layer leaves alone.

use crate::{
    At, Build, Cx, DropNulls, Empty, Fold, FromNode, Leaf, LeafValues, Lift, Merge, Node, SetLeaves,
    Slot, Spell, ToAuthored, ToPatch, TypeExpr, Unset, Walk,
};
use std::sync::Arc;

/// A model field boxed like `Box<T>`, whose clone is a reference count: writing through it copies the
/// value first when another holder shares it. Its twins are shared too.
pub struct Shared<T>(Arc<T>);

/// The default is one value per type and thread: a sparse layer is mostly empty subtrees.
impl<T: Default + 'static> Default for Shared<T> {
    fn default() -> Self {
        thread_local! {
            static EMPTY: std::cell::RefCell<std::collections::HashMap<std::any::TypeId, Box<dyn std::any::Any>>> = Default::default();
        }
        let held = EMPTY.with_borrow(|empty| empty.get(&std::any::TypeId::of::<T>()).and_then(|e| e.downcast_ref::<Self>()).cloned());
        held.unwrap_or_else(|| {
            let empty = Self::new(T::default());
            EMPTY.with_borrow_mut(|held| held.insert(std::any::TypeId::of::<T>(), Box::new(empty.clone())));
            empty
        })
    }
}

impl<T> Shared<T> {
    pub fn new(value: T) -> Self {
        Self(Arc::new(value))
    }

    /// Whether both hold the very same value.
    pub fn ptr_eq(a: &Self, b: &Self) -> bool {
        Arc::ptr_eq(&a.0, &b.0)
    }

    fn into_inner(self) -> T
    where
        T: Clone,
    {
        Arc::unwrap_or_clone(self.0)
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> std::ops::Deref for Shared<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Clone> std::ops::DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut T {
        Arc::make_mut(&mut self.0)
    }
}

impl<T: PartialEq> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        Self::ptr_eq(self, other) || *self.0 == *other.0
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Shared<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// Take `old`'s own copy of every [`Shared`] subtree equal to it: a pass that wrote a whole tree
/// copies every subtree it walked, changed or not, and this gives back what it left as it was.
/// Generated for every model struct, over its `Shared` fields.
pub trait Share {
    fn share(&mut self, old: &Self);
}

impl<T: Share + PartialEq> Share for Shared<T> {
    fn share(&mut self, old: &Self) {
        if Self::ptr_eq(self, old) {
            return;
        }
        // The subtrees first, so that comparing the whole meets them shared.
        if let Some(own) = Arc::get_mut(&mut self.0) {
            own.share(&old.0);
        }
        if *self.0 == *old.0 {
            *self = old.clone();
        }
    }
}

impl<T: Leaf + Clone> Leaf for Shared<T>
where
    T::Authored: Lift<Value = T::Authored> + 'static,
    T::Patch: Lift<Value = T::Patch> + Clone + 'static,
{
    type Whole = Shared<T::Whole>;
    type Authored = Shared<T::Authored>;
    type Patch = Shared<T::Patch>;
    const MERGE: Merge = T::MERGE;
    const EXPR: TypeExpr = T::EXPR;

    fn copy_at(into: &mut Self::Patch, from: Option<&Self::Patch>, path: &[u16]) {
        T::copy_at(into, from.map(|f| &**f), path);
    }

    fn copy_value_at(into: &mut Self::Patch, from: Option<&Self::Patch>, path: &[u16]) {
        T::copy_value_at(into, from.map(|f| &**f), path);
    }

    fn unset_at(from: &Self::Patch, path: &[u16], null_unset: bool) -> bool {
        T::unset_at(from, path, null_unset)
    }

    fn unset_value_at(from: &Self::Patch, path: &[u16], null_unset: bool) -> bool {
        T::unset_value_at(from, path, null_unset)
    }

    fn rebuild_at(&mut self, patch: &Self::Patch, path: &[u16], at: &str, unset: &mut Vec<String>) {
        (**self).rebuild_at(patch, path, at, unset);
    }
}

impl<S: Slot + Clone> Slot for Shared<S> {
    fn merge(&mut self, upper: Self) {
        (**self).merge(upper.into_inner());
    }
}

impl<E: Empty> Empty for Shared<E> {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<S: SetLeaves> SetLeaves for Shared<S> {
    fn set_leaves(&self, at: &str, f: &mut dyn FnMut(&str)) {
        self.0.set_leaves(at, f);
    }
}

/// A model's twin lifts as itself, so a shared one does too.
impl<L: Lift<Value = L>> Lift for Shared<L> {
    type Value = Self;
    fn lift(self) -> Option<Self> {
        Some(self)
    }
    fn put(v: Self) -> Self {
        v
    }
    fn leaves(v: &Self, at: &str, f: &mut dyn FnMut(&str)) {
        L::leaves(v, at, f);
    }
    fn values(v: &Self, at: &str, f: &mut dyn FnMut(&str, &dyn Spell)) {
        L::values(v, at, f);
    }
}

impl<F: Fold<Value = F> + Clone> Fold for Shared<F> {
    fn fold(lower: &mut Self, upper: Self) {
        F::fold(lower, upper.into_inner());
    }
}

impl<T: Spell> Spell for Shared<T> {
    fn spell(&self) -> crate::serde_json::Value {
        self.0.spell()
    }
}

impl<S: LeafValues> LeafValues for Shared<S> {
    fn leaf_values(&self, at: &str, f: &mut dyn FnMut(&str, &dyn Spell)) {
        self.0.leaf_values(at, f);
    }
}

impl<A: ToPatch + Clone> ToPatch for Shared<A> {
    type Out = Shared<A::Out>;
    fn to_patch(self) -> Self::Out {
        Shared::new(self.into_inner().to_patch())
    }
}

impl<P: ToAuthored + Clone> ToAuthored for Shared<P> {
    type Out = Shared<P::Out>;
    fn to_authored(self) -> Self::Out {
        Shared::new(self.into_inner().to_authored())
    }
    fn to_authored_ref(&self) -> Self::Out {
        Shared::new(self.0.to_authored_ref())
    }
}

impl<P: DropNulls + Clone> DropNulls for Shared<P> {
    fn drop_nulls(&mut self) {
        (**self).drop_nulls();
    }
}

impl<T: Build + Clone> Build for Shared<T>
where
    T::Authored: Lift<Value = T::Authored> + Clone + 'static,
    T::Patch: Lift<Value = T::Patch> + Clone + 'static,
{
    fn build(slot: Self::Patch, at: &At<'_>) -> Result<Self, Unset> {
        T::build(slot.into_inner(), at).map(Shared::new)
    }
    fn build_authored(slot: Self::Authored, at: &At<'_>) -> Result<Self, Unset> {
        T::build_authored(slot.into_inner(), at).map(Shared::new)
    }
}

impl<T: FromNode + Clone> FromNode for Shared<T>
where
    T::Authored: Lift<Value = T::Authored> + 'static,
    T::Patch: Lift<Value = T::Patch> + Clone + 'static,
{
    fn authored(node: &Node, cx: &mut Cx) -> Self::Authored {
        Shared::new(T::authored(node, cx))
    }
    fn patch(node: &Node, cx: &mut Cx) -> Self::Patch {
        Shared::new(T::patch(node, cx))
    }
    fn whole(node: &Node, cx: &mut Cx) -> Option<Self::Whole> {
        T::whole(node, cx).map(Shared::new)
    }
    fn keys() -> Vec<String> {
        T::keys()
    }
    fn walk(w: &mut Walk) {
        T::walk(w);
    }
}
