//! The motif library: tiles and ramps generated once by `chart_svg_dev/gen_pattern_motifs.py`
//! and read from `assets/pattern_motifs.json`. The data carries geometry only; ink and ground
//! are painted per series.

use scene::{Attrs, Node, PathCommand, PathData, Role, Shape, Transform};
use serde::{Deserialize, Deserializer};
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// A mark of a tile, in tile coordinates.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum Mark {
    Circles { circles: Vec<[f64; 2]>, r: f64 },
    Filled {
        #[serde(deserialize_with = "path_data")]
        path: PathData,
        fill: bool,
        fill_rule: String,
    },
    Stroked {
        #[serde(deserialize_with = "path_data")]
        path: PathData,
        stroke_width: f64,
        linecap: String,
    },
}

/// A tile path as the generator writes it: `M`, `L`, `Q`, relative `h` and `v`, and `Z`, with
/// space-separated numbers. A quadratic is the cubic that draws the same curve.
fn path_data<'de, D: Deserializer<'de>>(de: D) -> Result<PathData, D::Error> {
    parse_tile_path(&String::deserialize(de)?).map_err(serde::de::Error::custom)
}

fn parse_tile_path(text: &str) -> Result<PathData, String> {
    let mut path = PathData::new();
    let mut at = (0.0, 0.0);
    let mut start = at;
    let mut rest = text;
    while let Some(command) = rest.chars().next() {
        let end = rest[1..].find(|c: char| c.is_ascii_alphabetic()).map_or(rest.len(), |next| next + 1);
        let numbers: Vec<f64> = rest[1..end].split_whitespace().map(str::parse).collect::<Result<_, _>>().map_err(|e| format!("tile path `{text}`: {e}"))?;
        rest = &rest[end..];
        path = match (command, numbers.as_slice()) {
            ('M', &[x, y]) => {
                start = (x, y);
                path.move_to(x, y)
            }
            ('L', &[x, y]) => path.line_to(x, y),
            ('h', &[dx]) => path.line_to(at.0 + dx, at.1),
            ('v', &[dy]) => path.line_to(at.0, at.1 + dy),
            ('Q', &[qx, qy, x, y]) => {
                let toward = |p: (f64, f64)| (p.0 + 2.0 / 3.0 * (qx - p.0), p.1 + 2.0 / 3.0 * (qy - p.1));
                let (c1, c2) = (toward(at), toward((x, y)));
                PathData(path.0.into_iter().chain([PathCommand::C(c1.0, c1.1, c2.0, c2.1, x, y)]).collect())
            }
            ('Z', []) => path.close(),
            _ => return Err(format!("tile path `{text}`: `{command}` with {} numbers", numbers.len())),
        };
        at = match path.commands().last() {
            Some(PathCommand::Z) => start,
            Some(&(PathCommand::M(x, y) | PathCommand::L(x, y) | PathCommand::C(_, _, _, _, x, y))) => (x, y),
            _ => at,
        };
    }
    Ok(path)
}

/// One repeating tile.
#[derive(Debug, Deserialize)]
pub struct Tile {
    pub width: f64,
    pub height: f64,
    /// The distance between repeats of the motif's pattern, in px.
    pub spacing: f64,
    /// The share of the tile the marks cover.
    pub coverage: f64,
    /// Where in the tile (px) a legend key's window starts: the crop of the tile the key shows.
    pub key_window: [f64; 2],
    /// A pixel-grid tile: its legend key draws at full scale, since shrinking would blur its grain.
    #[serde(default)]
    pub crisp: bool,
    /// Degrees the tile turns clockwise about the plot's origin, which anchors it.
    #[serde(default)]
    pub angle: f64,
    pub marks: Vec<Mark>,
}

/// One of the see-through fills crossing areas take on a one-ink ladder: all lie on one grid of [`CROSSING_PITCH`] anchored at
/// the plot's origin, open between their marks, so every area behind shows through and an overlap reads as each of them.
#[derive(Clone, Copy)]
pub enum Crossing {
    /// A line along each gridline of the turned grid. A pair's larger area.
    Lines,
    /// A dot centered in each gap between the lines, in rows [`CROSSING_DOT_ROWS`] pitches apart. A pair's smaller area.
    Dots,
    /// Lines across [`Self::Lines`], centered in its gaps.
    BackLines,
    /// Lines along the x axis.
    LevelLines,
    /// Lines along the y axis.
    UprightLines,
}

/// The motifs in the order series take them, each with the name its tile ids carry: three to five areas take the first that many.
pub const CROSSING_MOTIFS: [(Crossing, &str); 5] = [
    (Crossing::Lines, "crossing-lines"),
    (Crossing::Dots, "crossing-dots"),
    (Crossing::BackLines, "crossing-back-lines"),
    (Crossing::LevelLines, "crossing-level-lines"),
    (Crossing::UprightLines, "crossing-upright-lines"),
];

/// Degrees the turned motifs' grid turns.
pub const CROSSING_ANGLE: f64 = 45.0;
const CROSSING_PITCH: f64 = 8.0;
const CROSSING_LINE_W: f64 = 1.0;
const CROSSING_DOT_R: f64 = 1.75;
const CROSSING_DOT_ROWS: f64 = 2.0;
/// The scale small areas draw at: pitch, line and dot shrink together, so each inks the canvas as much.
pub const CROSSING_SMALL_SCALE: f64 = 0.75;

/// The tile of `motif` at `scale`, its coverage the share of the canvas its marks ink.
pub fn crossing_tile(motif: Crossing, scale: f64) -> Tile {
    let pitch = CROSSING_PITCH * scale;
    let width = CROSSING_LINE_W * scale;
    let tile = |height: f64, coverage: f64, angle: f64, marks: Vec<Mark>| Tile { width: pitch, height, spacing: pitch, coverage, key_window: [0.0, 0.0], crisp: false, angle, marks };
    let line = |from: (f64, f64), to: (f64, f64)| Mark::Stroked { path: PathData::new().move_to(from.0, from.1).line_to(to.0, to.1), stroke_width: width, linecap: "butt".to_string() };
    let lines = |angle: f64, marks: Vec<Mark>| tile(pitch, width / pitch, angle, marks);
    let mid = pitch / 2.0;
    match motif {
        // A line at both edges of the tile, half of each inside it, so the repeat draws every line whole.
        Crossing::Lines => lines(CROSSING_ANGLE, [0.0, pitch].map(|x| line((x, 0.0), (x, pitch))).into()),
        Crossing::Dots => {
            let height = pitch * CROSSING_DOT_ROWS;
            let r = CROSSING_DOT_R * scale;
            // The key's window centers on the first tile's dot, where the turn puts it: dots this far apart can miss a swatch.
            let (sin, cos) = CROSSING_ANGLE.to_radians().sin_cos();
            let (x, y) = (mid * cos - height / 2.0 * sin, mid * sin + height / 2.0 * cos);
            let key_window = [x - KEY_W / KEY_SCALE / 2.0, y - KEY_H / KEY_SCALE / 2.0];
            Tile { key_window, ..tile(height, std::f64::consts::PI * r * r / (pitch * height), CROSSING_ANGLE, vec![Mark::Circles { circles: vec![[mid, height / 2.0]], r }]) }
        }
        Crossing::BackLines => lines(CROSSING_ANGLE, vec![line((0.0, mid), (pitch, mid))]),
        Crossing::LevelLines => lines(0.0, vec![line((0.0, mid), (pitch, mid))]),
        Crossing::UprightLines => lines(0.0, vec![line((mid, 0.0), (mid, pitch))]),
    }
}

/// One step of a ramp: a tile plus how the step is painted.
#[derive(Debug, Deserialize)]
pub struct Step {
    #[serde(flatten)]
    pub tile: Tile,
    /// Marks sit on an ink ground in the ground color.
    pub inverse: bool,
    /// CIE L* of the step rendered in black on white: the lightness its flat tint reproduces.
    #[serde(rename = "L_star")]
    pub l_star: f64,
}

/// One step of a ladder: the full-size step, and the same marks and tone as tiles at three
/// quarters and half size for narrow bars. A size whose strokes would fall under the screen-scale
/// floor is absent: a mark that needs it draws the step's flat tint.
#[derive(Debug, Deserialize)]
pub struct LadderStep {
    #[serde(flatten)]
    pub step: Step,
    pub three_quarter: Option<Tile>,
    pub half: Option<Tile>,
}

#[derive(Debug, Deserialize)]
pub struct Library {
    /// Rendered ink over nominal coverage: a flat tint is mixed at `coverage * flat_k`.
    pub flat_k: f64,
    pub motifs: BTreeMap<String, Tile>,
    /// `ramps[name][step count]`: the tiles of a ramp of that many steps, lightest first.
    pub ramps: BTreeMap<String, BTreeMap<String, Vec<Step>>>,
    /// `ladders[name][series count]`: the steps between solid and open for that many series,
    /// darkest (the base of a stack) first, ending in the loose dots.
    pub ladders: BTreeMap<String, BTreeMap<String, Vec<LadderStep>>>,
}

static SHIPPED: LazyLock<Library> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../assets/pattern_motifs.json"))
        .expect("assets/pattern_motifs.json is generated by gen_pattern_motifs.py and always parses")
});

/// The library the engine ships.
pub fn shipped() -> &'static Library {
    &SHIPPED
}

/// A legend key's size. Legend keys are an exception to the 1.5 px stroke floor and the
/// 4 px period rule: the key draws its tile at [`KEY_SCALE`], so a 4 px period is 3 px there
/// (a `crisp` tile draws at full scale).
pub const KEY_W: f64 = 16.0;
pub const KEY_H: f64 = 12.0;
pub const KEY_SCALE: f64 = 0.75;
/// The prefix of a legend key's paint id: the legend sizes a fill with this prefix as a key.
pub const KEY_PREFIX: &str = "dbt-key-";

/// Whether `fill` paints a legend key, which draws at `KEY_W` x `KEY_H` with square corners.
pub fn is_key(fill: &str) -> bool {
    fill.strip_prefix("url(#").is_some_and(|id| id.starts_with(KEY_PREFIX))
}

/// The `<defs>` of a legend key `key_id`: a `KEY_W` x `KEY_H` pattern holding the key's fill
/// and a 1 px outline in `ink`. The key's fill is the `tile_id` pattern drawn at [`KEY_SCALE`]
/// with its `key_window` at the key's top-left: a rect filled with the tile, inside a group
/// that scales and shifts the tile's user space.
pub fn key_node(key_id: &str, tile_id: &str, tile: &Tile, ink: &str) -> Node {
    let key_scale = if tile.crisp { 1.0 } else { KEY_SCALE };
    let [wx, wy] = tile.key_window;
    let fill = Attrs::new().set("fill", format!("url(#{tile_id})"));
    let window = Node::rect(Role::Chrome, (wx, wy, KEY_W / key_scale, KEY_H / key_scale), fill);
    let cropped = Node::group(Role::Chrome, Attrs::new(), vec![window])
        .translate(-wx * key_scale, -wy * key_scale)
        .with_transform(Transform::Scale(key_scale));
    let outline = Node::rect(
        Role::Chrome,
        (0.5, 0.5, KEY_W - 1.0, KEY_H - 1.0),
        Attrs::new().set("fill", "none").set("stroke", ink).num("stroke-width", 1.0),
    );
    let attrs = Attrs::new().set("id", key_id).set("patternUnits", "userSpaceOnUse");
    Node::new(Role::Chrome, attrs, Shape::Pattern { w: KEY_W, h: KEY_H, transform: None, children: vec![cropped, outline] })
}

/// The `<defs>` of a legend key `key_id` whose fill is the flat `fill`: a `KEY_W` x `KEY_H` pattern
/// of that color under the same 1 px outline in `ink` a tiled key has.
pub fn flat_key_node(key_id: &str, fill: &str, ink: &str) -> Node {
    boxed_key_node(key_id, fill, Attrs::new().set("fill", "none").set("stroke", ink).num("stroke-width", 1.0))
}

/// [`flat_key_node`] with the outline dashed: `dash` is its `stroke-dasharray`.
pub fn dashed_key_node(key_id: &str, fill: &str, ink: &str, dash: &str) -> Node {
    boxed_key_node(key_id, fill, Attrs::new().set("fill", "none").set("stroke", ink).num("stroke-width", 1.0).set("stroke-dasharray", dash))
}

fn boxed_key_node(key_id: &str, fill: &str, outline: Attrs) -> Node {
    let bed = Node::rect(Role::Chrome, (0.0, 0.0, KEY_W, KEY_H), Attrs::new().set("fill", fill));
    let outline = Node::rect(Role::Chrome, (0.5, 0.5, KEY_W - 1.0, KEY_H - 1.0), outline);
    let attrs = Attrs::new().set("id", key_id).set("patternUnits", "userSpaceOnUse");
    Node::new(Role::Chrome, attrs, Shape::Pattern { w: KEY_W, h: KEY_H, transform: None, children: vec![bed, outline] })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where the key's window rect lands in the key's own space, as its two corners.
    fn window_in_key(key: &Node) -> [(f64, f64); 2] {
        let cropped = &key.children()[0];
        let window = &cropped.children()[0];
        let Shape::Rect { x, y, w, h, .. } = window.shape else { panic!("the window is a rect") };
        [(x, y), (x + w, y + h)].map(|corner| cropped.affine().apply(corner))
    }

    #[test]
    fn a_tiled_key_draws_the_tile_at_three_quarters_from_its_window_under_an_ink_outline() {
        let tile = Tile { width: 8.0, height: 8.0, spacing: 5.6, coverage: 0.3, key_window: [4.0, 0.0], crisp: false, angle: 0.0, marks: Vec::new() };
        let key = key_node("k", "t", &tile, "#123456");
        assert_eq!(window_in_key(&key), [(0.0, 0.0), (KEY_W, KEY_H)]);
        let cropped = &key.children()[0];
        assert_eq!(cropped.affine().apply((0.0, 0.0)), (-3.0, 0.0), "the tile's origin sits at minus the window, scaled");
        assert_eq!(cropped.children()[0].attrs.get("fill"), Some("url(#t)"));
        assert_eq!(key.children()[1].attrs.get("stroke"), Some("#123456"));
    }

    fn parsed(text: &str) -> Vec<PathCommand> {
        parse_tile_path(text).unwrap().0
    }

    #[test]
    fn a_quadratic_is_the_cubic_that_draws_the_same_curve() {
        let cubic = PathCommand::C(2.0, 0.0, 3.0, 1.0, 3.0, 3.0);
        assert_eq!(parsed("M0 0Q3 0 3 3"), [PathCommand::M(0.0, 0.0), cubic]);
    }

    #[test]
    fn relative_h_and_v_become_absolute_lines_from_the_current_point() {
        let lines = [PathCommand::M(1.0, 2.0), PathCommand::L(4.0, 2.0), PathCommand::L(4.0, 0.0)];
        assert_eq!(parsed("M1 2h3v-2"), lines);
    }

    #[test]
    fn a_relative_command_after_z_starts_from_the_subpath_start() {
        let commands = parsed("M1 1L5 1L5 4Zh2v3");
        assert_eq!(commands[4..], [PathCommand::L(3.0, 1.0), PathCommand::L(3.0, 4.0)]);
    }

    #[test]
    fn a_crisp_key_draws_its_tile_at_full_scale() {
        let tile = Tile { width: 4.0, height: 4.0, spacing: 4.0, coverage: 0.375, key_window: [0.0, 0.0], crisp: true, angle: 0.0, marks: Vec::new() };
        let key = key_node("k", "t", &tile, "#123456");
        assert_eq!(key.children()[0].affine().apply((1.0, 1.0)), (1.0, 1.0));
    }

    /// A dot key is drawn as every other pattern's: the mark's own tile, cut by the swatch's edge, so no dot is left out.
    #[test]
    fn a_dot_key_is_the_marks_tile_at_three_quarters_with_a_whole_dot_near_its_middle() {
        let lib = shipped();
        let ramps = lib.ramps.values().flat_map(|by_count| by_count.values().flatten()).map(|step| &step.tile);
        let ladders = lib.ladders.values().flat_map(|by_count| by_count.values().flatten()).flat_map(|step| [Some(&step.step.tile), step.three_quarter.as_ref(), step.half.as_ref()]).flatten();
        let crossing = [1.0, CROSSING_SMALL_SCALE].map(|scale| crossing_tile(Crossing::Dots, scale));
        let tiles: Vec<&Tile> = lib.motifs.values().chain(ramps).chain(ladders).chain(&crossing).filter(|tile| crate::pattern::Lattice::of(tile).is_some()).collect();
        assert!(tiles.len() > 5, "the shipped library draws dots");
        for tile in tiles {
            let key = key_node("k", "t", tile, "#123456");
            assert_eq!(key.children().len(), 2, "the tile's window and the outline");
            let [_, (right, bottom)] = window_in_key(&key);
            assert!((right - KEY_W).abs() < 1e-9 && (bottom - KEY_H).abs() < 1e-9);
            let window = &key.children()[0];
            assert_eq!(window.children()[0].attrs.get("fill"), Some("url(#t)"));
            let origin = window.affine().apply((0.0, 0.0));
            assert_eq!(window.affine().apply((1.0, 1.0)), (origin.0 + KEY_SCALE, origin.1 + KEY_SCALE));
            let lattice = crate::pattern::Lattice::of(tile).unwrap();
            let (sin, cos) = tile.angle.to_radians().sin_cos();
            let whole_near_middle = lattice.dots.iter().any(|dot| {
                (-8..=8).flat_map(|i| (-8..=8).map(move |j| (i, j))).any(|(i, j)| {
                    let (u, v) = (dot.center.0 + f64::from(i) * tile.width, dot.center.1 + f64::from(j) * tile.height);
                    let (x, y) = window.affine().apply((u * cos - v * sin, u * sin + v * cos));
                    let r = dot.half() * KEY_SCALE;
                    (x - KEY_W / 2.0).abs() <= KEY_W / 4.0 && (y - KEY_H / 2.0).abs() <= KEY_H / 4.0 && x - r >= 1.0 && x + r <= KEY_W - 1.0 && y - r >= 1.0 && y + r <= KEY_H - 1.0
                })
            });
            assert!(whole_near_middle, "{}x{} at {} from {:?}", tile.width, tile.height, tile.angle, tile.key_window);
        }
    }

    #[test]
    fn every_shipped_key_window_sits_inside_its_tile() {
        let lib = shipped();
        let steps = lib.ramps.values().flat_map(|by_count| by_count.values().flatten()).map(|step| &step.tile);
        for tile in lib.motifs.values().chain(steps) {
            let [x, y] = tile.key_window;
            assert!((0.0..tile.width).contains(&x) && (0.0..tile.height).contains(&y));
        }
    }

    #[test]
    fn the_shipped_library_parses_with_every_contract_motif_and_ramp() {
        let lib = shipped();
        for name in [
            "hatch-45", "hatch-135", "bluenoise-dots", "dash-field", "bendday-hex", "worms-fine", "crosshatch", "pebbles-fine",
        ] {
            let tile = &lib.motifs[name];
            assert_eq!(tile.width % 4.0, 0.0, "{name}: tile periods are multiples of 4");
            assert_eq!(tile.height % 4.0, 0.0, "{name}: tile periods are multiples of 4");
            assert!(!tile.marks.is_empty());
        }
        for name in ["hatch-crosshatch", "dots", "hatch-dots"] {
            for n in 3..=9 {
                assert_eq!(lib.ramps[name][&n.to_string()].len(), n, "{name} at {n} steps");
            }
        }
        for name in ["dots-brick", "grid", "hatch-0", "hatch-90"] {
            assert!(lib.motifs.contains_key(name), "{name}");
        }
    }
}
