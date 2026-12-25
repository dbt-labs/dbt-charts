//! The shipped palettes and the color-token grammar over them: `palette.slot`, `role[N]`,
//! `role.alias`, a bare theme role, and a trailing variant, as Python's
//! `color` and `color_from_theme` resolved them. The catalog is the package's palette YAML, compiled
//! in (`build.rs`); an unknown palette, role, alias or stop is an error naming it. Palette
//! references (`:N`, `_r`, a role, a variant) resolve as Python's did,
//! checked by `tests/it/palette.rs` over `tests/fixtures/palette_tokens.json`.

use crate::names::{HARD_FAIL_PALETTE_NAMES, WARNED_RECOMMENDATIONS};
use indexmap::IndexMap;
use std::fmt;
use std::sync::OnceLock;
use yaml::{Kind, Node, Value};

include!(concat!(env!("OUT_DIR"), "/palette_sources.rs"));

/// Why a token or a palette does not resolve.
#[derive(Debug, Clone, PartialEq)]
pub struct PaletteError(pub String);

impl fmt::Display for PaletteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PaletteError {}

impl PaletteError {
    /// Python's `UnknownPaletteError`: a name no palette answers to, a perceptual anti-pattern, or
    /// a variant on a palette that takes none. Every other failure (a tone, an over-request) is
    /// the palette's own and unusable, not unknown.
    pub fn is_unknown(&self) -> bool {
        self.0.starts_with("unknown palette ")
            || self.0.contains("is a known perceptual anti-pattern")
            || self.0.contains("has no 'colors:' array")
    }
}

fn err<T>(msg: impl Into<String>) -> Result<T, PaletteError> {
    Err(PaletteError(msg.into()))
}

#[derive(Debug, Clone, PartialEq)]
enum Alias {
    Stop(i64),
    Text(String),
}

/// A pattern palette's kind: which scale of `pattern:` it suits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternKind {
    Categorical,
    Sequential,
    Diverging,
}

impl PatternKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Categorical => "categorical",
            Self::Sequential => "sequential",
            Self::Diverging => "diverging",
        }
    }
}

/// A line palette's stroke cap (`LineStyle.cap`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineCap {
    Butt,
    Round,
}

impl LineCap {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Butt => "butt",
            Self::Round => "round",
        }
    }
}

/// `LineStyleInline`: a canvas-colored stroke drawn over a line's ink, cutting a hollow or beaded look.
#[derive(Debug, Clone, PartialEq)]
pub struct LineStyleInline {
    pub width: f64,
    pub dash: Vec<f64>,
    pub cap: LineCap,
    pub offset: f64,
}

/// `LineStyle`: one stroke style of a line palette, how a series' line is drawn without color. An empty `dash` is solid.
#[derive(Debug, Clone, PartialEq)]
pub struct LineStyle {
    pub width: f64,
    pub dash: Vec<f64>,
    pub cap: LineCap,
    pub inline: Option<LineStyleInline>,
}

/// A line palette file (`kind: line`): stroke styles in slot order.
#[derive(Debug, Clone, PartialEq)]
pub struct LinePalette {
    pub styles: Vec<LineStyle>,
}

/// A pattern palette file: a categorical one lists motifs or names a ladder (fills chosen by the chart's series count), a sequential or diverging one names a ramp of `steps`.
#[derive(Debug, Clone, PartialEq)]
pub struct PatternPalette {
    pub kind: PatternKind,
    pub motifs: Vec<String>,
    pub ladder: Option<String>,
    pub ramp: Option<String>,
    pub steps: Option<usize>,
}

#[derive(Debug, Clone)]
struct Spine {
    family: &'static str,
    colors: Option<Vec<String>>,
    aliases: IndexMap<String, Alias>,
    pattern: Option<PatternPalette>,
    line: Option<LinePalette>,
}

struct Raw {
    family: &'static str,
    extends: Option<String>,
    colors: Option<Vec<String>>,
    aliases: IndexMap<String, Alias>,
    pattern: Option<PatternPalette>,
    line: Option<LinePalette>,
}

fn scalar_text(n: &Node) -> Option<String> {
    match &n.kind {
        Kind::Scalar(Value::Str(s)) => Some(s.clone()),
        Kind::Scalar(Value::Number(x)) => Some(x.to_string()),
        _ => None,
    }
}

fn parse(family: &'static str, text: &str) -> Result<(String, Raw), PaletteError> {
    let node = yaml::parse_node(text).map_err(|d| {
        PaletteError(format!(
            "palette YAML: {}",
            d.iter()
                .map(|d| d.code.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ))
    })?;
    let Kind::Map(map) = &node.kind else {
        return err("palette is not a mapping");
    };
    let get = |k: &str| map.get(k).map(|e| &e.value);
    let name = get("name")
        .and_then(scalar_text)
        .ok_or_else(|| PaletteError("palette has no name".into()))?;
    let extends = get("extends").and_then(scalar_text);
    let colors = match get("colors").map(|n| &n.kind) {
        Some(Kind::Seq(items)) => Some(
            items
                .iter()
                .map(|i| {
                    scalar_text(i).ok_or_else(|| PaletteError("palette colors must be text".into()))
                })
                .collect::<Result<Vec<_>, _>>()?,
        ),
        _ => None,
    };
    let mut aliases = IndexMap::new();
    if let Some(Kind::Map(a)) = get("aliases").map(|n| &n.kind) {
        for (k, e) in a {
            let alias = match &e.value.kind {
                Kind::Scalar(Value::Number(x)) => match x.as_i64() {
                    Some(i) => Alias::Stop(i),
                    None => return err(format!("alias {k:?} is not an integer")),
                },
                _ => match scalar_text(&e.value) {
                    Some(t) => Alias::Text(t),
                    None => return err(format!("alias {k:?} is not text")),
                },
            };
            aliases.insert(k.clone(), alias);
        }
    }
    let (pattern, line) = shape_of(&name, map, colors.is_some())?;
    // `Palette._numeric_aliases_stay_outside_the_ladder`: a numbered address checks aliases before `colors`, so a numeric alias
    // inside the ladder would silently redefine that stop.
    let stops = colors.as_ref().map_or(0, Vec::len);
    let shadowed: Vec<String> = aliases
        .keys()
        .filter(|k| {
            k.bytes().all(|b| b.is_ascii_digit())
                && k.parse::<usize>().is_ok_and(|n| (1..=stops).contains(&n))
        })
        .map(|k| pyrepr::py_str_repr(k))
        .collect();
    if !shadowed.is_empty() {
        return err(format!("palette '{name}' declares numeric alias(es) [{}] inside its own stops 1-{stops}; declare only stops outside them.", shadowed.join(", ")));
    }
    // The four variant words are reserved on a categorical palette's own aliases.
    if let Some(alias) = family
        .eq("categorical")
        .then(|| {
            aliases
                .keys()
                .find(|k| color::VARIANT_WORDS.contains(&k.as_str()))
        })
        .flatten()
    {
        return err(format!("categorical palette '{name}' alias '{alias}' collides with the variant segment; rename the alias."));
    }
    Ok((
        name,
        Raw {
            family,
            extends,
            colors,
            aliases,
            pattern,
            line,
        },
    ))
}

/// `Palette._kind_shape`: the `kind` of a palette file with the `motifs`, `ladder`, `ramp`, `steps` or `styles` it needs, which must agree:
/// a pattern palette or a line palette (`kind: line`), none for a color palette.
fn shape_of(
    name: &str,
    map: &IndexMap<String, yaml::Entry>,
    has_colors: bool,
) -> Result<(Option<PatternPalette>, Option<LinePalette>), PaletteError> {
    let get = |k: &str| map.get(k).map(|e| &e.value);
    if get("kind").and_then(scalar_text).as_deref() == Some("line") {
        let other = ["motifs", "ladder", "ramp", "steps"]
            .iter()
            .any(|k| get(k).is_some_and(|n| !matches!(n.kind, Kind::Scalar(Value::Null))));
        if has_colors {
            return err(format!("line palette '{name}' draws no colors."));
        }
        let styles = match get("styles").map(|n| &n.kind) {
            Some(Kind::Seq(items)) if !items.is_empty() && !other => items.iter().map(|item| line_style_of(name, item)).collect::<Result<Vec<_>, _>>()?,
            _ => return err(format!("line palette '{name}' needs `styles:` and no `motifs:`, `ladder:`, `ramp:` or `steps:`.")),
        };
        return Ok((None, Some(LinePalette { styles })));
    }
    if get("styles").is_some_and(|n| !matches!(n.kind, Kind::Scalar(Value::Null))) {
        return match get("kind").and_then(scalar_text) {
            Some(kind) => err(format!(
                "{kind} pattern palette '{name}' takes no `styles:`."
            )),
            None => err(format!(
                "palette '{name}' names motifs, a ladder, a ramp or styles without a kind."
            )),
        };
    }
    Ok((pattern_of(name, map, has_colors)?, None))
}

/// `LineStyle` or `LineStyleInline`'s fields off a styles entry: a `width` over zero, a `dash` list, a `cap` of `butt` or `round`.
fn stroke_of(
    name: &str,
    map: &IndexMap<String, yaml::Entry>,
    allowed: &[&str],
) -> Result<(f64, Vec<f64>, LineCap), PaletteError> {
    if map.keys().any(|k| !allowed.contains(&k.as_str())) {
        return err("Extra inputs are not permitted");
    }
    let number = |n: &Node| match &n.kind {
        Kind::Scalar(Value::Number(x)) => x.as_f64(),
        _ => None,
    };
    // The messages are pydantic's own for these fields (`LineStyle`/`LineStyleInline`).
    let width = match map.get("width").map(|e| number(&e.value)) {
        None => return err("Field required"),
        Some(Some(w)) if w > 0.0 => w,
        Some(Some(_)) => return err("Input should be greater than 0"),
        Some(None) => return err("Input should be a valid number"),
    };
    let dash = match map.get("dash").map(|e| &e.value.kind) {
        None | Some(Kind::Scalar(Value::Null)) => Vec::new(),
        Some(Kind::Seq(items)) => items
            .iter()
            .map(|i| {
                number(i).ok_or_else(|| {
                    PaletteError(format!(
                        "line palette '{name}' style `dash` must be numbers."
                    ))
                })
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => {
            return err(format!(
                "line palette '{name}' style `dash` must be a list of numbers."
            ))
        }
    };
    let cap = match map
        .get("cap")
        .and_then(|e| scalar_text(&e.value))
        .as_deref()
    {
        None | Some("butt") => LineCap::Butt,
        Some("round") => LineCap::Round,
        Some(_) => return err("Input should be 'butt' or 'round'"),
    };
    Ok((width, dash, cap))
}

fn line_style_of(name: &str, item: &Node) -> Result<LineStyle, PaletteError> {
    let Kind::Map(map) = &item.kind else {
        return err(format!("line palette '{name}' styles must be mappings."));
    };
    let (width, dash, cap) = stroke_of(name, map, &["width", "dash", "cap", "inline"])?;
    let inline = match map.get("inline").map(|e| &e.value) {
        None => None,
        Some(node) if matches!(node.kind, Kind::Scalar(Value::Null)) => None,
        Some(node) => {
            let Kind::Map(inline) = &node.kind else {
                return err(format!(
                    "line palette '{name}' style `inline` must be a mapping."
                ));
            };
            let (width, dash, cap) = stroke_of(name, inline, &["width", "dash", "cap", "offset"])?;
            let offset = match inline.get("offset").map(|e| &e.value.kind) {
                None => 0.0,
                Some(Kind::Scalar(Value::Number(x))) => x.as_f64().unwrap_or(0.0),
                Some(_) => {
                    return err(format!(
                        "line palette '{name}' style inline `offset` must be a number."
                    ))
                }
            };
            Some(LineStyleInline {
                width,
                dash,
                cap,
                offset,
            })
        }
    };
    Ok(LineStyle {
        width,
        dash,
        cap,
        inline,
    })
}

/// The `kind`, `motifs`, `ladder`, `ramp` and `steps` of a pattern palette file, which must agree.
fn pattern_of(
    name: &str,
    map: &IndexMap<String, yaml::Entry>,
    has_colors: bool,
) -> Result<Option<PatternPalette>, PaletteError> {
    let get = |k: &str| map.get(k).map(|e| &e.value);
    let motifs = match get("motifs").map(|n| &n.kind) {
        Some(Kind::Seq(items)) => Some(
            items
                .iter()
                .map(|i| {
                    scalar_text(i).ok_or_else(|| PaletteError("palette motifs must be text".into()))
                })
                .collect::<Result<Vec<_>, _>>()?,
        ),
        _ => None,
    };
    let ladder = get("ladder").and_then(scalar_text);
    let ramp = get("ramp").and_then(scalar_text);
    let steps = match get("steps").map(|n| &n.kind) {
        Some(Kind::Scalar(Value::Number(x))) => match x
            .as_i64()
            .and_then(|i| usize::try_from(i).ok())
            .filter(|i| (3..=9).contains(i))
        {
            Some(steps) => Some(steps),
            None => {
                return err(format!(
                    "palette '{name}' steps must be an integer from 3 to 9"
                ))
            }
        },
        _ => None,
    };
    let kind = match get("kind").and_then(scalar_text).as_deref() {
        None => None,
        Some("categorical") => Some(PatternKind::Categorical),
        Some("sequential") => Some(PatternKind::Sequential),
        Some("diverging") => Some(PatternKind::Diverging),
        Some(other) => {
            return err(format!(
                "palette '{name}' has an unknown pattern kind {other:?}"
            ))
        }
    };
    let Some(kind) = kind else {
        if motifs.is_some() || ladder.is_some() || ramp.is_some() || steps.is_some() {
            return err(format!(
                "palette '{name}' names motifs, a ladder or a ramp without a pattern kind."
            ));
        }
        return Ok(None);
    };
    if has_colors {
        return err(format!("pattern palette '{name}' draws no colors."));
    }
    let motifs_listed = motifs.as_ref().is_some_and(|m| !m.is_empty());
    if kind == PatternKind::Categorical {
        if motifs_listed == ladder.is_some() || ramp.is_some() || steps.is_some() {
            return err(format!("categorical pattern palette '{name}' needs exactly one of `motifs:` or `ladder:`, and takes no `ramp:` or `steps:`."));
        }
    } else if ramp.is_none() || steps.is_none() || motifs.is_some() || ladder.is_some() {
        return err(format!("{} pattern palette '{name}' needs `ramp:` and `steps:` (3-9) and no `motifs:` or `ladder:`.", kind.as_str()));
    }
    Ok(Some(PatternPalette {
        kind,
        motifs: motifs.unwrap_or_default(),
        ladder,
        ramp,
        steps,
    }))
}

/// Every shipped palette by name, `extends:` folded.
fn catalog() -> &'static Result<IndexMap<String, Spine>, PaletteError> {
    static CATALOG: OnceLock<Result<IndexMap<String, Spine>, PaletteError>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut raw: IndexMap<String, Raw> = IndexMap::new();
        for (family, text) in PALETTE_SOURCES {
            let (name, r) = parse(family, text)?;
            raw.insert(name, r);
        }
        let mut out = IndexMap::new();
        for name in raw.keys() {
            out.insert(name.clone(), merged(&raw, name, &mut Vec::new())?);
        }
        Ok(out)
    })
}

fn merged(
    raw: &IndexMap<String, Raw>,
    name: &str,
    seen: &mut Vec<String>,
) -> Result<Spine, PaletteError> {
    if seen.iter().any(|s| s == name) {
        let mut chain = seen.clone();
        chain.sort_unstable();
        chain.push(name.to_string());
        return err(format!(
            "palette extends cycle detected: {}",
            chain.join(" → ")
        ));
    }
    let Some(r) = raw.get(name) else {
        // The catalog is still being built here, so the nearest-name hint is unavailable.
        return err(format!("unknown palette '{name}'"));
    };
    let Some(parent) = &r.extends else {
        return Ok(Spine {
            family: r.family,
            colors: r.colors.clone(),
            aliases: r.aliases.clone(),
            pattern: r.pattern.clone(),
            line: r.line.clone(),
        });
    };
    seen.push(name.to_string());
    let p = merged(raw, parent, seen)?;
    seen.pop();
    let mut aliases = p.aliases;
    aliases.extend(r.aliases.clone());
    Ok(Spine {
        family: r.family,
        colors: r.colors.clone().or(p.colors),
        aliases,
        pattern: r.pattern.clone(),
        line: r.line.clone(),
    })
}

/// The shipped palette `name`; a probe that discards the miss must not build `spine`'s
/// did-you-mean message, a difflib pass over the whole catalog.
fn find(name: &str) -> Option<&'static Spine> {
    catalog().as_ref().ok()?.get(name)
}

fn spine(name: &str) -> Result<&'static Spine, PaletteError> {
    match catalog() {
        Ok(c) => c
            .get(name)
            .ok_or_else(|| PaletteError(unknown_palette_message(name, name))),
        Err(e) => Err(e.clone()),
    }
}

/// Every alias of tone palette `name` (`solid`, `bg`, ...) as its color, in the palette's own order
/// (Python's `tone_colors`).
pub fn tone_colors(name: &str) -> Result<IndexMap<String, String>, PaletteError> {
    let sp = spine(name)?;
    if sp.family != "tone" {
        return err(format!("{name:?} is not a tone palette."));
    }
    sp.aliases
        .keys()
        .map(|alias| Ok((alias.clone(), color(&format!("{name}.{alias}"))?)))
        .collect()
}

/// Every shipped palette name, sorted (Python's `list_palettes`).
pub fn palette_names() -> Result<Vec<String>, PaletteError> {
    let mut names: Vec<String> = catalog()
        .as_ref()
        .map_err(Clone::clone)?
        .keys()
        .cloned()
        .collect();
    names.sort_unstable();
    Ok(names)
}

/// `list_palettes(family)`: the shipped palette names of one family, sorted.
pub fn palette_names_of(family: &str) -> Result<Vec<String>, PaletteError> {
    let mut names: Vec<String> = catalog()
        .as_ref()
        .map_err(Clone::clone)?
        .iter()
        .filter(|(_, sp)| sp.family == family)
        .map(|(name, _)| name.clone())
        .collect();
    names.sort_unstable();
    Ok(names)
}

/// The shipped palette `name`, as `Unresolved` would not tell it: a miss carries the unknown-palette message.
fn shipped(name: &str) -> Result<&'static Spine, Raised> {
    find(name).ok_or_else(|| raised("UnknownPaletteError", unknown_palette_message(name, name)))
}

/// The shipped palette names of `family`, comma-joined for a "takes one of" message.
fn one_of(family: &str) -> String {
    palette_names_of(family)
        .map(|names| names.join(", "))
        .unwrap_or_default()
}

/// `pattern_palette`: the pattern palette `name` names, a theme pattern role (`roles` is the theme's `palettes:` map) or a
/// pattern palette file.
pub fn pattern_palette(
    name: &str,
    roles: &IndexMap<String, String>,
) -> Result<PatternPalette, Raised> {
    let resolved = roles.get(name).map_or(name, String::as_str);
    let sp = shipped(resolved)?;
    sp.pattern.clone().ok_or_else(|| {
        let kind = if sp.line.is_some() { "line" } else { "color" };
        raised("UnknownPaletteError", format!("'{resolved}' is a {kind} palette, not a pattern palette; `style.pattern.palette` takes one of: {}.", one_of("pattern")))
    })
}

/// `line_palette_styles`: the stroke styles of the line palette the theme binds to `line_category`, none when it binds no line palette.
pub fn line_palette_styles(roles: &IndexMap<String, String>) -> Result<Vec<LineStyle>, Raised> {
    let Some(bound) = roles.get("line_category") else {
        return Ok(Vec::new());
    };
    shipped(bound)?.line.as_ref().map(|line| line.styles.clone()).ok_or_else(|| {
        raised("UnknownPaletteError", format!("palettes.line_category names '{bound}', which is not a line palette; it takes one of: {}.", one_of("line")))
    })
}

/// Whether `name` is a shipped palette.
pub fn is_palette(name: &str) -> bool {
    find(name).is_some()
}

/// The one word a font color takes besides a color where Python types it `Color(keywords=(AUTO,))`
/// on a shared model (`SupportTableFontStyle`).
pub fn is_auto_keyword(word: &str) -> bool {
    word == "auto"
}

/// The word a bar label's `font.color` takes besides a color.
pub fn is_series_keyword(word: &str) -> bool {
    word == "series"
}

/// The words `style.pattern.ground` takes besides a color: `background`, `tint`, and the name of
/// a categorical palette (`PATTERN_GROUND_KEYWORDS`).
pub fn is_pattern_ground_keyword(word: &str) -> bool {
    matches!(word, "background" | "tint") || find(word).is_some_and(|s| s.family == "categorical")
}

const STOP_LIST: [&str; 4] = ["categorical", "sequential", "diverging", "scaffold"];

fn alias_chain(
    key: &str,
    aliases: &IndexMap<String, Alias>,
    colors: Option<&[String]>,
) -> Result<String, PaletteError> {
    let mut visited: Vec<&str> = Vec::new();
    let mut current = key;
    loop {
        if visited.contains(&current) {
            return err(format!(
                "alias cycle detected: {} → {current}",
                visited.join(" → ")
            ));
        }
        visited.push(current);
        let Some(value) = aliases.get(current) else {
            return err(format!(
                "alias '{key}' → '{current}' not found in palette aliases. Known aliases: {}",
                known_aliases(aliases)
            ));
        };
        match value {
            Alias::Stop(i) => {
                let Some(colors) = colors else {
                    return err(format!("alias '{current}' resolves to slot index {i} but palette has no 'colors:' array"));
                };
                return match usize::try_from(*i)
                    .ok()
                    .filter(|i| (1..=colors.len()).contains(i))
                {
                    Some(i) => Ok(colors.get(i - 1).cloned().unwrap_or_default()),
                    None => err(format!("alias '{current}' slot index {i} out of range (palette has {} stops; 1-indexed)", colors.len())),
                };
            }
            Alias::Text(t) if t.starts_with('#') => return Ok(t.clone()),
            Alias::Text(t) => current = t,
        }
    }
}

/// `sorted(keys)` as Python prints the list.
fn sorted_keys<'a>(keys: impl Iterator<Item = &'a String>) -> String {
    let mut keys: Vec<&String> = keys.collect();
    keys.sort_unstable();
    let items: Vec<String> = keys
        .into_iter()
        .map(|k| pyrepr::py_str_repr(k))
        .collect();
    format!("[{}]", items.join(", "))
}

fn known_aliases(aliases: &IndexMap<String, Alias>) -> String {
    sorted_keys(aliases.keys())
}

fn positional(name: &str, idx: i64, sp: &Spine) -> Result<String, PaletteError> {
    if sp.aliases.contains_key(&idx.to_string()) {
        return alias_chain(&idx.to_string(), &sp.aliases, sp.colors.as_deref());
    }
    let stops = sp.colors.as_deref().unwrap_or(&[]);
    match usize::try_from(idx)
        .ok()
        .filter(|i| (1..=stops.len()).contains(i))
    {
        Some(i) => Ok(stops.get(i - 1).cloned().unwrap_or_default()),
        None => {
            let mut valid: Vec<usize> = sp
                .aliases
                .keys()
                .filter_map(|k| {
                    k.bytes()
                        .all(|b| b.is_ascii_digit())
                        .then(|| k.parse().ok())?
                })
                .chain(1..=stops.len())
                .collect();
            valid.sort_unstable();
            valid.dedup();
            err(format!(
                "palette '{name}' has no stop {idx}; valid stops: {}",
                stop_runs(&valid).join(", ")
            ))
        }
    }
}

/// Sorted stops as Python words them: a run of three or more consecutive stops is `a-b`.
fn stop_runs(valid: &[usize]) -> Vec<String> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for &n in valid {
        match groups.last_mut() {
            Some(run) if run.last().is_some_and(|last| last + 1 == n) => run.push(n),
            _ => groups.push(vec![n]),
        }
    }
    groups
        .iter()
        .flat_map(|run| match (run.first(), run.last()) {
            (Some(a), Some(b)) if run.len() >= 3 => vec![format!("{a}-{b}")],
            _ => run.iter().map(usize::to_string).collect(),
        })
        .collect()
}

/// `(base, variant)` when `name` ends in `.dark`, `.light`, `.pale` or `.deep`.
fn split_variant(name: &str) -> (&str, Option<&'static str>) {
    if let Some((base, tail)) = name.rsplit_once('.') {
        if let Some(w) = color::VARIANT_WORDS.iter().find(|w| **w == tail) {
            if !base.is_empty() {
                return (base, Some(w));
            }
        }
    }
    (name, None)
}

/// The theme role a palette's stops name instead of colors (`ink-12`), and the refusal to read such a palette without a theme.
fn role_stop(sp: &Spine) -> Option<&str> {
    sp.colors.as_ref()?.iter().map(String::as_str).find(|stop| !stop.starts_with('#'))
}

fn role_stops_message(name: &str, role: &str) -> String {
    format!("palette '{name}' stops are the `{role}` role, which only a theme can resolve: bind it to a role and write `<role>[N]`.")
}

fn color_without_variant(token: &str) -> Result<String, PaletteError> {
    let Some((palette, slot)) = token.split_once('.') else {
        return err(format!(
            "color token must be dotted 'palette.slot', got {token:?}"
        ));
    };
    let sp = find(palette).ok_or_else(|| PaletteError(unknown_palette_message(palette, token)))?;
    if let Some(role) = role_stop(sp) {
        return err(role_stops_message(palette, role));
    }
    if matches!(sp.family, "tone" | "scaffold") {
        if sp.aliases.contains_key(slot) {
            return alias_chain(slot, &sp.aliases, sp.colors.as_deref());
        }
        if sp.family == "tone" || !is_int(slot) {
            return err(format!(
                "palette '{palette}' has no alias '{slot}'. Known aliases: {}",
                known_aliases(&sp.aliases)
            ));
        }
    }
    if STOP_LIST.contains(&sp.family) {
        if !(slot.is_ascii() && !slot.is_empty() && slot.bytes().all(|b| b.is_ascii_digit())) {
            return err(format!(
                "{} palette '{palette}' indexed by integer; got '{slot}'",
                sp.family
            ));
        }
        return match slot.parse::<i64>() {
            Ok(i) => positional(palette, i, sp),
            Err(_) => err(format!("palette '{palette}' has no stop {slot}")),
        };
    }
    err(format!(
        "palette '{palette}' (family={}) does not support color() access",
        sp.family
    ))
}

fn is_int(s: &str) -> bool {
    let t = s.strip_prefix('-').unwrap_or(s);
    !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit())
}

/// A `palette.slot` token (`dbt-grays.8`, `vivid-10.3.dark`) as an sRGB hex.
pub fn color(token: &str) -> Result<String, PaletteError> {
    match color_without_variant(token) {
        Ok(c) => Ok(c),
        Err(original) => {
            let (base, Some(kind)) = split_variant(token) else {
                return Err(original);
            };
            let resolved = color_without_variant(base).map_err(|_| original.clone())?;
            let palette = base.split_once('.').map_or(base, |(p, _)| p);
            if find(palette).map(|s| s.family) != Some("categorical") {
                return err(format!(
                    "unknown color token {token:?}. Variants apply to categorical palettes."
                ));
            }
            apply_variant(&resolved, kind)
        }
    }
}

fn apply_variant(c: &str, kind: &str) -> Result<String, PaletteError> {
    color::variant(c, kind).map_err(PaletteError)
}

/// A theme's palette bindings and role aliases, the single-series ink list, and the board's
/// categorical palette: the context a role-indirected token resolves in.
pub struct ThemeColors<'a> {
    pub palettes: &'a IndexMap<String, String>,
    pub roles: &'a IndexMap<String, String>,
    pub single_series: Option<&'a [String]>,
    /// The board's own categorical palette, what `category[N]` indexes. `None` when the board
    /// authors none: the `category` role's bound palette is then the board's palette.
    pub category: Option<&'a [String]>,
}

/// Whether every stop of `sp` is the theme's ink (`ink-12`).
fn one_ink(sp: &Spine) -> bool {
    sp.colors.as_deref().is_some_and(|stops| !stops.is_empty() && stops.iter().all(|stop| stop == "ink"))
}

/// Whether `token` asks a one-ink palette for a hue it has no alias for, so that it draws as the ink.
pub fn follows_ink(token: &str, t: &ThemeColors) -> bool {
    token.split_once('.').is_some_and(|(role, alias)| bound(role, token, t).is_ok_and(|(_, _, sp)| one_ink(sp) && !sp.aliases.contains_key(alias)))
}

fn bound(
    role: &str,
    token: &str,
    t: &ThemeColors,
) -> Result<(String, Option<&'static str>, &'static Spine), PaletteError> {
    let Some(b) = t.palettes.get(role) else {
        let mut roles: Vec<&str> = t.palettes.keys().map(String::as_str).collect();
        roles.sort_unstable();
        let retired = diagnostic::hints::respell_retired_variant(token)
            .map(|now| format!(" '{token}' was retired; use '{now}' instead."))
            .unwrap_or_default();
        return err(format!(
            "color token {}: theme has no palette assigned to role '{role}'.{retired} Roles with a palette: {}. Write a token as `<role>.<alias>` or `<role>[N]` with one of those roles.",
            pyrepr::py_repr(&token.into()),
            roles.join(", ")
        ));
    };
    let (name, v) = split_variant(b);
    let sp = find(name).ok_or_else(|| {
        PaletteError(format!(
            "palette '{name}' (role '{role}') not found in catalog"
        ))
    })?;
    Ok((name.to_string(), v, sp))
}

fn with_bound(c: String, v: Option<&str>) -> Result<String, PaletteError> {
    match v {
        None => Ok(c),
        Some(k) => apply_variant(&c, k),
    }
}

fn dispatch(
    token: &str,
    t: &ThemeColors,
    visited: &mut Vec<String>,
) -> Result<(String, &'static str), PaletteError> {
    // role[N]
    if let Some((role, rest)) = token.split_once('[') {
        if let Some(n) = rest
            .strip_suffix(']')
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        {
            if role.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && role
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            {
                let n: i64 = n
                    .parse()
                    .map_err(|_| PaletteError(format!("bad stop in {token:?}")))?;
                if role == "single_series" {
                    let Some(list) = t.single_series else {
                        return err(format!(
                            "no single-series palette context available for {token:?}"
                        ));
                    };
                    return match usize::try_from(n)
                        .ok()
                        .filter(|i| (1..=list.len()).contains(i))
                    {
                        Some(i) => Ok((list.get(i - 1).cloned().unwrap_or_default(), "literal")),
                        None => err(format!(
                            "single-series palette has {} slot(s); requested slot {n} (1-indexed)",
                            list.len()
                        )),
                    };
                }
                if let ("category", Some(list)) = (role, t.category) {
                    return match usize::try_from(n)
                        .ok()
                        .filter(|i| (1..=list.len()).contains(i))
                    {
                        Some(i) => Ok((list.get(i - 1).cloned().unwrap_or_default(), "categorical")),
                        None => err(format!(
                            "color token '{token}': the board's categorical palette has no stop {n}; valid stops 1-{}",
                            list.len()
                        )),
                    };
                }
                let (name, v, sp) = bound(role, token, t)?;
                if sp.colors.is_none() {
                    return err(format!("palette '{name}' (role '{role}') has no 'colors:' array; bracket form requires a colors array"));
                }
                let stop = positional(&name, n, sp)?;
                // A role stop is the theme's own color: a board that sets the role gets its value.
                let stop = if t.roles.contains_key(&stop) {
                    resolve(&stop, t, visited)?.0
                } else {
                    stop
                };
                return Ok((with_bound(stop, v)?, sp.family));
            }
        }
    }
    if let Some((role, alias)) = token.split_once('.') {
        let (name, v, sp) = bound(role, token, t)?;
        // A one-ink palette has no hues: a hue asked of it, variant and all, is the ink, as its every stop is.
        if !sp.aliases.contains_key(alias) && one_ink(sp) {
            return Ok((resolve("ink", t, visited)?.0, sp.family));
        }
        if !sp.aliases.contains_key(alias) {
            let variants = if alias.contains('.') {
                format!(
                    " If you meant a variant, the four are: {}.",
                    color::VARIANT_WORDS.join(", ")
                )
            } else {
                String::new()
            };
            return err(format!(
                "palette '{name}' (role '{role}') has no alias '{alias}'. Known aliases: {}.{variants}",
                known_aliases(&sp.aliases)
            ));
        }
        let c = alias_chain(alias, &sp.aliases, sp.colors.as_deref())?;
        return Ok((with_bound(c, v)?, sp.family));
    }
    let Some(target) = t.roles.get(token) else {
        return err(format!("unknown color token '{token}': not a dotted palette address, bracket form, or theme role. Defined theme roles: {}", sorted_keys(t.roles.keys())));
    };
    // A board's own ink is a hex role, used as set.
    if token == "ink" && target.starts_with('#') {
        return Ok((target.clone(), "literal"));
    }
    if visited.iter().any(|v| v == token) {
        return err(format!("theme.roles cycle detected involving '{token}'"));
    }
    visited.push(token.to_string());
    let out = resolve(target, t, visited);
    visited.pop();
    out
}

fn resolve(
    token: &str,
    t: &ThemeColors,
    visited: &mut Vec<String>,
) -> Result<(String, &'static str), PaletteError> {
    match dispatch(token, t, visited) {
        Ok(r) => Ok(r),
        Err(original) => {
            let (base, Some(kind)) = split_variant(token) else {
                return Err(original);
            };
            let (resolved, family) = dispatch(base, t, visited).map_err(|_| original.clone())?;
            if !matches!(family, "categorical" | "literal") {
                return err(format!(
                    "unknown color token {token:?}. Variants apply to categorical palettes."
                ));
            }
            Ok((apply_variant(&resolved, kind)?, family))
        }
    }
}

/// The 0-based slot a bare `category[N]` names; `None` for anything else, `category[0]` and variants included.
pub fn category_stop(token: &str) -> Option<usize> {
    let digits = token.strip_prefix("category[")?.strip_suffix(']')?;
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<usize>().ok()?.checked_sub(1)
}

/// A role-indirected token (`chrome[11]`, `chrome.white`, `category[2].dark`, `ink`,
/// `single_series[1]`) as an sRGB hex, against a theme's palette bindings and roles.
pub fn color_from_theme(token: &str, theme: &ThemeColors) -> Result<String, PaletteError> {
    resolve(token, theme, &mut Vec::new()).map(|(c, _)| c)
}

/// What a token resolves to wherever the theme's palette context applies: a direct
/// `palette.slot` address first, then the role-indirected forms.
pub fn resolve_token(token: &str, theme: &ThemeColors) -> Result<String, PaletteError> {
    // A token whose head names no shipped palette (no dot at all, or `role.slot`) is no `palette.slot` address: the direct
    // read can only fail, and its message, a did-you-mean over every palette, is never used.
    if !token
        .split_once('.')
        .is_some_and(|(head, _)| is_palette(head))
    {
        return color_from_theme(token, theme);
    }
    match color(token) {
        Ok(c) => Ok(c),
        Err(direct) => {
            // A shipped palette that is not also a theme role can only mean itself.
            let head = token.split_once('.').map(|(h, _)| h);
            if let Some(head) = head {
                if !theme.palettes.contains_key(head) && is_palette(head) {
                    return Err(direct);
                }
            }
            color_from_theme(token, theme)
        }
    }
}

/// `(base, variants)` with every trailing variant segment split off, in application order.
fn split_variants(mut name: &str) -> (&str, Vec<&'static str>) {
    let mut found = Vec::new();
    while let (base, Some(v)) = split_variant(name) {
        found.push(v);
        name = base;
    }
    found.reverse();
    (name, found)
}

/// `name[:N][_r]` as `(name, steps, reverse)`.
fn parse_reference(r: &str) -> Result<(String, Option<usize>, bool), PaletteError> {
    if r.is_empty() {
        return err("palette reference must be a non-empty string");
    }
    let (body, reverse) = match r.strip_suffix("_r") {
        Some(b) => (b, true),
        None => (r, false),
    };
    let (name, steps) = match body.rsplit_once(':') {
        Some((n, steps)) => {
            if !is_int(steps) {
                return err(format!(
                    "palette reference steps must be a positive integer, got {}",
                    pyrepr::py_str_repr(r)
                ));
            }
            match steps.parse::<usize>() {
                Ok(k) if k > 0 => (n, Some(k)),
                _ => return err(format!("steps must be positive, got {steps}")),
            }
        }
        None => (body, None),
    };
    if name.is_empty() {
        return err(format!(
            "palette reference is missing name: {}",
            pyrepr::py_str_repr(r)
        ));
    }
    Ok((name.to_string(), steps, reverse))
}

/// `_downsample`: `n` evenly spaced stops, the midpoint of a diverging ramp skipped on an even `n`.
fn downsample(stops: &[String], n: usize, skip_midpoint_on_even: bool) -> Vec<String> {
    let len = stops.len();
    let at = |i: usize| stops.get(i).cloned().unwrap_or_default();
    if n >= len {
        return stops.to_vec();
    }
    if n == 1 {
        return vec![at(len / 2)];
    }
    // Python's `round` is half-to-even; the quotients here are exact or never halves except at
    // ties, which the `Equal` arm rounds to even.
    let round = |num: usize, den: usize| -> usize {
        let (q, r) = (num / den, num % den);
        match (2 * r).cmp(&den) {
            std::cmp::Ordering::Less => q,
            std::cmp::Ordering::Greater => q + 1,
            std::cmp::Ordering::Equal => q + (q % 2),
        }
    };
    if skip_midpoint_on_even && n.is_multiple_of(2) && len % 2 == 1 {
        let mid = len / 2;
        let half = n / 2;
        if half == 1 {
            return vec![at(0), at(len - 1)];
        }
        let left = (0..half).map(|i| round(i * (mid - 1), half - 1));
        let right = (0..half).map(|i| mid + 1 + round(i * (len - 1 - mid - 1), half - 1));
        return left.chain(right).map(at).collect();
    }
    (0..n).map(|i| at(round(i * (len - 1), n - 1))).collect()
}

/// What a palette reference names: its variants, shipped name, `:N` count and `_r` reversal, and the palette.
struct Reference {
    variants: Vec<&'static str>,
    name: String,
    steps: Option<usize>,
    reverse: bool,
    spine: &'static Spine,
}

/// The exception `palette()` raises: its class and text.
#[derive(Debug, Clone, PartialEq)]
pub struct Raised {
    pub class: &'static str,
    pub message: String,
}

impl fmt::Display for Raised {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.class, self.message)
    }
}

fn raised(class: &'static str, message: String) -> Raised {
    Raised { class, message }
}

/// Why a palette reference names no palette, as the resolver's own checks tell them apart: a malformed `:N`, a perceptual
/// anti-pattern, or a name nothing answers to.
enum Unresolved {
    Malformed(PaletteError),
    AntiPattern(String),
    Unknown(String),
}

const ANTI_PATTERN_DOCS: &str = "https://docs.dbtcharts.com/guides/palette-resolver/#anti-patterns";

impl Unresolved {
    fn raised(self, authored: &str) -> Raised {
        match self {
            Self::Malformed(e) => raised("ValueError", e.0),
            Self::AntiPattern(name) => raised("UnknownPaletteError", format!("palette '{name}' is a known perceptual anti-pattern and is not shipped. See {ANTI_PATTERN_DOCS}")),
            Self::Unknown(name) => raised("UnknownPaletteError", unknown_palette_message(&name, authored)),
        }
    }
}

fn resolve_reference(authored: &str) -> Result<Reference, Unresolved> {
    let (name, variants) = split_variants(authored);
    let (name, steps, reverse) = if name.contains(':') || name.ends_with("_r") {
        parse_reference(name).map_err(Unresolved::Malformed)?
    } else {
        (name.to_string(), None, false)
    };
    if HARD_FAIL_PALETTE_NAMES.contains(&name.as_str()) {
        return Err(Unresolved::AntiPattern(name));
    }
    let Some(spine) = find(&name) else {
        return Err(Unresolved::Unknown(name));
    };
    Ok(Reference {
        variants,
        name,
        steps,
        reverse,
        spine,
    })
}

fn reference(authored: &str) -> Result<Reference, PaletteError> {
    resolve_reference(authored)
        .map_err(|unresolved| PaletteError(unresolved.raised(authored).message))
}

/// The retirement hint for a retired spelling of `authored`, else the shipped palette `name`
/// is closest to.
pub fn unknown_palette_message(name: &str, authored: &str) -> String {
    if let Some(now) = diagnostic::hints::respell_retired_variant(authored) {
        return format!("unknown palette '{name}'. '{authored}' was retired; use '{now}' instead.");
    }
    let names: Vec<&str> = match catalog() {
        Ok(c) => c.keys().map(String::as_str).collect(),
        Err(_) => Vec::new(),
    };
    match diagnostic::hints::close_match_at(name, &names, 0.6) {
        Some(near) => format!("unknown palette '{name}'. Did you mean '{near}'?"),
        None => format!("unknown palette '{name}'"),
    }
}

/// `warned_palette_name` with `recommended_palette_for`: the base of `authored` and the house palette recommended in its place,
/// when the base is a discouraged ramp (a trailing variant, `:N` and `_r` are stripped first, in `palette()`'s order).
pub fn warned_palette(authored: &str) -> Option<(String, &'static str)> {
    let (name, _) = split_variants(authored);
    let base = if name.contains(':') || name.ends_with("_r") {
        parse_reference(name).ok()?.0
    } else {
        name.to_string()
    };
    WARNED_RECOMMENDATIONS
        .iter()
        .find(|(warned, _)| *warned == base)
        .map(|(_, recommended)| (base, *recommended))
}

/// `palette_family`: the family of a palette reference, resolved the way `palette_list` resolves it.
pub fn palette_family(authored: &str) -> Result<&'static str, PaletteError> {
    Ok(reference(authored)?.spine.family)
}

/// A palette name as its list of sRGB stops, `palette()` for the default surface: `:N` takes the
/// first N stops of a categorical or scaffold palette and evenly spaces N over a continuous ramp
/// (11 when unstated), `_r` reverses, and a trailing variant moves every stop of a categorical one.
pub fn palette_list(authored: &str) -> Result<Vec<String>, PaletteError> {
    palette_stops(authored).map_err(|raised| PaletteError(raised.message))
}

/// What `palette()` raises for a palette that is no list of color stops, or `None`.
fn not_stops(name: &str, family: &str) -> Option<Raised> {
    match family {
        "tone" => Some(raised("ToneAsPaletteError", format!("'{name}' is a tone palette. Write a slot such as {name}.solid as a color, not as a palette name."))),
        "pattern" => Some(raised("PatternAsPaletteError", format!("'{name}' is a pattern palette: it names fill patterns, not color stops. Set it as `style.pattern.palette`."))),
        "line" => Some(raised("LineAsPaletteError", format!("'{name}' is a line palette: it names stroke styles, not color stops. Set it as the `palettes.line_category` role."))),
        _ => None,
    }
}

/// How many stops `authored` has when they are theme roles rather than colors (`ink-12`): such a palette is read only as
/// `<role>[N]`, where the theme resolves each stop, and is refused as a list.
pub fn role_stop_count(authored: &str) -> Result<Option<usize>, PaletteError> {
    let sp = reference(authored)?.spine;
    Ok(role_stop(sp).and(sp.colors.as_ref()).map(Vec::len))
}

/// The stops of the palette `name` bound to `role`, a role-stop palette's resolved against the theme.
pub fn role_palette_list(role: &str, name: &str, theme: &ThemeColors) -> Result<Vec<String>, PaletteError> {
    match role_stop_count(name)? {
        Some(count) => (1..=count).map(|n| color_from_theme(&format!("{role}[{n}]"), theme)).collect(),
        None => palette_list(name),
    }
}

/// [`palette_list`] with the exception `palette()` raises, its class and text.
pub fn palette_stops(authored: &str) -> Result<Vec<String>, Raised> {
    let Reference {
        variants,
        name,
        steps,
        reverse,
        spine: sp,
    } = resolve_reference(authored).map_err(|unresolved| unresolved.raised(authored))?;
    if let Some(raised) = not_stops(&name, sp.family) {
        return Err(raised);
    }
    let colors = || {
        sp.colors.clone().ok_or_else(|| {
            raised(
                "UnknownPaletteError",
                format!("palette '{name}' has no 'colors:' array"),
            )
        })
    };
    let mut stops = match sp.family {
        "categorical" | "scaffold" => {
            let mut stops = colors()?;
            if let Some(role) = role_stop(sp) {
                return Err(raised("UnknownPaletteError", role_stops_message(&name, role)));
            }
            if let Some(n) = steps {
                if n > stops.len() {
                    return Err(raised("CategoricalOverrequestError", format!("palette '{name}' has {} stops; cannot return {n}. Pick a different palette or reduce steps.", stops.len())));
                }
                stops.truncate(n);
            }
            if reverse {
                stops.reverse();
            }
            stops
        }
        family => {
            let mut stops = downsample(&colors()?, steps.unwrap_or(11), family == "diverging");
            if reverse {
                stops.reverse();
            }
            stops
        }
    };
    if !variants.is_empty() {
        if sp.family != "categorical" {
            return Err(variants_on_continuous(&name, &variants));
        }
        for v in variants {
            stops = stops
                .iter()
                .map(|s| apply_variant(s, v).map_err(|e| raised("ValueError", e.0)))
                .collect::<Result<_, _>>()?;
        }
    }
    Ok(stops)
}

fn variants_on_continuous(name: &str, variants: &[&str]) -> Raised {
    raised(
        "UnknownPaletteError",
        format!(
            "unknown palette '{name}.{}'. Variants apply to categorical palettes.",
            variants.join(".")
        ),
    )
}

/// `resolve_named_palette(name, surface="table", text_color=..., canvas_tone=...)`: a sequential or diverging palette carved to the
/// stops whose fill holds `text_color` at WCAG AA (see [`carve_sequential`] and
/// [`carve_diverging`]), on a dark canvas the palette's `-dark` twin when it has one. `Err` is the
/// exception `palette()` raises, as `Class: message`.
pub fn table_palette_list(
    authored: &str,
    text_color: &str,
    dark_canvas: bool,
) -> Result<Vec<String>, Raised> {
    let Reference {
        variants,
        name,
        steps,
        reverse,
        spine: sp,
    } = resolve_reference(authored).map_err(|unresolved| unresolved.raised(authored))?;
    if let Some(raised) = not_stops(&name, sp.family) {
        return Err(raised);
    }
    if matches!(sp.family, "categorical" | "scaffold") {
        return Err(raised(
            "SurfaceUnsupportedError",
            format!(
                "palette '{name}' (family={}) does not support surface variants",
                sp.family
            ),
        ));
    }
    let twin = format!("{name}-dark");
    let (name, sp) = if dark_canvas && !name.ends_with("-dark") {
        match find(&twin) {
            Some(twin_spine) if matches!(twin_spine.family, "sequential" | "diverging") => {
                (twin, twin_spine)
            }
            _ => {
                let recommended = WARNED_RECOMMENDATIONS
                    .iter()
                    .find(|(warned, _)| *warned == name)
                    .map(|(_, to)| *to)
                    .ok_or_else(|| raised("KeyError", pyrepr::py_str_repr(&name)))?;
                return Err(raised("SurfaceUnsupportedError", format!("palette '{name}' has no dark-canvas version, so it cannot keep table text readable on a dark theme. Use {recommended}, which has one.")));
            }
        }
    } else {
        (name, sp)
    };
    let source = sp.colors.clone().ok_or_else(|| {
        raised(
            "UnknownPaletteError",
            format!(
                "palette '{name}' (family={}) is missing 'colors:' array",
                sp.family
            ),
        )
    })?;
    let oklch = source
        .iter()
        .map(|hex| color::hex_to_oklch(hex).map_err(|e| raised("ValueError", e)))
        .collect::<Result<Vec<_>, _>>()?;
    let steps = steps.unwrap_or(11);
    let mut stops = if sp.family == "sequential" {
        carve_sequential(&oklch, steps, text_color)
    } else {
        carve_diverging(&oklch, steps, text_color)
    }?;
    if reverse {
        stops.reverse();
    }
    if !variants.is_empty() {
        return Err(variants_on_continuous(&name, &variants));
    }
    Ok(stops)
}

/// The tints of `ink` on `canvas` a table column scale shades in place of a named palette: `steps` tints of the canvas toward
/// the ink ([`color::ink_tint`], the step every one-ink ramp takes: the ink's hue at the lightness of the linear-light mix), evenly spaced in lightness from one step in
/// from the canvas (a cell in the canvas color reads as one with no value) to the ink itself. A number on a tint takes the text
/// or canvas color, whichever reads more.
pub fn table_tint_list(canvas: &str, ink: &str, steps: usize) -> Result<Vec<String>, Raised> {
    let failed = |e: String| raised("ValueError", e);
    let (y0, y1) = (color::relative_luminance(canvas).map_err(failed)?, color::relative_luminance(ink).map_err(failed)?);
    if y0 == y1 {
        return Err(raised("ValueError", format!("the ink '{ink}' is as light as the canvas '{canvas}': its tints have no range")));
    }
    let (l0, l1) = (color::lightness_of_luminance(y0), color::lightness_of_luminance(y1));
    (1..=steps)
        .map(|step| {
            let y = color::luminance_of_lightness(l0 + (l1 - l0) * step as f64 / steps as f64);
            color::ink_tint(canvas, ink, ((y - y0) / (y1 - y0)).clamp(0.0, 1.0)).map_err(failed)
        })
        .collect()
}

/// WCAG AA, the contrast `_WCAG_TABLE_MIN` asks of a cell's text on its fill.
const WCAG_TABLE_MIN: f64 = 4.5;

/// The OKLCH spine at `t`, hue by the shortest arc.
fn oklch_at(spine: &[(f64, f64, f64)], t: f64) -> Result<String, Raised> {
    let n = spine.len();
    let segment = t * n.saturating_sub(1) as f64;
    let at = n.saturating_sub(2).min(segment as usize);
    let seg_t = segment - at as f64;
    let (Some(&(l0, c0, h0)), Some(&(l1, c1, h1))) = (spine.get(at), spine.get(at + 1)) else {
        return Err(raised(
            "ValueError",
            "a table palette's OKLCH spine needs two or more stops".to_string(),
        ));
    };
    let hue = ((h1 - h0 + 540.0) % 360.0) - 180.0;
    color::oklch_to_hex(
        l0 + seg_t * (l1 - l0),
        c0 + seg_t * (c1 - c0),
        (h0 + seg_t * hue).rem_euclid(360.0),
    )
    .map_err(|e| raised("ValueError", e))
}

fn contrast_at(spine: &[(f64, f64, f64)], t: f64, text: &str) -> Result<f64, Raised> {
    color::wcag_contrast(text, &oklch_at(spine, t)?).map_err(|e| raised("ValueError", e))
}

/// The last `t` that holds the text, searched from a passing `t_pass` toward a failing `t_fail`.
fn boundary(
    spine: &[(f64, f64, f64)],
    (mut t_pass, mut t_fail): (f64, f64),
    text: &str,
) -> Result<f64, Raised> {
    for _ in 0..50 {
        let mid = (t_pass + t_fail) / 2.0;
        if contrast_at(spine, mid, text)? >= WCAG_TABLE_MIN {
            t_pass = mid;
        } else {
            t_fail = mid;
        }
    }
    Ok(t_pass)
}

/// The sub-range of the spine that holds `text`, anchored on its better end, `steps` stops.
fn carve_sequential(
    spine: &[(f64, f64, f64)],
    steps: usize,
    text: &str,
) -> Result<Vec<String>, Raised> {
    let (c0, c1) = (
        contrast_at(spine, 0.0, text)?,
        contrast_at(spine, 1.0, text)?,
    );
    if c0.max(c1) < WCAG_TABLE_MIN {
        return Err(raised("ValueError", format!("No stop of sequential palette meets WCAG {WCAG_TABLE_MIN}:1 against table text '{text}'.")));
    }
    let (t_lo, t_hi) = if c0 >= c1 {
        (
            0.0,
            if c1 >= WCAG_TABLE_MIN {
                1.0
            } else {
                boundary(spine, (0.0, 1.0), text)?
            },
        )
    } else {
        (
            if c0 >= WCAG_TABLE_MIN {
                0.0
            } else {
                boundary(spine, (1.0, 0.0), text)?
            },
            1.0,
        )
    };
    if steps == 1 {
        return Ok(vec![oklch_at(spine, (t_lo + t_hi) / 2.0)?]);
    }
    (0..steps)
        .map(|i| {
            oklch_at(
                spine,
                t_lo + (i as f64 * (t_hi - t_lo)) / (steps - 1) as f64,
            )
        })
        .collect()
}

/// Each arm of the spine truncated toward its pole until the fill no longer holds `text`, anchored
/// on the midpoint, which must hold it; an even `steps` flanks the midpoint and leaves it out.
fn carve_diverging(
    spine: &[(f64, f64, f64)],
    steps: usize,
    text: &str,
) -> Result<Vec<String>, Raised> {
    if contrast_at(spine, 0.5, text)? < WCAG_TABLE_MIN {
        return Err(raised("ValueError", format!("Midpoint of diverging palette fails WCAG {WCAG_TABLE_MIN}:1 against table text '{text}'.")));
    }
    let t_left = if contrast_at(spine, 0.0, text)? >= WCAG_TABLE_MIN {
        0.0
    } else {
        boundary(spine, (0.5, 0.0), text)?
    };
    let t_right = if contrast_at(spine, 1.0, text)? >= WCAG_TABLE_MIN {
        1.0
    } else {
        boundary(spine, (0.5, 1.0), text)?
    };
    if steps == 1 {
        return Ok(vec![oklch_at(spine, 0.5)?]);
    }
    let ts: Vec<f64> = if steps.is_multiple_of(2) {
        let half = steps / 2;
        let left = (0..half).map(|i| t_left + (i as f64 * (0.5 - t_left)) / half as f64);
        let right = (0..half).map(|i| 0.5 + ((i + 1) as f64 * (t_right - 0.5)) / half as f64);
        left.chain(right).collect()
    } else {
        (0..steps)
            .map(|i| t_left + (i as f64 * (t_right - t_left)) / (steps - 1) as f64)
            .collect()
    };
    ts.into_iter().map(|t| oklch_at(spine, t)).collect()
}

/// `resolve_palette_ref`: a leading theme role in a palette reference replaced by the palette the
/// theme binds, the reference's `:N`/`_r` shorthand and variant kept (the binding's variant first).
pub fn resolve_palette_ref(
    r: &str,
    palettes: &IndexMap<String, String>,
) -> Result<String, PaletteError> {
    let (base, requested) = split_variant(r);
    let (name, _, _) = parse_reference(base)?;
    let Some(target) = palettes.get(&name) else {
        return Ok(r.to_string());
    };
    let (target_name, bound) = split_variant(target);
    let mut substituted = format!(
        "{target_name}{}",
        base.get(name.len()..).unwrap_or_default()
    );
    for v in [bound, requested].into_iter().flatten() {
        substituted = format!("{substituted}.{v}");
    }
    Ok(substituted)
}

/// Carry the categorical palette and `gray_series` a board authors into the theme-derived `context` its tokens
/// resolve against, so a bare `category[N]` indexes the board's palette and a pinned chrome token follows the board's gray mode.
pub fn adopt_board_palette(
    context: &mut crate::style::style::StylePatch,
    own: &crate::style::style::StylePatch,
) {
    let model_core::Tri::Value(authored) = &own.charts.color.categorical else {
        return;
    };
    if let model_core::Tri::Value(theirs) = &mut context.charts.color.categorical {
        if let Some(palette) = &authored.palette {
            theirs.palette = Some(palette.clone());
        }
        if authored.gray_series.is_some() {
            theirs.gray_series = authored.gray_series;
        }
    }
}

/// `_canvases`: the canvas a chart or board sits on. Its own fill when it paints one, else the card fill `card` (`charts.background`,
/// when some layer of the lineage authored it), over each body's background from the innermost out (`chain`, the root's
/// first), the root's over the theme's. A layer that is the canvas token itself contributes nothing, as an unparsed one does.
pub fn canvas_over(
    own: Option<&str>,
    card: Option<&str>,
    chain: &[&str],
    theme_background: &str,
) -> Result<String, String> {
    let layers: Vec<&str> = own
        .or(card)
        .into_iter()
        .chain(chain.iter().rev().copied())
        .chain([theme_background])
        .collect();
    color::ink_canvas(&layers)
}

/// `composited`, the board canvas, spelled as the card fill or the page fill that is it (`ink_canvas` lowercases, and a
/// re-spelled opaque `#FFFFFF` would churn what reads the token's text).
pub fn spelled_ground(composited: String, card_fill: &str, page_fill: &str) -> String {
    let spelled = [card_fill, page_fill]
        .into_iter()
        .find(|candidate| candidate.to_lowercase() == composited);
    spelled.map_or(composited, str::to_string)
}

/// What the generated color pass calls: the palette bindings and roles of the patch being
/// resolved, and one token at a time.
pub mod hook {
    use super::{palette_list, resolve_palette_ref, resolve_token, ThemeColors};
    use crate::style::style::StylePatch;
    use indexmap::IndexMap;

    pub struct Ctx {
        palettes: IndexMap<String, String>,
        roles: IndexMap<String, String>,
        /// The theme's single-series ink list, what `single_series[N]` indexes.
        single_series: std::sync::OnceLock<Option<Vec<String>>>,
        /// The leaf `single_series` is built from, on the first token that reads it.
        single_series_leaf: Option<crate::primitives::PaletteChoice>,
        /// Whether a theme role's value names `single_series`: such a role reads the list through its alias.
        roles_read_single_series: bool,
        /// The board's categorical palette, what `category[N]` indexes; the error when the list
        /// the board authors does not resolve, which every token then reports.
        category: Result<Option<Vec<String>>, String>,
        /// Whether a series colored by a chrome token paints in the ink (`gray_series: light_ink`).
        gray_ink: bool,
        /// The card canvas, when it is known: the pass then replaces the canvas token with it and
        /// nothing else.
        canvas: Option<String>,
    }

    impl Ctx {
        /// The single-series ink list, built on first use: building it resolves every color it lists.
        fn single_series(&self) -> Option<&[String]> {
            self.single_series
                .get_or_init(|| {
                    single_series_list(
                        self.single_series_leaf.as_ref(),
                        &self.palettes,
                        &self.roles,
                    )
                })
                .as_deref()
        }

        /// The theme `token` resolves in; the single-series list only for a token that can read it: its own
        /// text names `single_series`, or a role it may reach does.
        fn theme_for(&self, token: &str) -> Result<ThemeColors<'_>, String> {
            let reads = self.roles_read_single_series || token.contains("single_series");
            let mut theme = self.theme()?;
            theme.single_series = if reads { self.single_series() } else { None };
            Ok(theme)
        }

        fn theme(&self) -> Result<ThemeColors<'_>, String> {
            Ok(ThemeColors {
                palettes: &self.palettes,
                roles: &self.roles,
                single_series: None,
                category: self.category.as_ref().map_err(Clone::clone)?.as_deref(),
            })
        }
    }

    /// A context with the patch it was built from, cut to what it reads.
    struct Memoed {
        from: StylePatch,
        ctx: Ctx,
    }

    impl Memoed {
        fn built_from(&self, style: &StylePatch) -> bool {
            self.from.palettes == style.palettes
                && self.from.roles == style.roles
                && self.from.charts.color.categorical == style.charts.color.categorical
        }
    }

    /// [`ctx`] with no card canvas, reusing what `memo` holds when it was built from the same palettes, roles and
    /// categorical palette: a style applied many times builds its context once. With a canvas, a fresh one in `fresh`.
    pub fn ctx_in<'a>(
        memo: Option<&'a model_core::cascade::Memo>,
        style: &StylePatch,
        canvas: Option<&str>,
        fresh: &'a mut Option<Ctx>,
    ) -> &'a Ctx {
        if let (None, Some(memo)) = (canvas, memo) {
            let held = memo
                .get_or_init(|| {
                    let mut from = StylePatch {
                        palettes: style.palettes.clone(),
                        roles: style.roles.clone(),
                        ..StylePatch::default()
                    };
                    from.charts.color.categorical = style.charts.color.categorical.clone();
                    Box::new(Memoed {
                        from,
                        ctx: ctx(style, None),
                    })
                })
                .downcast_ref::<Memoed>();
            if let Some(held) = held.filter(|held| held.built_from(style)) {
                return &held.ctx;
            }
        }
        fresh.insert(ctx(style, canvas))
    }

    pub fn ctx(style: &StylePatch, canvas: Option<&str>) -> Ctx {
        let mut palettes = IndexMap::with_capacity(style.palettes.len());
        palettes.extend(
            style
                .palettes
                .iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_ref()?.as_str().to_string()))),
        );
        let mut roles = IndexMap::with_capacity(style.roles.len());
        roles.extend(
            style
                .roles
                .iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_ref()?.clone()))),
        );
        let single_series_leaf = match &style.charts.color.categorical {
            model_core::Tri::Value(categorical) => categorical.single_series_palette.clone(),
            _ => None,
        };
        let single_series = std::sync::OnceLock::new();
        // A categorical palette listed as colors resolves its tokens against the single-series list.
        let listed = matches!(&style.charts.color.categorical, model_core::Tri::Value(c) if c.palette.as_ref().is_some_and(|leaf| PaletteLeaf::name(leaf).is_none()));
        if listed {
            let _ = single_series.set(single_series_list(
                single_series_leaf.as_ref(),
                &palettes,
                &roles,
            ));
        }
        let roles_read_single_series = roles.values().any(|value| value.contains("single_series"));
        let category = category_list(
            style,
            &palettes,
            &roles,
            single_series.get().and_then(|list| list.as_deref()),
        );
        Ctx {
            palettes,
            roles,
            single_series,
            single_series_leaf,
            roles_read_single_series,
            category,
            gray_ink: matches!(&style.charts.color.categorical, model_core::Tri::Value(c) if c.gray_series == Some(crate::primitives::GraySeries::LightInk)),
            canvas: canvas.map(str::to_string),
        }
    }

    /// The categorical palette the patch authors, as colors: a palette name's stops, or the listed
    /// colors with their tokens resolved against the role, never against the list itself, and the
    /// canvas token `theme.background` kept for the board's canvas. `None` when it authors none.
    fn category_list(
        style: &StylePatch,
        palettes: &IndexMap<String, String>,
        roles: &IndexMap<String, String>,
        single_series: Option<&[String]>,
    ) -> Result<Option<Vec<String>>, String> {
        let model_core::Tri::Value(categorical) = &style.charts.color.categorical else {
            return Ok(None);
        };
        let Some(leaf) = categorical.palette.as_ref() else {
            return Ok(None);
        };
        match PaletteLeaf::name(leaf) {
            Some(name) => {
                let r = resolve_palette_ref(&name, palettes).map_err(|e| e.0)?;
                palette_list(&r)
                    .map(Some)
                    .map_err(|e| format!("unknown palette {name:?}: {}", e.0))
            }
            None => {
                let theme = ThemeColors {
                    palettes,
                    roles,
                    single_series,
                    category: None,
                };
                PaletteLeaf::colors(leaf)
                    .iter()
                    .map(|c| {
                        if c != "theme.background" && (color::is_color_token(c) || roles.contains_key(c)) {
                            resolve_token(c, &theme).map_err(|e| e.0)
                        } else {
                            Ok(c.clone())
                        }
                    })
                    .collect::<Result<_, _>>()
                    .map(Some)
            }
        }
    }

    /// The single-series palette as colors: a palette name's stops, or the listed colors with
    /// their tokens resolved (`single_series[N]` inside it has no list to index). `None` when it
    /// does not resolve; its own leaf pass then refuses the token.
    fn single_series_list(
        leaf: Option<&crate::primitives::PaletteChoice>,
        palettes: &IndexMap<String, String>,
        roles: &IndexMap<String, String>,
    ) -> Option<Vec<String>> {
        let leaf = leaf?;
        match PaletteLeaf::name(leaf) {
            Some(name) => palette_list(&resolve_palette_ref(&name, palettes).ok()?).ok(),
            None => {
                let theme = ThemeColors {
                    palettes,
                    roles,
                    single_series: None,
                    category: None,
                };
                PaletteLeaf::colors(leaf)
                    .iter()
                    .map(|c| resolve_token(c, &theme).ok())
                    .collect()
            }
        }
    }

    /// `s`, a token no palette resolves, refused with `reason`.
    fn token(s: &str, reason: String) -> model_core::ColorRefusal {
        model_core::ColorRefusal {
            word: false,
            text: s.to_string(),
            reason,
            below: Vec::new(),
        }
    }

    fn resolve_known(ctx: &Ctx, s: &str) -> Result<String, model_core::ColorRefusal> {
        let theme = ctx.theme_for(s).map_err(|e| token(s, e))?;
        resolve_token(s, &theme).map_err(|e| token(s, e.0))
    }

    /// A category binding's color: `None` for a string that is neither a token nor a bare theme
    /// role, or the canvas token `theme.background`, which stays until the board's canvas is known.
    /// A binding states its own colors, which the parse already checked.
    fn resolve_stated(ctx: &Ctx, s: &str) -> Result<Option<String>, model_core::ColorRefusal> {
        if s == "theme.background" || ctx.canvas.is_some() {
            return Ok(ctx.canvas.clone().filter(|_| s == "theme.background"));
        }
        if !color::is_color_token(s) && !ctx.roles.contains_key(s) {
            return Ok(None);
        }
        resolve_known(ctx, s).map(Some)
    }

    /// [`resolve_stated`] for a category pin, which keeps a bare `category[N]` once it checks, for the plan to seat by its stop:
    /// a palette may list one color at several stops. A chrome pin the theme draws in light ink keeps its token too, once its ink
    /// checks: the plan paints it in the ink and draws it light.
    pub fn resolve_binding(ctx: &Ctx, s: &str) -> Result<Option<String>, model_core::ColorRefusal> {
        if grayed(ctx, ctx.gray_ink, s)?.is_some() {
            return Ok(None);
        }
        let resolved = resolve_stated(ctx, s)?;
        Ok(resolved.filter(|_| super::category_stop(s).is_none()))
    }

    /// The ink for a chrome token `s` when the theme paints chrome series in the ink, else `None`. A series color is the only place
    /// a chrome token turns ink: text and chrome keep their gray.
    fn grayed(ctx: &Ctx, gray_ink: bool, s: &str) -> Result<Option<String>, model_core::ColorRefusal> {
        if !gray_ink || ctx.canvas.is_some() || !color::is_chrome_token(s) {
            return Ok(None);
        }
        let ink = resolve_known(ctx, "ink")?;
        if ink.len() != 7 {
            return Err(token(s, format!("the ink {ink:?} is no #rrggbb color a gray series can take")));
        }
        Ok(Some(ink))
    }

    /// As [`resolve_stated`] for a color field, where a bare word that is neither a token, a theme
    /// role nor a CSS color name is refused.
    pub fn resolve(ctx: &Ctx, s: &str) -> Result<Option<String>, model_core::ColorRefusal> {
        let resolved = resolve_stated(ctx, s)?;
        if resolved.is_none() && ctx.canvas.is_none() && color::is_unknown_color_name(s) {
            return Err(model_core::ColorRefusal {
                word: true,
                text: s.to_string(),
                reason: format!("'{s}' is not a CSS color name or a palette token"),
                below: Vec::new(),
            });
        }
        Ok(resolved)
    }

    /// As [`resolve`] for a field whose `keywords` name words it takes besides a color.
    pub fn resolve_except(
        ctx: &Ctx,
        keywords: fn(&str) -> bool,
        s: &str,
    ) -> Result<Option<String>, model_core::ColorRefusal> {
        if keywords(s) {
            return Ok(None);
        }
        resolve(ctx, s)
    }

    /// As [`resolve`] inside `annotations`, where `theme.series` stands for the series' ink and is
    /// left for the annotation's own chart to substitute.
    pub fn resolve_annotation(
        ctx: &Ctx,
        s: &str,
    ) -> Result<Option<String>, model_core::ColorRefusal> {
        if s == "theme.series" {
            return Ok(None);
        }
        resolve(ctx, s)
    }

    /// As [`resolve_stated`], for a field that may name a query column or holds free text (the
    /// walk reads every string of a style): a bare word there is the column or the text, never a
    /// role.
    pub fn resolve_column(ctx: &Ctx, s: &str) -> Result<Option<String>, model_core::ColorRefusal> {
        if s == "theme.background" || ctx.canvas.is_some() {
            return Ok(ctx.canvas.clone().filter(|_| s == "theme.background"));
        }
        if !color::is_color_token(s) {
            return Ok(None);
        }
        resolve_known(ctx, s).map(Some)
    }

    /// As [`resolve_column`] for free text inside `annotations`, where `theme.series` stays for the series' ink.
    pub fn resolve_annotation_text(
        ctx: &Ctx,
        s: &str,
    ) -> Result<Option<String>, model_core::ColorRefusal> {
        if s == "theme.series" {
            return Ok(None);
        }
        resolve_column(ctx, s)
    }

    /// A palette field of a categorical color style: a name (or a theme role) becomes its stops;
    /// a list keeps its colors, each resolved as a token or a theme role.
    pub fn palette_leaf<L: PaletteLeaf>(
        ctx: &Ctx,
        own: &Option<crate::primitives::GraySeries>,
        context: Option<crate::primitives::GraySeries>,
        slot: &mut Option<L>,
    ) -> Result<(), String> {
        // The leaf's own scope says whether its chrome tokens turn ink, then the style it resolves over, then the board's.
        let gray_ink = own.or(context).map_or(ctx.gray_ink, |gray| gray == crate::primitives::GraySeries::LightInk);
        let Some(leaf) = slot.as_ref() else {
            return Ok(());
        };
        if let Some(canvas) = &ctx.canvas {
            let mut colors = leaf.colors();
            if leaf.name().is_none() && colors.contains(&"theme.background".to_string()) {
                colors
                    .iter_mut()
                    .filter(|c| *c == "theme.background")
                    .for_each(|c| *c = canvas.clone());
                *slot = Some(L::from_colors(colors)?);
            }
            return Ok(());
        }
        let (stops, gray) = match leaf.name() {
            Some(name) => {
                let r = resolve_palette_ref(&name, &ctx.palettes)
                    .map_err(|e| named_unknown(&name, e))?;
                (palette_list(&r).map_err(|e| named_unknown(&name, e))?, Vec::new())
            }
            None => {
                // These colors define a palette, so `category[N]` among them names the role's
                // palette, never the list being defined.
                let theme = ThemeColors {
                    palettes: &ctx.palettes,
                    roles: &ctx.roles,
                    single_series: ctx.single_series(),
                    category: None,
                };
                let mut colors = leaf.colors();
                let mut gray = Vec::new();
                for (slot, c) in colors.iter_mut().enumerate() {
                    if let Some(ink) = grayed(ctx, gray_ink, c).map_err(|e| e.reason)? {
                        *c = ink;
                        gray.push(slot);
                    } else if c != "theme.background" && (color::is_color_token(c) || ctx.roles.contains_key(c.as_str())) {
                        *c = resolve_token(c, &theme).map_err(|e| e.0)?;
                    }
                }
                (colors, gray)
            }
        };
        *slot = Some(L::from_gray_colors(stops, gray)?);
        Ok(())
    }

    /// The refusal for a palette field that names nothing usable: `unknown palette "<authored>":
    /// <why>` when no palette answers to it, `unusable palette "<authored>": <why>` when one does
    /// but cannot serve as written (a tone, an over-request, a malformed `:N`).
    pub fn named_unknown(name: &str, e: super::PaletteError) -> String {
        let lead = if e.is_unknown() {
            UNKNOWN_PALETTE
        } else {
            UNUSABLE_PALETTE
        };
        format!("{lead}{name:?}: {}", e.0)
    }

    /// The start of a refusal [`named_unknown`] words; the authored name follows, quoted.
    pub const UNKNOWN_PALETTE: &str = "unknown palette ";
    /// As [`UNKNOWN_PALETTE`], for a palette that exists but cannot be used as written.
    pub const UNUSABLE_PALETTE: &str = "unusable palette ";

    /// The authored name in a [`named_unknown`] refusal, `None` for any other.
    pub fn unknown_name(why: &str) -> Option<&str> {
        quoted_name(why, UNKNOWN_PALETTE).map(|(name, _)| name)
    }

    /// The authored name and the palette's own reason in an unusable-palette refusal.
    pub fn unusable_name(why: &str) -> Option<(&str, &str)> {
        quoted_name(why, UNUSABLE_PALETTE)
    }

    fn quoted_name<'a>(why: &'a str, lead: &str) -> Option<(&'a str, &'a str)> {
        why.strip_prefix(lead)?
            .strip_prefix('"')?
            .split_once("\": ")
    }

    /// A palette name in a slot that bakes it later (a gradient, a scale): a theme role is
    /// replaced by the palette it binds, and the name must still be a shipped palette or a Vega
    /// scheme. Returns the name to keep.
    pub fn name_only_ref(ctx: &Ctx, name: &str) -> Result<String, String> {
        let r = resolve_palette_ref(name, &ctx.palettes).map_err(|e| named_unknown(name, e))?;
        if d3rs::vega_schemes::scheme(&r).is_none() {
            palette_list(&r).map_err(|e| named_unknown(name, e))?;
        }
        Ok(r)
    }

    /// [`name_only_ref`] with no theme bindings: the refusal for a name no shipped palette or
    /// Vega scheme serves.
    pub fn name_only_check(name: &str) -> Result<(), String> {
        let ctx = Ctx {
            palettes: IndexMap::new(),
            roles: IndexMap::new(),
            single_series: std::sync::OnceLock::new(),
            single_series_leaf: None,
            roles_read_single_series: false,
            category: Ok(None),
            gray_ink: false,
            canvas: None,
        };
        name_only_ref(&ctx, name).map(drop)
    }

    /// The refusal for a name that is no shipped palette's stops (a Vega scheme is no answer).
    pub fn name_check(name: &str) -> Result<(), String> {
        palette_list(name)
            .map(drop)
            .map_err(|e| named_unknown(name, e))
    }

    /// What Python's model validators say of a palette name before any theme role is known:
    /// `Some(text)` is the `ValueError` they raise, `None` is a name they accept or defer (a bare
    /// word may still be a theme role). `gradient` is a gradient or scale slot, which also takes a
    /// Vega scheme and words a dash-digit variant of one.
    pub fn python_refusal(authored: &str, gradient: bool) -> Option<String> {
        if gradient && d3rs::vega_schemes::scheme(authored).is_some() {
            return None;
        }
        let Err(e) = palette_list(authored) else {
            return None;
        };
        if !e.is_unknown() {
            return Some(e.0);
        }
        if gradient {
            if let Some((base, steps)) = authored.rsplit_once('-') {
                if d3rs::vega_schemes::scheme(base).is_some()
                    && !steps.is_empty()
                    && steps.chars().all(|c| c.is_ascii_digit())
                {
                    return Some(format!(
                        "palette '{authored}' requests a {steps}-step discrete variant of the '{base}' scheme. dbt charts does not support bucketed/quantized color scales yet \u{2014} use the continuous scheme '{base}' instead."
                    ));
                }
            }
        }
        let role = !authored.is_empty()
            && !authored.contains(':')
            && !authored.starts_with('#')
            && d3rs::vega_schemes::scheme(authored).is_none()
            && !super::HARD_FAIL_PALETTE_NAMES.contains(&authored);
        if role {
            return None;
        }
        Some(e.0)
    }

    /// A palette-or-colors leaf type.
    pub trait PaletteLeaf: Sized {
        /// The palette name, when it is one.
        fn name(&self) -> Option<String>;
        /// The colors, when it is a list.
        fn colors(&self) -> Vec<String>;
        fn from_colors(colors: Vec<String>) -> Result<Self, String>;
        /// [`Self::from_colors`], recording the slots whose chrome token became the ink.
        fn from_gray_colors(colors: Vec<String>, gray: Vec<usize>) -> Result<Self, String>;
    }

    impl PaletteLeaf for crate::primitives::PaletteChoice {
        fn name(&self) -> Option<String> {
            match self {
                Self::Name(n) => Some(n.as_str().to_string()),
                Self::Colors(_) | Self::Grayed(..) => None,
            }
        }
        fn colors(&self) -> Vec<String> {
            match self {
                Self::Colors(c) | Self::Grayed(c, _) => c.iter().map(|c| c.as_str().to_string()).collect(),
                Self::Name(_) => Vec::new(),
            }
        }
        fn from_colors(colors: Vec<String>) -> Result<Self, String> {
            colors
                .into_iter()
                .map(crate::facet::Color::try_from)
                .collect::<Result<_, _>>()
                .map(Self::Colors)
        }
        fn from_gray_colors(colors: Vec<String>, gray: Vec<usize>) -> Result<Self, String> {
            match Self::from_colors(colors)? {
                Self::Colors(colors) if !gray.is_empty() => Ok(Self::Grayed(colors, gray)),
                same => Ok(same),
            }
        }
    }

    /// A gradient's or a scale's palette: the name is baked later, so only a theme role is replaced
    /// by the palette it binds.
    pub fn palette_name_leaf<L: NameOnlyLeaf>(
        ctx: &Ctx,
        slot: &mut Option<L>,
    ) -> Result<(), String> {
        let Some(leaf) = slot.as_ref() else {
            return Ok(());
        };
        let Some(name) = leaf.name() else {
            let mut colors = leaf.colors();
            for c in &mut colors {
                if let Some(resolved) = resolve_column(ctx, c).map_err(|e| e.reason)? {
                    *c = resolved;
                }
            }
            if let Some(updated) = leaf.with_colors(colors)? {
                *slot = Some(updated);
            }
            return Ok(());
        };
        if ctx.canvas.is_some() {
            return Ok(());
        }
        let r = name_only_ref(ctx, &name)?;
        if r != name {
            *slot = Some(L::with_name(r)?);
        }
        Ok(())
    }

    /// A palette-name-or-colors leaf whose name survives.
    pub trait NameOnlyLeaf: Sized {
        fn name(&self) -> Option<String>;
        /// The colors, when the leaf is a list of them.
        fn colors(&self) -> Vec<String>;
        fn with_name(name: String) -> Result<Self, String>;
        /// The leaf with its colors replaced; `None` when it holds no color list.
        fn with_colors(&self, colors: Vec<String>) -> Result<Option<Self>, String>;
    }

    impl NameOnlyLeaf for crate::primitives::ScalePalette {
        fn name(&self) -> Option<String> {
            match self {
                Self::Name(n) => Some(n.as_str().to_string()),
                _ => None,
            }
        }
        fn colors(&self) -> Vec<String> {
            match self {
                Self::Colors(c) => c.iter().map(|c| c.as_str().to_string()).collect(),
                _ => Vec::new(),
            }
        }
        fn with_colors(&self, colors: Vec<String>) -> Result<Option<Self>, String> {
            match self {
                Self::Colors(_) => colors
                    .into_iter()
                    .map(crate::facet::Color::try_from)
                    .collect::<Result<_, _>>()
                    .map(|c| Some(Self::Colors(c))),
                _ => Ok(None),
            }
        }
        fn with_name(name: String) -> Result<Self, String> {
            crate::facet::SchemeName::try_from(name).map(Self::Name)
        }
    }

    impl NameOnlyLeaf for crate::primitives::ColumnPalette {
        fn name(&self) -> Option<String> {
            match self {
                Self::Name(n) => Some(n.as_str().to_string()),
                Self::Colors(_) => None,
            }
        }
        fn colors(&self) -> Vec<String> {
            match self {
                Self::Colors(c) => c.iter().map(|c| c.as_str().to_string()).collect(),
                Self::Name(_) => Vec::new(),
            }
        }
        fn with_colors(&self, colors: Vec<String>) -> Result<Option<Self>, String> {
            match self {
                Self::Colors(_) => colors
                    .into_iter()
                    .map(crate::facet::Color::try_from)
                    .collect::<Result<_, _>>()
                    .map(|c| Some(Self::Colors(c))),
                Self::Name(_) => Ok(None),
            }
        }
        fn with_name(name: String) -> Result<Self, String> {
            crate::facet::SchemeName::try_from(name).map(Self::Name)
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod line_palette_tests {
    use super::*;

    /// Each line palette body of `tests/fixtures/line_palettes.json`'s `refused`, with the message it is refused with
    /// (`UPDATE_RECORDINGS=1` rewrites the messages).
    #[test]
    fn a_line_palette_file_is_refused_with_its_recorded_message() -> Result<(), String> {
        crate::recording::replay("tests/fixtures/line_palettes.json", "", |file| {
            let refused: serde_json::Map<String, serde_json::Value> = file["refused"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(label, case)| {
                    let body = case["body"].as_str().unwrap();
                    let error = parse("line", &format!("name: probe\nkind: line\n{body}"))
                        .err()
                        .unwrap_or_else(|| panic!("{label}: accepted"));
                    (label.clone(), serde_json::json!({ "body": body, "msg": error.0 }))
                })
                .collect();
            assert!(refused.len() >= 6);
            serde_json::json!({ "refused": refused })
        });
        assert!(parse("line", "name: probe\nkind: line\nstyles:\n  - width: 1\n").is_ok());
        Ok(())
    }

    /// A categorical palette file whose own alias reuses a numbered stop inside its ladder, or one of the four variant words, is
    /// refused when it loads: the first would silently redefine that stop and the second collides with the variant segment.
    #[test]
    fn a_categorical_palette_alias_may_not_shadow_a_stop_or_name_a_variant() -> Result<(), String> {
        let body = |aliases: &str| format!("name: probe\ncolors: ['#111111', '#222222', '#333333', '#444444']\naliases:\n{aliases}");
        let shadowed = parse("categorical", &body("  '3': '#abcdef'\n")).err().ok_or("a numeric alias inside the ladder is refused")?;
        assert!(shadowed.0.contains("numeric alias(es) ['3']") && shadowed.0.contains("stops 1-4"), "{}", shadowed.0);
        for word in ["dark", "pale"] {
            let collides = parse("categorical", &body(&format!("  {word}: 2\n"))).err().ok_or("a variant word alias is refused")?;
            assert!(collides.0.contains(&format!("alias '{word}' collides with the variant segment")), "{}", collides.0);
        }
        assert!(parse("categorical", &body("  '7': '#abcdef'\n  ink: 2\n")).is_ok());
        Ok(())
    }
}
