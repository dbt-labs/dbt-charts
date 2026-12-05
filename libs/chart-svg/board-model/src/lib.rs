//! The typed spine's hand-written board model, on `model-core` and `model-derive`.
//!
//! This crate holds the shared primitives every style module builds on, and the
//! style modules ported so far. Nothing here parses YAML: `TryFrom` on a
//! newtype is the validation `FromNode` calls per scalar.
//!
//! - [`facet`]: one newtype per Python facet, validated as Python validates it;
//!   `Facet::FACET` names the facet for the schema emitter.
//! - [`ids`]: `BoardId`, `ChartId`, `QueryId`, `TemplateRef` and the cross-file ref types; render builds these in fixtures.
//! - [`board`]: the root `Board`, the `BoardBody` every board holds, `Layout` and its items.
//! - `fixtures` (cargo feature): boards built through `try_from`, for tests before normalize exists.
//! - [`primitives`]: the box and line types of `primitives.py` the style modules share.
//! - [`unit`]: `Px`, `Fraction` and `Ratio`, the units more than one style model shares.
//! - [`rule`]: the rule enum behind `Engine<T, R>` fields.
//! - [`string_enum!`]: a closed string set (Python `Literal[...]`) as a Rust enum.
//! - [`query`], [`variable`], [`sql_analysis`]: the structure phase's query side.
//! - [`variable_value`]: a variable's resolved value as render holds it (`normalize_render_values`), pure data with a JSON wire form.
//! - `fixtures` (feature `fixtures`): builders for render's mock board values and for tests.
//! - [`style`]: one module per group of style fields (legend, axis, table, ...).
//!
//! `tests/fixtures/*.json` hold the last recorded answers of the Python models this crate
//! replaced (style field tables, `query`, `variable`, `constants`, `chart`); the Rust tests that read
//! them pin the model against them.
//!
//! The `fixtures` feature adds `board_model::fixtures`; the `cascade` feature (implied by
//! `fixtures`, and turned on by `normalize`) adds the generated inherit and `fill` and `TABLES`
//! in `cascade.rs`, which `UPDATE_GENERATED=1 cargo test -p board-model inherit` rewrites after a
//! port adds a link.
//!
//! Modeling rules:
//! - A Python subclass is `#[flatten]` composition; a private base such as
//!   `_LegendStyleBase` becomes a model of its own.
//! - `X | None` with `Absent("..")` is `Option<X>` with `absent = ".."`. A bare
//!   `X | None` whose `None` is a documented state still needs a meaning.
//! - `AutoUnset`, or a `Literal["auto"]` arm in the union, is `Engine<X, Auto>`.
//! - A bound shared by more than one model is a unit newtype; a one-off bound
//!   (`ge=1`, `gt=0`) stays a plain number with a `range` constraint.
//! - A `*StylePatch | None` overlay slot is `Option<Patch<T>>` with `absent` and `local`: `null`
//!   clears the layers below it, and unset and `null` both build to `None`. A non-optional overlay
//!   (`charts.axis_x`, ...) is `Patch<T>`, and `null` on it is refused when the value is built.
//! - `InheritSlot(from_path)` is `inherit_slot = "path"`, copied verbatim.
//! - A named-font slot Python leaves partly `None` (`text.code`/`blockquote`,
//!   `table.paginator`, `spark_bar.subtitle`/`more_rows`, `point.labels`,
//!   `table.header.font_compact`, `table.row.roles.{summary,total}.font`: the table renderer
//!   reads each as set or unset, and applies only the leaves it sets) is `Option<Patch<_>>`,
//!   absent meaning the enclosing font applies. A map family's chart-level font (`geoshape`,
//!   `point_map`), which no consumer reads, takes the enclosing `charts.font` through a
//!   generated link.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
#[path = "../../test_support/recording.rs"]
mod recording;

pub mod board;
/// The generated inherit and fill over `Style`; `tests/it/inherit` regenerates it.
#[cfg(feature = "cascade")]
#[rustfmt::skip]
pub mod cascade;
pub mod cache;
pub mod chart;
pub mod convert;
pub mod facet;
#[cfg(feature = "fixtures")]
pub mod fixtures;
pub mod ids;
pub mod names;
pub mod nested;
pub mod palette;
pub mod preset;
pub mod primitives;
pub mod query;
pub mod regional;
pub mod rule;
pub mod rust_only_links;
pub mod sql_analysis;
pub mod sql_wire;
pub mod style;
pub mod unit;
pub mod variable;
pub mod variable_value;

/// Declares a closed string set: the enum, its authored spelling, a
/// `TryFrom<&str>` that refuses anything else, and its `Model` (a unit-only
/// enum whose fields are the spellings, so a hyphenated spelling such as
/// `triangle-up` is expressible). The enum is a spine leaf replaced wholesale.
/// An `internal { .. }` list adds spellings that are read but not part of the schema, `VALUES`
/// or an error's list of what was meant.
#[macro_export]
macro_rules! string_enum {
    ($(#[doc = $doc:literal])* $name:ident { $($variant:ident = $s:literal),+ $(,)? } $(internal { $($ivariant:ident = $is:literal),+ $(,)? })?) => {
        $(#[doc = $doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($variant),+ $(, $($ivariant),+)? }

        impl $name {
            /// The spellings an author may write, in declaration order.
            pub const VALUES: &'static [&'static str] = &[$($s),+];
            const ALL: &'static [$name] = &[$($name::$variant),+];
            /// Spellings read but kept out of the schema.
            const INTERNAL: &'static [&'static str] = &[$($($is),+)?];
            const INTERNAL_ALL: &'static [$name] = &[$($($name::$ivariant),+)?];

            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $s),+ $(, $(Self::$ivariant => $is),+)? }
            }
        }

        impl ::model_core::Spell for $name {
            fn spell(&self) -> ::model_core::serde_json::Value {
                self.as_str().into()
            }
        }

        impl TryFrom<&str> for $name {
            type Error = String;
            fn try_from(v: &str) -> Result<Self, Self::Error> {
                match v {
                    $($s => Ok(Self::$variant),)+
                    $($($is => Ok(Self::$ivariant),)+)?
                    _ => Err($crate::facet::one_of(Self::VALUES)),
                }
            }
        }

        impl ::model_core::ReadScalar for $name {
            fn read(node: &::model_core::Node, cx: &mut ::model_core::Cx) -> Option<Self> {
                if let ::model_core::Kind::Scalar(::model_core::ScalarValue::Str(s)) = &node.kind {
                    if let Some(at) = Self::INTERNAL.iter().position(|v| v == s) {
                        return Self::INTERNAL_ALL.get(at).copied();
                    }
                }
                let at = ::model_core::read_enum(node, cx, Self::VALUES)?;
                Self::ALL.get(at).copied()
            }
        }

        impl ::model_core::FromNode for $name {
            fn authored(node: &::model_core::Node, cx: &mut ::model_core::Cx) -> Self::Authored {
                <$name as ::model_core::ReadScalar>::read(node, cx)
            }
            fn patch(node: &::model_core::Node, cx: &mut ::model_core::Cx) -> Self::Patch {
                <$name as ::model_core::ReadScalar>::read(node, cx)
            }
            fn whole(node: &::model_core::Node, cx: &mut ::model_core::Cx) -> Option<Self::Whole> {
                <$name as ::model_core::ReadScalar>::read(node, cx)
            }
        }

        impl ::model_core::Leaf for $name {
            type Whole = $name;
            type Authored = Option<$name>;
            type Patch = Option<$name>;
            const MERGE: ::model_core::Merge = ::model_core::Merge::Override;
            const EXPR: ::model_core::TypeExpr = ::model_core::TypeExpr::Ref(
                stringify!($name),
                <$name as ::model_core::Model>::info,
            );
        }
        ::model_core::build_leaf!($name);

        impl ::model_core::Model for $name {
            fn info() -> &'static ::model_core::ModelInfo {
                const INFO: ::model_core::ModelInfo = ::model_core::ModelInfo {
                    name: stringify!($name),
                    doc: $crate::doc(concat!($($doc, "\n"),*)),
                    kind: ::model_core::ModelKind::Enum,
                    fields: &[$(::model_core::Field {
                        name: $s,
                        ty: &::model_core::TypeExpr::Unit,
                        doc: "",
                        merge: ::model_core::Merge::Override,
                        attrs: ::model_core::Attrs {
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
                        },
                    }),+],
                    constraints: &[],
                    shorthand: None,
                    string_pattern: None,
                    shorthand_items: None,
                    complete: false,
                    bare_number: false,
                    read_under: None,
                    tag_inferred: false,
                    tag_explicit: &[],
                    font_registry: &[],
                    palettes: &[],
                };
                &INFO
            }
        }
    };
}

/// A doc comment's text without its leading space and trailing newline.
pub const fn doc(text: &'static str) -> &'static str {
    text.trim_ascii()
}
