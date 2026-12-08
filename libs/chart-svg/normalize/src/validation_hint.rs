//! The one-edit fixes Python's error formatter gives a field the model refused: a bar label
//! position written as a side, a mapping with an empty key, a mapping where the one number of
//! `style.frame.margin` goes, and a number or boolean where a string goes. Each reads the value
//! the author wrote.

use crate::extra_field::at_path;
use diagnostic::Diagnostic;
use pyrepr::py_str_repr;
use serde_json::Value as Json;
use yaml::{Kind, Node, Value};

/// What `position` is relative to a bar's end, whatever its orientation.
const BAR_POSITION_FOR_WORD: [(&str, &str); 6] = [
    ("right", "above"),
    ("end", "above"),
    ("outside", "above"),
    ("inside", "top"),
    ("left", "bottom"),
    ("start", "bottom"),
];

fn bar_position_meaning(orientation: &str, replacement: &str) -> Option<&'static str> {
    Some(match (orientation, replacement) {
        ("horizontal", "above") => "puts the label past the end of the bar (right)",
        ("horizontal", "top") => "puts the label inside the end of the bar",
        ("horizontal", "bottom") => "puts the label inside the start of the bar (left)",
        ("vertical", "above") => "puts the label over the top of the bar",
        ("vertical", "top") => "puts the label inside the top of the bar",
        ("vertical", "bottom") => "puts the label inside the base of the bar",
        _ => return None,
    })
}

fn scalar_str(node: &Node) -> Option<&str> {
    match &node.kind {
        Kind::Scalar(Value::Str(s)) => Some(s),
        _ => None,
    }
}

/// The message and hint for a side or edge word written as a bar label `position`; `None` when
/// the word has no known replacement, so the allowed-values list stays.
fn bar_position(path: &[String], board: &Node, word: &str) -> Option<(String, String)> {
    let replacement = BAR_POSITION_FOR_WORD
        .iter()
        .find_map(|(w, r)| (*w == word).then_some(*r))?;
    let orientation = at_path(
        board,
        &[
            path.get(..2)?.to_vec(),
            vec!["style".into(), "orientation".into()],
        ]
        .concat(),
    )
    .and_then(scalar_str);
    let message = format!("{} is not a bar label position", py_str_repr(word));
    let edit = format!("write `position: {replacement}`");
    let hint = match orientation.and_then(|o| Some((o, bar_position_meaning(o, replacement)?))) {
        Some((orientation, meaning)) => {
            let sides = if orientation == "vertical" && matches!(word, "left" | "right") {
                " A vertical bar has no left or right."
            } else {
                ""
            };
            format!("On a {orientation} bar, `{replacement}` {meaning}; {edit}.{sides}")
        }
        None => format!(
            "`position` is relative to the bar's end: `{replacement}` puts the label past it \
             (right of a horizontal bar, over a vertical one); {edit}."
        ),
    };
    Some((message, hint))
}

/// What the author typed after the key on a single-line scalar: YAML reads `No` as false and
/// `0.50` as 0.5, and a quote fix must echo what was written.
fn authored_text(node: &Node, text: &str) -> Option<String> {
    let line = text.get(node.span.start..)?.lines().next()?;
    let value = match line.find(" #").or_else(|| line.find("\t#")) {
        Some(at) => line.get(..at)?,
        None => line,
    };
    Some(value.trim().to_string()).filter(|v| !v.is_empty())
}

const STRING_EXPECTED: &str = "Input should be a valid string";

/// The spark variants that were renamed, and what each became.
const SPARK_RENAMED: [(&str, &str); 3] = [
    (
        "progress",
        "'bar' (no max, no track) or 'bar_normalize' (with max, with background track)",
    ),
    ("bars", "'columns' (multi-value vertical bars)"),
    (
        "histogram",
        "'columns' — pre-bin in SQL (width_bucket / histogram_continuous) and render as columns",
    ),
];

/// A literal color written where the chart's color channel takes a column.
const LITERAL_COLOR_PATTERN: &str = "String should match pattern '^(?:[^#]|$)'";

fn hint(path: &[String], node: &Node, pydantic_msg: &str, text: &str) -> Option<String> {
    let field = path.last()?;
    let axis_label = field == "x_label" || field == "y_label";
    let in_frame = path.iter().rev().nth(1).is_some_and(|p| p == "frame");
    match &node.kind {
        Kind::Map(_) if in_frame && field == "margin" => Some(
            "`style.frame.margin` is one number, the same on every side. Per-side spacing is \
             `style.margin` or `style.padding`: `{top: …, right: …, bottom: …, left: …}`."
                .into(),
        ),
        Kind::Map(map)
            if map
                .values()
                .any(|e| matches!(e.value.kind, Kind::Scalar(Value::Null))) =>
        {
            let empty = map.iter().find_map(|(k, e)| {
                matches!(e.value.kind, Kind::Scalar(Value::Null)).then_some(k)
            })?;
            Some(format!(
                "`{empty}:` is empty: indent the lines that follow so they sit under `{empty}:`, \
                 not beside it."
            ))
        }
        Kind::Scalar(Value::Bool(b)) if axis_label && pydantic_msg == STRING_EXPECTED => {
            let axis = format!("style.axis_{}.title", field.chars().next()?);
            Some(if *b {
                format!("Delete `{field}`: the axis title shows by default.")
            } else {
                format!(
                    "To hide the axis title, delete `{field}` and set `{axis}.visible: false` on \
                     this chart."
                )
            })
        }
        Kind::Map(map) if axis_label && pydantic_msg == STRING_EXPECTED => {
            let axis = format!("style.axis_{}.title", field.chars().next()?);
            let text = map
                .values()
                .find_map(|e| scalar_str(&e.value))
                .unwrap_or("...");
            Some(format!(
                "`{field}` is the axis title text only: `{field}: {}`. Its look (font, angle, \
                 visible) is `{axis}`.",
                Json::String(text.into())
            ))
        }
        _ if field == "sizes"
            && path.iter().rev().nth(1).is_some_and(|p| p == "heading")
            && pydantic_msg == "Input should be a valid list" =>
        {
            Some(
                "`sizes` is the H1–H6 heading ramp, a list of six sizes, largest first: `sizes: \
                 [28, 20, 16, 14, 12, 12]`."
                    .into(),
            )
        }
        Kind::Scalar(Value::Str(old))
            if SPARK_RENAMED.iter().any(|(name, _)| name == old)
                && (field == "spark"
                    || (field == "type" && path.iter().rev().nth(1).is_some_and(|p| p == "spark"))) =>
        {
            SPARK_RENAMED
                .iter()
                .find_map(|(name, says)| (name == old).then(|| format!("spark.type '{name}' renamed to {says}")))
        }
        Kind::Scalar(Value::Number(_) | Value::Bool(_)) if pydantic_msg == STRING_EXPECTED => {
            let received = match &node.kind {
                Kind::Scalar(Value::Bool(b)) => {
                    format!("a boolean: {}", if *b { "True" } else { "False" })
                }
                _ => format!("a number: {}", node.to_json()),
            };
            let quote_it = match authored_text(node, text) {
                Some(literal) => format!("`{field}: {}`", Json::String(literal)),
                None => format!("the value of `{field}`"),
            };
            Some(format!(
                "`{field}` expects a string; received {received}. Quote it: {quote_it}."
            ))
        }
        _ => None,
    }
}

fn set_message(d: &mut Diagnostic, message: String) {
    d.params.insert("pydantic_msg", Json::String(message));
}

/// The refusal of a chart or query whose required `type:` is absent: the edit that adds it.
fn missing_type(d: &mut Diagnostic, path: &[String], board: &Node) -> bool {
    let [root, name, field] = path else {
        return false;
    };
    let Some(owner) = at_path(board, &[root.clone(), name.clone()]) else {
        return false;
    };
    let message = match root.as_str() {
        "charts" if field == "type" => crate::chart_shapes::missing_type(name, owner),
        "queries"
            if field == "type"
                && ["schema", "table"]
                    .iter()
                    .any(|k| at_path(owner, &[(*k).to_string()]).is_some()) =>
        {
            "A schema query needs `type: schema`; the type is never inferred.".to_string()
        }
        _ => return false,
    };
    set_message(d, message);
    true
}

/// The refusal of a value whose whole message is the edit: a literal color on the color channel,
/// a warning code a chart cannot suppress, a chart `type:` that is a known shape.
fn whole_message(path: &[String], word: &str, pydantic_msg: &str, templates: &[String]) -> Option<String> {
    let in_chart = path.first().is_some_and(|p| p == "charts");
    match path {
        [_, _, field] if in_chart && field == "color" && pydantic_msg == LITERAL_COLOR_PATTERN => {
            Some(format!(
                "chart.color is a data channel (bare field name only); a literal color like \
                 '{word}' belongs on the chart's mark (a bar chart's shown; a line's is \
                 marks.line.stroke.color, a point's marks.point.color):\n  style:\n    marks:\n      \
                 bar:\n        color: '{word}'"
            ))
        }
        [_, _, field] if in_chart && field == "type" && pydantic_msg.starts_with("Input should be") => {
            crate::chart_shapes::unknown_type(word, templates)
        }
        [.., list, _] if in_chart && list == "warnings_ignore" => Some(format!(
            "unknown or query-domain warning code {} in warnings_ignore. Use a registered WARN-* \
             code (error codes cannot be suppressed); a query-domain code never carries a chart \
             id, so write it on the query that raised it: `queries.<name>.ignore: [{word}]`.",
            py_str_repr(word)
        )),
        _ => None,
    }
}

/// `d` with the one-edit fix of the value it refused, when it has one. `templates` are the
/// project's template names.
pub(crate) fn special(mut d: Diagnostic, board: &Node, text: &str, templates: &[String]) -> Diagnostic {
    if d.code != "ERR-VALIDATION-FIELD" {
        return d;
    }
    // A refusal raised outside the model's parse carries no model path, only its `field_path` param.
    let Some(path) = d.path.clone().map(|p| p.0).or_else(|| {
        let field = d.params.get("field_path")?.as_str()?;
        Some(field.split('.').map(String::from).collect())
    }) else {
        return d;
    };
    let pydantic_msg = d
        .params
        .get("pydantic_msg")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_string();
    if pydantic_msg == "Field required" && missing_type(&mut d, &path, board) {
        return d;
    }
    let Some(node) = at_path(board, &path) else {
        return d;
    };
    if let Some(message) = scalar_str(node)
        .and_then(|word| whole_message(&path, word, &pydantic_msg, templates))
    {
        set_message(&mut d, message);
        return d.without_hint();
    }
    if path.ends_with(&[
        "marks".into(),
        "bar".into(),
        "labels".into(),
        "position".into(),
    ]) {
        if let Some((message, hint)) =
            scalar_str(node).and_then(|word| bar_position(&path, board, word))
        {
            set_message(&mut d, message);
            return d.with_hint(hint);
        }
    }
    match hint(&path, node, &pydantic_msg, text) {
        Some(h) => d.with_hint(h),
        None => d,
    }
}
