//! The built-in themes as board patches: each `defaults/themes/<name>.yaml` compiled in, parsed as
//! a board patch, its names-only `extends` chain folded lowest first. A theme is package data,
//! so a file that fails to parse is a build defect the tests catch, not a runtime state.
//!
//! `build.rs` emits `THEME_SOURCES`; `built_in_theme(name)` parses and folds each theme once per
//! process. `BoardBody.style` is `Option<Box<Style>>`, since a style twin is
//! about 87 KB.

use crate::board::BoardBody;
use model_core::{parse_patch, Leaf, Tri};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::OnceLock;

include!(concat!(env!("OUT_DIR"), "/theme_sources.rs"));

type Patch = <BoardBody as Leaf>::Patch;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeError {
    /// `entry` names no theme; `from` is the theme whose `extends` wrote it, `None` for a direct lookup.
    Unknown { from: Option<String>, entry: String },
    /// The chain returns to a theme it is already folding.
    Circular(String),
    /// The theme file is not a valid board patch.
    Invalid { theme: String, first: String },
}

impl fmt::Display for ThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown {
                from: Some(t),
                entry,
            } => {
                write!(f, "theme {t:?} extends {entry:?}, which is no theme")
            }
            Self::Unknown { from: None, entry } => write!(f, "{entry:?} is no built-in theme"),
            Self::Circular(t) => write!(f, "Circular extends: {t}.yaml is already in the chain"),
            Self::Invalid { theme, first } => write!(f, "theme {theme:?} is invalid: {first}"),
        }
    }
}

impl std::error::Error for ThemeError {}

/// The fragment every theme folds over. It is in [`THEME_SOURCES`] to be folded, but it is not a
/// theme a board can name or run under: it states no color a chart needs.
pub const BASE_THEME: &str = "_base";

/// Whether `name` is a built-in theme stem (`_base` and the diagnostics themes included).
pub fn is_built_in(name: &str) -> bool {
    THEME_SOURCES.iter().any(|(n, _)| *n == name)
}

/// `name` folded over `sources` (`(name, yaml text)`): its `extends` entries low to high, then its
/// own keys. The folded patch carries no `extends`.
pub fn fold_theme(sources: &[(&str, &str)], name: &str) -> Result<Patch, ThemeError> {
    fold_in(sources, name, &mut Vec::new())
}

fn fold_in(
    sources: &[(&str, &str)],
    name: &str,
    chain: &mut Vec<String>,
) -> Result<Patch, ThemeError> {
    if chain.iter().any(|c| c == name) {
        return Err(ThemeError::Circular(name.to_string()));
    }
    let invalid = |first: String| ThemeError::Invalid {
        theme: name.to_string(),
        first,
    };
    let Some((_, text)) = sources.iter().find(|(n, _)| *n == name) else {
        return Err(ThemeError::Unknown {
            from: chain.last().cloned(),
            entry: name.to_string(),
        });
    };
    let node = yaml::parse_node(text).map_err(|d| {
        invalid(
            d.iter()
                .map(|d| d.code.to_string())
                .collect::<Vec<_>>()
                .join(", "),
        )
    })?;
    let parsed = parse_patch::<BoardBody>(&node, None);
    if let Some(e) = parsed.errors.first() {
        return Err(invalid(format!("{} at {:?}", e.diagnostic.code, e.path())));
    }
    let mut own = parsed.twin;
    let entries = match std::mem::take(&mut own.extends) {
        Tri::Value(e) => e.0,
        Tri::Unset | Tri::Null => Vec::new(),
    };
    chain.push(name.to_string());
    let mut folded = Patch::default();
    for entry in &entries {
        folded.merge(fold_in(sources, entry, chain)?);
    }
    chain.pop();
    folded.merge(own);
    Ok(folded)
}

/// The built-in theme `name` folded; computed for every theme on first use.
pub fn built_in_theme(name: &str) -> Result<&'static Patch, ThemeError> {
    static ALL: OnceLock<BTreeMap<&'static str, Result<Patch, ThemeError>>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        THEME_SOURCES
            .iter()
            .map(|(n, _)| (*n, fold_theme(THEME_SOURCES, n)))
            .collect()
    });
    match all.get(name) {
        Some(Ok(p)) => Ok(p),
        Some(Err(e)) => Err(e.clone()),
        None => Err(ThemeError::Unknown {
            from: None,
            entry: name.to_string(),
        }),
    }
}

#[cfg(feature = "cascade")]
type StylePatch = <crate::style::style::Style as model_core::Leaf>::Patch;

/// The built-in theme `name`'s style resolved alone, as [`model_core::Resolved::base`] resolves it: built once per process
/// from package data. `None` for an unknown theme, or one whose style does not resolve (the fold from scratch reports why).
#[cfg(feature = "cascade")]
fn built_in_resolved(
    name: &str,
) -> Option<&'static model_core::Resolved<crate::style::style::Style>> {
    static ALL: OnceLock<
        BTreeMap<&'static str, Option<model_core::Resolved<crate::style::style::Style>>>,
    > = OnceLock::new();
    let all = ALL.get_or_init(|| {
        THEME_SOURCES
            .iter()
            .map(|(n, _)| {
                let resolved = built_in_theme(n).ok().and_then(|theme| match &theme.style {
                    Tri::Value(style) => {
                        model_core::Resolved::base(&crate::cascade::TABLES, (**style).clone()).ok()
                    }
                    _ => None,
                });
                (*n, resolved)
            })
            .collect()
    });
    all.get(name)?.as_ref()
}

/// The palette and role context a layer's tokens resolve in over `base`, and the layer once its family reaches the theme's
/// named fonts: the theme's own palettes and roles under the layer's, and the layer's categorical palette.
#[cfg(feature = "cascade")]
fn over_theme(base: &StylePatch, mut own: StylePatch) -> (StylePatch, StylePatch) {
    let mut context = base.clone();
    context.palettes.extend(own.palettes.clone());
    context.roles.extend(own.roles.clone());
    crate::palette::adopt_board_palette(&mut context, &own);
    crate::nested::board_family_reaches_fonts(&mut own, base);
    (context, own)
}

/// A scope's style resolved from scratch: the theme's style with the layer `own` folded over it, its color tokens bound to the
/// theme under the layer's own `palettes:`, `roles:` and categorical palette. `own` has had `family_reaches_recipe` applied.
#[cfg(feature = "cascade")]
pub fn resolve_over_theme_from_scratch(
    base: &StylePatch,
    own: StylePatch,
) -> Result<model_core::Resolved<crate::style::style::Style>, model_core::CascadeError> {
    let (context, own) = over_theme(base, own);
    let mut folded = base.clone();
    folded.merge(own);
    model_core::Resolved::base_in(&crate::cascade::TABLES, folded, &context)
}

/// A scope's style, as [`resolve_over_theme_from_scratch`] resolves it. A layer that touches no palette, role, font,
/// `extends` or categorical palette is applied over the theme resolved alone, which costs what the layer changes; any other
/// resolves the folded whole from scratch. Debug builds resolve both ways and assert they agree.
#[cfg(feature = "cascade")]
pub fn resolve_over_theme(
    theme: &str,
    base: &StylePatch,
    own: StylePatch,
) -> Result<model_core::Resolved<crate::style::style::Style>, model_core::CascadeError> {
    #[cfg(debug_assertions)]
    let original = own.clone();
    let (context, own) = over_theme(base, own);
    if let Some(prebuilt) =
        built_in_resolved(theme).filter(|prebuilt| prebuilt.applies_incrementally(&own))
    {
        let applied = if model_core::Empty::is_empty(&own) {
            prebuilt.clone()
        } else {
            prebuilt.apply(&own)?
        };
        #[cfg(debug_assertions)]
        assert!(
            applied == resolve_over_theme_from_scratch(base, original)?,
            "theme {theme}: applying a layer over the resolved theme differs from resolving the fold"
        );
        return Ok(applied);
    }
    let mut folded = base.clone();
    folded.merge(own);
    model_core::Resolved::base_in(&crate::cascade::TABLES, folded, &context)
}
