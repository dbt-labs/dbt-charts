//! A legend whose entries are buttons: what a click on one sets and which entries the board holds.
//!
//! A chart whose `link:` sets a declared select, radio or multiselect variable from its color has its rows
//! filtered by the query itself. Its legend lists the options the chart can draw in option order, then any series the rows hold
//! that is no option, and recedes the entries the variable does not hold; every series keeps the palette slot of its place in the
//! whole option list. A click sets the variable. This is the
//! one copy of that law: the engine's pie reads it, each handing over what it holds as plain
//! data; how an entry is drawn stays theirs.

use serde_json::{json, Value};

use board_model::variable_value::VariableValue;
use diagnostic::Diagnostic;

use crate::bound::HeldView;
use crate::links::js_string;
use crate::run::{LinkedLegend, RunResult};
use crate::variables::LEGEND_VIEW_PREFIX;

/// What a click on a legend entry does: write the board param `param` to `next`, a JSON value.
#[derive(Clone, Debug, PartialEq)]
pub struct Press {
    pub param: String,
    pub next: String,
    /// The entry's series is not shown: its entry draws receded and carries the mark.
    pub hidden: bool,
}

/// A declared choice variable a chart's link sets from its color, and the series its rows hold.
#[derive(Clone, Debug, PartialEq)]
pub struct Variable {
    pub param: String,
    multiple: bool,
    /// The value that clears the param.
    cleared: Value,
    /// The variable's options in option order, then the rows' series that are none: each series' palette slot is its place here.
    domain: Vec<String>,
    /// The part of `domain` the legend lists, in the same order.
    listed: Vec<String>,
    /// The options the variable holds; `None` holds nothing, which recedes no entry.
    held: Option<Vec<String>>,
    /// The series the chart's rows hold.
    present: Vec<String>,
}

/// The names a variable or param holds, as a legend reads them: an empty name is none, and no name at all is
/// nothing held.
pub fn held_names(names: impl IntoIterator<Item = String>) -> Option<Vec<String>> {
    Some(names.into_iter().filter(|name| !name.is_empty()).collect::<Vec<_>>()).filter(|held| !held.is_empty())
}

/// The distinct series the rows hold in `color`, in row order; a null cell is no series.
pub fn present_series(rows: &[serde_json::Map<String, Value>], color: &str) -> Vec<String> {
    let mut present: Vec<String> = Vec::new();
    for row in rows.iter().filter(|row| row.get(color).is_some_and(|cell| !cell.is_null())) {
        let series = crate::rows::row_str(row, color);
        if !present.contains(&series) {
            present.push(series);
        }
    }
    present
}

impl Variable {
    pub fn new(param: &str, multiple: bool, options: Vec<String>, held: Option<Vec<String>>, present: Vec<String>) -> Self {
        let strays: Vec<String> = present.iter().filter(|series| !options.contains(series)).cloned().collect();
        let mut domain = options;
        domain.extend(strays);
        Variable { param: param.to_string(), multiple, cleared: if multiple { json!([]) } else { json!("") }, listed: domain.clone(), domain, held, present }
    }

    /// A chart's own view param: `held` are the series a click left shown, `present` every series its rows hold. It narrows
    /// as a multiselect does and a clear writes null.
    pub fn view(param: &str, held: Option<Vec<String>>, present: Vec<String>) -> Self {
        Variable { param: param.to_string(), multiple: true, cleared: Value::Null, domain: present.clone(), listed: present.clone(), held, present }
    }

    /// The variable narrowed to list only the series in `keep`; every series keeps the palette slot it has in the whole domain.
    pub fn listing(mut self, keep: &[String]) -> Self {
        self.listed.retain(|name| keep.contains(name));
        self
    }

    /// The variable narrowed to what the host read for chart `public_id`'s legend (`RunResult::linked_legends`): with no answer
    /// the series the drawn rows hold; with rows those, the held options and the drawn series. The reason is why the chart has
    /// no linked legend: it then lists the drawn series, and every series keeps its palette slot.
    pub fn narrowed_by(self, run: &RunResult, public_id: &str) -> Result<(Self, Option<String>), Diagnostic> {
        let keep = match run.linked_legends.get(public_id) {
            None => self.present.clone(),
            Some(LinkedLegend::Rows(answer)) => {
                let mut columns = answer.schema.0.keys();
                let (Some(column), None) = (columns.next(), columns.next()) else {
                    return Err(diagnostic::diag::err_internal(format!("the linked legend of {public_id} holds {} columns, not one", answer.schema.0.len())));
                };
                [present_series(&answer.rows, column), self.held.clone().unwrap_or_default(), self.present.clone()].concat()
            }
            Some(LinkedLegend::OverCap { cap }) => return Ok(self.dropped(format!("its color field has more than {cap} distinct values"))),
            Some(LinkedLegend::Refused { refusal, detail }) => return Ok(self.dropped(refusal.reason(detail.as_deref()))),
        };
        Ok((self.listing(&keep), None))
    }

    fn dropped(self, reason: String) -> (Self, Option<String>) {
        let present = self.present.clone();
        (self.listing(&present), Some(reason))
    }

    /// Whether the variable takes several series at once.
    pub fn is_multiple(&self) -> bool {
        self.multiple
    }

    /// Whether every series the rows hold is one of the variable's options, and the value it holds (if any) is one of them.
    pub fn seats_the_rows(&self) -> bool {
        self.present.iter().all(|name| self.domain.contains(name)) && self.held.as_ref().is_none_or(|held| held.iter().all(|name| self.domain.contains(name)))
    }

    /// How many of the series the legend lists are held by no row.
    pub fn absent_count(&self) -> usize {
        self.listed.iter().filter(|name| !self.present.contains(name)).count()
    }

    /// Every option and stray series in option order: what palette slots count over.
    pub fn domain(&self) -> &[String] {
        &self.domain
    }

    /// The series a linked legend lists, in legend order.
    pub fn listed(&self) -> &[String] {
        &self.listed
    }

    /// `series`' position in the legend, the palette slot an unbound scale gives it.
    pub fn slot(&self, series: &str) -> Option<usize> {
        self.domain.iter().position(|name| name == series)
    }

    /// Whether the chart draws marks for `series`: its rows hold it (the query already filtered them).
    pub fn shows(&self, series: &str) -> bool {
        self.present.iter().any(|name| name == series)
    }

    /// Whether the entry of `series` is at full ink: held by the variable, or nothing is held.
    pub fn holds(&self, series: &str) -> bool {
        self.held.as_ref().is_none_or(|held| held.iter().any(|name| name == series))
    }

    /// The options the variable holds; `None` holds nothing.
    pub fn held(&self) -> Option<&[String]> {
        self.held.as_deref()
    }

    /// Whether the variable holds a value, so a clear would show something again.
    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// Whether the param holds some series back: a held list that leaves one of the domain out.
    pub fn hides_any(&self) -> bool {
        self.held.is_some() && self.listed.iter().any(|name| !self.holds(name))
    }

    /// The value that clears the variable.
    pub fn cleared(&self) -> Value {
        self.cleared.clone()
    }

    /// The value a click on `series` sets: a single-value variable switches to the series and clears when it
    /// already holds it. A multiselect narrows from all held to the one series, then each click takes a held
    /// series out or puts an unheld one back; nothing held, or every series held, is the cleared value.
    fn next(&self, series: &str) -> Value {
        let held: Vec<&String> = self.listed.iter().filter(|name| self.holds(name)).collect();
        let only = |name: &&String| *name == series;
        let next: Vec<&String> = match () {
            () if !self.multiple && held.len() == 1 && held[0] == series => Vec::new(),
            () if !self.multiple || held.len() == self.listed.len() => self.listed.iter().filter(only).collect(),
            () => self.listed.iter().filter(|name| (*name == series) != self.holds(name)).collect(),
        };
        match next.as_slice() {
            [] => self.cleared(),
            // The runtime reads an empty series name (a null color's) as no value (`held_names`).
            [one] if one.is_empty() => self.cleared(),
            [one] if !self.multiple => json!(one),
            next if next.len() == self.domain.len() => self.cleared(),
            next => json!(next),
        }
    }

    /// Whether a click on an entry changes anything: a lone listed series has nothing to switch to, unless a single value
    /// holds it, the variable has other options, and the click clears.
    pub fn pressable(&self) -> bool {
        self.listed.len() >= 2 || (!self.multiple && self.is_held() && self.domain.len() >= 2)
    }

    /// What a click on `series`' entry does; `None` where `pressable` is false.
    pub fn press(&self, series: &str) -> Option<Press> {
        self.pressable().then(|| Press { param: self.param.clone(), next: self.next(series).to_string(), hidden: !self.holds(series) })
    }
}

/// A list of series names a variable or param holds: a scalar is one, an array lists several, and
/// nothing (absent, null, `""`, `[]`) is none. A number or boolean prints as a link writes it.
pub fn names(param: &str, value: Option<&Value>) -> Result<Option<Vec<String>>, String> {
    let scalar = |name: &Value| match name {
        Value::String(_) | Value::Number(_) | Value::Bool(_) => js_string(Some(name)).map_err(String::from),
        _ => Err(format!("`{param}` lists series names; {name} is not one")),
    };
    let held = match value {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Array(series)) => series.iter().map(scalar).collect::<Result<Vec<_>, _>>()?,
        Some(one @ (Value::String(_) | Value::Number(_) | Value::Bool(_))) => vec![scalar(one)?],
        Some(other) => return Err(format!("`{param}` is a series name or a list of them, not {other}")),
    };
    Ok(held_names(held))
}

/// The board param holding chart `chart_id`'s own view of its series.
pub fn param(chart_id: impl std::fmt::Display) -> String {
    format!("{LEGEND_VIEW_PREFIX}{chart_id}")
}

/// The JSON of a view param's `value`, when the board holds one: the chart carries it whether or not it draws a way
/// to change it. A null, `""` or `[]` is a cleared view.
pub fn held_view(value: &Value) -> Option<String> {
    let cleared = match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(list) => list.is_empty(),
        _ => false,
    };
    (!cleared).then(|| value.to_string())
}

/// The series the board variable `name` holds in `run`: one for a single value, several for a list.
pub fn held_series(run: &RunResult, name: &str) -> Result<Option<Vec<String>>, Diagnostic> {
    let Some(value) = run.variables.get(name) else { return Ok(None) };
    Ok(names(name, Some(&VariableValue::plain(value).map_err(diagnostic::diag::err_internal)?))?)
}

/// The chart's own view param and its JSON value, when `run` holds one (`held_view`).
pub fn chart_view(run: &RunResult, chart_id: &str) -> Result<Option<HeldView>, Diagnostic> {
    let param = param(chart_id);
    held_series(run, &param)?;
    let Some(value) = run.variables.get(&param) else { return Ok(None) };
    let value = VariableValue::plain(value).map_err(diagnostic::diag::err_internal)?;
    Ok(held_view(&value).map(|value| HeldView { param, value }))
}
