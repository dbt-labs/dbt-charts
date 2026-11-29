/// A value that can be unset (nothing authored), null (the absent state), or set.
#[derive(Debug, Clone, PartialEq)]
pub enum Tri<T> {
    Unset,
    Null,
    Value(T),
}

// A derive would require `T: Default`; no slot's value type has to be.
#[allow(clippy::derivable_impls)]
impl<T> Default for Tri<T> {
    fn default() -> Self {
        Tri::Unset
    }
}

impl<T> Tri<T> {
    pub fn as_ref(&self) -> Tri<&T> {
        match self {
            Tri::Unset => Tri::Unset,
            Tri::Null => Tri::Null,
            Tri::Value(v) => Tri::Value(v),
        }
    }
}

/// Whether a layer set a leaf: the one provenance question every "did the board or chart author X"
/// check asks of a folded patch (production's `pre_style.x is not None`, `model_fields_set`). An
/// authored `null` is not authored: production cannot tell it from an absent leaf, and inherit
/// refills it from its parent.
pub trait IsAuthored {
    fn is_authored(&self) -> bool;
}

impl<T> IsAuthored for Option<T> {
    fn is_authored(&self) -> bool {
        self.is_some()
    }
}

impl<T> IsAuthored for Tri<T> {
    fn is_authored(&self) -> bool {
        matches!(self, Tri::Value(_))
    }
}

/// An engine-decided value: a named rule the engine resolves, or a value.
/// A rule's spelling is a contract.
#[derive(Debug, Clone, PartialEq)]
pub enum Engine<T, R> {
    Rule(R),
    Value(T),
}

impl<T: crate::Spell, R: crate::Spell> crate::Spell for Engine<T, R> {
    fn spell(&self) -> serde_json::Value {
        match self {
            Engine::Rule(r) => r.spell(),
            Engine::Value(v) => v.spell(),
        }
    }
}

impl<T, R> From<T> for Engine<T, R> {
    /// A value is the engine slot's own value.
    fn from(v: T) -> Self {
        Engine::Value(v)
    }
}

/// The specificity walk for one leaf: layers most specific first. The first
/// set layer wins; null wins as absent (`None`); unset falls through. Callers
/// end the list with a total layer.
pub fn first_set<'a, T: 'a>(layers: impl IntoIterator<Item = Tri<&'a T>>) -> Option<&'a T> {
    for layer in layers {
        match layer {
            Tri::Unset => continue,
            Tri::Null => return None,
            Tri::Value(v) => return Some(v),
        }
    }
    None
}
