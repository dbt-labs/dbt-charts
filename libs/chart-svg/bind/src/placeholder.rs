//! The rows a chart with none draws over when the host asks for placeholders: a port of
//! `render/placeholder.py`'s `generate_placeholder_data` and the generators it calls, one function
//! per Python function, with production's values, order and column names. The same literals
//! production's `literal_schema` types: text and whole numbers only.

use column_types::{ColumnType, ColumnTypes, Dataset};
use serde_json::{Map, Value};

type Row = Map<String, Value>;

/// What `generate_placeholder_data` reads of the chart: its type, `x`, the first of its `y`, and
/// its small-multiples fields (`multiples` lives on the cartesian families only).
pub struct Spec<'a> {
    pub chart_type: &'a str,
    pub x: Option<&'a str>,
    pub y: Option<&'a str>,
    pub multiples: Option<Multiples<'a>>,
}

/// A chart's `multiples:` fields.
pub struct Multiples<'a> {
    pub rows: Option<&'a str>,
    pub columns: Option<&'a str>,
}

/// `placeholder.py::generate_placeholder_data`: the rows for `spec`, typed by their own literals.
pub fn generate_placeholder_data(spec: &Spec) -> Result<Dataset, String> {
    let x_field = spec.x.filter(|x| !x.is_empty()).unwrap_or("category");
    let y_field = spec.y.filter(|y| !y.is_empty()).unwrap_or("value");
    let mut rows = placeholder_rows(spec.chart_type, x_field, y_field)?;
    if let Some(multiples) = &spec.multiples {
        rows = expand_for_multiples(rows, multiples);
    }
    let mut schema = ColumnTypes::default();
    for row in &rows {
        for (name, cell) in row {
            let kind = if cell.is_string() { ColumnType::String } else { ColumnType::Integer };
            schema.0.insert(name.clone(), kind);
        }
    }
    Ok(Dataset { rows: rows.into(), schema, ..Dataset::default() })
}

/// `placeholder.py::_placeholder_rows`: the base rows for a chart type, before small-multiples expansion.
fn placeholder_rows(chart_type: &str, x_field: &str, y_field: &str) -> Result<Vec<Row>, String> {
    match chart_type {
        "line" | "area" => generate_line_placeholder(x_field, y_field),
        "scatter" | "circle" => Ok(generate_scatter_placeholder(
            if x_field != "category" { x_field } else { "x" },
            if y_field != "value" { y_field } else { "y" },
        )),
        "pie" | "donut" => generate_pie_placeholder(x_field, y_field),
        "table" => generate_table_placeholder(),
        "kpi" => Ok(generate_kpi_placeholder(y_field)),
        "histogram" => Ok(generate_histogram_placeholder()),
        "boxplot" => generate_boxplot_placeholder(x_field, y_field),
        "heatmap" | "rect" => generate_heatmap_placeholder(),
        "spark_bar" => generate_spark_bar_placeholder(x_field, y_field),
        // "bar", "column", and production's default.
        _ => generate_bar_placeholder(x_field, y_field),
    }
}

fn row<const N: usize>(cells: [(&str, Value); N]) -> Row {
    cells.into_iter().map(|(name, cell)| (name.to_string(), cell)).collect()
}

/// `placeholder.py::_expand_for_multiples`: the base rows crossed with two synthetic values per facet field.
fn expand_for_multiples(base: Vec<Row>, multiples: &Multiples) -> Vec<Row> {
    let fields: Vec<&str> = [multiples.rows, multiples.columns].into_iter().flatten().filter(|f| !f.is_empty()).collect();
    if fields.is_empty() {
        return base;
    }
    let mut combos: Vec<Row> = vec![Row::new()];
    for field in fields {
        combos = combos
            .iter()
            .flat_map(|combo| {
                ["A", "B"].map(|letter| {
                    let mut crossed = combo.clone();
                    crossed.insert(field.to_string(), Value::String(format!("{field} {letter}")));
                    crossed
                })
            })
            .collect();
    }
    combos
        .iter()
        .flat_map(|combo| {
            base.iter().map(|base_row| {
                let mut crossed = base_row.clone();
                crossed.extend(combo.clone());
                crossed
            })
        })
        .collect()
}

/// A board word with its `{letter}` or `{n}` filled (`board_word`).
fn word(id: &str, arg: Option<(&str, &str)>) -> Result<Value, String> {
    let args: Vec<(&str, &str)> = arg.into_iter().collect();
    display_text::language::tr(id, None, &args).map(Value::String)
}

/// `placeholder.py::_category`.
fn category(letter: &str) -> Result<Value, String> {
    word("placeholder.category", Some(("letter", letter)))
}

/// `placeholder.py::_generate_bar_placeholder`.
fn generate_bar_placeholder(x_field: &str, y_field: &str) -> Result<Vec<Row>, String> {
    ["A", "B", "C", "D", "E"]
        .into_iter()
        .zip([100, 75, 50, 85, 60])
        .map(|(letter, value)| Ok(row([(x_field, category(letter)?), (y_field, value.into())])))
        .collect()
}

/// `placeholder.py::_generate_line_placeholder`.
fn generate_line_placeholder(x_field: &str, y_field: &str) -> Result<Vec<Row>, String> {
    let time_field = if x_field != "category" { x_field } else { "month" };
    let locale = crate::time_locale::active_time_locale()?;
    [10, 25, 40, 35, 50, 45, 60]
        .into_iter()
        .enumerate()
        .map(|(month, value)| Ok(row([(time_field, Value::String(locale.short_months[month].clone())), (y_field, value.into())])))
        .collect()
}

/// `placeholder.py::_generate_scatter_placeholder`.
fn generate_scatter_placeholder(x_field: &str, y_field: &str) -> Vec<Row> {
    [(10, 20), (25, 45), (35, 30), (50, 60), (65, 55), (75, 80), (90, 70), (40, 50), (55, 40), (80, 90)]
        .into_iter()
        .map(|(x, y)| row([(x_field, Value::from(x)), (y_field, Value::from(y))]))
        .collect()
}

/// `placeholder.py::_generate_pie_placeholder`.
fn generate_pie_placeholder(x_field: &str, y_field: &str) -> Result<Vec<Row>, String> {
    ["A", "B", "C", "D"]
        .into_iter()
        .zip([40, 30, 20, 10])
        .map(|(letter, value)| Ok(row([(x_field, word("placeholder.segment", Some(("letter", letter)))?), (y_field, value.into())])))
        .collect()
}

/// `placeholder.py::_generate_table_placeholder`.
fn generate_table_placeholder() -> Result<Vec<Row>, String> {
    let active = word("placeholder.status_active", None)?;
    let statuses = [active.clone(), word("placeholder.status_pending", None)?, active.clone(), word("placeholder.status_inactive", None)?, active];
    (1..=5)
        .zip([123, 456, 789, 234, 567])
        .zip(statuses)
        .map(|((number, value), status)| {
            Ok(row([("name", word("placeholder.item", Some(("n", &number.to_string())))?), ("value", value.into()), ("status", status)]))
        })
        .collect()
}

/// `placeholder.py::_generate_kpi_placeholder`.
fn generate_kpi_placeholder(value_field: &str) -> Vec<Row> {
    vec![row([(value_field, 1234.into())])]
}

/// `placeholder.py::_generate_histogram_placeholder`.
fn generate_histogram_placeholder() -> Vec<Row> {
    (0..50_i64)
        .map(|i| {
            let value = 50 + (i % 10 - 5) * 5 + (i / 10 - 2) * 3;
            row([("value", value.clamp(0, 100).into())])
        })
        .collect()
}

/// `placeholder.py::_generate_boxplot_placeholder`.
fn generate_boxplot_placeholder(x_field: &str, y_field: &str) -> Result<Vec<Row>, String> {
    let mut data = Vec::new();
    for (letter, base) in [("A", 50), ("B", 70), ("C", 40)] {
        let group = word("placeholder.group", Some(("letter", letter)))?;
        for offset in [-20, -10, -5, 0, 5, 10, 20, 25, -15, 15] {
            data.push(row([(x_field, group.clone()), (y_field, (base + offset).into())]));
        }
    }
    Ok(data)
}

/// `placeholder.py::_generate_heatmap_placeholder`.
fn generate_heatmap_placeholder() -> Result<Vec<Row>, String> {
    let rows = ["A", "B", "C", "D"].map(|letter| word("placeholder.row", Some(("letter", letter))));
    let cols = (1..=4).map(|number| word("placeholder.col", Some(("n", &number.to_string())))).collect::<Result<Vec<_>, _>>()?;
    let values = [[80, 60, 40, 20], [70, 90, 50, 30], [40, 50, 80, 60], [30, 40, 60, 90]];
    let mut data = Vec::new();
    for (i, y) in rows.into_iter().enumerate() {
        let y = y?;
        for (j, x) in cols.iter().enumerate() {
            data.push(row([("x", x.clone()), ("y", y.clone()), ("value", values[i][j].into())]));
        }
    }
    Ok(data)
}

/// `placeholder.py::_generate_spark_bar_placeholder`.
fn generate_spark_bar_placeholder(x_field: &str, y_field: &str) -> Result<Vec<Row>, String> {
    let freq_field = if x_field != "category" { x_field } else { "frequency" };
    ["A", "B", "C", "D", "E"]
        .into_iter()
        .zip([100, 75, 50, 35, 20])
        .map(|(letter, value)| Ok(row([(y_field, category(letter)?), (freq_field, value.into())])))
        .collect()
}
