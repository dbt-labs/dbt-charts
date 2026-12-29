//! The one text measurer: every run shaped (GPOS kerning) in the face the
//! browser paints it with, at its painted size, weight and style.
//!
//! The painted face is the served `@font-face` the CSS stack selects
//! (`dbt_charts.core.fonts.FONT_REGISTRY`, the rows with a web file): a
//! variable face instanced at the requested `wght`, the italic file when the
//! family ships one and the upright otherwise (the browser slants the upright,
//! which keeps its advances). Each code point is set in the first face of the
//! stack that maps it (joiners and variation selectors stay with the code
//! point before them). Shaping is HarfBuzz's, through its rustybuzz port;
//! ascent and descent are the face's own vertical metrics (OS/2 typo metrics
//! when the face asks for them, else hhea), at the instance.

use std::path::Path;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::fonts::FontFile;

use rustybuzz::Face;
use sha2::{Digest, Sha256};

/// (CSS family, italic, file). One served face per family and style.
const PAINTED_FACES: &[(&str, bool, &str)] = &[
    ("Inter Variable", false, "InterVariable.ttf"),
    ("Inter Variable", true, "InterVariable-Italic.ttf"),
    ("Source Serif 4", false, "SourceSerif4Variable.ttf"),
    ("Source Serif 4", true, "SourceSerif4-Italic.ttf"),
    ("Noto Emoji", false, "NotoEmoji-Regular.ttf"),
    ("Source Code Pro", false, "SourceCodePro-Regular.ttf"),
];

/// The files a [`FontBook`] cannot be built without: one per painted face.
pub fn painted_files() -> impl Iterator<Item = &'static str> {
    PAINTED_FACES.iter().map(|(_, _, file)| *file)
}

/// What a stack naming no served text face measures in.
const DEFAULT_SANS: &str = "Inter Variable";

/// The served face that draws emoji alone.
const EMOJI_FAMILY: &str = "Noto Emoji";

fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase()
}

/// How a run paints: the CSS `font-family` stack, size in px, numeric
/// `font-weight` (`None`: each face's own default instance, how Python measures a weight naming no
/// axis value such as `semibold`), and whether `font-style` is italic.
#[derive(Clone, Copy, Debug)]
pub struct Font<'a> {
    pub family: &'a str,
    pub size: f64,
    pub weight: Option<f32>,
    pub italic: bool,
    /// OpenType feature tags (`tnum`, `onum`) turned on for the run, as `font-feature-settings`
    /// paints them. A tag the face lacks does nothing; a malformed tag is an error.
    pub features: &'a [String],
}

/// A measured run, in px: the advance, and the largest ascent above and
/// descent below the baseline (both positive) among the stack's first face and
/// every face the run uses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    pub advance: f64,
    pub ascent: f64,
    pub descent: f64,
}

pub struct FontBook {
    /// Every `.ttf` the host handed over, by normalized stem (sorted): the faces [`Self::stack_file`]
    /// resolves among, the Python measurer's set.
    files: Vec<File>,
    /// Indexed like `PAINTED_FACES`: the index into `files` of each painted face.
    painted: Vec<usize>,
    /// Painted faces parsed and instanced once per (face, authored weight): parsing builds the
    /// GSUB lookup tables, which dominated a board's draw when every `run` redid it.
    instances: Mutex<Instances>,
    /// Shaped runs by a SHA-256 of their complete input (see [`run_key`]): a board sets the same axis
    /// labels once per panel, and shaping dominated a faceted draw. The book is shared by every render
    /// of the process, so the memo keeps no caller text, only a digest and a `Run`; at [`RUN_MEMO_CAP`]
    /// entries of that fixed size it is cleared.
    runs: Mutex<HashMap<RunKey, Run>>,
}

type RunKey = [u8; 32];

const RUN_MEMO_CAP: usize = 4096;

/// The digest a run is memoized under. `Font` is destructured whole, so a field it gains does not compile
/// until the digest covers it; every input of `shape` is the text, the `Font` and the immutable book.
fn run_key(text: &str, font: &Font) -> RunKey {
    let Font { family, size, weight, italic, features } = *font;
    digest(text, family, size, weight, italic, features)
}

fn digest(text: &str, family: &str, size: f64, weight: Option<f32>, flag: bool, features: &[String]) -> RunKey {
    let mut digest = Sha256::new();
    for part in [text, family] {
        digest.update((part.len() as u64).to_le_bytes());
        digest.update(part.as_bytes());
    }
    digest.update(size.to_bits().to_le_bytes());
    match weight {
        Some(w) => digest.update([&[1][..], &w.to_bits().to_le_bytes()].concat()),
        None => digest.update([0]),
    }
    digest.update([flag as u8]);
    for feature in features {
        digest.update((feature.len() as u64).to_le_bytes());
        digest.update(feature.as_bytes());
    }
    digest.finalize().into()
}

/// `compute`'s value under `key`, computed once: an error is returned and not memoized, and at [`RUN_MEMO_CAP`]
/// entries the memo is cleared.
fn memoized<T: Copy>(memo: &Mutex<HashMap<RunKey, T>>, key: RunKey, compute: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    if let Some(hit) = memo.lock().unwrap().get(&key) {
        return Ok(*hit);
    }
    let value = compute()?;
    let mut memo = memo.lock().unwrap();
    if memo.len() >= RUN_MEMO_CAP {
        memo.clear();
    }
    memo.insert(key, value);
    Ok(value)
}

/// Instanced faces by (painted face, authored weight bits).
type Instances = HashMap<(usize, Option<u32>), Arc<Instance>>;

type Plans = HashMap<(rustybuzz::Direction, rustybuzz::Script, Vec<String>), Arc<rustybuzz::ShapePlan>>;

/// A parsed face and the font file whose bytes it reads.
struct Instance {
    // Declared first so it drops before `_file`.
    face: Face<'static>,
    _file: Arc<FontFile>,
    /// Shape plans by (direction, script, carried features): rustybuzz compiles one per `shape` call otherwise.
    plans: Mutex<Plans>,
}

impl FontBook {
    /// The shape plans compiled so far, across every instanced face.
    #[cfg(test)]
    fn plan_count(&self) -> usize {
        self.instances.lock().unwrap().values().map(|instance| instance.plans.lock().unwrap().len()).sum()
    }
}

/// A font file: its normalized stem and the file the host handed over.
struct File {
    stem: String,
    file: Arc<FontFile>,
}

impl FontBook {
    /// A book of the font files `files` (file name and bytes), which the host reads and owns: the
    /// book does no I/O. Every painted face must be among them and parse, so a book never measures
    /// with a face missing; any other `.ttf` is a shipped face of the Python measurer. A name
    /// that is not a `.ttf` is skipped.
    pub fn from_files(files: impl IntoIterator<Item = (String, Vec<u8>)>) -> Result<Self, String> {
        let mut files: Vec<File> = files
            .into_iter()
            .filter_map(|(name, bytes)| {
                let stem = name.strip_suffix(".ttf")?;
                Some(File { stem: normalize(stem), file: Arc::new(FontFile::new(name, bytes)) })
            })
            .collect();
        files.sort_by(|a, b| a.stem.cmp(&b.stem).then_with(|| a.file.name.cmp(&b.file.name)));
        let painted = PAINTED_FACES
            .iter()
            .map(|(_, _, file)| {
                let at = files.iter().position(|f| f.file.name == *file).ok_or_else(|| format!("font {file}: not handed to the book"))?;
                ttf_parser::Face::parse(files[at].file.bytes(), 0).map_err(|e| format!("font {file}: {e}"))?;
                Ok(at)
            })
            .collect::<Result<_, String>>()?;
        Ok(FontBook { files, painted, instances: Mutex::default(), runs: Mutex::default() })
    }

    /// A book of every `.ttf` of `dir`, read now: a host convenience over [`Self::from_files`].
    pub fn load_dir(dir: &Path) -> Result<Self, String> {
        let mut files = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(|e| format!("font {}: {e}", dir.display()))?.flatten() {
            let path = entry.path();
            let (Some(name), Some("ttf")) = (path.file_name().and_then(|s| s.to_str()), path.extension().and_then(|e| e.to_str())) else {
                continue;
            };
            let bytes = std::fs::read(&path).map_err(|e| format!("font {}: {e}", path.display()))?;
            files.push((name.to_string(), bytes));
        }
        Self::from_files(files)
    }

    /// The bytes of painted face `i` (an index into `PAINTED_FACES`).
    fn painted_bytes(&self, i: usize) -> &[u8] {
        self.files[self.painted[i]].file.bytes()
    }

    /// The file of the face Python's `FontBook::face_for` picks for a CSS family list: only the
    /// first entry names the face, matched against the shipped stems (exact, then a prefix with
    /// "regular" or "variable" after it, then any prefix, then containment, the first of the sorted
    /// stems winning a tie), else the body face. A caller instances its measurers at its own weights.
    pub fn stack_file(&self, family_list: &str) -> &Arc<FontFile> {
        &self.files[self.stack_index(family_list)].file
    }

    fn stack_index(&self, family_list: &str) -> usize {
        let primary = family_list.split(',').next().unwrap_or_default();
        self.match_shipped(primary)
            .or_else(|| self.match_shipped(DEFAULT_SANS))
            .expect("the body face is a shipped file")
    }

    /// The mdsvg measurer of the face [`Self::stack_file`] picks for `family_list`: the one
    /// `font_measure.py`'s reservation composition measures a glyph's advance through.
    pub fn stack_measurer(&self, family_list: &str) -> Arc<crate::fonts::FontMeasurer> {
        self.stack_measurer_at(family_list, None)
    }

    /// [`Self::stack_measurer`] instanced at `weight` when given: `get_weighted_font_measurer`.
    pub fn stack_measurer_at(&self, family_list: &str, weight: Option<f32>) -> Arc<crate::fonts::FontMeasurer> {
        self.stack_file(family_list).measurer(0, weight)
    }

    fn match_shipped(&self, family: &str) -> Option<usize> {
        let f = normalize(family);
        if f.is_empty() || f == "systemui" || f == "sansserif" || f == "serif" {
            return None;
        }
        let mut best: Option<(u8, usize)> = None;
        for (i, File { stem: n, .. }) in self.files.iter().enumerate() {
            let score = if *n == f {
                0
            } else if n.starts_with(&f)
                && (n[f.len()..].contains("regular") || n[f.len()..].contains("variable"))
            {
                1
            } else if n.starts_with(&f) {
                2
            } else if n.contains(f.as_str()) || f.contains(n.as_str()) {
                3
            } else {
                continue;
            };
            if best.is_none_or(|(s, _)| score < s) {
                best = Some((score, i));
            }
        }
        best.map(|(_, i)| i)
    }

    /// The served faces `font.family` lists, in order, an alias as its family; an entry the book does
    /// not serve (a system font, a generic keyword) is skipped, since its
    /// metrics are unreadable here. A stack naming no served text face measures its text as
    /// Inter, as Python does: the emoji face draws emoji alone.
    fn stack(&self, font: &Font) -> Result<Vec<Arc<Instance>>, String> {
        let mut faces = Vec::new();
        let served = |name: &str| {
            let face = |italic: bool| {
                PAINTED_FACES
                    .iter()
                    .position(|(family, i, _)| family.eq_ignore_ascii_case(name) && *i == italic)
            };
            face(font.italic).or_else(|| face(false))
        };
        let mut text_face = false;
        for entry in font.family.split(',') {
            let name = crate::weighted::aliased(entry.trim().trim_matches(|c| c == '\'' || c == '"'));
            if let Some(i) = served(name) {
                text_face |= PAINTED_FACES[i].0 != EMOJI_FAMILY;
                faces.push(self.instance(i, font.weight)?);
            }
        }
        if !text_face {
            let inter = served(DEFAULT_SANS).expect("the default sans is a painted face");
            faces.push(self.instance(inter, font.weight)?);
        }
        Ok(faces)
    }

    /// Face `i` instanced at `weight`, clamped to its `wght` axis; a face
    /// with no `wght` axis paints every weight with its one instance.
    fn instance(&self, i: usize, weight: Option<f32>) -> Result<Arc<Instance>, String> {
        let key = (i, weight.map(f32::to_bits));
        if let Some(hit) = self.instances.lock().unwrap().get(&key) {
            return Ok(hit.clone());
        }
        let file = self.files[self.painted[i]].file.clone();
        // SAFETY: `face` reads `file`'s bytes, an immutable `Arc<[u8]>` heap buffer that does not
        // move, and the `Instance` keeps `file` alive and drops `face` first.
        let bytes: &'static [u8] = unsafe { std::mem::transmute(file.bytes()) };
        let mut face = Face::from_slice(bytes, 0).ok_or("rustybuzz refused a face")?;
        let wght = ttf_parser::Tag::from_bytes(b"wght");
        let axis = face
            .variation_axes()
            .into_iter()
            .find(|axis| axis.tag == wght);
        if let (Some(axis), Some(weight)) = (axis, weight) {
            let value = weight.clamp(axis.min_value, axis.max_value);
            face.set_variations(&[rustybuzz::Variation { tag: wght, value }]);
        }
        let made = Arc::new(Instance { face, _file: file, plans: Mutex::default() });
        Ok(self.instances.lock().unwrap().entry(key).or_insert(made).clone())
    }

    /// The width of `ch`'s ink at `font.size`, in the first face of `font`'s stack that draws it.
    pub fn ink_width(&self, ch: char, font: &Font) -> Result<f64, String> {
        self.stack(font)?
            .iter()
            .find_map(|held| {
                let face = &held.face;
                let bounds = face.glyph_bounding_box(face.glyph_index(ch)?)?;
                Some(f64::from(bounds.width()) / f64::from(face.units_per_em()) * font.size)
            })
            .ok_or_else(|| format!("no face of {:?} draws {ch:?}", font.family))
    }

    /// The advance, ascent and descent of `text` set on one line in `font`.
    pub fn run(&self, text: &str, font: &Font) -> Result<Run, String> {
        memoized(&self.runs, run_key(text, font), || self.shape(text, font))
    }

    /// `text` set on one line in `font` as SVG path data, its pen starting at the origin on the baseline and `tracking`
    /// px after each glyph: for a picture that can load no font. None when a character has no glyph in the stack.
    pub fn outline(&self, text: &str, font: &Font, tracking: f64) -> Result<Option<String>, String> {
        let held = self.stack(font)?;
        let faces: Vec<&Face> = held.iter().map(|i| &i.face).collect();
        let mut path = PathWriter { data: String::new(), pen: (0.0, 0.0), scale: 1.0 };
        let mut x = 0.0;
        for (face, segment) in segments(&faces, text) {
            let glyphs = shaped_glyphs(&held[face], segment, font.features)?;
            path.scale = font.size / f64::from(faces[face].units_per_em());
            for (info, at) in glyphs.glyph_infos().iter().zip(glyphs.glyph_positions()) {
                if info.glyph_id == 0 {
                    return Ok(None);
                }
                path.pen = (x + f64::from(at.x_offset) * path.scale, -f64::from(at.y_offset) * path.scale);
                // A glyph with no outline, such as a space, only advances.
                let _ = faces[face].outline_glyph(ttf_parser::GlyphId(info.glyph_id as u16), &mut path);
                x += f64::from(at.x_advance) * path.scale + tracking;
            }
        }
        Ok(Some(path.data))
    }

    fn shape(&self, text: &str, font: &Font) -> Result<Run, String> {
        let held = self.stack(font)?;
        let faces: Vec<&Face> = held.iter().map(|i| &i.face).collect();
        let mut run = vertical(faces[0], font.size, None);
        for (face, segment) in segments(&faces, text) {
            let f = &faces[face];
            run.advance += shaped_units(&held[face], segment, font.features)? / f.units_per_em() as f64 * font.size;
            run = vertical(f, font.size, Some(run));
        }
        Ok(run)
    }

    /// How far above the baseline the tallest glyph of `text` reaches at `size` px, in the first served
    /// face of `family`. A character the face has no glyph for counts as a full em.
    pub fn ink_ascent(&self, text: &str, family: &str, size: f64) -> Result<f64, String> {
        let font = Font { family, size, weight: None, italic: false, features: &[] };
        Ok(crate::ink_ascent_in(&self.stack(&font)?[0].face, text, size))
    }

    /// The shaped advance of `text` in `font`, the width [`crate::fit::truncate`] cuts a drawn label by.
    pub fn advance(&self, text: &str, font: &Font) -> Result<f64, String> {
        Ok(self.run(text, font)?.advance)
    }

    /// `centered_baseline_offset(family, size)`: how far below a container's
    /// vertical center a centered line's baseline sits, `(ascent - descent) / 2` of the face
    /// `get_font_path` picks (any `Source Serif` spelling names its cut, every other stack Inter),
    /// from the raw `hhea` metrics: `FontMeasurer` never reads the OS/2 typographic ones.
    pub fn centered_baseline_offset(&self, family: &str, size: f64) -> Result<f64, String> {
        let painted = if crate::weighted::registry_family(family) == "Source Serif 4" { "Source Serif 4" } else { DEFAULT_SANS };
        let face = PAINTED_FACES.iter().position(|(name, italic, _)| *name == painted && !italic).expect("a served face");
        let face = ttf_parser::Face::parse(self.painted_bytes(face), 0).map_err(|e| e.to_string())?;
        let hhea = face.tables().hhea;
        let upem = f64::from(face.units_per_em());
        Ok(crate::centered_baseline(f64::from(hhea.ascender) / upem, f64::from(hhea.descender).abs() / upem, size))
    }

    /// The cap height, in ems, of the face `centered_baseline_offset` picks (OS/2 `sCapHeight`).
    pub fn cap_height_em(&self, family: &str) -> Result<f64, String> {
        let painted = if crate::weighted::registry_family(family) == "Source Serif 4" { "Source Serif 4" } else { DEFAULT_SANS };
        let face = PAINTED_FACES.iter().position(|(name, italic, _)| *name == painted && !italic).expect("a served face");
        let face = ttf_parser::Face::parse(self.painted_bytes(face), 0).map_err(|e| e.to_string())?;
        let cap = face.capital_height().expect("a served face declares its cap height");
        Ok(f64::from(cap) / f64::from(face.units_per_em()))
    }
}

/// `text` split into maximal runs set in one face: each character goes to the
/// first face that maps it; a joiner or variation selector stays with the
/// character before it when that face maps it, so an emoji sequence is set in
/// one face; a character no face maps stays in the current face (it paints as
/// that face's missing glyph).
fn segments<'t>(faces: &[&Face], text: &'t str) -> Vec<(usize, &'t str)> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut current: Option<usize> = None;
    for (at, c) in text.char_indices() {
        let covered = |f: usize| faces[f].glyph_index(c).is_some();
        let joins = matches!(c, '\u{200D}' | '\u{20E3}' | '\u{FE00}'..='\u{FE0F}');
        let face = match current {
            Some(f) if joins && covered(f) => f,
            _ => (0..faces.len())
                .find(|&f| covered(f))
                .or(current)
                .unwrap_or(0),
        };
        if let Some(previous) = current.filter(|&f| f != face) {
            out.push((previous, &text[start..at]));
            start = at;
        }
        current = Some(face);
    }
    if let Some(face) = current {
        out.push((face, &text[start..]));
    }
    out
}

/// The shaped advance of `text` in `face`, in font units.
fn shaped_units(face: &Instance, text: &str, features: &[String]) -> Result<f64, String> {
    Ok(shaped_glyphs(face, text, features)?.glyph_positions().iter().map(|p| p.x_advance as f64).sum())
}

/// `text` shaped in `face`.
fn shaped_glyphs(face: &Instance, text: &str, features: &[String]) -> Result<rustybuzz::GlyphBuffer, String> {
    let carried = crate::gsub::carried(&face.face, features)?;
    let parsed = carried
        .iter()
        .map(|f| crate::gsub::parse_tag(f).map(|tag| rustybuzz::Feature::new(tag, 1, ..)))
        .collect::<Result<Vec<_>, _>>()?;
    let mut buf = rustybuzz::UnicodeBuffer::new();
    buf.push_str(text);
    buf.guess_segment_properties();
    let (direction, script) = (buf.direction(), buf.script());
    let key = (direction, script, carried);
    let plan = face
        .plans
        .lock()
        .unwrap()
        .entry(key)
        .or_insert_with(|| {
            // `script()` reads an unguessed script as UNKNOWN; `rustybuzz::shape` takes it as `None`.
            let script = Some(script).filter(|s| *s != rustybuzz::script::UNKNOWN);
            Arc::new(rustybuzz::ShapePlan::new(&face.face, direction, script, None, &parsed))
        })
        .clone();
    Ok(rustybuzz::shape_with_plan(&face.face, &plan, buf))
}

/// Glyph outlines written as SVG path data, each placed by `pen` (px) and scaled from font units.
struct PathWriter {
    data: String,
    pen: (f64, f64),
    scale: f64,
}

impl PathWriter {
    fn command(&mut self, letter: char, points: &[(f32, f32)]) {
        self.data.push(letter);
        for (index, (x, y)) in points.iter().enumerate() {
            let at = (self.pen.0 + f64::from(*x) * self.scale, self.pen.1 - f64::from(*y) * self.scale);
            let gap = if index == 0 { "" } else { " " };
            self.data.push_str(&format!("{gap}{:.2} {:.2}", at.0, at.1));
        }
    }
}

impl ttf_parser::OutlineBuilder for PathWriter {
    fn move_to(&mut self, x: f32, y: f32) {
        self.command('M', &[(x, y)]);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.command('L', &[(x, y)]);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.command('Q', &[(x1, y1), (x, y)]);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.command('C', &[(x1, y1), (x2, y2), (x, y)]);
    }
    fn close(&mut self) {
        self.data.push('Z');
    }
}

/// `run` widened to `face`'s ascent and descent at `size`.
fn vertical(face: &Face, size: f64, run: Option<Run>) -> Run {
    let upem = face.units_per_em() as f64;
    let ascent = face.ascender() as f64 / upem * size;
    let descent = -(face.descender() as f64) / upem * size;
    match run {
        Some(r) => Run {
            advance: r.advance,
            ascent: r.ascent.max(ascent),
            descent: r.descent.max(descent),
        },
        None => Run {
            advance: 0.0,
            ascent,
            descent,
        },
    }
}

#[cfg(test)]
#[path = "shaped_tests.rs"]
mod tests;
