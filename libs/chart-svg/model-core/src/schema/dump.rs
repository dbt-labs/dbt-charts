use super::{Body, Schema, Ty};
use serde_json::{Map, Value};

impl Schema {
    /// `spelled`, a document of the root model as [`crate::Spell`] writes its set leaves, with
    /// every field the schema declares, in declaration order: pydantic's `model_dump(mode="json")`
    /// of the same model. An unset field is `null`, unless `filled_when_unset` (sorted, a map key
    /// or list item as `*`) names its path: then it is what its `default_factory` makes, a model
    /// with each leaf unset, or an empty map or list. A field that takes a model or a scalar dumps
    /// an object through its model. `spelled` is a cascaded style: a field the Python model fills
    /// with a plain default reads as set only once the cascade has filled it.
    pub fn dump(&self, spelled: &Value, filled_when_unset: &[&str]) -> Value {
        let dump = Dump { schema: self, filled: filled_when_unset };
        dump.ty(&self.root_ty, Some(spelled), "")
    }

    fn is_struct(&self, ty: &Ty) -> bool {
        matches!(ty.bare(), Ty::Ref(name) if matches!(self.model(name).map(|m| &m.body), Some(Body::Struct { .. })))
    }
}

struct Dump<'a> {
    schema: &'a Schema,
    filled: &'a [&'a str],
}

impl Dump<'_> {
    fn ty(&self, ty: &Ty, v: Option<&Value>, at: &str) -> Value {
        let v = v.filter(|v| !v.is_null());
        if v.is_none() && !at.is_empty() && self.filled.binary_search(&at).is_err() {
            return Value::Null;
        }
        match ty {
            Ty::Option(t, _) | Ty::Patch(t) | Ty::Keyed(_, t) => self.ty(t, v, at),
            Ty::Ref(name) => match self.schema.model(name).map(|m| (m, &m.body)) {
                Some((m, Body::Struct { .. })) => Value::Object(
                    self.schema
                        .flat(m)
                        .props
                        .iter()
                        .map(|p| {
                            let below = if at.is_empty() { p.key.to_string() } else { format!("{at}.{}", p.key) };
                            (p.key.to_string(), self.ty(p.ty, v.and_then(|v| v.get(p.key)), &below))
                        })
                        .collect(),
                ),
                _ => v.cloned().unwrap_or(Value::Null),
            },
            Ty::Accept(a, b) => match v {
                Some(Value::Object(_)) if self.schema.is_struct(a) => self.ty(a, v, at),
                Some(Value::Object(_)) if self.schema.is_struct(b) => self.ty(b, v, at),
                _ => v.cloned().unwrap_or(Value::Null),
            },
            Ty::Map(t) => match v {
                Some(Value::Object(o)) => Value::Object(
                    o.iter().map(|(k, e)| (k.clone(), self.ty(t, Some(e), &format!("{at}.*")))).collect(),
                ),
                _ => Value::Object(Map::new()),
            },
            Ty::List(t) => match v {
                Some(Value::Array(a)) => Value::Array(a.iter().map(|e| self.ty(t, Some(e), &format!("{at}.*"))).collect()),
                Some(other) => other.clone(),
                None => Value::Array(Vec::new()),
            },
            _ => v.cloned().unwrap_or(Value::Null),
        }
    }
}
