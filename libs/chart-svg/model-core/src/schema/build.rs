use super::at::Step;
use super::{Body, Schema, SchemaField, SchemaModel, Ty};
use crate::{Attrs, Condition, Field, Merge, Model, ModelInfo, ModelKind, TypeExpr};
use indexmap::IndexMap;

/// Why a field table does not make a schema.
#[derive(Debug, Clone, PartialEq)]
pub enum SchemaError {
    /// Two different models share a name.
    NameClash(&'static str),
    /// A `shorthand_items` type holds something other than scalars, unions, null and a tuple.
    ShorthandItems,
    /// An enum with data variants used where no `keys` field or `tag` reads it.
    UntaggedVariants {
        model: &'static str,
        field: &'static str,
    },
    /// `keys` on a field that is not a data enum.
    KeysNotVariants {
        model: &'static str,
        field: &'static str,
    },
    /// The rule type of an `Engine` is not a unit-only enum.
    RulesNotEnum {
        model: &'static str,
        field: &'static str,
    },
    /// A constraint names a key the model does not carry.
    UnknownConstraintKey { model: &'static str, key: String },
    /// A tagged enum variant does not hold a struct or tagged model.
    TaggedVariant {
        model: &'static str,
        variant: &'static str,
    },
    /// `#[flatten]` on something other than a struct.
    BadFlatten {
        model: &'static str,
        field: &'static str,
    },
    /// The root is not a struct.
    RootNotStruct(&'static str),
    /// `explicit` names a tag the enum has no variant for.
    ExplicitTagUnknown {
        model: &'static str,
        tag: &'static str,
    },
    /// `default_empty` on a scalar, enum or facet: only a map, a list or a model has an empty value.
    DefaultEmptyNotAContainer {
        model: &'static str,
        field: &'static str,
    },
    /// `default_empty` on a model that does not build from an empty patch.
    DefaultEmptyNeedsFields {
        model: &'static str,
        field: &'static str,
        missing: &'static str,
    },
}

impl Schema {
    /// The schema of `T` and every model it reaches.
    pub fn of<T: Model>() -> Result<Schema, SchemaError> {
        let root = T::info();
        if root.kind != ModelKind::Struct {
            return Err(SchemaError::RootNotStruct(root.name));
        }
        let mut infos: IndexMap<&'static str, &'static ModelInfo> = IndexMap::new();
        infos.insert(root.name, root);
        let mut models = IndexMap::new();
        let mut next = 0;
        while let Some((_, info)) = infos.get_index(next) {
            let info: &'static ModelInfo = info;
            next += 1;
            let model = lower_model(info, &mut infos)?;
            models.insert(info.name.to_string(), model);
        }
        let schema = Schema {
            root: root.name.to_string(),
            root_ty: Ty::Ref(root.name.to_string()),
            models,
        };
        schema.check_flatten()?;
        schema.check_constraints()?;
        schema.check_default_empty()?;
        Ok(schema)
    }

    /// A `default_empty` field holding a model is "unset builds to the model's empty value", so the
    /// model must build from an empty patch: every key of it is filled by something.
    fn check_default_empty(&self) -> Result<(), SchemaError> {
        for m in self.models.values() {
            let Body::Struct { fields, .. } = &m.body else {
                continue;
            };
            for f in fields.iter().filter(|f| f.attrs.default_empty) {
                // A `Patch` slot is a sparse overlay: unset is the empty overlay, which needs no
                // total value of the model it overlays.
                let held = match &f.ty {
                    Ty::Patch(_) => continue,
                    t => t,
                };
                let n = match held {
                    Ty::Ref(n) => n,
                    Ty::Map(_) | Ty::List(_) => continue,
                    _ => {
                        return Err(SchemaError::DefaultEmptyNotAContainer {
                            model: m.name,
                            field: f.key,
                        })
                    }
                };
                let Some(child) = self.models.get(n) else {
                    return Err(SchemaError::DefaultEmptyNeedsFields {
                        model: m.name,
                        field: f.key,
                        missing: "(a model the schema does not hold)",
                    });
                };
                if !matches!(child.body, Body::Struct { .. }) {
                    return Err(SchemaError::DefaultEmptyNeedsFields {
                        model: m.name,
                        field: f.key,
                        missing: child.name,
                    });
                }
                if let Some(p) = self
                    .flat(child)
                    .props
                    .iter()
                    .find(|p| super::json::needs_saying(p))
                {
                    return Err(SchemaError::DefaultEmptyNeedsFields {
                        model: m.name,
                        field: f.key,
                        missing: p.key,
                    });
                }
            }
        }
        Ok(())
    }

    fn check_flatten(&self) -> Result<(), SchemaError> {
        for m in self.models.values() {
            let Body::Struct { fields, .. } = &m.body else {
                continue;
            };
            for f in fields.iter().filter(|f| f.attrs.flatten) {
                let ok = matches!(&f.ty, Ty::Ref(n)
                    if self.models.get(n).is_some_and(|t| matches!(t.body, Body::Struct { .. })));
                if !ok {
                    return Err(SchemaError::BadFlatten {
                        model: m.name,
                        field: f.key,
                    });
                }
            }
        }
        Ok(())
    }

    fn check_constraints(&self) -> Result<(), SchemaError> {
        for m in self.models.values() {
            let Body::Struct { constraints, .. } = &m.body else {
                continue;
            };
            for c in *constraints {
                let keys = c
                    .fields
                    .iter()
                    .copied()
                    .chain(c.when.iter().map(|w| match w {
                        Condition::IsSet(k) | Condition::IsList(k) => *k,
                        Condition::ValueIn { key, .. }
                        | Condition::IsCall { key, .. }
                        | Condition::ItemsSet { key, .. } => key,
                    }));
                for k in keys {
                    if !self.key_exists(m, k) {
                        return Err(SchemaError::UnknownConstraintKey {
                            model: m.name,
                            key: k.to_string(),
                        });
                    }
                }
            }
        }
        Ok(())
    }

    /// Whether a (dotted) authored key resolves from `model`, by the same
    /// steps `at` takes.
    fn key_exists(&self, model: &SchemaModel, key: &str) -> bool {
        if matches!(&model.body, Body::Struct { read_under: Some(tag), .. } if *tag == key) {
            return true;
        }
        let start = Ty::Ref(model.name.to_string());
        let mut cur = &start;
        for seg in key.split('.') {
            // `spanners[*]` is the list, then any one of its items.
            let (name, items) = match seg.strip_suffix("[*]") {
                Some(name) => (name, true),
                None => (seg, false),
            };
            match self.step(cur, name) {
                Step::Found(t) => cur = t,
                _ => return false,
            }
            if items {
                match self.step(cur, "0") {
                    Step::Found(t) => cur = t,
                    _ => return false,
                }
            }
        }
        true
    }
}

static NO_ATTRS: Attrs = Attrs {
    absent: None,
    omit: None,
    default_empty: false,
    inherit: None,
    inherit_slot: None,
    links: &[],
    links_at: &[],
    fills_at: &[],
    local: false,
    cascade: false,
    nested_drop: false,
    nullable: false,
    filled: false,
    fill_value: None,
    accept: None,
    directive: false,
    keys: false,
    flatten: false,
    role: None,
    arm_pattern: false,
    min_items: None,
    color_keywords: None,
    color_keywords_at: &[],
};

fn lower_model(
    info: &'static ModelInfo,
    infos: &mut IndexMap<&'static str, &'static ModelInfo>,
) -> Result<SchemaModel, SchemaError> {
    let body = match info.kind {
        ModelKind::Struct => Body::Struct {
            fields: info
                .fields
                .iter()
                .map(|f| lower_field(info, f, infos))
                .collect::<Result<_, _>>()?,
            constraints: info.constraints,
            shorthand: info.shorthand,
            string_pattern: info.string_pattern,
            shorthand_items: info.shorthand_items.map(lower_items).transpose()?,
            complete: info.complete,
            bare_number: info.bare_number,
            read_under: info.read_under,
        },
        ModelKind::Tagged(tag) => {
            let mut variants = Vec::new();
            for v in info.fields {
                let ty = lower(info, v, v.ty, infos)?;
                if !matches!(ty, Ty::Ref(_)) {
                    return Err(SchemaError::TaggedVariant {
                        model: info.name,
                        variant: v.name,
                    });
                }
                variants.push((v.name, ty));
            }
            if let Some(tag) = info
                .tag_explicit
                .iter()
                .find(|t| !variants.iter().any(|(v, _)| v == *t))
            {
                return Err(SchemaError::ExplicitTagUnknown {
                    model: info.name,
                    tag,
                });
            }
            let mut spellings: Vec<&'static str> = variants.iter().map(|(t, _)| *t).collect();
            spellings.sort_unstable();
            let tag_field = SchemaField {
                key: tag,
                doc: "",
                ty: Ty::Enum(spellings),
                merge: Merge::Override,
                attrs: &NO_ATTRS,
            };
            Body::Tagged {
                tag,
                inferred: info.tag_inferred,
                explicit: info.tag_explicit,
                tag_field,
                variants,
            }
        }
        // Only structs and tagged enums enter the work list; enums inline where used.
        ModelKind::Enum | ModelKind::Variants => return Err(SchemaError::RootNotStruct(info.name)),
    };
    Ok(SchemaModel {
        name: info.name,
        doc: info.doc,
        body,
    })
}

fn lower_field(
    owner: &'static ModelInfo,
    f: &'static Field,
    infos: &mut IndexMap<&'static str, &'static ModelInfo>,
) -> Result<SchemaField, SchemaError> {
    // An `omit` field is omittable, not nullable: its schema is the inner type's.
    let shown = match f.ty {
        TypeExpr::Option(inner) if f.attrs.omit.is_some() => *inner,
        t => t,
    };
    let mut ty = lower(owner, f, shown, infos)?;
    if let Some(also) = f.attrs.accept {
        let also = lower(owner, f, also, infos)?;
        ty = match ty {
            // Keep Option outermost: the absent state is not an alternative spelling.
            Ty::Option(inner, a) => Ty::Option(Box::new(Ty::Accept(inner, Box::new(also))), a),
            t => Ty::Accept(Box::new(t), Box::new(also)),
        };
    }
    Ok(field(f, ty))
}

fn field(f: &'static Field, ty: Ty) -> SchemaField {
    SchemaField {
        key: f.name,
        doc: f.doc,
        ty,
        merge: f.merge,
        attrs: &f.attrs,
    }
}

/// A shorthand list's items: scalars, unions of them, null and the tuple around them.
fn lower_items(e: &'static TypeExpr) -> Result<Ty, SchemaError> {
    Ok(match e {
        TypeExpr::Scalar(s) => Ty::Scalar(*s),
        TypeExpr::Either(a, b) => Ty::Accept(Box::new(lower_items(a)?), Box::new(lower_items(b)?)),
        TypeExpr::Option(i) => Ty::Option(Box::new(lower_items(i)?), ""),
        TypeExpr::Tuple(items) => Ty::Tuple(items.iter().map(|t| lower_items(t)).collect::<Result<_, _>>()?),
        _ => return Err(SchemaError::ShorthandItems),
    })
}

fn lower(
    owner: &'static ModelInfo,
    f: &'static Field,
    e: &'static TypeExpr,
    infos: &mut IndexMap<&'static str, &'static ModelInfo>,
) -> Result<Ty, SchemaError> {
    Ok(match e {
        TypeExpr::Scalar(s) => Ty::Scalar(*s),
        TypeExpr::Facet(n, s) => Ty::Facet(n, *s),
        TypeExpr::Keyed(k, i) => Ty::Keyed(k, Box::new(lower(owner, f, i, infos)?)),
        TypeExpr::OneOf(names) => Ty::Enum(names.to_vec()),
        TypeExpr::Either(a, b) => Ty::Accept(
            Box::new(lower(owner, f, a, infos)?),
            Box::new(lower(owner, f, b, infos)?),
        ),
        TypeExpr::Tuple(items) => Ty::Tuple(
            items
                .iter()
                .map(|t| lower(owner, f, t, infos))
                .collect::<Result<_, _>>()?,
        ),
        TypeExpr::Const(b) => Ty::Const(*b),
        TypeExpr::Literals(v) => Ty::Literals(v.to_vec()),
        TypeExpr::Unit => Ty::Unit,
        TypeExpr::List(i) => Ty::List(Box::new(lower(owner, f, i, infos)?)),
        TypeExpr::Map(i) => Ty::Map(Box::new(lower(owner, f, i, infos)?)),
        TypeExpr::Patch(i) => Ty::Patch(Box::new(lower(owner, f, i, infos)?)),
        TypeExpr::Option(i) => Ty::Option(
            Box::new(lower(owner, f, i, infos)?),
            f.attrs.absent.unwrap_or(""),
        ),
        TypeExpr::Engine(v, r) => {
            let rules = match lower(owner, f, r, infos)? {
                Ty::Enum(r) => r,
                _ => {
                    return Err(SchemaError::RulesNotEnum {
                        model: owner.name,
                        field: f.name,
                    })
                }
            };
            Ty::Engine(Box::new(lower(owner, f, v, infos)?), rules)
        }
        TypeExpr::Ref(name, info) => {
            let info = info();
            match info.kind {
                ModelKind::Enum => Ty::Enum(info.fields.iter().map(|v| v.name).collect()),
                ModelKind::Variants if f.attrs.keys => Ty::Keys(
                    info.fields
                        .iter()
                        .map(|v| lower_field(info, v, infos))
                        .collect::<Result<_, _>>()?,
                ),
                ModelKind::Variants => {
                    return Err(SchemaError::UntaggedVariants {
                        model: owner.name,
                        field: f.name,
                    })
                }
                ModelKind::Struct | ModelKind::Tagged(_) => {
                    if f.attrs.keys {
                        return Err(SchemaError::KeysNotVariants {
                            model: owner.name,
                            field: f.name,
                        });
                    }
                    match infos.get(name) {
                        Some(seen) if **seen != *info => {
                            return Err(SchemaError::NameClash(info.name))
                        }
                        Some(_) => {}
                        None => {
                            infos.insert(info.name, info);
                        }
                    }
                    Ty::Ref(name.to_string())
                }
            }
        }
    })
}
