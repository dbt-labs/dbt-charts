//! What a host reads of a board's cascaded style: the dump a custom template reads
//! ([`bind::style_tree`]), the swatches the design panel's color popover offers, and which named font a
//! slot reads. The host decodes each; it never rebuilds a style model from them.

use board_model::palette::{color_from_theme, palette_family, palette_list, palette_names_of, role_palette_list, role_stop_count, ThemeColors};
use board_model::style::style::Style;
use color::VARIANT_WORDS;
use diagnostic::{diag, Diagnostic};
use indexmap::IndexMap;
use model_core::{Resolved, Spell};
use serde::Serialize;
use serde_json::Value;

/// The style families the palette library lists, in display order.
const LIBRARY_FAMILIES: [&str; 3] = ["categorical", "sequential", "diverging"];

/// A theme's colors as the design panel's popover shows them.
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Swatches {
    /// Each role alias (`ink`) as its hex.
    pub roles: IndexMap<String, String>,
    /// The four semantic tones as hex.
    pub tones: Tones,
    /// Each palette role's bound palette: its name, family and, for a list of stops, the stops.
    pub palettes: IndexMap<String, RolePalette>,
}

#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Tones {
    pub positive: String,
    pub negative: String,
    pub warning: String,
    pub info: String,
}

#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RolePalette {
    pub name: String,
    pub family: String,
    /// Empty for a tone, pattern or line palette, which names no list of stops.
    pub stops: Vec<String>,
}

/// One shipped palette as the library lists it.
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LibraryPalette {
    pub name: String,
    pub stops: Vec<String>,
}

/// The palettes of one library family, a categorical one followed by its four tiers.
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LibraryFamily {
    pub family: String,
    pub palettes: Vec<LibraryPalette>,
}

/// The style dump of `style` as a custom template's `style` context reads it.
pub fn style_dump(style: &Resolved<Style>) -> Result<Value, Diagnostic> {
    bind::style_tree::style_tree(style)
}

/// The leaves of [`style_dump`] the cascade leaves on `auto`, which the dump decides.
pub fn style_autos(style: &Resolved<Style>) -> Result<Vec<String>, Diagnostic> {
    bind::style_tree::autos(style)
}

/// Each named font's fields as the layers write them, before any `extends` expands: what a slot
/// copies when it goes custom. `extends`, the size ramp and a field no layer sets are left out.
pub fn registry_fonts(style: &Resolved<Style>) -> Value {
    let layers = Spell::spell(&*style.raw());
    let fonts = layers.get("fonts").and_then(Value::as_object);
    fonts
        .into_iter()
        .flatten()
        .map(|(name, font)| {
            let own = font.as_object().into_iter().flatten();
            let own = own.filter(|(field, value)| !matches!(field.as_str(), "extends" | "sizes") && !value.is_null());
            (name.clone(), Value::Object(own.map(|(field, value)| (field.clone(), value.clone())).collect()))
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

pub fn swatches(style: &Resolved<Style>) -> Result<Swatches, Diagnostic> {
    let total = &*style.total;
    let palettes: IndexMap<String, String> = total.palettes.iter().map(|(role, name)| (role.clone(), name.as_str().to_string())).collect();
    let theme = ThemeColors { palettes: &palettes, roles: &total.roles, single_series: None, category: None };
    let roles = total
        .roles
        .keys()
        .map(|role| Ok((role.clone(), color_from_theme(role, &theme).map_err(|e| diag::err_internal(e.0))?)))
        .collect::<Result<_, Diagnostic>>()?;
    let role_palettes = palettes
        .iter()
        .map(|(role, name)| {
            let family = palette_family(name).map_err(|e| diag::err_internal(e.0))?;
            let stops = match family {
                "tone" | "pattern" | "line" => Vec::new(),
                _ => role_palette_list(role, name, &theme).map_err(|e| diag::err_internal(e.0))?,
            };
            Ok((role.clone(), RolePalette { name: name.clone(), family: family.to_string(), stops }))
        })
        .collect::<Result<_, Diagnostic>>()?;
    let tones = &total.tones;
    Ok(Swatches {
        roles,
        tones: Tones {
            positive: tones.positive.as_str().to_string(),
            negative: tones.negative.as_str().to_string(),
            warning: tones.warning.as_str().to_string(),
            info: tones.info.as_str().to_string(),
        },
        palettes: role_palettes,
    })
}

/// Every shipped categorical, sequential and diverging palette with its stops, a categorical one
/// followed by its dark, light, pale and deep tiers.
pub fn palette_library() -> Result<Vec<LibraryFamily>, Diagnostic> {
    let stops = |name: &str| palette_list(name).map_err(|e| diag::err_internal(e.0));
    LIBRARY_FAMILIES
        .into_iter()
        .map(|family| {
            let mut palettes = Vec::new();
            for name in palette_names_of(family).map_err(|e| diag::err_internal(e.0))? {
                if role_stop_count(&name).map_err(|e| diag::err_internal(e.0))?.is_some() {
                    continue;
                }
                palettes.push(LibraryPalette { stops: stops(&name)?, name: name.clone() });
                if family == "categorical" {
                    for tier in VARIANT_WORDS {
                        let tiered = format!("{name}.{tier}");
                        palettes.push(LibraryPalette { stops: stops(&tiered)?, name: tiered });
                    }
                }
            }
            Ok(LibraryFamily { family: family.to_string(), palettes })
        })
        .collect()
}

/// The named font the slot at `path` reads when the board writes nothing there, and whether a layer
/// passed on the way sets fields of the slot's own. A chart family's text reads the family's layer,
/// then the charts-level block, then the root style; a board's only the last. In each, a slot with no
/// `extends` takes its parent slot's, up the inherit links. `("", false)` when none names a font.
pub fn inherited_font(style: &Resolved<Style>, family: Option<&str>, path: &str) -> (String, bool) {
    let layers = Spell::spell(&*style.raw());
    let slot = |at: &str| layers.pointer(&format!("/{}", at.replace('.', "/"))).and_then(Value::as_object);
    let candidates = match family {
        Some(family) => vec![format!("charts.{family}.{path}"), format!("charts.{path}"), path.to_string()],
        None => vec![path.to_string()],
    };
    let mut tweaked = false;
    for candidate in candidates {
        let Some(own) = slot(&candidate) else { continue };
        tweaked |= own.iter().any(|(field, value)| field != "extends" && !value.is_null());
        let mut at = Some(candidate);
        while let Some(current) = at {
            if let Some(name) = slot(&current).and_then(|s| s.get("extends")).and_then(Value::as_str) {
                return (name.to_string(), tweaked);
            }
            at = style
                .link_sources(&format!("{current}.extends"))
                .into_iter()
                .next()
                .and_then(|source| source.strip_suffix(".extends"))
                .map(str::to_string);
        }
    }
    (String::new(), false)
}
