//! The 0.13.0 -> 0.14.0 boundary.
//!
//! - **`style.charts.tooltip.max_rows` is removed.** An x-unified tooltip lists every series
//!   and folds into "+N" only the rows the viewport has no room for.
//! - **`style.charts.view` is renamed `style.charts.plot`**: one `Move`, on the theme and
//!   board tiers and every nested board. The block sizes and borders the area inside the
//!   axes; `plot.background` is new.
//! - **A font family that was a figure style or a weight becomes the family plus `features`.**
//!   Wherever a font slot's `family` names a retired family first, that entry is respelled and
//!   the slot gains the OpenType tags the family baked in: `dbt Sans Tabular` (and its
//!   `Medium`, `SemiBold` and `Bold` cuts) is `'Inter Variable'` with `features: [tnum]`;
//!   `dbt Serif Oldstyle Tabular` is `'Source Serif 4'` with `[onum, tnum]` and `dbt Serif
//!   Oldstyle Proportional` with `[onum]`; the static weight families `Inter Variable Medium`,
//!   `SemiBold`, `Bold` and `dbt Serif Medium`, `SemiBold` become their variable family alone,
//!   the weight staying on `weight:`. The rest of the stack is kept, and tags the slot already
//!   authors are kept in front. Both spellings are strings in the current grammar, so the
//!   move is `live`: the document alone decides, at every `family` the grammar holds.
//! - **A point map's `basemap:` splits into content and style.** `basemap.source` becomes the
//!   chart's `geo_source` (the key a geoshape already reads), and `basemap.fill` and `stroke`
//!   become `style.basemap.fill` and `stroke`, so the colors cascade from the theme and board
//!   like every other style. A `basemap.source` beside a `geo_source` refuses: both name the
//!   geography.
//! - **`style.basemap.source` is removed** wherever a style held it (theme, board, chart): no
//!   reader ever drew it, and a theme cannot name a chart's geography.
//! - **A point map's `geo`, `lookup` and `value` are removed.** No point map ever read them:
//!   points sit at `latitude`/`longitude`, and `geo_source` names the regions behind them.
//! - **Grammar keywords are snake_case.** `bar-normalize` (a table spark's `type`, or the
//!   shorthand `spark:`) is `bar_normalize`, `style.variables.position: title-inline` is
//!   `title_inline`, `style.font.emoji: system-default` is `system_default`, and a board's
//!   `html_policy` tiers `trusted-raw` and `safe-subset` are `trusted_raw` and `safe_subset`.
//!   Each is a value respelled where the field is authored; catalog slugs and upstream names
//!   keep their hyphens (`docs/contributing/grammar-value-spelling.md`).

use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::Value as Json;

use crate::decl::{path, value_map, Declarations, Deletion, Grammars, Move, Rewrote};
use crate::v0_12_0::{holder, value_at};

const RENAMES: &[(&[&str], &[&str])] = &[(&["charts", "plot"], &["charts", "view"])];

const POINT_MAP_TYPES: [&str; 2] = ["point_map", "bubble_map"];
const STYLE_BASEMAP_SOURCE_REASON: &str = "A style never chose a map's geography and nothing drew it. Set `geo_source:` on the chart.";
const POINT_MAP_GEO_REASON: &str = "A point map never read `geo`, `lookup` or `value`: points sit at `latitude` and `longitude`, and `geo_source` names the regions drawn behind them.";
const TOOLTIP_MAX_ROWS_REASON: &str = "A multi-series tooltip lists every series and folds into \"+N\" only the rows the viewport has no room for.";

pub fn declarations(g: &Grammars) -> Declarations {
    let mut max_rows = Deletion::new(
        g.source,
        g.target,
        &["style", "charts", "tooltip", "max_rows"],
    );
    max_rows.reason = Some(TOOLTIP_MAX_ROWS_REASON.into());
    let del = |parts: &[&str], reason: &str, chart_type: Option<&str>| {
        let mut d = Deletion::new(g.source, g.target, parts);
        d.reason = Some(reason.into());
        d.chart_type = chart_type.map(str::to_string);
        d
    };
    let mut deletions = vec![
        max_rows,
        del(&["style", "charts", "point_map", "basemap", "source"], STYLE_BASEMAP_SOURCE_REASON, None),
        del(&["style", "charts", "geoshape", "basemap"], STYLE_BASEMAP_SOURCE_REASON, None),
    ];
    for t in ["map", "geoshape"] {
        deletions.push(del(&["style", "basemap"], STYLE_BASEMAP_SOURCE_REASON, Some(t)));
    }
    let mut moves = g.suffix_rename_moves(RENAMES, None, None);
    moves.extend(retired_family_moves(g));
    moves.extend(respelled_keywords(g));
    for t in POINT_MAP_TYPES {
        deletions.push(del(&["style", "basemap", "source"], STYLE_BASEMAP_SOURCE_REASON, Some(t)));
        for key in ["geo", "lookup", "value"] {
            deletions.push(del(&[key], POINT_MAP_GEO_REASON, Some(t)));
        }
        moves.extend(g.suffix_rename_moves(
            &[
                (&["geo_source"], &["basemap", "source"]),
                (&["style", "basemap", "fill"], &["basemap", "fill"]),
                (&["style", "basemap", "stroke"], &["basemap", "stroke"]),
            ],
            None,
            Some(t),
        ));
    }
    Declarations {
        moves,
        deletions,
        ..Declarations::default()
    }
}

/// Each dashed keyword with the snake_case one that replaces it, at the fields that author it.
type Tails = &'static [&'static [&'static str]];
type Respellings = &'static [(&'static str, &'static str)];
const DASHED_KEYWORDS: &[(Tails, Respellings)] = &[
    (&[&["spark"], &["spark", "type"]], &[("bar-normalize", "bar_normalize")]),
    (&[&["variables", "position"]], &[("title-inline", "title_inline")]),
    (&[&["font", "emoji"]], &[("system-default", "system_default")]),
    (&[&["html_policy"]], &[("trusted-raw", "trusted_raw"), ("safe-subset", "safe_subset")]),
];

fn respelled_keywords(g: &Grammars) -> Vec<Move> {
    DASHED_KEYWORDS
        .iter()
        .flat_map(|(tails, renames)| {
            let renames = Arc::new(value_map(renames));
            tails.iter().flat_map(move |tail| g.suffix_rename_moves(&[(tail, tail)], Some(renames.clone()), None))
        })
        .collect()
}

/// A retired family, the family that replaces it and the OpenType tags it had baked in.
const RETIRED_FAMILIES: &[(&str, &str, &[&str])] = &[
    ("dbt Sans Tabular", "Inter Variable", &["tnum"]),
    ("dbt Sans Tabular Medium", "Inter Variable", &["tnum"]),
    ("dbt Sans Tabular SemiBold", "Inter Variable", &["tnum"]),
    ("dbt Sans Tabular Bold", "Inter Variable", &["tnum"]),
    ("dbt Serif Oldstyle Tabular", "Source Serif 4", &["onum", "tnum"]),
    ("dbt Serif Oldstyle Proportional", "Source Serif 4", &["onum"]),
    ("Inter Variable Medium", "Inter Variable", &[]),
    ("Inter Variable SemiBold", "Inter Variable", &[]),
    ("Inter Variable Bold", "Inter Variable", &[]),
    ("dbt Serif Medium", "Source Serif 4", &[]),
    ("dbt Serif SemiBold", "Source Serif 4", &[]),
];

/// The first entry of a font stack, unquoted, and the stack after it (from its comma on).
fn primary_entry(stack: &str) -> (&str, &str) {
    let stack = stack.trim_start();
    let quote = stack.chars().next().filter(|c| matches!(c, '\'' | '"'));
    let (name, rest) = match quote.and_then(|q| stack.get(1..).and_then(|s| s.split_once(q))) {
        Some((name, rest)) => (name, rest),
        None => stack.split_once(',').map_or((stack, ""), |(name, _)| {
            (name, stack.get(name.len()..).unwrap_or_default())
        }),
    };
    (name.trim(), rest.trim_start())
}

fn retired_family(doc: &Json, source: &[String], value: &Json) -> Result<Rewrote, String> {
    let leave = Rewrote {
        leave: true,
        ..Rewrote::default()
    };
    // Runs at every `family` of every document: most hold no retired name.
    let Some(stack) = value
        .as_str()
        .filter(|s| s.contains("dbt S") || s.contains("Inter Variable "))
    else {
        return Ok(leave);
    };
    let (primary, rest) = primary_entry(stack);
    let Some((_, family, tags)) = RETIRED_FAMILIES.iter().find(|(old, ..)| *old == primary) else {
        return Ok(leave);
    };
    let slot = holder(source, 1);
    let features_at = [&slot[..], &path(&["features"])[..]].concat();
    let mut features = match value_at(doc, &features_at) {
        None | Some(Json::Null) => Vec::new(),
        Some(Json::Array(items)) => items.clone(),
        Some(_) => {
            return Err(format!(
                "Cannot migrate `{}`: `features` beside it must be a list of OpenType tags.",
                source.join(".")
            ))
        }
    };
    for tag in *tags {
        if !features.iter().any(|f| f.as_str() == Some(tag)) {
            features.push(Json::from(*tag));
        }
    }
    let stack = if rest.is_empty() {
        format!("'{family}'")
    } else {
        format!("'{family}'{}{rest}", if rest.starts_with(',') { "" } else { " " })
    };
    let notice = if tags.is_empty() {
        format!("`{primary}` was a static weight cut: the family is now `{family}`, and the weight comes from `weight:`.")
    } else {
        format!(
            "`{primary}` had its figures baked in: the family is now `{family}` with `features: [{}]`.",
            tags.join(", ")
        )
    };
    let writes = if tags.is_empty() {
        Vec::new()
    } else {
        vec![(features_at, Some(Json::Array(features)))]
    };
    Ok(Rewrote {
        value: Some(Json::from(stack)),
        notice: Some(notice),
        writes,
        leave: false,
    })
}

/// One live identity move per `family` the grammar holds.
fn retired_family_moves(g: &Grammars) -> Vec<Move> {
    let nesting = g.nesting_prefixes();
    let tail = path(&["family"]);
    g.paths_ending(&BTreeSet::from([tail.clone()]))
        .into_iter()
        .filter(|p| p.ends_with(&tail))
        .filter(|p| g.source_schema.path_exists(p, false))
        .map(|p| {
            let mut m = Move::new(g.source, g.target, p.clone(), p);
            m.rewrite_in_document = Some(Arc::new(retired_family));
            m.live = true;
            m.sub_board_prefixes = nesting.clone();
            m
        })
        .collect()
}
