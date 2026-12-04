//! The nouns an author reaches for in `type:` that are no tag: the shapes dbt Charts draws by
//! composing fields (and the recipe), the shapes it cannot draw, and the words that say so.

/// Each noun in its normalized spelling (lowercase, no spaces, hyphens or underscores) and its recipe.
const RECIPES: &[(&str, &str)] = &[
    ("streamgraph", "type: area with color: and style.stack: center"),
    ("stackedarea", "type: area with color: and style.stack: zero"),
    ("stackedbar", "type: bar with color: and style.stack: zero"),
    ("groupedbar", "type: bar with color: and style.stack: none"),
    ("clusteredbar", "type: bar with color: and style.stack: none"),
    ("horizontalbar", "type: bar with style.orientation: horizontal"),
    ("column", "type: bar with style.orientation: vertical"),
    ("100%stacked", "type: bar or type: area with color: and style.stack: normalize"),
    ("percentstackedbar", "type: bar with color: and style.stack: normalize"),
    ("normalizedbar", "type: bar with color: and style.stack: normalize"),
    ("smallmultiples", "multiples.rows: <column> (or multiples.columns:) on a cartesian chart"),
    ("trellis", "multiples.rows: <column> (or multiples.columns:) on a cartesian chart"),
    ("faceted", "multiples.rows: <column> (or multiples.columns:) on a cartesian chart"),
    ("dualaxis", "layers: on a cartesian chart, with axis_y.position: right on the added layer for its own y-axis"),
    ("combo", "layers: on a cartesian chart, with axis_y.position: right on the added layer for its own y-axis"),
    ("barandline", "layers: on a cartesian chart, with axis_y.position: right on the added layer for its own y-axis"),
    ("stackedcolumn", "type: bar with style.orientation: vertical, color:, and style.stack: zero"),
    ("groupedcolumn", "type: bar with style.orientation: vertical, color:, and style.stack: none"),
    ("clusteredcolumn", "type: bar with style.orientation: vertical, color:, and style.stack: none"),
    ("rowchart", "type: bar with style.orientation: horizontal"),
    ("verticalbar", "type: bar with style.orientation: vertical"),
    ("streamchart", "type: area with color: and style.stack: center"),
    ("lollipop", "type: bar with style.marks.bar.band_width thinned to a stem, plus a layers: scatter on the same y (style.marks.bar.size, a fixed pixel width, thins the bar too and wins over band_width)"),
    ("bullet", "type: bar with style.stack: zero, style.series_order: data and color: on the qualitative range column — one row per (category, band) — plus a layers: bar on the value and a layers: line on the target, both reading their own one-row-per-category source via layers[].query (sharing the ranges' rows multiplies each by the band count). Thin the value bar with style.marks.bar.band_width so the ranges stay visible, give the target style.marks.line.curve: step with connect: false for the goal tick, and set style.orientation: vertical"),
    ("slope", "type: line with a two-category x and color: on the series column (year-shaped x values resolve to a continuous temporal scale, which fills in the span between the pair)"),
    ("bump", "type: line on a rank column with color: on the series column (the data is entity x period x rank, so without it the rows collide on the period key) and a descending style.axis_y.scale.continuous.domain (e.g. [6, 1]) so rank 1 is on top"),
    ("dotplot", "type: scatter with a categorical x and a measure y; for several dots per category use long-format rows with color: on the series column rather than layers:, which keeps the shape rotatable"),
    ("clevelanddotplot", "type: scatter with a categorical x and a measure y; for several dots per category use long-format rows with color: on the series column rather than layers:, which keeps the shape rotatable"),
    ("dumbbell", "type: bar with y_start for one end and y for the other, thinned to a stem with style.marks.bar.band_width (0.03), plus a layers: scatter on each end. The y dot wears the stem's legend color, so paint only the y_start dot, with layers[].style.marks.point.color"),
    ("barbell", "type: bar with y_start for one end and y for the other, thinned to a stem with style.marks.bar.band_width (0.03), plus a layers: scatter on each end. The y dot wears the stem's legend color, so paint only the y_start dot, with layers[].style.marks.point.color"),
    ("connecteddotplot", "type: bar with y_start for one end and y for the other, thinned to a stem with style.marks.bar.band_width (0.03), plus a layers: scatter on each end. The y dot wears the stem's legend color, so paint only the y_start dot, with layers[].style.marks.point.color"),
    ("rangeddot", "type: bar with y_start for the low end, drawn as a pale interval (color: from style.color.categorical.palette), plus a layers: scatter on the point estimate"),
    ("floatingbar", "type: bar with y_start, so the bar runs from y_start to y instead of from zero"),
    ("rangebar", "type: bar with y_start, so the bar runs from y_start to y instead of from zero"),
    ("waterfall", "type: bar with y_start and y from a running total the query computes over one row per step (SUM(delta) OVER (ORDER BY ord) - delta and SUM(delta) OVER (ORDER BY ord), ord unique per step; the opening and closing totals are rows starting at 0), color: on the query's own direction column pinned with board category_colors, style.overlap: full so each step's bar fills its band instead of splitting into a grouped slot, and style.orientation: vertical"),
    ("bridgechart", "type: bar with y_start and y from a running total the query computes over one row per step (SUM(delta) OVER (ORDER BY ord) - delta and SUM(delta) OVER (ORDER BY ord), ord unique per step; the opening and closing totals are rows starting at 0), color: on the query's own direction column pinned with board category_colors, style.overlap: full so each step's bar fills its band instead of splitting into a grouped slot, and style.orientation: vertical"),
    ("candlestick", "type: bar with y_start: low and y: high as a thin wick, plus a layers: bar with y_start: open and y: close as the body. Same-color convention: color: on the query's session column on both the base bar and the body layer, with style.marks.bar.border.width: 0 to drop the knockout outline and border.radius: 0 for square candles. Ink-outline convention: no color: on the base bar (an ink palette slot), color: on the body layer alone, and style.marks.bar.border in ink"),
    ("ohlc", "type: bar with y_start: low and y: high as a thin wick, plus a layers: bar with y_start: open and y: close as the body. Same-color convention: color: on the query's session column on both the base bar and the body layer, with style.marks.bar.border.width: 0 to drop the knockout outline and border.radius: 0 for square candles. Ink-outline convention: no color: on the base bar (an ink palette slot), color: on the body layer alone, and style.marks.bar.border in ink"),
    ("stockchart", "type: bar with y_start: low and y: high as a thin wick, plus a layers: bar with y_start: open and y: close as the body. Same-color convention: color: on the query's session column on both the base bar and the body layer, with style.marks.bar.border.width: 0 to drop the knockout outline and border.radius: 0 for square candles. Ink-outline convention: no color: on the base bar (an ink palette slot), color: on the body layer alone, and style.marks.bar.border in ink"),
    ("gantt", "type: bar with a date y and a date y_start, style.orientation: horizontal so time runs left to right, keeping the query's row order rather than the usual value-descending default"),
];

/// Shapes dbt Charts cannot draw at all, normalized.
const UNSUPPORTED: &[&str] = &[
    "alluvial",
    "chord",
    "gauge",
    "marimekko",
    "network",
    "radar",
    "sankey",
    "spider",
    "sunburst",
    "treemap",
    "violin",
    "wordcloud",
];

/// Trailing words that name the medium rather than the shape. Stripped only as a fallback after
/// the full spelling misses: "dot plot" and "box plot" are shapes whose own last word is in this
/// set.
const GENERIC_TAILS: [&str; 4] = ["chart", "graph", "plot", "diagram"];

fn normalize(noun: &str) -> String {
    noun.trim()
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_' && *c != '-')
        .collect()
}

/// The spellings to try for one authored noun, most specific first.
fn keys(noun: &str) -> Vec<String> {
    let full = normalize(noun);
    let stripped = GENERIC_TAILS
        .iter()
        .filter_map(|tail| full.strip_suffix(tail).filter(|rest| !rest.is_empty()))
        .map(str::to_string)
        .collect::<Vec<_>>();
    std::iter::once(full).chain(stripped).collect()
}

fn supported() -> String {
    crate::extra_field::chart_types().join(", ")
}

/// The refusal text for a `type:` that is a known shape, not a tag: its recipe, the project
/// template that draws it, or the plain "no built-in type". `None` for any other word, which keeps
/// the tag list and the nearest tag.
pub(crate) fn unknown_type(given: &str, templates: &[String]) -> Option<String> {
    let keys = keys(given);
    let supported = supported();
    if let Some(recipe) = keys.iter().find_map(|k| {
        RECIPES
            .iter()
            .find_map(|(noun, recipe)| (noun == k).then_some(*recipe))
    }) {
        return Some(format!(
            "Unknown chart type {}. dbt Charts draws that shape as {recipe}. Run `dct skills \
             chart` for the chart reference. Supported chart types: {supported}.",
            diagnostic::py_str_repr(given)
        ));
    }
    if !keys.iter().any(|k| UNSUPPORTED.contains(&k.as_str())) {
        return None;
    }
    let given = diagnostic::py_str_repr(given);
    Some(match templates.iter().find(|t| keys.contains(&normalize(t))) {
        Some(template) => format!(
            "Unknown chart type {given}. This project has a template for that shape: use `type: \
             custom` with `template: {template}`. Run `dct describe templates/` for its channels \
             and options. Supported chart types: {supported}."
        ),
        None => format!(
            "Unknown chart type {given}. dbt Charts has no built-in type for that shape; draw it \
             with `type: custom`, a sandboxed Jinja SVG template (`template:` names \
             templates/<name>.svg.j2, or `svg:` carries the source inline). Run `dct skills \
             custom-chart-build` for the contract. Supported chart types: {supported}."
        ),
    })
}

/// The edit for chart `chart` with no `type:`, read off the keys it does have.
pub(crate) fn missing_type(chart: &str, authored: &yaml::Node) -> String {
    let lead = "Missing required field 'type'.";
    let yaml::Kind::Map(map) = &authored.kind else {
        return format!("{lead} Add `type:` to `charts.{chart}`, one of: {}.", supported());
    };
    let valid = crate::extra_field::chart_types();
    let is_tag = |k: &str| valid.iter().any(|t| t == k);
    if let Some((family, _)) = map
        .iter()
        .find(|(k, e)| is_tag(k) && matches!(e.value.kind, yaml::Kind::Map(_)))
    {
        return format!(
            "{lead} Write `type: {family}` under `charts.{chart}` and move the keys under \
             `{family}:` up one level."
        );
    }
    let chart_fields = crate::extra_field::families().values().flatten();
    let known: Vec<&String> = chart_fields.collect();
    let renamed = map.iter().find(|(k, e)| {
        !known.contains(k)
            && matches!(&e.value.kind, yaml::Kind::Scalar(yaml::Value::Str(v)) if is_tag(v))
    });
    match renamed {
        Some((key, _)) => format!("{lead} Rename `{key}:` to `type:`."),
        None => format!("{lead} Add `type:` to `charts.{chart}`, one of: {}.", supported()),
    }
}

/// The refusal text for a layout item (a mapping beside `rows`, `cols`, `grid` or `tabs` entries)
/// that holds no layout key and no `type:`: its keys, and what the slot accepts.
pub(crate) fn untyped_item(keys: &[&str]) -> String {
    format!(
        "this item has no `type:` (keys present: {}). Accepted here: a chart id, a layout \
         container (rows, cols, grid or tabs), or an inline chart whose `type:` is one of: {}.",
        keys.join(", "),
        supported()
    )
}
