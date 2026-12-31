//! A board's variable controls, settled: the widget each visible variable is, its label, the text it
//! displays and the facts the strip publishes on it, and the filter text a chart with nothing to show
//! names for a variable ([`filter_text`]). Data only: where a
//! control sits and what it measures to is layout's.
//!
//! Settled from `RunResult.variables` and `overridden`: the
//! widget, label, drawn and committed text, ticked state, slider bounds and unset label of a
//! `text`, `number`, `checkbox`, `slider`, `select`, `radio` (static string options: a button row; a query's or none: a
//! field), `date`, `datepicker` or `daterange` input (its presets a button row under
//! `presets_display: buttons`).
//!
//! Compile settles `input: auto` to a widget, so an unsettled one is an internal error. What this
//! slice does not model is refused by name: a radio over numbers, an `enabled:` that is not a
//! literal, and a value a widget does not show. A multiselect settles like a select over the list it
//! holds: its text is the one chosen value, or a count beside the first, and it commits the list as JSON.

use crate::context::Context;
use board_model::board::BoardBody;
use board_model::style::style::Style;
use board_model::unit::Number;
use board_model::ids::QueryId;
use column_types::Dataset;
use board_model::preset::{self, Kind, Preset};
use board_model::style::variables::PresetsDisplay;
use indexmap::{IndexMap, IndexSet};
use board_model::variable::{bool_of, is_option, refine_options, DefaultValue, Enabled, InputType, OptionsQuery, Refinement, StaticOptions, Variable, VariableQuery};
use std::collections::BTreeMap;
use board_model::variable_value::{Atom, VariableValue};
use pyrepr::float_repr;
use diagnostic::{diag, refuse, Diagnostic};
use display_text::language::tr;
use model_core::Engine;

use crate::board::ChartStyles;
use crate::run::RunResult;

/// A chart's legend view lives in the variable `_dct_legend_<chart-id>` (`engine_router.py`'s
/// `LEGEND_VIEW_PREFIX`); a board's reset item clears it.
pub const LEGEND_VIEW_PREFIX: &str = "_dct_legend_";

/// The inputs the band draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Widget {
    Text,
    /// `input: input` and `input: textarea` draw as the text field they alias, and publish their own name.
    Input,
    Textarea,
    Number,
    Checkbox,
    Slider,
    Select,
    Radio,
    Multiselect,
    Date,
    /// A `date` a select's option values settled on (`refine_options`): drawn as a date, published by its own name.
    Datepicker,
    Daterange,
}

/// Where a field's width comes from (`InputTraits.sizing`): the text it draws, the theme's text
/// width as a floor, its number width as a floor, or a shape of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sizing {
    Content,
    Text,
    Number,
    Checkbox,
    Slider,
    Daterange,
    /// The theme's text width whatever is chosen, the text cut to fit it (`summary`).
    Summary,
}

/// The glyph marking a field's type inside its right edge (`InputTraits.ornament`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ornament {
    Arrow,
    Calendar,
    None,
}

impl Widget {
    /// The row of `_INPUT_TRAITS` (`variables_layout.py`) for this input.
    pub fn sizing(self) -> Sizing {
        match self {
            Widget::Select | Widget::Radio | Widget::Date | Widget::Datepicker => Sizing::Content,
            Widget::Text | Widget::Input | Widget::Textarea => Sizing::Text,
            Widget::Number => Sizing::Number,
            Widget::Checkbox => Sizing::Checkbox,
            Widget::Slider => Sizing::Slider,
            Widget::Daterange => Sizing::Daterange,
            Widget::Multiselect => Sizing::Summary,
        }
    }

    pub fn ornament(self) -> Ornament {
        match self {
            Widget::Select | Widget::Radio | Widget::Multiselect => Ornament::Arrow,
            Widget::Date | Widget::Datepicker | Widget::Daterange => Ornament::Calendar,
            _ => Ornament::None,
        }
    }

    /// The `data-dbt-input` the control publishes.
    pub fn name(self) -> &'static str {
        match self {
            Widget::Text => "text",
            Widget::Input => "input",
            Widget::Textarea => "textarea",
            Widget::Number => "number",
            Widget::Checkbox => "checkbox",
            Widget::Slider => "slider",
            Widget::Select => "select",
            Widget::Radio => "radio",
            Widget::Multiselect => "multiselect",
            Widget::Date => "date",
            Widget::Datepicker => "datepicker",
            Widget::Daterange => "daterange",
        }
    }
}

/// The bounds a control publishes (`InputTraits.bounds`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Bounds {
    None,
    /// A slider's range, refined from the board or the theme, and where its thumb sits in it.
    Slider {
        min: f64,
        max: f64,
        step: f64,
        fraction: f64,
    },
    /// What the board sets on a number, and nothing else.
    Authored {
        min: Option<f64>,
        max: Option<f64>,
        step: Option<f64>,
    },
}

/// Whether an empty value is a legal state and what it reads as (`can_unset`, `read_only_unset_label`).
#[derive(Debug, Clone, PartialEq)]
pub struct Unset {
    pub can: bool,
    pub label: String,
}

/// One button of a button row (`Segment`): the value it commits, its text and
/// its link, `None` when the button does nothing (the selected button of a required variable).
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub value: String,
    pub label: String,
    pub selected: bool,
    pub href: Option<String>,
}

/// One variable, settled.
#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    pub name: String,
    /// Declared elsewhere: a `variables:` ref brought it in from another file, or the band only lists
    /// it. Its control is no authored handle here.
    pub elsewhere: bool,
    pub widget: Widget,
    pub label: String,
    /// The text the field draws; a checkbox draws none.
    pub value: String,
    /// The value in the form a host commits it, not the drawn text.
    pub committed: String,
    pub checked: bool,
    /// False for a control the board gated off: `enabled: false`, or an expression or query probe that settles false.
    pub enabled: bool,
    /// Whether the drawn text is the placeholder standing in for a value.
    pub hint: bool,
    /// The authored hint a free-entry field publishes.
    pub placeholder: Option<String>,
    pub bounds: Bounds,
    /// Only the inputs that offer a "no value" state.
    pub unset: Option<Unset>,
    /// Whether the viewer set this variable (`current_overridden_variables`), whatever it equals the default to.
    pub overridden: bool,
    /// The text the read-out of the set filters shows for a set control (a folded strip's or a float chip's): its drawn value, a multiselect's first member and
    /// how many more.
    pub readout: String,
    /// The buttons form's buttons; empty for a control drawn as a field.
    pub segments: Vec<Segment>,
    /// The option values a runtime opens (`ResolvedControl.option_values`), each once in option order. Only a live
    /// board carries them (`RenderEnv::interactive_controls`): the picture draws the committed value alone.
    pub options: Vec<String>,
    /// The text the menu draws for each option, aligned with `options`; empty when every option draws its value.
    pub option_labels: Vec<String>,
    /// Each option's count (`options.count_column`) as the number a count sort compares and the text the menu draws, aligned with
    /// `options`; empty unless the variable declares one and the board is live.
    pub option_counts: Vec<(i64, String)>,
    /// Each held value that is not among the options, and the text it draws as ([`unlisted`]).
    pub unlisted: IndexMap<String, String>,
    /// What a live calendar opens with; None for a control with no calendar, or a render no runtime opens.
    pub calendar: Option<Calendar>,
}

/// A live calendar's payload, each a JSON text as Python's `json.dumps` writes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Calendar {
    /// The month and day names and first weekday the calendar prints.
    pub time_locale: String,
    /// A daterange's preset menu: groups of `{id, label, range}`, a divider between a rolling group and an anchored one.
    pub presets: Option<String>,
    /// A committed preset the menu does not list, which still names the window the popover seeds its calendar with.
    pub off_menu: Option<String>,
}

/// The visible controls of a board in document order, and whether its reset item is enabled.
#[derive(Debug, Clone, PartialEq)]
pub struct Controls {
    pub list: Vec<Control>,
    pub reset_enabled: bool,
    /// The words the controls runtime prints itself, as the JSON `controls_language()` writes it: the page cannot fetch
    /// the catalog. Only a live board carries it.
    pub language: Option<String>,
    /// The board is drawn for a page that runs the variables runtime (`RenderEnv::interactive_controls`), which overlays
    /// the fields and folds the strip. An export has neither: it reads the filters out in one line.
    pub live: bool,
}

/// The catalog words `variables.js` prints (`controls.py::_CONTROLS_RUNTIME_WORDS`), each with the placeholders
/// the runtime fills in (`_PATTERN_PLACEHOLDERS`).
const RUNTIME_WORDS: [(&str, &[&str]); 34] = [
    ("today", &[]),
    ("custom", &[]),
    ("clear", &[]),
    ("apply", &[]),
    ("previous_month", &[]),
    ("next_month", &[]),
    ("calendar_header", &["month", "year"]),
    ("calendar_day", &["weekday", "day", "month", "year"]),
    ("date", &["day", "month", "year"]),
    ("date_no_year", &["day", "month"]),
    ("range", &["start", "end"]),
    ("range_same_month", &["start_day", "end_day", "month", "year"]),
    ("sort_text_ascending", &[]),
    ("sort_text_descending", &[]),
    ("sort_number_ascending", &[]),
    ("sort_number_descending", &[]),
    ("sort_date_ascending", &[]),
    ("sort_date_descending", &[]),
    ("clear_sort", &[]),
    ("remove_value", &["value"]),
    ("search", &[]),
    ("search_values", &[]),
    ("select_all", &[]),
    ("selection_summary", &["first", "n"]),
    ("show_all", &[]),
    ("show_only_selected", &["n"]),
    ("options_truncated", &["shown", "total"]),
    ("sort_count_ascending", &[]),
    ("sort_count_descending", &[]),
    ("filter_by_range", &[]),
    ("filter_by_values", &[]),
    ("page_range", &["first", "last", "total"]),
    ("rows_shown", &["shown", "total"]),
    ("clear_filters", &[]),
];

/// `controls.py::controls_language`: `json.dumps` of the runtime words in the board's language.
fn controls_language() -> Result<String, Diagnostic> {
    let mut entries = Vec::new();
    for (word, placeholders) in RUNTIME_WORDS {
        let held: Vec<(&str, String)> = placeholders.iter().map(|name| (*name, format!("{{{name}}}"))).collect();
        let args: Vec<(&str, &str)> = held.iter().map(|(name, text)| (*name, text.as_str())).collect();
        let text = tr(&format!("controls.{word}"), None, &args).map_err(diag::err_internal)?;
        entries.push(format!("{}: {}", d3rs::py_str::json_string(word), d3rs::py_str::json_string(&text)));
    }
    Ok(format!("{{{}}}", entries.join(", ")))
}

/// What a band draws: the variables its board declares visible, or each one its list names.
pub struct Drawn<'a> {
    pub variables: Vec<(&'a str, &'a Variable)>,
    /// The band lists its variables: they are declared, and edited, elsewhere.
    pub listed: bool,
}

/// What `body`'s band draws. A listed name is the variable as `board` (the root body) declares it
/// anywhere in its tree, whatever its `visible`.
pub fn drawn<'a>(body: &'a BoardBody, board: &'a BoardBody) -> Result<Drawn<'a>, Diagnostic> {
    if body.variables.listed.is_empty() {
        let variables = body.variables.declared.iter().filter(|(_, v)| v.visible).map(|(n, v)| (n.as_str(), v)).collect();
        return Ok(Drawn { variables, listed: false });
    }
    let declared = board.declared_variables();
    let variables = body
        .variables
        .listed
        .iter()
        .map(|name| {
            declared.iter().find(|(n, _)| n == name).copied().ok_or_else(|| {
                diag::err_internal(format!("the listed variable `{name}` is declared by no board, which compile refuses"))
            })
        })
        .collect::<Result<_, _>>()?;
    Ok(Drawn { variables, listed: true })
}

/// Settles each variable a band draws over the values `run` resolved. `style` is the band's
/// board's total style.
pub fn controls(context: &Context, drawn: &Drawn, run: &RunResult, style: &Style, styles: &ChartStyles) -> Result<Controls, Diagnostic> {
    let list = drawn
        .variables
        .iter()
        .map(|(name, variable)| control(context, name, variable, drawn.listed, run, style, styles))
        .collect::<Result<Vec<_>, _>>()?;
    // `render_variables_strip_svg`: any control's name, or any legend view, among the caller's.
    let reset_enabled = list.iter().any(|c| run.overridden.contains(&c.name))
        || run
            .overridden
            .iter()
            .any(|name| name.starts_with(LEGEND_VIEW_PREFIX));
    let language = if run.env.interactive_controls { Some(controls_language()?) } else { None };
    Ok(Controls {
        list,
        reset_enabled,
        language,
        live: run.env.interactive_controls,
    })
}

fn control(context: &Context,
    name: &str,
    variable: &Variable,
    elsewhere_listed: bool,
    run: &RunResult,
    style: &Style,
    styles: &ChartStyles,
) -> Result<Control, Diagnostic> {
    let input = match &variable.input {
        Engine::Value(input) => *input,
        Engine::Rule(_) => {
            return Err(diag::err_internal(format!(
                "variable `{name}` reached bind with `input: auto`, which compile settles"
            )));
        }
    };
    let widget = match input {
        InputType::Text => Widget::Text,
        InputType::Input => Widget::Input,
        InputType::Textarea => Widget::Textarea,
        InputType::Number => Widget::Number,
        InputType::Checkbox => Widget::Checkbox,
        InputType::Slider => Widget::Slider,
        InputType::Select => Widget::Select,
        InputType::Radio => Widget::Radio,
        InputType::Multiselect => Widget::Multiselect,
        InputType::Date => Widget::Date,
        InputType::Datepicker => Widget::Datepicker,
        InputType::Daterange => Widget::Daterange,
    };
    // Every select, radio and multiselect reads its options (`resolve_options`), an options query that fails included.
    let options = match widget {
        Widget::Select | Widget::Radio | Widget::Multiselect => Some(match variable.static_options() {
            Some(statics) => statics.spelled(),
            None => query_option_values(name, variable, run, &styles.root_queries)?,
        }),
        _ => None,
    };
    let mut refined_slider = None;
    let auto_detected = styles.input_auto_detected.contains(name);
    let widget = match options.as_deref().and_then(|options| refinement(variable, auto_detected, options)) {
        Some(refined) => {
            refined_slider = refined.slider;
            match refined.input {
                InputType::Datepicker => Widget::Datepicker,
                InputType::Checkbox => Widget::Checkbox,
                InputType::Slider => Widget::Slider,
                other => return Err(diag::err_internal(format!("the options of variable {name} refine to {}, which bind does not draw", other.as_str()))),
            }
        }
        None => widget,
    };
    // A gated-off control is dimmed and says so; it moves no box.
    let enabled = match &variable.enabled {
        None | Some(Enabled::Static(true)) => true,
        Some(Enabled::Static(false)) => false,
        Some(Enabled::Expression(expression)) => crate::board::expression_drawn(context, expression, "Variable enabled", run)?.0,
        Some(Enabled::Probe(probe)) => crate::board::probe_drawn(probe, "Variable enabled", styles, run)?,
    };
    // A list a scalar widget holds (a text variable set to a JSON list; `normalize` refuses one for a select, radio, date, number,
    // slider or checkbox, save a select's `[]`): the field reads Python's `str` of it and commits `json.dumps` of it.
    let listed = match run.variables.get(name) {
        Some(VariableValue::Multiselect(members)) if !matches!(widget, Widget::Select | Widget::Radio | Widget::Multiselect | Widget::Daterange) => Some(members),
        _ => None,
    };
    let listed_text = listed.map(|members| Atom::Text(list_repr(members)));
    let current = match run.variables.get(name) {
        Some(VariableValue::Unset) => None,
        Some(VariableValue::One(atom)) => Some(atom),
        Some(VariableValue::Multiselect(_)) if listed_text.is_some() => listed_text.as_ref(),
        Some(VariableValue::Daterange { .. } | VariableValue::EmptyRange) if widget == Widget::Daterange => None,
        // A multiselect reads its whole value below: it is a list, a bare scalar or nothing.
        Some(VariableValue::Multiselect(_)) if widget == Widget::Multiselect => None,
        Some(_) => {
            return Err(diag::err_variable_value_invalid(name, format!("a `{}` variable takes one value, not a list or a date range", widget.name())))
        }
        None => {
            return Err(diag::err_internal(format!(
                "the run carries no value for variable {name}"
            )))
        }
    };
    let label = display_text::variable_label(
        name,
        variable.label.as_ref().map(|label| label.as_str()),
        style.variables.label.font.case.as_str(),
    )
    .map_err(diag::err_internal)?;
    let placeholder = variable.placeholder.clone().filter(|p| !p.is_empty());
    let blank = current.is_none_or(|atom| matches!(atom, Atom::Text(text) if text.is_empty()));
    let committed = match listed {
        Some(members) => committed_list(&members.iter().map(Option::as_ref).collect::<Vec<_>>()),
        None => current.map_or_else(String::new, |atom| held_text(variable, atom)),
    };
    // The word a "no value" reads as: the board's hint, else the language's.
    let unset_label = |id: &str| -> Result<String, Diagnostic> {
        match &placeholder {
            Some(hint) => Ok(hint.clone()),
            None => tr(id, None, &[]).map_err(diag::err_internal),
        }
    };
    let option_counts = match (&options, variable.static_options()) {
        (Some(_), None) => query_option_counts(context, name, variable, run, &styles.root_queries, style)?,
        _ => Vec::new(),
    };
    let option_list: Vec<String> = if run.env.interactive_controls {
        let all = options.clone().or_else(|| variable.static_options().map(|statics| statics.spelled())).unwrap_or_default();
        all.into_iter().collect::<IndexSet<String>>().into_iter().collect()
    } else {
        Vec::new()
    };
    let labels = option_labels(variable);
    let unlisted = match widget {
        Widget::Select | Widget::Radio | Widget::Multiselect => unlisted(name, variable, auto_detected, run, &styles.root_queries)?,
        _ => IndexMap::new(),
    };
    let shown = |value: String| labels.get(&value).or_else(|| unlisted.get(&value)).cloned().unwrap_or(value);
    let mut control = Control {
        name: name.to_string(),
        elsewhere: elsewhere_listed || styles.imported_variables.contains(name),
        widget,
        label,
        value: String::new(),
        committed,
        checked: false,
        enabled,
        hint: false,
        placeholder: None,
        bounds: Bounds::None,
        unset: None,
        overridden: run.overridden.contains(name),
        readout: String::new(),
        segments: Vec::new(),
        option_labels: if labels.is_empty() { Vec::new() } else { option_list.iter().cloned().map(shown).collect() },
        options: option_list,
        option_counts: if run.env.interactive_controls { option_counts } else { Vec::new() },
        unlisted: unlisted.clone(),
        calendar: None,
    };
    match widget {
        Widget::Text | Widget::Input | Widget::Textarea | Widget::Number => {
            control.value = if blank {
                placeholder.clone().unwrap_or_default()
            } else {
                text_of(current.expect("not blank"))
            };
            control.hint = blank && placeholder.is_some();
            control.placeholder = placeholder;
            if widget == Widget::Number {
                control.bounds = Bounds::Authored {
                    min: variable.min.map(Number::get),
                    max: variable.max.map(Number::get),
                    step: variable.step.map(Number::get),
                };
            }
        }
        Widget::Checkbox => {
            control.checked = match current {
                Some(_) if listed.is_some() => listed.is_some_and(|members| !members.is_empty()),
                Some(Atom::Text(text)) => {
                    matches!(text.trim_matches(d3rs::py_str::is_py_space).to_lowercase().as_str(), "true" | "yes" | "1")
                }
                Some(Atom::Bool(checked)) => *checked,
                Some(Atom::Int(n)) => *n != 0,
                Some(Atom::Float(n)) => *n != 0.0,
                Some(Atom::Date(_)) => true,
                None => false,
            };
            let word = if control.checked { "controls.yes" } else { "controls.no" };
            control.value = tr(word, None, &[]).map_err(diag::err_internal)?;
        }
        Widget::Slider => {
            let defaults = &style.variables.input.range;
            let (min, max, step) = refined_slider.unwrap_or_else(|| {
                (
                    variable.min.map_or(defaults.default_min, Number::get),
                    variable.max.map_or(defaults.default_max, Number::get),
                    variable.step.map_or(defaults.default_step, Number::get),
                )
            });
            let at = match current {
                None | Some(Atom::Date(_)) => min,
                Some(Atom::Int(n)) => *n as f64,
                Some(Atom::Float(n)) => *n,
                Some(Atom::Bool(b)) => f64::from(u8::from(*b)),
                Some(Atom::Text(text)) => crate::display_text::python_float(text).unwrap_or(min),
            };
            let shown = current.map_or_else(|| float_repr(min), text_of);
            // `format_variable_display_value`.
            control.value = if shown.is_empty() { placeholder.clone().unwrap_or_default() } else { shown.clone() };
            control.committed = shown;
            let fraction = if max <= min {
                0.0
            } else if at.is_nan() {
                return Err(Diagnostic::refused(refuse!("a slider whose value is NaN is not supported")));
            } else {
                ((at - min) / (max - min)).clamp(0.0, 1.0)
            };
            control.bounds = Bounds::Slider {
                min,
                max,
                step,
                fraction,
            };
        }
        Widget::Select | Widget::Radio | Widget::Multiselect => {
            let statics = variable.static_options();
            if widget == Widget::Radio {
                // `_segments`: a radio draws buttons with static options and a field otherwise, and
                // `_refine` leaves it as it is whatever its options are. No button reads a value outside
                // the options, so one is drawn as the field, which does.
                if let Some(statics) = statics.filter(|_| unlisted.is_empty()) {
                    let options = statics.spelled();
                    let chosen = if blank { None } else { Some(held_text(variable, current.expect("not blank"))) };
                    let mut seen = std::collections::BTreeSet::new();
                    let entries = options.iter().filter(|value| seen.insert(value.as_str())).map(|value| (value.clone(), shown(value.clone())));
                    control.segments = segments(run, name, entries, chosen.as_deref(), !variable.required)?;
                }
            }
            let all = unset_label("controls.all")?;
            if widget != Widget::Multiselect {
                control.value = if blank {
                    all.clone()
                } else {
                    shown(held_text(variable, current.expect("not blank")))
                };
            } else {
                let chosen = selection(run.variables.get(name));
                control.value = match chosen.as_slice() {
                    [] => all.clone(),
                    [only] => shown(member_option_text(variable, only)),
                    [first, ..] => tr(
                        "controls.selection_summary",
                        None,
                        &[("first", &shown(member_option_text(variable, first))), ("n", &chosen.len().to_string())],
                    )
                    .map_err(diag::err_internal)?,
                };
                // The coerced list, so nothing chosen commits `[]`, never an empty text.
                control.committed = committed_list(&chosen);
                if let [first, _, rest @ ..] = chosen.as_slice() {
                    control.readout = format!("{} +{}", shown(member_option_text(variable, first)), rest.len() + 1);
                }
            }
            control.unset = Some(Unset {
                can: !variable.required,
                label: all,
            });
        }
        Widget::Daterange => {
            let all = unset_label("controls.all_dates")?;
            let (label, committed) = daterange_text(context, name, variable, run, all.clone())?;
            control.value = label;
            control.committed = committed;
            // `_segments`: the presets draw as buttons when the style asks, each by the name it links by.
            if style.variables.presets_display == PresetsDisplay::Buttons {
                let names = variable.presets.as_ref().map_or(&style.variables.presets.0, |own| &own.0);
                let entries = names
                    .iter()
                    .map(|id| {
                        let preset = preset::parse(id).ok_or_else(|| diag::err_internal(format!("the daterange preset {id} is outside the preset grammar")))?;
                        Ok((id.clone(), compact_preset_label(preset)?))
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                control.segments = segments(run, name, entries.into_iter(), run.presets.get(name).map(String::as_str), !variable.required)?;
            }
            control.unset = Some(Unset {
                can: !variable.required,
                label: all,
            });
        }
        Widget::Date | Widget::Datepicker => {
            let any = unset_label("controls.any_date")?;
            control.value = if blank {
                any.clone()
            } else {
                date_label(context, &text_of(current.expect("not blank")))?
            };
            control.unset = Some(Unset {
                can: !variable.required,
                label: any,
            });
        }
    }
    if control.readout.is_empty() {
        control.readout = control.value.clone();
    }
    if run.env.interactive_controls && matches!(widget, Widget::Date | Widget::Datepicker | Widget::Daterange) {
        control.calendar = Some(calendar(context, name, variable, widget, run, style)?);
    }
    Ok(control)
}

/// The control's `data-dbt-time-locale`, `data-dbt-presets` and `data-dbt-preset-off-menu`: the names the calendar
/// prints and each preset with its label and the window the host resolved for it, so the runtime does no date math.
fn calendar(context: &Context, name: &str, variable: &Variable, widget: Widget, run: &RunResult, style: &Style) -> Result<Calendar, Diagnostic> {
    let list = |items: &[String]| format!("[{}]", items.iter().map(|item| d3rs::py_str::json_string(item)).collect::<Vec<_>>().join(", "));
    let locale = &context.time_locale;
    let time_locale = format!(
        r#"{{"months": {}, "shortMonths": {}, "days": {}, "shortDays": {}, "weekStart": {}}}"#,
        list(&locale.months),
        list(&locale.short_months),
        list(&locale.days),
        list(&locale.short_days),
        context.week_start
    );
    if widget != Widget::Daterange {
        return Ok(Calendar { time_locale, presets: None, off_menu: None });
    }
    let entry = |id: &str| -> Result<(bool, String), Diagnostic> {
        let preset = preset::parse(id).ok_or_else(|| diag::err_internal(format!("the daterange preset {id} is outside the preset grammar")))?;
        let window = run.preset_windows.get(id).ok_or_else(|| diag::err_internal(format!("the host supplied no window for the preset {id} of variable {name}")))?;
        let anchored = !matches!(preset.kind, Kind::Today | Kind::Yesterday | Kind::Last | Kind::Trailing | Kind::AllTime);
        let json = format!(
            r#"{{"id": {}, "label": {}, "range": [{}, {}]}}"#,
            d3rs::py_str::json_string(id),
            d3rs::py_str::json_string(&preset_label(preset)?),
            d3rs::py_str::json_string(&window[0]),
            d3rs::py_str::json_string(&window[1])
        );
        Ok((anchored, json))
    };
    let names = variable.presets.as_ref().map_or(&style.variables.presets.0, |own| &own.0);
    let mut groups: Vec<Vec<String>> = Vec::new();
    let mut previous = None;
    for id in names {
        let (anchored, json) = entry(id)?;
        if previous != Some(anchored) {
            groups.push(Vec::new());
            previous = Some(anchored);
        }
        groups.last_mut().expect("a group was just opened").push(json);
    }
    let presets = format!("[{}]", groups.iter().map(|group| format!("[{}]", group.join(", "))).collect::<Vec<_>>().join(", "));
    let off_menu = match run.presets.get(name) {
        Some(held) if !names.contains(held) => Some(entry(held)?.1),
        _ => None,
    };
    Ok(Calendar { time_locale, presets: Some(presets), off_menu })
}

/// `_segments`: a button per `(value, label)`, each linking to its own value, the selected one to the
/// unset state, or to nothing when the variable cannot be unset.
fn segments(run: &RunResult, name: &str, entries: impl Iterator<Item = (String, String)>, chosen: Option<&str>, can_unset: bool) -> Result<Vec<Segment>, Diagnostic> {
    entries
        .map(|(value, label)| {
            let selected = chosen == Some(value.as_str());
            let href = if selected && !can_unset { None } else { Some(variable_link(run, name, if selected { "" } else { &value })?) };
            Ok(Segment { value, label, selected, href })
        })
        .collect()
}

/// `preset_label`: the picker's text for a preset in the board's language.
fn preset_label(preset: Preset) -> Result<String, Diagnostic> {
    let unit = if preset.fiscal { format!("fiscal_{}", preset.unit.name()) } else { preset.unit.name().to_string() };
    let words = match preset.kind {
        Kind::Today | Kind::Yesterday | Kind::AllTime => tr(&format!("controls.{}", preset.kind.name()), None, &[]),
        Kind::This => tr(&format!("controls.this_{unit}"), None, &[]),
        Kind::ToDate => tr(&format!("controls.{unit}_to_date"), None, &[]),
        Kind::Last | Kind::Previous | Kind::BeforePrevious | Kind::Trailing => {
            let n = u64::try_from(preset.n).map_err(|e| diag::err_internal(e.to_string()))?;
            let duration = tr(&format!("duration.{unit}"), Some(n), &[]).map_err(diag::err_internal)?;
            tr(&format!("controls.preset_{}", preset.kind.name()), None, &[("duration", &duration)])
        }
    };
    words.map_err(diag::err_internal)
}

/// `compact_preset_label`: the button row's ticker text (1D 5D 3M YTD ALL), the same in every
/// language; forms without a ticker spelling (fiscal, `previous_`, `yesterday`) keep `preset_label`.
fn compact_preset_label(preset: Preset) -> Result<String, Diagnostic> {
    let letter = match preset.unit {
        preset::Unit::Day => "D",
        preset::Unit::Week => "W",
        preset::Unit::Month => "M",
        preset::Unit::Quarter => "Q",
        preset::Unit::Year => "Y",
    };
    if preset.fiscal {
        return preset_label(preset);
    }
    match preset.kind {
        Kind::Today => Ok("1D".to_string()),
        Kind::AllTime => Ok("ALL".to_string()),
        Kind::Trailing => Ok(format!("{}{letter}", preset.n)),
        Kind::Last if preset.n > 1 || preset.unit == preset::Unit::Day => Ok(format!("{}{letter}", preset.n)),
        // `last_1_<unit>` is calendar-aligned, so its dates are the unit to date.
        Kind::Last | Kind::ToDate => Ok(format!("{letter}TD")),
        _ => preset_label(preset),
    }
}

/// `variable_link`: a `?` link that sets one variable and keeps every other set
/// one as it is (a preset daterange by its preset id, any other range as its committed pair), an
/// existing parameter updated in place and a new one appended last. An empty `value` is how a link
/// unsets `name`.
pub fn variable_link(run: &RunResult, name: &str, value: &str) -> Result<String, Diagnostic> {
    let mut params = Vec::new();
    for (key, held) in &run.variables {
        // A preset-valued daterange links its preset id, so the link stays rolling.
        let text = match (run.presets.get(key), held) {
            (_, VariableValue::Unset) => continue,
            (Some(id), _) => id.clone(),
            (None, VariableValue::One(atom)) => text_of(atom),
            (None, VariableValue::Daterange { start, end }) => range_committed(&start.as_ref().map(text_of), &end.as_ref().map(text_of)),
            (None, VariableValue::Multiselect(members)) => committed_list(&members.iter().map(Option::as_ref).collect::<Vec<_>>()),
            // `committed_text([])`: the empty list a caller set rides along as written.
            (None, VariableValue::EmptyRange) => "[]".to_string(),
        };
        params.push((key.clone(), text));
    }
    Ok(toggle_url(&params, name, value))
}

/// `variables` as a query string with `name` set to `value`.
pub fn toggle_url(variables: &[(String, String)], name: &str, value: &str) -> String {
    let mut params: Vec<(&str, &str)> = variables.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    match params.iter_mut().find(|(k, _)| *k == name) {
        Some(param) => param.1 = value,
        None => params.push((name, value)),
    }
    let query: Vec<String> = params.iter().map(|(k, v)| format!("{}={}", crate::links::quote_plus(k), crate::links::quote_plus(v))).collect();
    format!("?{}", query.join("&"))
}

/// `coerce_multiselect`: a multiselect's members however its value arrived, a list, a bare scalar
/// from a link written before the input was one, or nothing. A blank scalar is no selection.
fn selection(held: Option<&VariableValue>) -> Vec<Option<&Atom>> {
    match held {
        Some(VariableValue::Multiselect(members)) => members.iter().map(Option::as_ref).collect(),
        Some(VariableValue::One(Atom::Text(text))) if text.trim_matches(d3rs::py_str::is_py_space).is_empty() => Vec::new(),
        Some(VariableValue::One(atom)) => vec![Some(atom)],
        _ => Vec::new(),
    }
}

/// `str(member)` for display: a member Python holds as `None` reads `None`.
fn member_text(member: &Option<&Atom>) -> String {
    member.map_or_else(|| "None".to_string(), text_of)
}

/// [`member_text`], read as the option it names ([`held_text`]).
fn member_option_text(variable: &Variable, member: &Option<&Atom>) -> String {
    member.map_or_else(|| member_text(&None), |atom| held_text(variable, atom))
}

/// Python's `str` of a list: each member's `repr`, a date's as `datetime.date`.
fn list_repr(members: &[Option<Atom>]) -> String {
    let repr = |member: &Option<Atom>| match member {
        None => "None".to_string(),
        Some(Atom::Text(text)) => pyrepr::py_str_repr(text),
        Some(Atom::Date(iso)) => match iso_date(iso) {
            Some(date) => format!("datetime.date({}, {}, {})", date.year(), date.month(), date.day()),
            None => pyrepr::py_str_repr(iso),
        },
        Some(atom) => text_of(atom),
    };
    format!("[{}]", members.iter().map(repr).collect::<Vec<_>>().join(", "))
}

/// `committed_text` of a list: `json.dumps` with its defaults, so `", "` between members and every
/// non-ASCII code point a `\uXXXX` escape (an astral one a surrogate pair).
fn committed_list(members: &[Option<&Atom>]) -> String {
    let mut out = String::from("[");
    for (i, member) in members.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        match member {
            None => out.push_str("null"),
            Some(Atom::Bool(on)) => out.push_str(if *on { "true" } else { "false" }),
            Some(Atom::Int(n)) => out.push_str(&n.to_string()),
            Some(Atom::Float(n)) if n.is_nan() => out.push_str("NaN"),
            Some(Atom::Float(n)) if n.is_infinite() => out.push_str(if *n > 0.0 { "Infinity" } else { "-Infinity" }),
            Some(Atom::Float(n)) => out.push_str(&float_repr(*n)),
            Some(Atom::Text(text) | Atom::Date(text)) => out.push_str(&d3rs::py_str::json_string(text)),
        }
    }
    out.push(']');
    out
}

/// A daterange's drawn text and the value a host commits (`format_variable_display_value`).
/// The text always reads the resolved dates, where there are any. A preset-valued range commits its
/// preset id (`RunResult::presets`), which keeps a link to it rolling; any other range commits its
/// pair of ends, empty ends included; a control holding no value commits nothing, or the blank text
/// it was given.
fn daterange_text(context: &Context, name: &str, variable: &Variable, run: &RunResult, unset: String) -> Result<(String, String), Diagnostic> {
    let preset = run.presets.get(name);
    if preset.is_none() && matches!(variable.default, Some(DefaultValue::Text(_))) && !run.overridden.contains(name) {
        return Err(diag::err_internal(format!("the plan carries no preset id for the daterange {name}, whose default is a preset")));
    }
    let held = run.variables.get(name);
    let (start, end) = match held {
        Some(VariableValue::Daterange { start, end }) => (start.as_ref().map(text_of), end.as_ref().map(text_of)),
        Some(VariableValue::Unset | VariableValue::EmptyRange) | None => (None, None),
        // `?d=`, the link that unsets a range, arrives as blank text: no value, committed as written.
        Some(VariableValue::One(Atom::Text(text))) if text.trim_matches(d3rs::py_str::is_py_space).is_empty() => (None, None),
        Some(_) => return Err(diag::err_internal(format!("the daterange {name} holds a value that is not a range"))),
    };
    let open = |end: &Option<String>| end.as_deref().is_none_or(str::is_empty);
    let label = match (open(&start), open(&end)) {
        // Only `all_time` names no end: a choice made, so it reads by name and not as the unset control.
        (true, true) => preset.and_then(|id| preset::parse(id)).map_or(Ok(unset), preset_label)?,
        (true, false) => tr("controls.until", None, &[("date", &date_label(context, end.as_deref().unwrap_or_default())?)]).map_err(diag::err_internal)?,
        (false, true) => tr("controls.from", None, &[("date", &date_label(context, start.as_deref().unwrap_or_default())?)]).map_err(diag::err_internal)?,
        (false, false) => range_label(context, start.as_deref().unwrap_or_default(), end.as_deref().unwrap_or_default())?,
    };
    let committed = match (preset, held) {
        (Some(id), _) => id.clone(),
        (None, Some(VariableValue::Daterange { .. })) => {
            range_committed(&start, &end)
        }
        (None, Some(VariableValue::One(Atom::Text(blank)))) => blank.clone(),
        (None, Some(VariableValue::EmptyRange)) => "[]".to_string(),
        (None, _) => String::new(),
    };
    Ok((label, committed))
}

/// `committed_text` of a `[start, end]` pair: `json.dumps`, an open end `null`.
fn range_committed(start: &Option<String>, end: &Option<String>) -> String {
    let quoted = |end: &Option<String>| end.as_ref().map_or_else(|| "null".to_string(), |text| serde_json::Value::String(text.clone()).to_string());
    format!("[{}, {}]", quoted(start), quoted(end))
}

/// `format_daterange_label`: the board language's words for a closed range.
fn range_label(context: &Context, start: &str, end: &str) -> Result<String, Diagnostic> {
    let (Some(s), Some(e)) = (iso_date(start), iso_date(end)) else {
        return tr("controls.range", None, &[("start", start), ("end", end)]).map_err(diag::err_internal);
    };
    let no_year = |d: &jiff::civil::Date| tr("controls.date_no_year", None, &[("day", &d.day().to_string()), ("month", &short_month(context, d)?)]).map_err(diag::err_internal);
    if s == e {
        return date_label(context, start);
    }
    if (s.year(), s.month()) == (e.year(), e.month()) {
        return tr(
            "controls.range_same_month",
            None,
            &[("start_day", &s.day().to_string()), ("end_day", &e.day().to_string()), ("month", &short_month(context, &s)?), ("year", &s.year().to_string())],
        )
        .map_err(diag::err_internal);
    }
    let (first, last) = if s.year() == e.year() { (no_year(&s)?, date_label(context, end)?) } else { (date_label(context, start)?, date_label(context, end)?) };
    tr("controls.range", None, &[("start", &first), ("end", &last)]).map_err(diag::err_internal)
}

/// The day `datetime.date.fromisoformat` (3.11+) reads `iso` as: `YYYY-MM-DD` or `YYYYMMDD`, and the ISO week forms `YYYY-Www`,
/// `YYYY-Www-D`, `YYYYWww` and `YYYYWwwD`; `None` where it raises `ValueError`.
fn iso_date(iso: &str) -> Option<jiff::civil::Date> {
    iso_date_of(iso).filter(|date| date.year() >= 1)
}

fn iso_date_of(iso: &str) -> Option<jiff::civil::Date> {
    let digits = |from: usize, to: usize| -> Option<i16> {
        let part = iso.get(from..to)?;
        part.bytes().all(|b| b.is_ascii_digit()).then(|| part.parse().ok()).flatten()
    };
    let at = |index: usize, byte: u8| iso.as_bytes().get(index) == Some(&byte);
    let week = |year: i16, week: i16, day: i16| {
        let weekday = jiff::civil::Weekday::from_monday_one_offset(i8::try_from(day).ok()?).ok()?;
        jiff::civil::ISOWeekDate::new(year, i8::try_from(week).ok()?, weekday).ok().map(|date| date.date())
    };
    let day = |year: i16, month: i16, day: i16| jiff::civil::Date::new(year, i8::try_from(month).ok()?, i8::try_from(day).ok()?).ok();
    match iso.len() {
        10 if at(4, b'-') && at(7, b'-') => day(digits(0, 4)?, digits(5, 7)?, digits(8, 10)?),
        10 if at(4, b'-') && at(5, b'W') && at(8, b'-') => week(digits(0, 4)?, digits(6, 8)?, digits(9, 10)?),
        8 if iso.bytes().all(|b| b.is_ascii_digit()) => day(digits(0, 4)?, digits(4, 6)?, digits(6, 8)?),
        8 if at(4, b'-') && at(5, b'W') => week(digits(0, 4)?, digits(6, 8)?, 1),
        8 if at(4, b'W') => week(digits(0, 4)?, digits(5, 7)?, digits(7, 8)?),
        7 if at(4, b'W') => week(digits(0, 4)?, digits(5, 7)?, 1),
        _ => None,
    }
}


/// Whether a variable's options are bound to a query or a column rather than authored.
fn options_queried(variable: &Variable) -> bool {
    let named = |column: &Option<String>| column.as_deref().is_some_and(|c| !c.is_empty());
    variable.query.is_some() || named(&variable.column) || variable.options.as_ref().is_some_and(|o| named(&o.column))
}

/// The option values of a select whose options a query answers, as `resolve_options` reads them: the
/// `option_value_column` of the rows, each cell as Python's `str` spells it, repeats dropped. The band never prints the
/// options, so only what they would do to the control is kept: no options at all read as none.
fn query_option_values(name: &str, variable: &Variable, run: &RunResult, queries: &BTreeMap<String, QueryId>) -> Result<Vec<String>, Diagnostic> {
    let Some((_, dataset, column)) = option_column(name, variable, run, queries)? else { return Ok(Vec::new()) };
    let mut values: IndexSet<String> = IndexSet::new();
    for (at, row) in dataset.rows.iter().enumerate() {
        let Some(cell) = row.get(column).filter(|cell| !cell.is_null()) else { continue };
        values.insert(option_text(cell, (dataset, at, column))?);
    }
    Ok(values.into_iter().collect())
}

/// An option cell as Python's `str` spells it; a list or struct cell, which Python holds as a list or dict, as its `repr`.
fn option_text(cell: &serde_json::Value, (dataset, at, column): (&Dataset, usize, &str)) -> Result<String, Diagnostic> {
    Ok(match cell {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), ..) => i.to_string(),
            (None, Some(u), _) => u.to_string(),
            (None, None, Some(f)) => float_repr(f),
            (None, None, None) => return Err(diag::err_internal(format!("the option {n} is not a number"))),
        },
        serde_json::Value::Bool(b) => text_of(&Atom::Bool(*b)),
        serde_json::Value::Null => return Err(diag::err_internal("a null option reached its text")),
        serde_json::Value::Array(_) | serde_json::Value::Object(_) => {
            let declared = dataset.schema.get(column).map_err(diag::err_internal)?;
            let value = crate::parity::py_cell::cell_value(cell, declared, dataset.cell_text.get(at).and_then(|tags| tags.get(column)));
            if let Some(crate::parity::py_cell::Unreadable(why)) = value.downcast_object_ref::<crate::parity::py_cell::Unreadable>() {
                return Err(Diagnostic::refused(refuse!("a select option holding {why} is not supported")));
            }
            crate::parity::py_order::py_str(&value).ok_or_else(|| diag::err_internal(format!("option cell {cell} has no Python `str`")))?
        }
    })
}

/// Python's `option_value_column`: the column an options query's values come from. `options.column`
/// when set, refused when the rows lack it; else the first of `value`, `label`, `name` and `id`,
/// else the first column.
pub fn option_value_column<'a>(columns: &[&'a str], query: &str, variable: &str, column: Option<&str>) -> Result<Option<&'a str>, Diagnostic> {
    if let Some(column) = column {
        let found = crate::column_refs::match_column(column, columns, &format!("variable {}", pyrepr::py_str_repr(variable)))?;
        return match found {
            Some(found) => Ok(Some(found)),
            None => Err(diag::err_variable_options_column_missing(variable, column, query, columns.join(", "))),
        };
    }
    let at = format!("options query {}", pyrepr::py_str_repr(query));
    for wanted in ["value", "label", "name", "id"] {
        if let Some(found) = crate::column_refs::match_column(wanted, columns, &at)? {
            return Ok(Some(found));
        }
    }
    Ok(columns.first().copied())
}

/// The query a select's options come from and its rows (`query_option_rows`): `options.query`, else the
/// variable's own `query:` (compile hoists an inline one to a name). None when no query answers them.
fn option_rows<'a>(name: &str, variable: &Variable, run: &'a RunResult, queries: &BTreeMap<String, QueryId>) -> Result<Option<(String, &'a Dataset)>, Diagnostic> {
    let named = match (variable.options.as_ref().and_then(|o| o.query.as_ref()), &variable.query) {
        (Some(OptionsQuery::Name(query)), _) | (None, Some(VariableQuery::Name(query))) => Some(query),
        _ => None,
    };
    let Some(query) = named else {
        let unhoisted_sql = matches!(variable.options.as_ref().and_then(|o| o.query.as_ref()), Some(OptionsQuery::Sql(_)));
        if unhoisted_sql || options_queried(variable) {
            return Err(diag::err_internal(format!("the options of variable {name} come from a query compile did not hoist to a name")));
        }
        return Ok(None);
    };
    let key = query.as_str().strip_prefix("queries.").unwrap_or(query.as_str());
    let id = queries.get(key).ok_or_else(|| diag::err_internal(format!("the options query {key} of variable {name} is not one of the board's")))?;
    // `query_option_rows`: an options query that failed is `ERR-VARIABLE-OPTIONS-FAILED`, never an empty dropdown.
    let dataset = match (run.datasets.get(id), run.query_errors.get(id)) {
        (Some(dataset), _) => dataset,
        (None, Some(cause)) => {
            let cause = cause.message().map_err(|e| diag::err_internal(format!("{e:?}")))?;
            return Err(diag::err_variable_options_failed(name, key, cause));
        }
        (None, None) => return Err(diag::err_engine_needs_data(id.to_string())),
    };
    Ok(Some((key.to_string(), dataset)))
}

/// The non-null cells of the column a select's options query answers with (`_option_cells`): its
/// `option_value_column`. A variable whose options no query answers has none.
pub fn query_option_cells<'a>(name: &str, variable: &Variable, run: &'a RunResult, queries: &BTreeMap<String, QueryId>) -> Result<Vec<&'a serde_json::Value>, Diagnostic> {
    // No options at all: `_refine` reads none, so the select stays a select.
    let Some((_, dataset, column)) = option_column(name, variable, run, queries)? else { return Ok(Vec::new()) };
    Ok(dataset.rows.iter().filter_map(|row| row.get(column)).filter(|cell| !cell.is_null()).collect())
}

/// The key, rows and value column of a select's options query; none with no query or no row.
fn option_column<'a>(name: &str, variable: &Variable, run: &'a RunResult, queries: &BTreeMap<String, QueryId>) -> Result<Option<(String, &'a Dataset, &'a str)>, Diagnostic> {
    let Some((key, dataset)) = option_rows(name, variable, run, queries)? else { return Ok(None) };
    let Some(first) = dataset.rows.first() else { return Ok(None) };
    let columns: Vec<&str> = first.keys().map(String::as_str).collect();
    let declared = variable.options.as_ref().and_then(|o| o.column.as_deref());
    let column = option_value_column(&columns, &key, name, declared)?
        .ok_or_else(|| diag::err_internal(format!("the options query {key} of variable {name} returned a row with no columns")))?;
    Ok(Some((key, dataset, column)))
}

/// Each option's count from `options.count_column`, aligned with the options `query_option_values` reads (`resolve_options`):
/// a repeated option keeps its last row's count, and the text is the board's `integer` format.
fn query_option_counts(context: &Context, name: &str, variable: &Variable, run: &RunResult, queries: &BTreeMap<String, QueryId>, style: &Style) -> Result<Vec<(i64, String)>, Diagnostic> {
    let Some(count_column) = variable.options.as_ref().and_then(|o| o.count_column.as_deref()) else { return Ok(Vec::new()) };
    let Some((key, dataset, value_key)) = option_column(name, variable, run, queries)? else { return Ok(Vec::new()) };
    let columns: Vec<&str> = dataset.rows[0].keys().map(String::as_str).collect();
    let count_key = crate::column_refs::match_column(count_column, &columns, &format!("variable {}", pyrepr::py_str_repr(name)))?
        .ok_or_else(|| diag::err_variable_count_column_missing(name, count_column, key.as_str(), columns.join(", ")))?;
    let mut counts: BTreeMap<String, i64> = BTreeMap::new();
    for (at, row) in dataset.rows.iter().enumerate() {
        let option = &row[value_key];
        if option.is_null() {
            continue;
        }
        let cell = &row[count_key];
        let whole = match cell {
            serde_json::Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)),
            _ => None,
        };
        let text = option_text(option, (dataset, at, value_key))?;
        let count = whole.ok_or_else(|| diag::err_variable_count_not_a_number(name, count_column, text.as_str(), cell.clone()))?;
        counts.insert(text, count);
    }
    let aliases = crate::formats::aliases(&style.formats);
    let formats = crate::formats::Formats::new(&context.number_locale, Some(&aliases));
    let locale = &context.number_locale;
    let integer = crate::formats::AuthoredFormat::named("integer");
    query_option_values(name, variable, run, queries)?
        .iter()
        .map(|value| {
            let count = counts[value];
            Ok((count, crate::formats::format_value(count as f64, &integer, formats, locale)?))
        })
        .collect()
}

/// What variable `name` adds to the filters of a chart with nothing to show: the text its control displays for the value it
/// holds, or `None` when the variable is unset or holds its default (no filter). A scalar widget handed a list is refused.
/// `auto_detected` as [`ChartStyles::input_auto_detected`] holds it.
pub fn filter_text(context: &Context, name: &str, variable: &Variable, auto_detected: bool, run: &RunResult, queries: &BTreeMap<String, QueryId>) -> Result<Option<String>, Diagnostic> {
    let Engine::Value(input) = &variable.input else {
        return Err(diag::err_internal(format!("variable `{name}` reached the empty filters with `input: auto`, which compile settles")));
    };
    // A value the caller did not set is the variable's default.
    if !run.overridden.contains(name) {
        return Ok(None);
    }
    let held = run.variables.get(name);
    if *input == InputType::Multiselect {
        let chosen = selection(held);
        if chosen.is_empty() || chosen.iter().map(member_text).collect::<Vec<_>>() == default_members(variable.default.as_ref()) {
            return Ok(None);
        }
        let labels = drawn_texts(name, variable, auto_detected, run, queries)?;
        return Ok(Some(chosen.iter().map(|member| member_option_text(variable, member)).map(|value| labels.get(&value).cloned().unwrap_or(value)).collect::<Vec<_>>().join(", ")));
    }
    let placeholder = variable.placeholder.as_deref().filter(|p| !p.is_empty());
    let unset_label = |id: &str| -> Result<String, Diagnostic> {
        match placeholder {
            Some(hint) => Ok(hint.to_string()),
            None => tr(id, None, &[]).map_err(diag::err_internal),
        }
    };
    if *input == InputType::Daterange {
        let committed_default = match (run.presets.get(name), &variable.default, held) {
            (Some(id), Some(DefaultValue::Text(default)), _) => id == default,
            (_, Some(DefaultValue::List(ends)), Some(VariableValue::Daterange { start, end })) => {
                let text = |end: &Option<Atom>| end.as_ref().map(text_of);
                matches!(ends.as_slice(), [first, second] if Some(default_text(first)) == text(start) && Some(default_text(second)) == text(end))
            }
            _ => false,
        };
        let open = matches!(held, None | Some(VariableValue::Unset | VariableValue::EmptyRange))
            || matches!(held, Some(VariableValue::Daterange { start, end }) if start.as_ref().is_none_or(|a| text_of(a).is_empty()) && end.as_ref().is_none_or(|a| text_of(a).is_empty()));
        if open || committed_default {
            return Ok(None);
        }
        return daterange_text(context, name, variable, run, unset_label("controls.all_dates")?).map(|(label, _)| Some(label));
    }
    let listed;
    let atom = match held {
        None | Some(VariableValue::Unset) => return Ok(None),
        Some(VariableValue::One(atom)) => atom,
        // A list a scalar widget holds reads as Python's `str` of it, as its control shows it.
        Some(VariableValue::Multiselect(members)) if !matches!(input, InputType::Select | InputType::Radio) => {
            listed = Atom::Text(list_repr(members));
            &listed
        }
        Some(_) => {
            return Err(diag::err_variable_value_invalid(name, format!("a `{}` variable takes one value, not a list or a date range", input.as_str())));
        }
    };
    if matches!(atom, Atom::Text(text) if text.is_empty()) || default_matches(atom, variable.default.as_ref()) {
        return Ok(None);
    }
    Ok(Some(match input {
        InputType::Checkbox => {
            let checked = match atom {
                Atom::Text(text) => matches!(text.trim_matches(d3rs::py_str::is_py_space).to_lowercase().as_str(), "true" | "yes" | "1"),
                Atom::Bool(on) => *on,
                Atom::Int(n) => *n != 0,
                Atom::Float(n) => *n != 0.0,
                Atom::Date(_) => true,
            };
            tr(if checked { "controls.yes" } else { "controls.no" }, None, &[]).map_err(diag::err_internal)?
        }
        InputType::Date | InputType::Datepicker => date_label(context, &text_of(atom))?,
        InputType::Select | InputType::Radio => {
            let value = held_text(variable, atom);
            drawn_texts(name, variable, auto_detected, run, queries)?.get(&value).cloned().unwrap_or(value)
        }
        _ => text_of(atom),
    }))
}

/// [`text_of`] a held value, save a boolean the written-out options spell `true` or `false`: it reads as
/// that option, so the option is ticked and its label found.
fn held_text(variable: &Variable, atom: &Atom) -> String {
    if let (Atom::Bool(on), Some(statics)) = (atom, variable.static_options()) {
        let written = on.to_string();
        if statics.strings().is_some_and(|options| options.contains(&written)) {
            return written;
        }
    }
    text_of(atom)
}

/// `_refine`: the control the option values of a select whose input was left to detection call for.
fn refinement(variable: &Variable, auto_detected: bool, options: &[String]) -> Option<Refinement> {
    if !auto_detected {
        return None;
    }
    let refined = variable.static_options().map_or_else(|| refine_options(options), StaticOptions::refined)?;
    // A slider always holds a value, so options a query answers stay a select, where "All" can mean no bound.
    let queried = options_queried(variable) || variable.options.as_ref().is_some_and(|o| o.query.is_some());
    (refined.input != InputType::Slider || !queried).then_some(refined)
}

/// The labels of `variable`'s written-out options, by value.
fn option_labels(variable: &Variable) -> IndexMap<String, String> {
    variable.static_options().map(StaticOptions::labels).unwrap_or_default()
}

/// The values of choice variable `name` that draw as other text: a labeled option's label, and a held value's note.
fn drawn_texts(name: &str, variable: &Variable, auto_detected: bool, run: &RunResult, queries: &BTreeMap<String, QueryId>) -> Result<IndexMap<String, String>, Diagnostic> {
    let mut texts = unlisted(name, variable, auto_detected, run, queries)?;
    texts.extend(option_labels(variable));
    Ok(texts)
}

/// Each value the caller set choice variable `name` to that is neither one of its options nor its default, and the text it
/// draws as: the value, noted as not in the list. It still filters. A select that draws as a calendar, a checkbox or a slider
/// shows no list.
fn unlisted(name: &str, variable: &Variable, auto_detected: bool, run: &RunResult, queries: &BTreeMap<String, QueryId>) -> Result<IndexMap<String, String>, Diagnostic> {
    if !run.overridden.contains(name) {
        return Ok(IndexMap::new());
    }
    let Some(mut listed) = whole_options(name, variable, run, queries) else { return Ok(IndexMap::new()) };
    if refinement(variable, auto_detected, &listed).is_some() {
        return Ok(IndexMap::new());
    }
    listed.extend(default_members(variable.default.as_ref()));
    // A boolean column's options are `True` and `False`, and a link writes `true`.
    let booleans = variable.static_options().is_none() && query_option_cells(name, variable, run, queries)?.iter().any(|cell| cell.is_boolean());
    let as_option = |value: &str| match bool_of(value).filter(|_| booleans) {
        Some(on) => is_option(&listed, &text_of(&Atom::Bool(on))),
        None => is_option(&listed, value),
    };
    selection(run.variables.get(name))
        .iter()
        .map(|member| member_option_text(variable, member))
        .filter(|value| !as_option(value))
        .map(|value| {
            let noted = tr("controls.not_in_list", None, &[("value", &value)]).map_err(diag::err_internal)?;
            Ok((value, noted))
        })
        .collect()
}

/// Every option of choice variable `name`; None when it declares none, when its options query failed (its control's error) or
/// never ran (it draws no control), and when a fetch limit cut the rows, where a value outside them may be past the cut.
fn whole_options(name: &str, variable: &Variable, run: &RunResult, queries: &BTreeMap<String, QueryId>) -> Option<Vec<String>> {
    if let Some(statics) = variable.static_options() {
        return Some(statics.spelled());
    }
    let (key, _) = option_rows(name, variable, run, queries).ok()??;
    if run.truncations.contains_key(queries.get(&key)?) {
        return None;
    }
    query_option_values(name, variable, run, queries).ok()
}

/// A multiselect default as the members it chooses, as text: unset, blank text or `null` choose none.
fn default_members(default: Option<&DefaultValue>) -> Vec<String> {
    match default {
        None | Some(DefaultValue::Null) => Vec::new(),
        Some(DefaultValue::List(members)) => members.iter().map(default_text).collect(),
        Some(DefaultValue::Text(text)) if text.trim_matches(d3rs::py_str::is_py_space).is_empty() => Vec::new(),
        Some(one) => vec![default_text(one)],
    }
}

fn default_text(default: &DefaultValue) -> String {
    match default {
        DefaultValue::Null => "None".to_string(),
        DefaultValue::Bool(true) => "True".to_string(),
        DefaultValue::Bool(false) => "False".to_string(),
        DefaultValue::Number(n) => n.as_f64().filter(|_| n.is_f64()).map_or_else(|| n.to_string(), float_repr),
        DefaultValue::Text(text) | DefaultValue::Date(text) | DefaultValue::DateTime(text) => text.clone(),
        DefaultValue::List(_) | DefaultValue::Map(_) => String::new(),
    }
}

/// Whether the value a variable holds is its declared default (Python's `current == default`).
fn default_matches(atom: &Atom, default: Option<&DefaultValue>) -> bool {
    match (atom, default) {
        (Atom::Text(a) | Atom::Date(a), Some(DefaultValue::Text(d) | DefaultValue::Date(d))) => a == d,
        (Atom::Bool(a), Some(DefaultValue::Bool(d))) => a == d,
        (Atom::Int(a), Some(DefaultValue::Number(d))) => Some(*a as f64) == d.as_f64(),
        (Atom::Float(a), Some(DefaultValue::Number(d))) => Some(*a) == d.as_f64(),
        _ => false,
    }
}

/// Python's `str(value)` of a variable's value.
pub fn text_of(atom: &Atom) -> String {
    match atom {
        Atom::Text(text) | Atom::Date(text) => text.clone(),
        Atom::Int(n) => n.to_string(),
        Atom::Float(n) => float_repr(*n),
        Atom::Bool(true) => "True".to_string(),
        Atom::Bool(false) => "False".to_string(),
    }
}

/// `format_date_label`: the board language's date words around the day, short month and year; the raw text where
/// `date.fromisoformat` rejects it.
fn date_label(context: &Context, iso: &str) -> Result<String, Diagnostic> {
    let Some(date) = iso_date(iso) else { return Ok(iso.to_string()) };
    tr(
        "controls.date",
        None,
        &[
            ("day", &date.day().to_string()),
            ("month", &short_month(context, &date)?),
            ("year", &date.year().to_string()),
        ],
    )
    .map_err(diag::err_internal)
}

/// `_month`: the date's month as the board's time locale abbreviates it.
fn short_month(context: &Context, date: &jiff::civil::Date) -> Result<String, Diagnostic> {
    let locale = &context.time_locale;
    Ok(locale.short_months[usize::try_from(date.month() - 1).expect("a month is 1 to 12")].clone())
}

#[cfg(test)]
mod multiselect_tests {
    use super::*;

    fn text(t: &str) -> Atom {
        Atom::Text(t.to_string())
    }

    #[test]
    fn a_list_commits_as_json_dumps_with_ascii_escapes() {
        let (a, b, c) = (text("Ünï \"q\"\n"), Atom::Int(3), text("😀"));
        let held = [Some(&a), Some(&b), None, Some(&c)];
        assert_eq!(
            committed_list(&held),
            r#"["\u00dcn\u00ef \"q\"\n", 3, null, "\ud83d\ude00"]"#
        );
        assert_eq!(committed_list(&[]), "[]");
    }

    #[test]
    fn a_float_commits_as_its_python_repr() {
        let (tiny, whole, big) = (Atom::Float(1e-5), Atom::Float(2.5), Atom::Float(1e16));
        assert_eq!(committed_list(&[Some(&tiny), Some(&whole), Some(&big), Some(&Atom::Bool(true))]).as_str(), "[1e-05, 2.5, 1e+16, true]");
        assert_eq!(committed_list(&[Some(&Atom::Float(f64::NAN)), Some(&Atom::Float(f64::NEG_INFINITY))]), "[NaN, -Infinity]");
    }

    #[test]
    fn a_value_is_one_selection_however_it_arrived() {
        let one = VariableValue::One(text("US"));
        let blank = VariableValue::One(text("  "));
        let list = VariableValue::Multiselect(vec![Some(text("a")), None]);
        assert_eq!(selection(Some(&one)).len(), 1);
        assert!(selection(Some(&blank)).is_empty());
        assert!(selection(Some(&VariableValue::Unset)).is_empty());
        assert!(selection(None).is_empty());
        assert_eq!(selection(Some(&list)), vec![Some(&text("a")), None]);
        assert_eq!(member_text(&None), "None");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What CPython 3.14's `datetime.date.fromisoformat` answers for each text (recorded by running it).
    #[test]
    fn a_date_reads_as_fromisoformat_reads_it() {
        let read = |iso: &str| iso_date(iso).map(|date| date.to_string());
        for (iso, day) in [
            ("2024-01-15", "2024-01-15"),
            ("20240115", "2024-01-15"),
            ("2024-W03", "2024-01-15"),
            ("2024-W03-2", "2024-01-16"),
            ("2024W03", "2024-01-15"),
            ("2024W032", "2024-01-16"),
            ("2020-W53-7", "2021-01-03"),
            ("2020-W53", "2020-12-28"),
            ("0001-01-01", "0001-01-01"),
        ] {
            assert_eq!(read(iso).as_deref(), Some(day), "{iso}");
        }
        for iso in ["2024-13-01", "2024-02-30", "2024-W53", "abc", "", "2024-1-5", "2024-W00", "2024-W01-8", "2024-W01-0", "0000-01-01", "2024-01-15T00:00", "2024-W3-1"] {
            assert_eq!(read(iso), None, "{iso}");
        }
    }

    /// The words the page's controls runtime prints are the board language's, placeholders left for the runtime to fill.
    #[test]
    fn the_controls_runtime_words_are_the_board_languages() {
        let words = |language: &str| -> serde_json::Value {
            let language = display_text::language::Language::new(language).unwrap();
            serde_json::from_str(&display_text::language::with_language(language, || controls_language().unwrap())).unwrap()
        };
        let (german, english) = (words("de"), words("en"));
        assert_eq!(german["today"], "Heute");
        assert_eq!(german["apply"], "Anwenden");
        assert_eq!(german["calendar_day"], "{weekday}, {day}. {month} {year}");
        assert_eq!(english["today"], "Today");
        assert_eq!(german.as_object().unwrap().len(), RUNTIME_WORDS.len());
    }

    /// `compact_preset_label` of `parse_daterange_preset(name)`.
    #[test]
    fn a_preset_button_reads_as_recorded() {
        for (name, label) in [
            ("today", "1D"),
            ("yesterday", "Yesterday"),
            ("last_7_days", "7D"),
            ("last_1_day", "1D"),
            ("last_1_month", "MTD"),
            ("last_6_months", "6M"),
            ("last_1_year", "YTD"),
            ("year_to_date", "YTD"),
            ("week_to_date", "WTD"),
            ("this_week", "This week"),
            ("this_fiscal_quarter", "This fiscal quarter"),
            ("last_4_fiscal_quarters", "Last 4 fiscal quarters"),
            ("previous_3_months", "Previous 3 months"),
            ("previous_1_week", "Previous 1 week"),
            ("before_previous_2_years", "Before previous 2 years"),
            ("trailing_1_years", "1Y"),
            ("trailing_1_month", "1M"),
            ("trailing_6_months", "6M"),
            ("trailing_2_weeks", "2W"),
            ("trailing_1_quarter", "1Q"),
            ("trailing_5_days", "5D"),
            ("all_time", "ALL"),
        ] {
            let preset = preset::parse(name).unwrap();
            assert_eq!(compact_preset_label(preset).unwrap(), label, "{name}");
        }
    }

    #[test]
    fn a_picker_entry_reads_trailing_and_all_time_in_words() {
        let label = |name| preset_label(preset::parse(name).unwrap()).unwrap();
        assert_eq!(label("trailing_3_months"), "Trailing 3 months");
        assert_eq!(label("all_time"), "All time");
    }
}

#[cfg(test)]
mod option_value_column_tests {
    use super::*;

    const COLUMNS: [&str; 2] = ["status_name", "status_id"];

    #[test]
    fn the_declared_column_wins_over_the_guess() {
        assert_eq!(option_value_column(&COLUMNS, "q", "status", Some("STATUS_ID")).unwrap(), Some("status_id"));
        assert_eq!(option_value_column(&COLUMNS, "q", "status", None).unwrap(), Some("status_name"));
    }

    #[test]
    fn a_declared_column_the_query_lacks_is_refused() {
        let err = option_value_column(&COLUMNS, "q", "status", Some("status_code")).unwrap_err();
        assert_eq!(err, diag::err_variable_options_column_missing("status", "status_code", "q", "status_name, status_id"));
    }
}
