//! The slice of `core/colors.py` and the palette resolver's laws
//! the compile-stage cascade needs to derive label ink live — `mark_ink`
//! (one `dark_companion_palette` entry) and `ink_canvas` (the opaque canvas
//! a scope's own background composites to).
//!
//! Every float step mirrors the Python arithmetic operation for operation
//! (`x ** (1/3)` stays `powf(1.0 / 3.0)`, never `cbrt`; Python's `round()`
//! is half-to-even, so `round_ties_even`) — the outputs are 8-bit hex
//! strings compared byte-for-byte by the sweep, and a last-ulp drift in
//! lightness flips a channel at the rounding boundary.
//!
//! `variant()`'s four literal tiers (`light`/`dark`/`pale`/`deep`) are
//! ported for the trailing-variant color-token grammar an authored `style:`
//! can now carry (`category.blue.dark`). `label_ink`'s dark step is inlined
//! rather than reached through `variant("dark")`: it steps away from a
//! canvas, a different move on a dark one.

pub mod vision;

use std::collections::HashMap;
use std::sync::OnceLock;

use regex::Regex;
use serde::Deserialize;


const CSS_NAMED_COLORS_JSON: &str = include_str!("data/css_named_colors.json");
const COLOR_VARIANTS_JSON: &str = include_str!("data/color_variants.json");

fn color_variants() -> &'static ColorVariants {
    static CFG: OnceLock<ColorVariants> = OnceLock::new();
    CFG.get_or_init(|| {
        serde_json::from_str(COLOR_VARIANTS_JSON).expect("embedded color variants config is valid")
    })
}

/// `LABEL_INK_MIN_CONTRAST`: the least contrast a value label's ink keeps against the fill it is drawn over.
pub fn label_ink_min_contrast() -> f64 {
    color_variants().label_ink_min_contrast
}

/// `TEXT_MIN_RATIO` and `LARGE_TEXT_MIN_RATIO` in `core/constants/contrast.py`: the WCAG AA floors a board's text is
/// checked against at render time (`WARN-LOW-TEXT-CONTRAST`).
pub const TEXT_MIN_RATIO: f64 = 4.5;
pub const LARGE_TEXT_MIN_RATIO: f64 = 3.0;

/// The floors a chart's author-typed colors are held to, below WCAG's 4.5:1 on purpose: only what a reader would lose.
/// None is authorable.
pub const PRIMARY_TEXT_MIN_RATIO: f64 = 3.0;
pub const MARK_MIN_RATIO: f64 = 2.0;
pub const CONTEXT_MARK_MIN_RATIO: f64 = 1.5;
pub const RED_GREEN_MIN_DELTA_E: f64 = 5.0;

/// The engine constants in `core/constants/color.py` and
/// `LABEL_INK_MIN_CONTRAST` in `core/constants/contrast.py`, embedded as
/// `data/color_variants.json`. Not theme values: no board or config authors
/// them.
#[derive(Debug, Deserialize)]
pub struct ColorVariants {
    pub light_k: f64,
    pub light_chroma: f64,
    pub light_min_gap: f64,
    pub light_pale_gap: f64,
    pub dark_pole: f64,
    pub dark_k: f64,
    pub pale_l: f64,
    pub pale_chroma: f64,
    pub deep_pole: f64,
    pub deep_k: f64,
    pub label_ink_min_contrast: f64,
}

/// `core/colors.py::VARIANT_WORDS` — the four literal tiers, in the order
/// `Variant = Literal["dark", "light", "pale", "deep"]` declares them.
pub const VARIANT_WORDS: [&str; 4] = ["dark", "light", "pale", "deep"];

pub type Rgba = (f64, f64, f64, f64);

// Every anchored pattern ends in `\n?$`: Python's `re.match(..., "$")` also
// matches just before one trailing newline, and these predicates decide
// whether a value is color data at all.

fn hex_alpha_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^#([0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})\n?$").unwrap()
    })
}

fn hex_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^#([0-9a-fA-F]{3}|[0-9a-fA-F]{6})\n?$").unwrap())
}

fn function_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^(rgba?|hsla?)\(\s*(.+?)\s*\)\n?$").unwrap())
}

fn cie_function_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^(oklch|oklab|lab|lch)\(\s*(.+?)\s*\)\n?$").unwrap())
}

fn color_token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(&format!(
            r"^[A-Za-z][A-Za-z0-9_-]*(\.[A-Za-z0-9_-]+|\[\d+\])(\.({}))?\n?$",
            VARIANT_WORDS.join("|")
        ))
        .unwrap()
    })
}

/// A token of the theme's `chrome` neutral ramp: `chrome[N]` or `chrome.<alias>`.
pub fn is_chrome_token(value: &str) -> bool {
    value.starts_with("chrome[") || value.starts_with("chrome.")
}

/// `core/colors.py::is_color_token`: the shape gate for a palette token —
/// `palette.slot` or `role[N]`, then an optional trailing variant word.
pub fn is_color_token(value: &str) -> bool {
    // Every token leads with a letter and holds a `.slot` or a `[N]`: most strings a style holds (hex colors, plain words) fail
    // one of the two without the pattern running.
    value.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && value.bytes().any(|b| b == b'.' || b == b'[')
        && color_token_re().is_match(value)
}

fn bare_identifier_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z][A-Za-z0-9_-]*\n?$").unwrap())
}

fn authored_color_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(concat!(
            r#"^(?:|#(?:[0-9a-fA-F]{3,4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})|[A-Za-z_][A-Za-z0-9_-]*"#,
            r#"|(?i:rgb|rgba|hsl|hsla|oklch|oklab|lab|lch|color|var)\([^;{}<>"'\\*\x00-\x1f\x7f]*\))$"#,
        ))
        .unwrap()
    })
}

/// `check_authored_color`: whether `value` is shaped like
/// something a color field may hold (empty, hex, bare identifier, palette
/// token or color function). A full match: a trailing newline is refused.
pub fn is_authored_color(value: &str) -> bool {
    authored_color_re().is_match(value) || (is_color_token(value) && !value.ends_with('\n'))
}

const CSS_RESERVED_UNREADABLE_KEYWORDS: &[&str] =
    &["currentcolor", "inherit", "initial", "unset", "revert"];

fn css_named_colors() -> &'static HashMap<String, String> {
    static MAP: OnceLock<HashMap<String, String>> = OnceLock::new();
    MAP.get_or_init(|| {
        serde_json::from_str(CSS_NAMED_COLORS_JSON)
            .expect("embedded CSS color table is valid")
    })
}

/// `css_named_color_to_hex`: case-insensitive, `transparent` excluded.
pub fn css_named_color_to_hex(name: &str) -> Option<&'static str> {
    css_named_colors()
        .get(&name.to_lowercase())
        .map(String::as_str)
}

/// `is_sanitizable_color`: a 3/6-digit hex, or `transparent`/`none`.
pub fn is_sanitizable_color(color: &str) -> bool {
    hex_re().is_match(color) || matches!(color.to_lowercase().as_str(), "transparent" | "none")
}

/// `is_deferred_color_reference`: token-shaped (`palette.slot`, `role[N]`)
/// or a bare identifier — a possible theme-role reference rather than
/// literal color data — minus the CSS-reserved keywords a browser owns.
pub fn is_deferred_color_reference(value: &str) -> bool {
    if CSS_RESERVED_UNREADABLE_KEYWORDS.contains(&value.trim().to_lowercase().as_str()) {
        return false;
    }
    is_color_token(value) || bare_identifier_re().is_match(value)
}

/// `is_unknown_color_name`: a bare identifier that names no color. A leading underscore marks an
/// internal column reference and is never flagged.
pub fn is_unknown_color_name(value: &str) -> bool {
    if !is_identifier(value) || value.starts_with('_') {
        return false;
    }
    let lower = value.to_ascii_lowercase();
    !matches!(lower.as_str(), "transparent" | "none" | "currentcolor" | "by_tone")
        && css_named_color_to_hex(&lower).is_none()
}

/// `^[A-Za-z_][A-Za-z0-9_-]*\n?$`: a letter or underscore, then letters, digits, `_` or `-`, then at most one newline.
fn is_identifier(value: &str) -> bool {
    let body = value.strip_suffix('\n').unwrap_or(value).as_bytes();
    body.first().is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        && body.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
}

/// `float(token)`, rejecting nan/inf. `float()` strips surrounding
/// whitespace itself (a `%` or `deg` suffix can leave a padded token, as in
/// `rgb(50 %, 0, 0)`), and its grammar allows a single `_` between two
/// digits; anything else with an underscore is rejected, as `float()`
/// rejects it.
fn finite_float(token: &str) -> Result<f64, String> {
    let token = token.trim();
    let cleaned = if token.contains('_') {
        let bytes = token.as_bytes();
        let well_placed = token.char_indices().all(|(i, ch)| {
            ch != '_'
                || (i > 0
                    && i + 1 < bytes.len()
                    && bytes[i - 1].is_ascii_digit()
                    && bytes[i + 1].is_ascii_digit())
        });
        if !well_placed {
            return Err(format!("could not convert string to float: {token:?}"));
        }
        token.replace('_', "")
    } else {
        token.to_string()
    };
    let value: f64 = cleaned
        .parse()
        .map_err(|_| format!("could not convert string to float: {token:?}"))?;
    if !value.is_finite() {
        return Err(format!("not a finite number: {token:?}"));
    }
    Ok(value)
}

fn parse_channel_0_1(token: &str) -> Result<f64, String> {
    let token = token.trim();
    let value = match token.strip_suffix('%') {
        Some(pct) => finite_float(pct)? / 100.0,
        None => finite_float(token)? / 255.0,
    };
    Ok(value.clamp(0.0, 1.0))
}

fn parse_unit_interval(token: &str) -> Result<f64, String> {
    let token = token.trim();
    let value = match token.strip_suffix('%') {
        Some(pct) => finite_float(pct)? / 100.0,
        None => finite_float(token)?,
    };
    Ok(value.clamp(0.0, 1.0))
}

fn parse_percentage(token: &str) -> Result<f64, String> {
    let token = token.trim();
    let Some(pct) = token.strip_suffix('%') else {
        return Err(format!("not a percentage: {token:?}"));
    };
    Ok((finite_float(pct)? / 100.0).clamp(0.0, 1.0))
}

fn split_function_channels(body: &str) -> Result<(Vec<&str>, Option<&str>), String> {
    if body.contains(',') {
        if body.contains('/') {
            return Err(format!("comma syntax cannot carry a slash alpha: {body:?}"));
        }
        let parts: Vec<&str> = body.split(',').map(str::trim).collect();
        if parts.iter().any(|p| p.is_empty()) || !(3..=4).contains(&parts.len()) {
            return Err(format!("expected 3 or 4 comma-separated values: {body:?}"));
        }
        return Ok(if parts.len() == 4 {
            (parts[..3].to_vec(), Some(parts[3]))
        } else {
            (parts, None)
        });
    }
    let (channels_part, alpha_token) = match body.split_once('/') {
        Some((channels, alpha)) => {
            let alpha = alpha.trim();
            if alpha.is_empty() {
                return Err(format!("empty alpha after slash: {body:?}"));
            }
            (channels, Some(alpha))
        }
        None => (body, None),
    };
    let parts: Vec<&str> = channels_part.split_whitespace().collect();
    if parts.len() != 3 {
        return Err(format!("expected 3 space-separated channels: {body:?}"));
    }
    Ok((parts, alpha_token))
}

fn hsl_to_rgb01(h_deg: f64, s: f64, lightness: f64) -> (f64, f64, f64) {
    let h = h_deg.rem_euclid(360.0);
    let c = (1.0 - (2.0 * lightness - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = lightness - c / 2.0;
    let (rp, gp, bp) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    (rp + m, gp + m, bp + m)
}

fn hex_byte(digits: &str, at: usize) -> Result<f64, String> {
    u8::from_str_radix(&digits[at..at + 2], 16)
        .map(|b| f64::from(b) / 255.0)
        .map_err(|_| {
            format!(
                "invalid literal for int() with base 16: {:?}",
                &digits[at..at + 2]
            )
        })
}

/// A CSS Color 4 `lab()`, `lch()`, `oklab()` or `oklch()` as gamma-encoded sRGB (r, g, b, a),
/// each channel clipped to 0-1. Space-separated channels only; `none` is 0; a hue is degrees,
/// bare or `deg`. `lab`/`lch` are CIE Lab under D50, adapted to sRGB's D65 by CSS's Bradford matrix.
fn cie_color(name: &str, body: &str) -> Result<Rgba, String> {
    if body.contains(',') {
        return Err(format!("{name}() takes space-separated channels: {body:?}"));
    }
    let (channels, alpha_token) = split_function_channels(body)?;
    let a = alpha_token.map_or(Ok(1.0), parse_unit_interval)?;
    // A channel's number, a percentage scaled to `full` at 100%, or `none`.
    let number = |token: &str, full: f64| -> Result<f64, String> {
        if token.eq_ignore_ascii_case("none") {
            return Ok(0.0);
        }
        match token.strip_suffix('%') {
            Some(pct) => Ok(finite_float(pct)? / 100.0 * full),
            None => finite_float(token),
        }
    };
    let hue = |token: &str| -> Result<f64, String> {
        if token.eq_ignore_ascii_case("none") {
            return Ok(0.0);
        }
        let degrees = token.len().checked_sub(3).filter(|&at| token.get(at..).is_some_and(|unit| unit.eq_ignore_ascii_case("deg"))).map_or(token, |at| &token[..at]);
        Ok(finite_float(degrees)?.to_radians())
    };
    let polar = |c: f64, h: f64| (c * h.cos(), c * h.sin());
    let linear = match name {
        "oklab" | "oklch" => {
            let l = number(channels[0], 1.0)?;
            let (ca, cb) = if name == "oklab" {
                (number(channels[1], 0.4)?, number(channels[2], 0.4)?)
            } else {
                polar(number(channels[1], 0.4)?.max(0.0), hue(channels[2])?)
            };
            oklab_to_lrgb(l, ca, cb)
        }
        _ => {
            let l = number(channels[0], 100.0)?;
            let (ca, cb) = if name == "lab" {
                (number(channels[1], 125.0)?, number(channels[2], 125.0)?)
            } else {
                polar(number(channels[1], 150.0)?.max(0.0), hue(channels[2])?)
            };
            lab_d50_to_lrgb(l, ca, cb)
        }
    };
    let encode = |c: f64| linear_to_srgb(c).clamp(0.0, 1.0);
    Ok((encode(linear.0), encode(linear.1), encode(linear.2), a))
}

/// CIE Lab (D50) to linear sRGB: CSS Color 4's `lab_to_xyz`, `D50_to_D65` and `XYZ_to_lin_sRGB`.
fn lab_d50_to_lrgb(l: f64, a: f64, b: f64) -> (f64, f64, f64) {
    const KAPPA: f64 = 24389.0 / 27.0;
    const EPSILON: f64 = 216.0 / 24389.0;
    let f1 = (l + 16.0) / 116.0;
    let (f0, f2) = (a / 500.0 + f1, f1 - b / 200.0);
    let cube = |f: f64| if f.powi(3) > EPSILON { f.powi(3) } else { (116.0 * f - 16.0) / KAPPA };
    let y = if l > KAPPA * EPSILON { f1.powi(3) } else { l / KAPPA };
    let (x, z) = (cube(f0) * 0.3457 / 0.3585, cube(f2) * (1.0 - 0.3457 - 0.3585) / 0.3585);
    let row = |m: [f64; 3], (x, y, z): (f64, f64, f64)| m[0] * x + m[1] * y + m[2] * z;
    let d65 = (
        row([0.955473421488075, -0.02309845494876471, 0.06325924320057072], (x, y, z)),
        row([-0.0283697093338637, 1.0099953980813041, 0.021041441191917323], (x, y, z)),
        row([0.012314014864481998, -0.020507649298898964, 1.330365926242124], (x, y, z)),
    );
    (
        row([3.2409699419045226, -1.537383177570094, -0.4986107602930034], d65),
        row([-0.9692436362808796, 1.8759675015077202, 0.04155505740717559], d65),
        row([0.05563007969699366, -0.20397695888897652, 1.0569715142428786], d65),
    )
}

/// `parse_css_color`: hex (3/4/6/8 digits), a CSS keyword name,
/// `transparent`/`none`, `rgb()`/`rgba()`, `hsl()`/`hsla()`, `lab()`/`lch()`/`oklab()`/`oklch()`
/// → (r, g, b, a), each 0-1. `color()` and `var()` do not parse.
pub fn parse_css_color(value: &str) -> Result<Rgba, String> {
    let stripped = value.trim();
    if matches!(stripped.to_lowercase().as_str(), "transparent" | "none") {
        return Ok((0.0, 0.0, 0.0, 0.0));
    }
    if let Some(m) = hex_alpha_re().captures(stripped) {
        let raw = &m[1];
        let digits: String = if raw.len() <= 4 {
            raw.chars().flat_map(|d| [d, d]).collect()
        } else {
            raw.to_string()
        };
        let a = if digits.len() == 8 {
            hex_byte(&digits, 6)?
        } else {
            1.0
        };
        return Ok((
            hex_byte(&digits, 0)?,
            hex_byte(&digits, 2)?,
            hex_byte(&digits, 4)?,
            a,
        ));
    }
    if let Some(named) = css_named_color_to_hex(stripped) {
        return Ok((
            hex_byte(named, 1)?,
            hex_byte(named, 3)?,
            hex_byte(named, 5)?,
            1.0,
        ));
    }
    let mut function_reason: Option<String> = None;
    if let Some(m) = function_re().captures(stripped) {
        let fn_name = m[1].to_lowercase();
        let parsed = (|| -> Result<Rgba, String> {
            let (channels, alpha_token) = split_function_channels(&m[2])?;
            let a = match alpha_token {
                Some(t) => parse_unit_interval(t)?,
                None => 1.0,
            };
            if fn_name.starts_with("rgb") {
                let r = parse_channel_0_1(channels[0])?;
                let g = parse_channel_0_1(channels[1])?;
                let b = parse_channel_0_1(channels[2])?;
                Ok((r, g, b, a))
            } else {
                let hue_token = channels[0];
                let hue_text = if hue_token.to_lowercase().ends_with("deg") {
                    &hue_token[..hue_token.len() - 3]
                } else {
                    hue_token
                };
                let h_deg = finite_float(hue_text)?;
                let s = parse_percentage(channels[1])?;
                let lightness = parse_percentage(channels[2])?;
                let (r, g, b) = hsl_to_rgb01(h_deg, s, lightness);
                Ok((r, g, b, a))
            }
        })();
        match parsed {
            Ok(rgba) => return Ok(rgba),
            Err(reason) => function_reason = Some(reason),
        }
    }
    if let Some(m) = cie_function_re().captures(stripped) {
        match cie_color(&m[1].to_lowercase(), &m[2]) {
            Ok(rgba) => return Ok(rgba),
            Err(reason) => function_reason = Some(reason),
        }
    }
    match function_reason {
        Some(reason) => Err(format!("Invalid color value: {value:?} ({reason})")),
        None => Err(format!("Invalid color value: {value:?}")),
    }
}

/// Source-over compositing of `top` onto `under`, un-premultiplied.
pub fn composite_over(top: Rgba, under: Rgba) -> Rgba {
    let (rt, gt, bt, at) = top;
    let (ru, gu, bu, au) = under;
    let a_out = at + au * (1.0 - at);
    if a_out <= 0.0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let under_weight = au * (1.0 - at);
    (
        (rt * at + ru * under_weight) / a_out,
        (gt * at + gu * under_weight) / a_out,
        (bt * at + bu * under_weight) / a_out,
        a_out,
    )
}

fn byte(c: f64) -> u8 {
    (c * 255.0).round_ties_even().clamp(0.0, 255.0) as u8
}

/// `rgb01_to_hex`: lowercase 6-digit hex, half-to-even rounding.
pub fn rgb01_to_hex(r: f64, g: f64, b: f64) -> String {
    format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
}

fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f64) -> f64 {
    if c <= 0.0 {
        0.0
    } else if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// The color whose linear luminance is `(1 - t) * a + t * b`, what the eye averages across a tile: a pattern's flat
/// tint. A ramp of tints takes [`ink_tint`].
pub fn lin_mix(a: &str, b: &str, t: f64) -> Result<String, String> {
    let (ar, ag, ab, _) = parse_css_color(a)?;
    let (br, bg, bb, _) = parse_css_color(b)?;
    let mix = |x: f64, y: f64| linear_to_srgb((srgb_to_linear(x) * (1.0 - t) + srgb_to_linear(y) * t).clamp(0.0, 1.0));
    Ok(rgb01_to_hex(mix(ar, br), mix(ag, bg), mix(ab, bb)))
}

/// The chroma (OKLab) below which an ink has no hue to keep.
const HUELESS_CHROMA: f64 = 0.01;

/// The tint of `ink` on `canvas` at share `t` (0 the canvas, 1 the ink), the one step every one-ink ramp takes: the lightness
/// of the straight [`lin_mix`], in the ink's hue, chroma rising from the canvas's to the ink's as the tint darkens. A straight
/// mix between two hues passes through gray; this keeps the ink's. An ink with no hue is the straight mix.
pub fn ink_tint(canvas: &str, ink: &str, t: f64) -> Result<String, String> {
    let straight = lin_mix(canvas, ink, t)?;
    let oklch = |color: &str| parse_css_color(color).and_then(|(r, g, b, _)| hex_to_oklch(&rgb01_to_hex(r, g, b)));
    let ((canvas_l, canvas_c, _), (ink_l, ink_c, ink_h)) = (oklch(canvas)?, oklch(ink)?);
    if ink_c < HUELESS_CHROMA || t <= 0.0 || t >= 1.0 || (canvas_l - ink_l).abs() < 1e-9 {
        return Ok(straight);
    }
    let (l, _, _) = hex_to_oklch(&straight)?;
    let k = ((canvas_l - l) / (canvas_l - ink_l)).clamp(0.0, 1.0);
    oklch_to_hex(l, canvas_c + (ink_c - canvas_c) * k, ink_h)
}

fn cbrt(x: f64) -> f64 {
    if x >= 0.0 {
        x.powf(1.0 / 3.0)
    } else {
        -((-x).powf(1.0 / 3.0))
    }
}

fn lrgb_to_oklab(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let lo = cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
    let m = cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
    let s = cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
    (
        0.2104542553 * lo + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * lo - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * lo + 0.7827717662 * m - 0.8086757660 * s,
    )
}

fn oklab_to_lrgb(l: f64, a: f64, b: f64) -> (f64, f64, f64) {
    let lo = (l + 0.3963377774 * a + 0.2158037573 * b).powf(3.0);
    let m = (l - 0.1055613458 * a - 0.0638541728 * b).powf(3.0);
    let s = (l - 0.0894841775 * a - 1.2914855480 * b).powf(3.0);
    (
        4.0767416621 * lo - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * lo + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * lo - 0.7034186147 * m + 1.7076147010 * s,
    )
}

fn hex_rgb01(hex: &str) -> Result<(f64, f64, f64), String> {
    let h = hex.trim_start_matches('#');
    if h.len() < 6 {
        return Err(format!("invalid literal for int() with base 16: {hex:?}"));
    }
    Ok((hex_byte(h, 0)?, hex_byte(h, 2)?, hex_byte(h, 4)?))
}

/// `hex_to_oklch`: sRGB hex → (lightness, chroma, hue-degrees in [0, 360)).
pub fn hex_to_oklch(hex: &str) -> Result<(f64, f64, f64), String> {
    let (r, g, b) = hex_rgb01(hex)?;
    let (l, a, bb) = lrgb_to_oklab(srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b));
    let c = (a * a + bb * bb).sqrt();
    let h = bb.atan2(a).to_degrees().rem_euclid(360.0);
    Ok((l, c, h))
}

/// `oklch_to_hex`: OKLCH → sRGB hex, gamut-clipped by a 30-step binary
/// search on chroma. `Err` is Python's `ValueError` for L outside [0, 1].
pub fn oklch_to_hex(l: f64, c: f64, h: f64) -> Result<String, String> {
    if !(0.0..=1.0).contains(&l) {
        return Err(format!("OKLCH lightness {l} is outside [0, 1]"));
    }
    let try_c = |cc: f64| -> Option<(f64, f64, f64)> {
        let a = cc * h.to_radians().cos();
        let b = cc * h.to_radians().sin();
        let (r, g, bb) = oklab_to_lrgb(l, a, b);
        let in_gamut = |v: f64| (-1e-5..=1.0001).contains(&v);
        if in_gamut(r) && in_gamut(g) && in_gamut(bb) {
            Some((r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), bb.clamp(0.0, 1.0)))
        } else {
            None
        }
    };
    let (r, g, b) = try_c(c).unwrap_or_else(|| {
        let (mut lo, mut hi) = (0.0, c);
        for _ in 0..30 {
            let mid = (lo + hi) / 2.0;
            if try_c(mid).is_some() {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        // Chroma 0 is inside sRGB for every L in [0, 1] (guarded above), so
        // `lo` always lands on an in-gamut point.
        try_c(lo).unwrap_or((0.0, 0.0, 0.0))
    });
    Ok(rgb01_to_hex(
        linear_to_srgb(r).clamp(0.0, 1.0),
        linear_to_srgb(g).clamp(0.0, 1.0),
        linear_to_srgb(b).clamp(0.0, 1.0),
    ))
}

fn luminance((r, g, b): (f64, f64, f64)) -> f64 {
    0.2126 * srgb_to_linear(r) + 0.7152 * srgb_to_linear(g) + 0.0722 * srgb_to_linear(b)
}

/// WCAG relative luminance of a 6-digit hex color.
pub fn relative_luminance(hex: &str) -> Result<f64, String> {
    Ok(luminance(hex_rgb01(hex)?))
}

/// The relative luminance of CIE lightness `l_star`.
pub fn luminance_of_lightness(l_star: f64) -> f64 {
    if l_star > 8.0 { ((l_star + 16.0) / 116.0).powi(3) } else { l_star * 27.0 / 24389.0 }
}

/// The CIE lightness of relative luminance `y`.
pub fn lightness_of_luminance(y: f64) -> f64 {
    if y > 216.0 / 24389.0 { 116.0 * y.cbrt() - 16.0 } else { y * 24389.0 / 27.0 }
}

fn contrast_of(a: f64, b: f64) -> f64 {
    let (hi, lo) = if a < b { (b, a) } else { (a, b) };
    (hi + 0.05) / (lo + 0.05)
}

/// The share of `color` that stays when it recedes toward `canvas`: the largest share of
/// the straight sRGB mix (`color-mix(in srgb, color share, canvas)`) whose WCAG contrast
/// against `canvas` is at most `target`. A color already at or below `target` keeps
/// everything (1.0): receding never makes a mark more prominent. The scan runs from the
/// full color down so a mix whose channels move in opposite directions cannot land on a
/// far branch of the contrast curve.
pub fn recede_share(color: &str, canvas: &str, target: f64) -> Result<f64, String> {
    let (mark, ground) = (hex_rgb01(color)?, hex_rgb01(canvas)?);
    let ground_luminance = luminance(ground);
    let at = |share: f64| {
        let mix = |m: f64, g: f64| share * m + (1.0 - share) * g;
        contrast_of(luminance((mix(mark.0, ground.0), mix(mark.1, ground.1), mix(mark.2, ground.2))), ground_luminance)
    };
    if at(1.0) <= target {
        return Ok(1.0);
    }
    const STEPS: u32 = 64;
    let below = (1..=STEPS).map(|i| 1.0 - f64::from(i) / f64::from(STEPS)).find(|&share| at(share) <= target).unwrap_or(0.0);
    let (mut lo, mut hi) = (below, below + 1.0 / f64::from(STEPS));
    for _ in 0..30 {
        let mid = (lo + hi) / 2.0;
        if at(mid) <= target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(lo)
}

/// `wcag_contrast`: WCAG 2.1 contrast ratio between two 6-digit hex colors.
pub fn wcag_contrast(hex_a: &str, hex_b: &str) -> Result<f64, String> {
    Ok(contrast_of(relative_luminance(hex_a)?, relative_luminance(hex_b)?))
}

/// `opacity_for_contrast`: the opacity at which `ink` over `canvas` reaches `target` contrast, so every ink has one apparent
/// strength; an ink that never reaches `target` stays opaque.
pub fn opacity_for_contrast(ink: &str, canvas: &str, target: f64) -> Result<f64, String> {
    let (r, g, b, _) = parse_css_color(ink)?;
    let under = parse_css_color(canvas)?;
    let contrast = |opacity: f64| {
        let painted = composite_over((r, g, b, opacity), under);
        wcag_contrast(&rgb01_to_hex(painted.0, painted.1, painted.2), canvas)
    };
    if contrast(1.0)? <= target {
        return Ok(1.0);
    }
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..12 {
        let middle = (low + high) / 2.0;
        if contrast(middle)? < target {
            low = middle;
        } else {
            high = middle;
        }
    }
    Ok((high * 1000.0).round_ties_even() / 1000.0)
}

/// `ink` when it reads at 4.5:1 on the
/// opaque `fill_canvas`, else black or white, whichever contrasts more. An
/// ink that does not parse or paints nothing is returned as it is.
pub fn ink_on_fill(ink: &str, fill_canvas: &str) -> Result<String, String> {
    let Ok(top) = parse_css_color(ink) else {
        return Ok(ink.to_string());
    };
    if top.3 <= 0.0 {
        return Ok(ink.to_string());
    }
    let (r, g, b, _) = parse_css_color(fill_canvas)?;
    let (r, g, b, _) = composite_over(top, (r, g, b, 1.0));
    if wcag_contrast(&rgb01_to_hex(r, g, b), fill_canvas)? >= 4.5 {
        return Ok(ink.to_string());
    }
    let pole = if is_light_canvas(fill_canvas)? { "#000000" } else { "#ffffff" };
    Ok(pole.to_string())
}

/// `is_light_canvas`: black ink has at least as much contrast against
/// `canvas` as white does. The crossover sits near relative luminance 0.18,
/// not 0.5 — both WCAG quantities are nonlinear.
pub fn is_light_canvas(canvas: &str) -> Result<bool, String> {
    Ok(wcag_contrast("#000000", canvas)? >= wcag_contrast("#ffffff", canvas)?)
}

/// Whether `color` is the board's own hex `style.roles.ink`, which is never moved.
pub fn is_board_ink(color: &str, ink: Option<&str>) -> Result<bool, String> {
    match ink {
        Some(ink) => Ok(parse_css_color(color)? == parse_css_color(ink)?),
        None => Ok(false),
    }
}

/// `ensure_readable_ink`: the closest-to-original OKLCH lightness (hue and
/// chroma held) that clears `min_ratio` against `background`, searching
/// toward each of black and white that clears it and keeping the nearer
/// result. `Err` is Python's `ValueError` when neither pole clears the floor.
pub fn ensure_readable_ink(
    color: &str,
    background: &str,
    min_ratio: f64,
    ink: Option<&str>,
) -> Result<String, String> {
    if is_board_ink(color, ink)? || wcag_contrast(color, background)? >= min_ratio {
        return Ok(color.to_string());
    }
    let black_contrast = wcag_contrast("#000000", background)?;
    let white_contrast = wcag_contrast("#ffffff", background)?;
    let best = black_contrast.max(white_contrast);
    if best < min_ratio {
        return Err(format!(
            "no ink clears {min_ratio}:1 contrast against background {background:?} \
             (best achievable: {best:.2}:1)"
        ));
    }
    let (l, c, h) = hex_to_oklch(color)?;
    let toward = |pole: f64| -> Result<f64, String> {
        let (mut pass_l, mut fail_l) = (pole, l);
        for _ in 0..30 {
            let mid = (pass_l + fail_l) / 2.0;
            if wcag_contrast(&oklch_to_hex(mid, c, h)?, background)? >= min_ratio {
                pass_l = mid;
            } else {
                fail_l = mid;
            }
        }
        Ok(pass_l)
    };
    // Only a pole that clears the floor is searched; when both do, the nearer lightness wins,
    // and the higher-contrast pole on a tie.
    let higher = if is_light_canvas(background)? { 0.0 } else { 1.0 };
    let mut best_l = toward(higher)?;
    let other = 1.0 - higher;
    if black_contrast.min(white_contrast) >= min_ratio {
        let other_l = toward(other)?;
        if (other_l - l).abs() < (best_l - l).abs() {
            best_l = other_l;
        }
    }
    oklch_to_hex(best_l, c, h)
}

/// `colorful_readable_ink`: the most colorful ink in `color`'s hue that clears `min_ratio`
/// against `background`, on the side `ensure_readable_ink` searches. Chroma is capped at
/// `chroma_stretch` times `color`'s own, since a gamut-maximal ink glows (a neon mint on a
/// green band); among equally colorful inks the one closest to `color`'s lightness wins.
pub fn colorful_readable_ink(
    color: &str,
    background: &str,
    min_ratio: f64,
    chroma_stretch: f64,
) -> Result<String, String> {
    if wcag_contrast(color, background)? >= min_ratio {
        return Ok(color.to_string());
    }
    let (l, c, h) = hex_to_oklch(color)?;
    let darken = is_light_canvas(background)?;
    let mut best: Option<(f64, f64, String)> = None;
    for step in 0..=200 {
        let lightness = f64::from(step) / 200.0;
        if (darken && lightness > l) || (!darken && lightness < l) {
            continue;
        }
        let ink = oklch_to_hex(lightness, c * chroma_stretch, h)?;
        if wcag_contrast(&ink, background)? < min_ratio {
            continue;
        }
        let chroma = hex_to_oklch(&ink)?.1;
        let distance = (lightness - l).abs();
        let better = match &best {
            None => true,
            Some((best_chroma, best_distance, _)) => {
                chroma > best_chroma + 1e-3
                    || ((chroma - best_chroma).abs() <= 1e-3 && distance < *best_distance)
            }
        };
        if better {
            best = Some((chroma, distance, ink));
        }
    }
    best.map(|(_, _, ink)| ink).ok_or_else(|| {
        format!("no ink in the hue of {color:?} clears {min_ratio}:1 contrast against background {background:?}")
    })
}

/// Ink for text over a mark painted `fill`: `ink` itself when it keeps `min_ratio`
/// against `fill`, else `ink`'s hue at the nearest lightness that does, else (a
/// mid-luminance fill no lightness of any hue clears) whichever of black and white
/// contrasts more. `ink` and `fill` may be any CSS color; a kept `ink` comes back as given.
pub fn readable_ink_on_fill(ink: &str, fill: &str, min_ratio: f64) -> Result<String, String> {
    let as_hex = |color: &str| {
        let (r, g, b, _) = parse_css_color(color)?;
        Ok::<_, String>(rgb01_to_hex(r, g, b))
    };
    let (ink_hex, fill_hex) = (as_hex(ink)?, as_hex(fill)?);
    if wcag_contrast(&ink_hex, &fill_hex)? >= min_ratio {
        return Ok(ink.to_string());
    }
    if let Ok(adjusted) = ensure_readable_ink(&ink_hex, &fill_hex, min_ratio, None) {
        return Ok(adjusted);
    }
    let pole = if is_light_canvas(&fill_hex)? { "#000000" } else { "#ffffff" };
    Ok(pole.to_string())
}

/// `label_ink`: ink for text painted on `canvas` about a mark of `color` —
/// the dark step away from the canvas (toward `dark_pole` on a light
/// canvas, clamped to darkening only; toward white on a dark one), then
/// `ensure_readable_ink`'s floor at `label_ink_min_contrast`.
pub fn label_ink(color: &str, canvas: &str, ink: Option<&str>) -> Result<String, String> {
    if is_board_ink(color, ink)? {
        return Ok(color.to_string());
    }
    let cfg = color_variants();
    let (r, g, b, _) = parse_css_color(color)?;
    let (l, c, h) = hex_to_oklch(&rgb01_to_hex(r, g, b))?;
    let stepped = if is_light_canvas(canvas)? {
        oklch_to_hex(l.min(l + (cfg.dark_pole - l) * cfg.dark_k), c, h)?
    } else {
        oklch_to_hex(l + (1.0 - l) * cfg.dark_k, c, h)?
    };
    ensure_readable_ink(&stepped, canvas, cfg.label_ink_min_contrast, None)
}

/// A literal tier of `color`, no canvas — OKLCH lightness
/// moved a fraction of the way toward a fixed pole, hue held, chroma scaled,
/// gamut-clipped. `dark`/`deep` never lighten the base.
pub fn variant(color: &str, kind: &str) -> Result<String, String> {
    let cfg = color_variants();
    let (l, c, h) = hex_to_oklch(color)?;
    match kind {
        "light" => {
            // Two competing clamps: under the pale band, at least
            // `light_min_gap` above base; the floor wins, and stops at white.
            let ln = l + (1.0 - l) * cfg.light_k;
            let ln = (ln.min(cfg.pale_l - cfg.light_pale_gap))
                .max(l + cfg.light_min_gap)
                .min(1.0);
            oklch_to_hex(ln, c * cfg.light_chroma, h)
        }
        "dark" => oklch_to_hex(l.min(l + (cfg.dark_pole - l) * cfg.dark_k), c, h),
        "pale" => oklch_to_hex(cfg.pale_l, c * cfg.pale_chroma, h),
        "deep" => oklch_to_hex(l.min(l + (cfg.deep_pole - l) * cfg.deep_k), c, h),
        other => Err(format!(
            "unknown variant {other:?}; expected one of {}",
            VARIANT_WORDS.join(", ")
        )),
    }
}

/// `color` moved toward `canvas` in OKLCH, hue held, until its WCAG contrast against the canvas
/// is the color's own raised to `k`: a mark that keeps a set share of its bar's contrast, on
/// light and dark canvases alike, and orders two colors as their bars order.
pub fn recede(color: &str, canvas: &str, k: f64) -> Result<String, String> {
    let (l, c, h) = hex_to_oklch(color)?;
    let (l_canvas, _, _) = hex_to_oklch(canvas)?;
    let target = wcag_contrast(color, canvas)?.powf(k);
    let toward = |s: f64| oklch_to_hex(l + (l_canvas - l) * s, c * (1.0 - s), h);
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..30 {
        let mid = (lo + hi) / 2.0;
        if wcag_contrast(&toward(mid)?, canvas)? > target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    toward(lo)
}

/// `ink_canvas`: composite `layers` top-down (`layers[0]` on top) into one
/// opaque hex. A layer that doesn't parse contributes nothing, like a fully
/// transparent one. `Err` when the result is still not opaque — unreachable
/// through authoring, since every caller's bottom layer is a theme canvas.
pub fn ink_canvas(layers: &[&str]) -> Result<String, String> {
    let mut composited: Rgba = (0.0, 0.0, 0.0, 0.0);
    for layer in layers.iter().rev() {
        if let Ok(parsed) = parse_css_color(layer) {
            composited = composite_over(parsed, composited);
        }
    }
    if composited.3 < 1.0 - 1e-9 {
        return Err("theme canvas must be opaque".to_string());
    }
    Ok(rgb01_to_hex(composited.0, composited.1, composited.2))
}

/// `mark_ink`: `label_ink` for one mark color. A token or bare identifier
/// that is not already a real color defers (passes through) for the
/// palette-spec validator to judge; anything unparseable or fully
/// transparent has no ink to derive and passes through unchanged too.
pub fn mark_ink(color: &str, canvas: &str, ink: Option<&str>) -> Result<String, String> {
    let lowered = color.trim().to_lowercase();
    let is_real_color = matches!(lowered.as_str(), "transparent" | "none")
        || is_sanitizable_color(color)
        || css_named_color_to_hex(color).is_some();
    if !is_real_color && is_deferred_color_reference(color) {
        return Ok(color.to_string());
    }
    let Ok((r, g, b, a)) = parse_css_color(color) else {
        return Ok(color.to_string());
    };
    if a <= 0.0 || is_board_ink(color, ink)? {
        return Ok(color.to_string());
    }
    label_ink(&rgb01_to_hex(r, g, b), canvas, ink)
}

#[cfg(test)]
mod tests {

    /// A tint of a hued ink on a canvas of another hue keeps the ink's hue and the straight mix's lightness; a straight mix
    /// across the two hues goes gray in the middle.
    #[test]
    fn a_hued_inks_tint_keeps_its_hue_where_a_straight_mix_goes_gray() {
        let (canvas, ink) = ("#fefcf9", "#1f3a5f");
        let (_, ink_c, ink_h) = hex_to_oklch(ink).unwrap();
        for t in [0.25, 0.5, 0.75] {
            let (l, c, h) = hex_to_oklch(&ink_tint(canvas, ink, t).unwrap()).unwrap();
            let (straight_l, straight_c, _) = hex_to_oklch(&lin_mix(canvas, ink, t).unwrap()).unwrap();
            assert!((l - straight_l).abs() < 0.01, "t={t}: lightness {l} is the straight mix's {straight_l}");
            assert!((h - ink_h).abs() < 8.0, "t={t}: hue {h} is the ink's {ink_h}");
            assert!(c > straight_c && c < ink_c, "t={t}: chroma {c} rises past the straight mix's {straight_c}, short of the ink's {ink_c}");
        }
        assert_eq!(ink_tint(canvas, ink, 0.0).unwrap(), canvas);
        assert_eq!(ink_tint(canvas, ink, 1.0).unwrap(), ink);
    }

    /// An ink with no hue (black, gray) has none to keep: its tints are the straight mix.
    #[test]
    fn a_neutral_inks_tint_is_the_straight_mix() {
        assert_eq!(ink_tint("#fefcf9", "#1a1a1a", 0.4).unwrap(), lin_mix("#fefcf9", "#1a1a1a", 0.4).unwrap());
    }

    /// Pinned against recorded answers of `opacity_for_contrast`.
    #[test]
    fn an_ink_lands_at_the_target_contrast_and_a_pale_one_stays_opaque() {
        for (ink, canvas, target, want) in [
            ("#284980", "#ffffff", 1.5, 0.239),
            ("#a16723", "#ffffff", 1.3, 0.207),
            ("#ffffff", "#1a1a1a", 1.4, 0.116),
            ("#eeeeee", "#ffffff", 1.5, 1.0),
        ] {
            assert_eq!(opacity_for_contrast(ink, canvas, target).unwrap(), want, "{ink} on {canvas}");
        }
    }
    #[test]
    fn label_ink_reads_any_css_color_as_its_hex() {
        assert_eq!(super::label_ink("rgb(40, 73, 128)", "#ffffff", None).unwrap(), super::label_ink("#284980", "#ffffff", None).unwrap());
    }
    #[test]
    fn readable_ink_on_fill_keeps_ink_that_already_reads() {
        assert_eq!(super::readable_ink_on_fill("#ffffff", "#1a1a1a", 4.5).unwrap(), "#ffffff");
    }

    #[test]
    fn readable_ink_on_fill_moves_unreadable_ink_to_a_readable_lightness_of_its_hue() {
        let ink = super::readable_ink_on_fill("#ffffff", "#f0f0f0", 4.5).unwrap();
        assert_ne!(ink, "#ffffff");
        assert!(super::wcag_contrast(&ink, "#f0f0f0").unwrap() >= 4.5);
    }

    #[test]
    fn readable_ink_on_fill_takes_the_better_pole_when_no_ink_reaches_the_floor() {
        // Mid-gray: neither black nor white reaches 6:1.
        let ink = super::readable_ink_on_fill("#808080", "#777777", 6.0).unwrap();
        let (black, white) = (super::wcag_contrast("#000000", "#777777").unwrap(), super::wcag_contrast("#ffffff", "#777777").unwrap());
        assert!(black.max(white) < 6.0);
        assert_eq!(ink, if black >= white { "#000000" } else { "#ffffff" });
    }

    #[test]
    fn readable_ink_on_fill_reads_any_css_color() {
        assert_eq!(super::readable_ink_on_fill("white", "rgb(10, 10, 10)", 4.5).unwrap(), "white");
    }
    #[test]
    fn a_bare_word_naming_no_color_is_unknown() {
        for known in ["white", "RebeccaPurple", "transparent", "none", "currentColor", "by_tone", "_column"] {
            assert!(!super::is_unknown_color_name(known), "{known}");
        }
        for unknown in ["accent", "nonsense", "my-color"] {
            assert!(super::is_unknown_color_name(unknown), "{unknown}");
        }
        for not_a_name in ["#fff", "chrome[3]", "rgb(1, 2, 3)", ""] {
            assert!(!super::is_unknown_color_name(not_a_name), "{not_a_name}");
        }
    }

    use super::*;

    // Every expected value below is the Python engine's own output for the
    // same input (the Python palette resolver's, frozen here), captured
    // when this rung was ported.

    #[test]
    fn label_ink_matches_python_on_light_and_dark_canvases() {
        let cases = [
            ("#40639c", "#ffffff", "#284980"),
            ("#779bc9", "#ffffff", "#4d709b"),
            ("#40639c", "#222222", "#6b90cc"),
            ("#e0e0e0", "#ffffff", "#777676"),
            ("#101010", "#161616", "#7f7f7e"),
            ("#a16723", "#FAF7F0", "#7c4900"),
            ("#ffffff", "#ffffff", "#777676"),
            ("#000000", "#000000", "#757474"),
        ];
        for (color, canvas, expected) in cases {
            assert_eq!(
                label_ink(color, canvas, None).unwrap(),
                expected,
                "{color} on {canvas}"
            );
        }
    }

    #[test]
    fn a_band_name_on_a_mid_green_band_keeps_its_green_at_the_floor() {
        let band = "#608470";
        let ink = colorful_readable_ink(band, band, 3.0, 1.5).unwrap();
        let (_, c, h) = hex_to_oklch(&ink).unwrap();
        let (l_band, c_band, h_band) = hex_to_oklch(band).unwrap();
        assert!(wcag_contrast(&ink, band).unwrap() >= 3.0, "{ink}");
        assert!(hex_to_oklch(&ink).unwrap().0 < l_band, "{ink} stays on the dark side");
        assert!(c > c_band, "{ink} chroma {c} is at least the band's {c_band}");
        assert!((h - h_band).abs() < 3.0, "{ink} keeps the band's hue");
    }

    #[test]
    fn a_band_name_ink_never_glows_past_its_chroma_stretch() {
        for band in ["#608470", "#40639c", "#779bc9", "#775770", "#d49656"] {
            let ink = colorful_readable_ink(band, band, 3.0, 1.5).unwrap();
            let c_band = hex_to_oklch(band).unwrap().1;
            assert!(hex_to_oklch(&ink).unwrap().1 <= c_band * 1.5 + 0.005, "{band} -> {ink}");
            assert!(wcag_contrast(&ink, band).unwrap() >= 3.0, "{band} -> {ink}");
        }
    }

    #[test]
    fn a_floor_no_ink_can_clear_is_an_error() {
        assert!(colorful_readable_ink("#777777", "#777777", 21.5, 1.5).is_err());
    }

    fn mixed_contrast(color: &str, canvas: &str, share: f64) -> f64 {
        let (m, g) = (hex_rgb01(color).unwrap(), hex_rgb01(canvas).unwrap());
        let mix = |a: f64, b: f64| share * a + (1.0 - share) * b;
        contrast_of(luminance((mix(m.0, g.0), mix(m.1, g.1), mix(m.2, g.2))), luminance(g))
    }

    #[test]
    fn a_receded_color_lands_on_the_target_contrast_on_light_and_dark_canvases() {
        for canvas in ["#ffffff", "#faf7f0", "#161616", "#0b0b0f"] {
            for color in ["#0073c2", "#d55e00", "#009e73", "#cc79a7", "#f0e442", "#000000"] {
                let share = recede_share(color, canvas, 1.5).unwrap();
                let contrast = mixed_contrast(color, canvas, share);
                if share < 1.0 {
                    assert!((contrast - 1.5).abs() < 0.01, "{color} on {canvas}: {contrast}");
                } else {
                    assert!(contrast <= 1.5, "{color} on {canvas}: {contrast}");
                }
            }
        }
    }

    #[test]
    fn a_color_already_at_or_below_the_target_is_left_alone() {
        assert_eq!(recede_share("#f4f4f4", "#ffffff", 1.5).unwrap(), 1.0);
        assert_eq!(recede_share("#1c1c1c", "#161616", 1.5).unwrap(), 1.0);
        assert_eq!(recede_share("#ffffff", "#ffffff", 1.5).unwrap(), 1.0);
    }

    #[test]
    fn a_dark_canvas_recedes_a_saturated_mark_further_than_a_fixed_blend_would() {
        // A fixed 70% blend leaves a saturated blue far above 1.5:1 on a near-black canvas.
        let share = recede_share("#0073c2", "#161616", 1.5).unwrap();
        assert!(share < 0.5, "{share}");
    }

    #[test]
    fn ink_on_fill_keeps_a_readable_ink_and_flips_one_that_is_not() {
        assert_eq!(ink_on_fill("#222222", "#dbeafe").unwrap(), "#222222");
        assert_eq!(ink_on_fill("#222222", "#17324d").unwrap(), "#ffffff");
        assert_eq!(ink_on_fill("#EDEFF2", "#dbeafe").unwrap(), "#000000");
        // A translucent ink is judged as it lands on the fill.
        assert_eq!(ink_on_fill("rgba(0, 0, 0, 0.2)", "#ffffff").unwrap(), "#000000");
        assert_eq!(ink_on_fill("var(--ink)", "#17324d").unwrap(), "var(--ink)");
    }

    #[test]
    fn ink_canvas_composites_every_css_form_and_skips_the_unreadable() {
        assert_eq!(
            ink_canvas(&["rgba(0, 0, 0, 0.2)", "#ffffff"]).unwrap(),
            "#cccccc"
        );
        assert_eq!(
            ink_canvas(&["rgba(255 0 0 / 50%)", "#222222"]).unwrap(),
            "#901111"
        );
        assert_eq!(ink_canvas(&["transparent", "#FAF7F0"]).unwrap(), "#faf7f0");
        assert_eq!(
            ink_canvas(&["hsl(220, 60%, 50%)", "#fff"]).unwrap(),
            "#3366cc"
        );
        assert_eq!(ink_canvas(&["rebeccapurple", "#fff"]).unwrap(), "#663399");
        // CSS Color 4's own worked example: one color in each CIE spelling.
        for cie in [
            "lab(29.2345% 39.3825 20.0664)",
            "lch(29.2345% 44.2 27)",
            "oklab(40.101% 0.1147 0.0453)",
            "oklch(40.101% 0.12332 21.555)",
            "OKLCH(0.40101 30.83% 21.555deg)",
        ] {
            assert_eq!(ink_canvas(&[cie, "#fff"]).unwrap(), "#7d2329", "{cie}");
        }
        assert_eq!(ink_canvas(&["oklch(30% 0 none / 50%)", "#ffffff"]).unwrap(), "#969696");
        assert_eq!(ink_canvas(&["var(--ink)", "#fff"]).unwrap(), "#ffffff");
        assert_eq!(ink_canvas(&["#8888", "#ffffff"]).unwrap(), "#c0c0c0");
        assert_eq!(
            ink_canvas(&["rgb(50 %, 0, 0)", "#ffffff"]).unwrap(),
            "#800000"
        );
        assert_eq!(
            ink_canvas(&["rgba(0, 0, 0, 0.5)"]).unwrap_err(),
            "theme canvas must be opaque"
        );
    }

    #[test]
    fn is_light_canvas_pivots_near_luminance_0_18_not_0_5() {
        assert!(is_light_canvas("#808080").unwrap());
        assert!(is_light_canvas("#767676").unwrap());
        assert!(!is_light_canvas("#595959").unwrap());
        assert!(!is_light_canvas("#161616").unwrap());
        assert!(is_light_canvas("#FAF7F0").unwrap());
    }

    #[test]
    fn recede_keeps_the_share_k_of_the_contrast_on_light_and_dark_canvases() {
        for canvas in ["#ffffff", "#161616"] {
            let bar = if canvas == "#ffffff" { "#3164a3" } else { "#779bc9" };
            let bar_contrast = wcag_contrast(bar, canvas).unwrap();
            for k in [0.25, 0.5, 0.75] {
                let got = wcag_contrast(&recede(bar, canvas, k).unwrap(), canvas).unwrap();
                let want = bar_contrast.powf(k);
                assert!((got / want - 1.0).abs() < 0.01, "{canvas} k={k}: {got} against {want}");
            }
        }
    }

    #[test]
    fn recede_holds_hue_and_runs_from_the_canvas_to_the_color() {
        let (_, _, hue) = hex_to_oklch("#3164a3").unwrap();
        let (_, _, receded_hue) = hex_to_oklch(&recede("#3164a3", "#ffffff", 0.5).unwrap()).unwrap();
        assert!((hue - receded_hue).abs() < 3.0, "{hue} against {receded_hue}");
        let faint = wcag_contrast(&recede("#3164a3", "#ffffff", 0.01).unwrap(), "#ffffff").unwrap();
        assert!(faint < 1.05, "k near 0 approaches the canvas: {faint}");
        let whole = wcag_contrast(&recede("#3164a3", "#ffffff", 1.0).unwrap(), "#ffffff").unwrap();
        let bar = wcag_contrast("#3164a3", "#ffffff").unwrap();
        assert!((whole / bar - 1.0).abs() < 0.01, "k = 1 keeps the color: {whole} against {bar}");
    }

    #[test]
    fn recede_keeps_the_order_of_two_colors() {
        let dark = recede("#1f3f6e", "#ffffff", 0.5).unwrap();
        let light = recede("#779bc9", "#ffffff", 0.5).unwrap();
        assert!(wcag_contrast(&dark, "#ffffff").unwrap() > wcag_contrast(&light, "#ffffff").unwrap());
    }

    /// Recorded from `colors.opacity_for_contrast` over a white canvas at the contrast of `#e5e5e5`, and a dark one at `#333333`'s.
    #[test]
    fn opacity_for_contrast_matches_the_python_solve() {
        let target = wcag_contrast("#e5e5e5", "#ffffff").unwrap();
        for (ink, want) in [("#3366cc", 0.167), ("#cc3333", 0.155), ("#ffee00", 1.0), ("#222222", 0.115)] {
            assert_eq!(opacity_for_contrast(ink, "#ffffff", target).unwrap(), want, "{ink}");
        }
        let dark = wcag_contrast("#333333", "#1a1a1a").unwrap();
        assert_eq!(opacity_for_contrast("#3366cc", "#1a1a1a", dark).unwrap(), 0.323);
    }

    #[test]
    fn ensure_readable_ink_nudges_toward_the_higher_contrast_pole() {
        assert_eq!(
            ensure_readable_ink("#777777", "#ffffff", 4.5, None).unwrap(),
            "#777676"
        );
        assert_eq!(
            ensure_readable_ink("#777777", "#161616", 4.5, None).unwrap(),
            "#7f7f7e"
        );
        assert_eq!(
            ensure_readable_ink("#000000", "#ffffff", 4.5, None).unwrap(),
            "#000000"
        );
        assert!(ensure_readable_ink("#777777", "#808080", 6.0, None)
            .unwrap_err()
            .starts_with("no ink clears 6:1 contrast"));
    }

    #[test]
    fn the_board_ink_is_used_as_set_on_any_canvas() {
        for canvas in ["#fefcf9", "#161616"] {
            for ink in ["#1F3A68", "#c9d4ea"] {
                assert_eq!(label_ink(ink, canvas, Some(ink)).unwrap(), ink, "{ink} on {canvas}");
                assert_eq!(ensure_readable_ink(ink, canvas, 4.5, Some(&ink.to_lowercase())).unwrap(), ink);
                assert_eq!(mark_ink(ink, canvas, Some(ink)).unwrap(), ink);
            }
        }
        assert_ne!(label_ink("#1f3a68", "#161616", None).unwrap(), "#1f3a68", "a color that is not the ink still lifts");
        assert_ne!(label_ink("#1f3a68", "#161616", Some("#c9d4ea")).unwrap(), "#1f3a68");
    }

    #[test]
    fn ensure_readable_ink_takes_the_nearer_lightness_when_both_poles_clear_the_floor() {
        // Black contrasts more with this blue, but the orange is nearer 3:1 lightening.
        let bg = "#0073ff";
        assert!(wcag_contrast("#000000", bg).unwrap() > wcag_contrast("#ffffff", bg).unwrap());
        let ink = ensure_readable_ink("#fe6703", bg, 3.0, None).unwrap();
        assert!(wcag_contrast(&ink, bg).unwrap() >= 3.0);
        assert!(hex_to_oklch(&ink).unwrap().0 > hex_to_oklch("#fe6703").unwrap().0, "{ink}");
    }

    #[test]
    fn mark_ink_defers_tokens_and_passes_the_unreadable_through() {
        let w = "#ffffff";
        let cases = [
            ("category[2]", "category[2]"),
            ("white", "#777676"),
            ("transparent", "transparent"),
            ("rgba(64,99,156,0.5)", "#284980"),
            ("var(--ink)", "var(--ink)"),
            ("currentColor", "currentColor"),
            ("#40639C", "#284980"),
            ("#468", "#2c4d6d"),
            ("  #40639c  ", "#284980"),
            ("none", "none"),
            ("dbt-grays.11", "dbt-grays.11"),
            ("Not A Color", "Not A Color"),
            ("rgb(64 99 156 / 0%)", "rgb(64 99 156 / 0%)"),
            ("rgb(50 %, 20 %, 0)", "#652600"),
            ("white\n", "white\n"),
            ("#fff\n", "#777676"),
        ];
        for (color, expected) in cases {
            assert_eq!(mark_ink(color, w, None).unwrap(), expected, "{color:?}");
        }
    }

    #[test]
    fn oklch_round_trip_matches_python_arithmetic() {
        let (l, c, h) = hex_to_oklch("#40639c").unwrap();
        assert!((l - 0.5003447109415566).abs() < 1e-12);
        assert!((c - 0.10015198855610985).abs() < 1e-12);
        assert!((h - 259.73540424734495).abs() < 1e-9);
        assert_eq!(oklch_to_hex(0.5, 0.3, 250.0).unwrap(), "#0065b0");
        assert_eq!(oklch_to_hex(0.86, 0.05, 100.0).unwrap(), "#d8d2ad");
        assert!(oklch_to_hex(1.2, 0.0, 0.0).is_err());
    }

    #[test]
    fn parse_css_color_refuses_a_cie_function_it_cannot_read() {
        for bad in ["lab(50%, 10, 10)", "oklch(0.5 0.1 1turn)", "lch(50 10)", "oklab(x 0 0)", "color(srgb 1 0 0)"] {
            assert!(parse_css_color(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn parse_css_color_rejects_mixed_and_malformed_function_bodies() {
        assert!(parse_css_color("rgb(1, 2, 3 / 0.5)")
            .unwrap_err()
            .contains("comma syntax"));
        assert!(parse_css_color("hsl(220, 60, 50%)")
            .unwrap_err()
            .contains("not a percentage"));
        assert!(parse_css_color("rgb(nan, 0, 0)")
            .unwrap_err()
            .contains("not a finite"));
        assert_eq!(parse_css_color("rgb(1_0, 0, 0)").unwrap().0, 10.0 / 255.0);
        assert!(parse_css_color("rgb(_10, 0, 0)").is_err());
        assert_eq!(
            parse_css_color("rgb(50 %, 0, 0)").unwrap(),
            (0.5, 0.0, 0.0, 1.0)
        );
        let (r, g, b, _) = parse_css_color("hsl(220 deg, 60%, 50%)").unwrap();
        assert_eq!(rgb01_to_hex(r, g, b), "#3366cc");
        let (r, g, b, a) = parse_css_color("HSL(220DEG 60% 50%)").unwrap();
        assert_eq!((rgb01_to_hex(r, g, b), a), ("#3366cc".to_string(), 1.0));
    }

    /// The four tiers of `variant(hex, kind)`, pinned against the recorded output: `dark`/`deep`
    /// never lighten, `light` clamps at white, `pale` lands on one flat band whatever the base.
    #[test]
    fn variant_matches_python_on_the_four_tiers() {
        for (base, expected) in [
            ("#0073c2", ["#005592", "#6c9dce", "#b9d4f0", "#00345d"]),
            ("#ffffff", ["#b1b1b1", "#ffffff", "#d1d1d1", "#444444"]),
            ("#101010", ["#101010", "#4d4d4d", "#d1d1d1", "#101010"]),
            ("#f4d35e", ["#b29300", "#f1df9f", "#dbd1b0", "#4d3e00"]),
        ] {
            for (kind, want) in VARIANT_WORDS.iter().zip(expected) {
                assert_eq!(variant(base, kind).unwrap(), want, "{base}.{kind}");
            }
        }
    }

    #[test]
    fn an_unknown_variant_kind_is_an_error() {
        assert!(variant("#0073c2", "darker").is_err());
    }

    /// `_COLOR_TOKEN_PATTERN`: an optional trailing variant word on either
    /// form — the four literal words only, never an arbitrary third segment.
    #[test]
    fn a_trailing_variant_word_is_part_of_the_token_shape() {
        for token in [
            "category.blue.dark",
            "category[2].dark",
            "vivid-10.3.pale",
            "chrome[11].deep",
            "category[2].light",
        ] {
            assert!(is_color_token(token), "{token}");
        }
        for token in ["category.blue.darker", "a.b.c", "category[2].dark.dark"] {
            assert!(!is_color_token(token), "{token}");
        }
    }
}

#[cfg(test)]
mod fast_path_tests {
    use super::*;

    const SAMPLES: &[&str] = &[
        "", "#fff", "#ffffff", "#ffffffff", "red", "Red", "RED", "transparent", "none", "currentcolor", "by_tone", "_col", "col-umn",
        "dbt-grays.8", "dbt-grays.8.dark", "chrome[10]", "chrome[10].light", "chrome[x]", "chrome[]", "a.b", "a.", ".a", "[1]", "1a.b",
        "ink", "accent", "info.solid-hover", "single_series[2]", "theme.background", "theme.series", "rgb(1, 2, 3)", "oklch(0.5 0.1 20)",
        "red\n", "red\n\n", "\n", "a.b\n", "a[1]\n", "a.b.dark\n", "é", "aé", "a b", "a-b_c9", "9a", "-a", "a-", "A_",
    ];

    /// The pre-checks and the hand-written identifier scan agree with the patterns they stand in front of.
    #[test]
    fn the_fast_paths_agree_with_the_patterns() {
        let ident = Regex::new(r"^[A-Za-z_][A-Za-z0-9_-]*\n?$").unwrap();
        for s in SAMPLES {
            assert_eq!(is_color_token(s), color_token_re().is_match(s), "token {s:?}");
            assert_eq!(is_identifier(s), ident.is_match(s), "identifier {s:?}");
        }
    }
}
