//! The `pattern:` channel's data half (bar, area, pie, heatmap), `resolve_pattern`: which field splits the series, which
//! scale the pattern draws on, which palette supplies the motifs or ramp, and which ink and ground paint it.

use board_model::palette::{self, PatternKind};
use board_model::primitives::PatternStyle;
use board_model::style::style::Style;
use diagnostic::{diag, Diagnostic};
use pyrepr::py_str_repr as r;
use indexmap::IndexMap;

use crate::column_kind::{channel_type, ChannelType, ColumnKind, Role};
use crate::wide::WIDE_LABEL_FIELD;

/// The theme palette role that patterns a chart by its series in place of hues.
pub const FILL_CATEGORY: &str = "fill_category";

/// The scale a pattern field draws on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternScale {
    /// One motif per discrete value.
    Category,
    /// A ramp over a number column.
    Ramp,
}

/// The authored channels and the merged `style.pattern` a pattern is resolved against.
pub struct PatternInput<'a> {
    pub field: &'a str,
    /// The authored `color:` column.
    pub color: Option<&'a str>,
    /// `style.pattern.palette`, or `None` when unset.
    pub palette: Option<&'a str>,
    pub steps: Option<usize>,
    /// `style.pattern.color` in the merged style.
    pub style_ink: Option<&'a str>,
    /// `style.pattern.color` in the chart's own style, the only ink that conflicts with `color:`.
    pub local_ink: Option<&'a str>,
    /// `style.pattern.ground`: `background`, `tint`, a color, or the name of a categorical palette.
    pub ground: &'a str,
    pub inverse: bool,
    /// The pattern color of a chart without a `color:` channel.
    pub single_color: &'a str,
    /// The board's hex `style.roles.ink`, which no motif ink is moved from.
    pub board_ink: Option<&'a str>,
    /// A theme binding `palettes.fill_category` patterns the chart by its series (`identity_series`): that role is the default palette.
    pub by_series: bool,
    /// `style.pattern.edge_width`.
    pub edge_width: Option<f64>,
    /// `style.pattern.ramp_reaches_ink`.
    pub reaches_ink: bool,
}

impl<'a> PatternInput<'a> {
    /// The input of `field` over a chart's merged `style.pattern`: `color` is the authored `color:` channel, `local_ink` the chart's
    /// own `style.pattern.color` and `single_color` the pattern color of a chart without a `color:` channel.
    pub fn of(field: &'a str, color: Option<&'a str>, style: &'a PatternStyle, local_ink: Option<&'a str>, single_color: &'a str) -> Self {
        Self {
            field,
            color,
            palette: style.palette.as_ref().map(|name| name.as_str()),
            steps: style.steps.map(|steps| steps as usize),
            style_ink: style.color.as_ref().map(|ink| ink.as_str()),
            local_ink,
            ground: style.ground.as_str(),
            inverse: style.inverse,
            single_color,
            board_ink: None,
            by_series: false,
            edge_width: style.edge_width,
            reaches_ink: style.ramp_reaches_ink == Some(true),
        }
    }
}

/// The theme's `palettes:` map: the pattern palette file each `pattern_*` role names.
pub fn roles(style: &Style) -> IndexMap<String, String> {
    style.palettes.iter().map(|(role, palette)| (role.clone(), palette.as_str().to_string())).collect()
}

/// Whether `error` is a `ValueError` the engine's resolve raises for one chart, which fails that chart alone.
pub fn is_raised(error: &Diagnostic) -> bool {
    error.is_raised_by_resolve()
}

/// What a pattern is drawn on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ground {
    /// `background`, `tint`, or one color under every series.
    Named(String),
    /// One color per series slot, a categorical palette's stops.
    Slots(Vec<String>),
}

/// `ResolvedPattern`: a chart's pattern channel after its palette, ink and ground are settled.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedPattern {
    pub field: String,
    pub scale: PatternKind,
    /// Category only: the motif of each slot.
    pub motifs: Vec<String>,
    /// Category only: the ladder name, fills chosen by the chart's series count in place of `motifs`.
    pub ladder: Option<String>,
    /// Sequential and diverging only: the ramp's name.
    pub ramp: Option<String>,
    /// Sequential and diverging only: how many steps the ramp has.
    pub steps: Option<usize>,
    /// The one ink every pattern is drawn in; `None` when a `color:` channel gives each series its hue.
    pub color: Option<String>,
    pub ground: Ground,
    pub inverse: bool,
    /// The board's hex `style.roles.ink`: a motif in it is never moved toward its ground's contrast.
    pub ink: Option<String>,
    /// Category only: the board's `category_patterns` pins for the field, value to motif. A pinned value paints its motif
    /// whatever its slot; with no `motifs` or `ladder`, a value not pinned paints flat.
    pub pins: IndexMap<String, String>,
    /// Width of the ink line a patterned mark shares with a neighbor; `None` keeps the engine's.
    pub edge_width: Option<f64>,
    /// A ramp's darkest step is the ink itself.
    pub reaches_ink: bool,
}

/// The series field of a chart whose `pattern:` names none of its drawn `axes` and that
/// authors no `color:`: the pattern alone splits the series, so it is the color field.
pub fn series_field<'a>(pattern: Option<&'a str>, color: Option<&'a str>, axes: &[&str]) -> Option<&'a str> {
    color.or(pattern.filter(|field| !axes.contains(field)))
}

/// The series a theme that binds `palettes.fill_category` (`fill_bound`) patterns a chart that authors no `pattern:` by:
/// its `color:` field where no drawn axis names it, else the measure name of
/// several `y:` columns, which the wide fold labels. Hue tells the series apart otherwise. An axis that names the `color:` field
/// tells its series apart, but not gray ones: `gray_slots` of two or more draw their ladder steps whatever axis names them.
pub fn identity_series<'a>(
    fill_bound: bool,
    pattern: Option<&str>,
    color: Option<&'a str>,
    axes: &[&str],
    many_measures: bool,
    gray_slots: usize,
) -> Option<&'a str> {
    if !fill_bound || pattern.is_some() {
        return None;
    }
    match color {
        Some(color) => (!axes.contains(&color) || gray_slots >= 2).then_some(color),
        None => many_measures.then_some(WIDE_LABEL_FIELD),
    }
}

/// The scale a pattern over a column of kind `kind` draws on: a number or boolean ramps,
/// anything else takes one motif per value.
pub fn pattern_scale(kind: ColumnKind, field: &str) -> Result<PatternScale, Diagnostic> {
    Ok(match channel_type(kind, Role::Color, field)? {
        ChannelType::Quantitative => PatternScale::Ramp,
        ChannelType::Temporal | ChannelType::Nominal => PatternScale::Category,
    })
}

/// The palette role an unset `style.pattern.palette` takes.
pub fn default_palette(scale: PatternScale) -> &'static str {
    match scale {
        PatternScale::Category => "pattern_category",
        PatternScale::Ramp => "pattern_sequential",
    }
}

/// `resolve_pattern`: the pattern of a field on `scale` (`pattern_scale` over its column), or the error the engine raises.
/// `roles` is the theme's `palettes:` map, which binds the `pattern_*` roles to pattern palette files.
pub fn resolve(input: &PatternInput, scale: PatternScale, roles: &IndexMap<String, String>) -> Result<ResolvedPattern, Diagnostic> {
    let field = input.field;
    let raised = |text: String| Diagnostic::raised_by_resolve(format!("ValueError: {text}"));
    if let Some(color) = input.color.filter(|color| *color != field) {
        return Err(raised(format!(
            "chart.pattern ({}) and chart.color ({}) must name the same column: one column \
             drives both the hue and the pattern of a series.",
            r(field),
            r(color)
        )));
    }
    let ramp = scale == PatternScale::Ramp;
    let authored = input.palette.unwrap_or(if input.by_series { FILL_CATEGORY } else { default_palette(scale) });
    let pattern = palette::pattern_palette(authored, roles).map_err(|e| diag::err_internal(e.to_string()))?;
    let kind = pattern.kind;
    if ramp == (kind == PatternKind::Categorical) {
        let (shape, wanted) = if ramp { ("quantitative", "sequential or diverging") } else { ("discrete", "categorical") };
        return Err(raised(format!(
            "style.pattern.palette {} is a {} pattern palette, but pattern field {} is {shape}: \
             use a {wanted} palette.",
            r(authored),
            kind.as_str(),
            r(field)
        )));
    }
    if !ramp && input.steps.is_some() {
        return Err(raised(format!(
            "style.pattern.steps is for a quantitative pattern field; {} is on a category scale, which \
             has no steps.",
            r(field)
        )));
    }
    if let (Some(color), Some(ink)) = (input.color, input.local_ink) {
        return Err(raised(format!(
            "style.pattern.color ({}) and `color: {color}` both paint the pattern: drop one. With a `color:` \
             channel each series' pattern takes its hue.",
            r(ink)
        )));
    }
    let ground = ground_of(input.ground)?;
    if ramp && matches!(ground, Ground::Slots(_)) {
        return Err(raised(format!(
            "style.pattern.ground names a color palette, which colors the series of a category pattern; \
             {} is on a {} ramp.",
            r(field),
            kind.as_str()
        )));
    }
    Ok(ResolvedPattern {
        field: field.to_string(),
        scale: kind,
        motifs: pattern.motifs,
        ladder: pattern.ladder,
        ramp: pattern.ramp,
        steps: input.steps.or(pattern.steps),
        color: input.color.is_none().then(|| input.style_ink.unwrap_or(input.single_color).to_string()),
        ground,
        inverse: input.inverse,
        ink: input.board_ink.map(str::to_string),
        pins: IndexMap::new(),
        edge_width: input.edge_width,
        reaches_ink: input.reaches_ink,
    })
}

/// `style.pattern.ground`: a categorical palette's name grounds each series slot in its stop, anything else names one ground.
fn ground_of(ground: &str) -> Result<Ground, Diagnostic> {
    Ok(if palette::palette_names_of("categorical").map_err(|e| diag::err_internal(e.to_string()))?.iter().any(|name| name == ground) {
        Ground::Slots(palette::palette_list(ground).map_err(|e| diag::err_internal(e.to_string()))?)
    } else {
        Ground::Named(ground.to_string())
    })
}

/// The board's `style.charts.category_patterns` pins for `field`, value to motif; empty when the board pins none.
pub fn pins(style: &Style, field: &str) -> IndexMap<String, String> {
    style.charts.category_patterns.get(field).map_or_else(IndexMap::new, |binding| binding.values.iter().map(|(value, motif)| (value.clone(), motif.as_str().to_string())).collect())
}

/// The pattern of a chart that authors no `pattern:` but whose `color:` field (`input.field`) the board pins in
/// `category_patterns`: each pinned value paints its motif in its series hue over `style.pattern.ground`, every other
/// value paints flat. `None` when the board pins nothing for the field.
pub fn pinned(input: &PatternInput, style: &Style) -> Result<Option<ResolvedPattern>, Diagnostic> {
    let pins = pins(style, input.field);
    if pins.is_empty() {
        return Ok(None);
    }
    Ok(Some(ResolvedPattern {
        field: input.field.to_string(),
        scale: PatternKind::Categorical,
        motifs: Vec::new(),
        ladder: None,
        ramp: None,
        steps: None,
        color: None,
        ground: ground_of(input.ground)?,
        inverse: input.inverse,
        ink: input.board_ink.map(str::to_string),
        pins,
        edge_width: input.edge_width,
        reaches_ink: input.reaches_ink,
    }))
}

/// `inked_palette`: `palette` with every series in the pattern's one color, for a chart whose pattern alone splits its
/// series: series-keyed text then reads the single color, not a rainbow the marks don't carry.
pub fn inked_palette(palette: Vec<String>, pattern: Option<&ResolvedPattern>) -> Vec<String> {
    match pattern.and_then(|pattern| pattern.color.as_ref()) {
        Some(color) => vec![color.clone(); palette.len()],
        None => palette,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn a_pattern_on_no_axis_and_no_color_is_the_series_field() {
        assert_eq!(series_field(Some("tier"), None, &["region", "sales"]), Some("tier"));
        assert_eq!(series_field(Some("region"), None, &["region", "sales"]), None);
        assert_eq!(series_field(Some("tier"), Some("tier"), &["region"]), Some("tier"));
    }

    #[test]
    fn a_pattern_identity_patterns_by_the_series_a_chart_authors_no_pattern_for() {
        let axes = ["region", "sales"];
        assert_eq!(identity_series(true, None, Some("tier"), &axes, false, 0), Some("tier"));
        assert_eq!(identity_series(true, None, None, &axes, true, 0), Some(WIDE_LABEL_FIELD));
        assert_eq!(identity_series(true, None, Some("region"), &axes, false, 0), None);
        assert_eq!(identity_series(true, None, Some("region"), &axes, false, 2), Some("region"));
        assert_eq!(identity_series(true, None, None, &axes, false, 0), None);
        assert_eq!(identity_series(true, Some("tier"), Some("tier"), &axes, false, 0), None);
        assert_eq!(identity_series(false, None, Some("tier"), &axes, false, 0), None);
    }

    #[test]
    fn a_number_column_ramps_and_any_other_takes_one_motif_per_value() {
        assert_eq!(pattern_scale(ColumnKind::Number { year: true }, "f").unwrap(), PatternScale::Ramp);
        assert_eq!(pattern_scale(ColumnKind::Boolean, "f").unwrap(), PatternScale::Ramp);
        assert_eq!(pattern_scale(ColumnKind::Text { year: false, dated: true, date_like: true, standard: false, numeric: false }, "f").unwrap(), PatternScale::Category);
        assert_eq!(pattern_scale(ColumnKind::Date, "f").unwrap(), PatternScale::Category);
        assert_eq!(default_palette(PatternScale::Ramp), "pattern_sequential");
    }

    #[test]
    fn a_pattern_over_a_single_color_channel_inks_every_series_alike() {
        let pattern = ResolvedPattern { field: "f".into(), scale: PatternKind::Categorical, motifs: vec![], ladder: None, ramp: None, steps: None, color: Some("#111".into()), ground: Ground::Named("background".into()), inverse: false, ink: None, edge_width: None, reaches_ink: false, pins: IndexMap::new() };
        assert_eq!(inked_palette(vec!["#a".into(), "#b".into()], Some(&pattern)), ["#111", "#111"]);
        assert_eq!(inked_palette(vec!["#a".into()], None), ["#a"]);
        let hued = ResolvedPattern { color: None, ..pattern };
        assert_eq!(inked_palette(vec!["#a".into()], Some(&hued)), ["#a"]);
    }

    fn roles(bound: &str) -> IndexMap<String, String> {
        let rebound = bound == "rebound";
        [("pattern_category", if rebound { "pattern-regular-8" } else { "pattern-mixed-8" }), ("pattern_sequential", if rebound { "pattern-hatch-dots" } else { "pattern-hatch" }), ("pattern_diverging", "pattern-dots")]
            .into_iter()
            .map(|(role, palette)| (role.to_string(), palette.to_string()))
            .collect()
    }

    /// A pattern role bound to a line palette is refused, naming the palette as a line palette.
    #[test]
    fn a_pattern_role_bound_to_a_line_palette_is_refused() {
        let input = PatternInput { field: "tier", color: None, palette: None, steps: None, style_ink: None, local_ink: None, ground: "background", inverse: false, single_color: "#111111", board_ink: None, by_series: false, edge_width: None, reaches_ink: false };
        let bound = IndexMap::from([("pattern_category".to_string(), "line-one-ink".to_string())]);
        let refused = resolve(&input, PatternScale::Category, &bound).unwrap_err().to_string();
        assert!(refused.contains("'line-one-ink' is a line palette, not a pattern palette"), "{refused}");
    }

    /// `resolve_pattern` over `pattern_recording.json`'s cases: the pattern, or the error (a recorded error is the
    /// part of the message the engine's contains).
    #[test]
    fn resolve_matches_the_recording() {
        let mut replayed = 0;
        crate::recording::replay("tests/it/pattern_recording.json", "", |case| {
            replayed += 1;
            let text = |key: &str| case[key].as_str();
            let input = PatternInput {
                field: "tier",
                color: text("color"),
                palette: text("palette"),
                steps: case["steps"].as_u64().map(|steps| steps as usize),
                style_ink: text("style_ink"),
                local_ink: text("local_ink"),
                ground: text("ground").unwrap_or("background"),
                inverse: case["inverse"].as_bool().unwrap_or(false),
                single_color: "#111111",
                board_ink: None,
                by_series: false,
                edge_width: None,
                reaches_ink: false,
            };
            let scale = if case["data"] == "quantitative" { PatternScale::Ramp } else { PatternScale::Category };
            let want = match resolve(&input, scale, &roles(text("roles").unwrap())) {
                Err(error) => match case["want"]["error"].as_str() {
                    Some(recorded) if error.to_string().contains(recorded) => case["want"].clone(),
                    _ => json!({"error": error.to_string()}),
                },
                Ok(got) => {
                    let mut want = json!({"field": got.field, "scale": got.scale.as_str().replace("categorical", "category")});
                    if !got.motifs.is_empty() {
                        want["motifs"] = json!(got.motifs);
                    }
                    for (key, value) in [("ladder", got.ladder.map(Value::from)), ("ramp", got.ramp.map(Value::from)), ("steps", got.steps.map(Value::from)), ("color", got.color.map(Value::from))] {
                        if let Some(value) = value {
                            want[key] = value;
                        }
                    }
                    want["ground"] = match got.ground {
                        Ground::Named(name) => json!(name),
                        Ground::Slots(slots) => json!(slots),
                    };
                    want["inverse"] = json!(got.inverse);
                    want
                }
            };
            json!({"want": want})
        });
        assert!(replayed > 100);
    }
}
