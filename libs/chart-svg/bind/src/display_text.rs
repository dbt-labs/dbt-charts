//! Display text: a board's titles and prose and a chart's title, subtitle and
//! message, rendered as production's `resolve_display_text` renders them (spec
//! § 5.1 step 4). Undefined names print empty and chain; every value prints as
//! Python's `str` prints it; `queries.<name>` reads `.rows`, `.one` and `.columns`
//! of the results the text references; fenced code passes through untouched.
//!
//! A query-result access error must reach the author, but a minijinja lookup cannot
//! fail, so the first error a lookup or print raises is kept beside the render and
//! returned in place of its output, which is what production's raise amounts to.

use std::sync::{Arc, Mutex};

use column_types::{ColumnType, Dataset};

use crate::formats::locale::active_number_locale;
use crate::formats::{
    column_format, format_value, is_predefined_name, is_time_format, resolve_format, Alias, AuthoredFormat, Formats, Kind as FormatKind, Notation, Tiers,
    TEXT_NAMES,
};
use crate::py_cell::{self, Unreadable};
use crate::py_order::{self, Unordered, Unrewritable};
use crate::py_arith;
use crate::run::TextListings;
use crate::table_dates;
use d3rs::py_float::float_repr;
use diagnostic::{diag, refuse, Diagnostic};
use indexmap::IndexMap;
use minijinja::value::{Enumerator, Kwargs, Object, ObjectRepr, Value, ValueKind};
use minijinja::{Error, ErrorKind, UndefinedBehavior};
use serde_json::Value as Json;
use board_model::variable_value::{Atom, VariableValue};
use template::environment::{environment, Kind};

/// The first error the render raised, in place of its output.
#[derive(Debug, Default)]
struct Raised(Mutex<Option<Diagnostic>>);

impl Raised {
    fn raise(&self, diagnostic: Diagnostic) {
        if let Ok(mut first) = self.0.lock() {
            first.get_or_insert(diagnostic);
        }
    }

    fn take(&self) -> Option<Diagnostic> {
        self.0.lock().ok().and_then(|mut first| first.take())
    }
}

/// The results each `queries.<name>` in `text` reads, by that name, as production's `text_queries`
/// resolves them: a chart another file declares reads that file's queries (`ChartStyles.text_queries`),
/// any other chart and a board's text (`chart` None) the root's map, which holds a nested board's
/// queries under their written names. A computed name, or a name the map does not hold, is refused by
/// name.
pub fn text_datasets(text: &str, chart: Option<&board_model::ids::ChartId>, styles: &crate::board::ChartStyles, run: &crate::run::RunResult) -> Result<IndexMap<String, Dataset>, Diagnostic> {
    let mut queries = IndexMap::new();
    // A text that does not parse reads nothing: `render_text` refuses it. A closed code fence is literal, so what it spells reads nothing either.
    let mut parsed = None;
    let Ok(_) = template::mask::resolve_outside_fences(text, |masked| {
        parsed = Some(template::parse(masked, Kind::Text));
        Ok::<_, std::convert::Infallible>(masked.to_string())
    });
    let Some(Ok(info)) = parsed else { return Ok(queries) };
    if info.queries_nonliteral {
        return Err(Diagnostic::refused(refuse!("display text that reads a query by a computed name is not supported")));
    }
    for name in &info.queries {
        let query = match chart.and_then(|id| styles.text_queries.get(id)) {
            Some(read) => read.get(name),
            None => styles.root_queries.get(name),
        };
        let query = query.ok_or_else(|| Diagnostic::refused(refuse!("display text that reads a query the board does not define is not supported")))?;
        let needs = || match chart {
            Some(id) => diag::err_engine_needs_data(query.to_string()).with_sink_param("chart_id", serde_json::json!(id.as_str())),
            None => diag::err_engine_needs_data(query.to_string()),
        };
        queries.insert(name.clone(), run.datasets.get(query).ok_or_else(needs)?.clone());
    }
    Ok(queries)
}

/// A chart text as drawn (a KPI's label or support label, a table's title or subtitle); an empty one is no text. Template syntax is
/// filled from the run's variables and the results of the queries it reads (`text_datasets`).
pub fn filled_chart_text(id: &board_model::ids::ChartId, text: Option<&str>, styles: &crate::board::ChartStyles, run: &crate::run::RunResult, aliases: &IndexMap<String, Alias>) -> Result<Option<String>, Diagnostic> {
    let Some(text) = text else { return Ok(None) };
    if !(text.contains("{{") || text.contains("{%")) {
        return Ok(Some(text.to_string()).filter(|text| !text.is_empty()));
    }
    let queries = crate::display_text::text_datasets(text, Some(id), styles, run)?;
    let words = crate::display_text::render_text_in(text, &run.variables, &run.builtins, &queries, &TextListings::default(), aliases)?;
    run.env.record(crate::run::Ledger::Chart(id.clone(), text.to_string()), text_chunks(text, &run.variables, &run.builtins, &queries, &TextListings::default(), aliases)?);
    Ok(Some(words).filter(|words| !words.is_empty()))
}

/// Renders `text` against the board's `variables` and the results of the queries it
/// references, keyed by the name the text reads them under.
pub fn render_text(
    text: &str,
    variables: &IndexMap<String, VariableValue>,
    queries: &IndexMap<String, Dataset>,
    formats: &IndexMap<String, Alias>,
) -> Result<String, Diagnostic> {
    render_text_in(text, variables, &serde_json::Map::new(), queries, &TextListings::default(), formats)
}

/// [`render_text`] where the host's `builtins` (the directory variables) stand under the board's own: a board
/// variable of the same name shadows one. `listings` answers the text's `glob_boards` and `glob_folders` calls.
pub fn render_text_in(
    text: &str,
    variables: &IndexMap<String, VariableValue>,
    builtins: &serde_json::Map<String, Json>,
    queries: &IndexMap<String, Dataset>,
    listings: &TextListings,
    formats: &IndexMap<String, Alias>,
) -> Result<String, Diagnostic> {
    template::mask::resolve_outside_fences(text, |masked| render_masked(masked, variables, builtins, queries, listings, formats, None))
}

/// The byte length of each piece production draws against the template output budget when it resolves `text`
/// (`render_with_budget` draws down one chunk per value the Jinja environment's generator yields). Jinja's code generator
/// yields one value per run between block tags, a loop body once per iteration, except that each expression that reads a name
/// is a value of its own and a literal run keeps the constant expressions around it (it folds them in). A text with no
/// template syntax draws nothing. The fenced blocks are masked as tokens, so a token's length is what production charges for
/// its block.
///
/// The chunks are read off one render of the text: a call to [`CHUNK_CUT`] stands at each boundary and the render's own
/// top-level writes are summed between the cuts, so a loop's iterations and an `if`'s branches are chunked as the template runs
/// and a value a block captures is one chunk where it is printed. The call prints nothing, so no value sees it.
pub fn text_chunks(
    text: &str,
    variables: &IndexMap<String, VariableValue>,
    builtins: &serde_json::Map<String, Json>,
    queries: &IndexMap<String, Dataset>,
    listings: &TextListings,
    formats: &IndexMap<String, Alias>,
) -> Result<Vec<usize>, Diagnostic> {
    let probe = Arc::new(ChunkProbe::default());
    template::mask::resolve_outside_fences(text, |masked| {
        if !masked.contains("{{") && !masked.contains("{%") {
            return Ok(String::new());
        }
        probe.cut();
        render_masked(&with_chunk_cuts(masked)?, variables, builtins, queries, listings, formats, Some(&probe))
    })?;
    let lengths = probe.lengths();
    Ok(lengths.iter().copied().filter(|len| *len > 0).collect())
}

/// The bytes the render writes to its output between the cuts the template calls.
#[derive(Default)]
struct ChunkProbe(Mutex<Vec<usize>>);

impl ChunkProbe {
    fn lengths(&self) -> std::sync::MutexGuard<'_, Vec<usize>> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn cut(&self) {
        let mut lengths = self.lengths();
        if lengths.last().is_some_and(|len| *len > 0) {
            lengths.push(0);
        }
    }
}

impl std::io::Write for &ChunkProbe {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let mut lengths = self.lengths();
        match lengths.last_mut() {
            Some(open) => *open += bytes.len(),
            None => lengths.push(bytes.len()),
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The function a template calls where a chunk ends; it prints nothing.
const CHUNK_CUT: &str = "__chunk_cut__";

/// The end of the tag that opens at the start of `tag`, past its closer. Outside a `raw` body, a closer inside a string
/// literal ends nothing.
fn tag_end(tag: &str, raw: bool) -> Result<usize, Diagnostic> {
    let closer = match &tag[..2] {
        "{{" => "}}",
        "{%" => "%}",
        _ => "#}",
    };
    let mut quote = None;
    let mut escaped = false;
    for (at, c) in tag.char_indices().skip(2) {
        match quote {
            Some(_) if escaped => escaped = false,
            Some(_) if c == '\\' => escaped = true,
            Some(open) if c == open => quote = None,
            Some(_) => {}
            None if !raw && closer != "#}" && (c == '"' || c == '\'') => quote = Some(c),
            None if tag[at..].starts_with(closer) => return Ok(at + closer.len()),
            None => {}
        }
    }
    Err(diag::err_internal("a display text opens a tag it never closes"))
}

/// `source` with a [`CHUNK_CUT`] call around each block tag and each expression that reads a name: where Jinja's generator
/// ends one value and starts the next. A `-` whitespace control strips the whitespace beside its tag, so the cut sits outside
/// that run. A `raw` block's body is text, so the tags in it are not tags.
fn with_chunk_cuts(source: &str) -> Result<String, Diagnostic> {
    let cut = format!("{{{{ {CHUNK_CUT}() }}}}");
    let mut out = String::with_capacity(source.len() + 16);
    let mut rest = source;
    let mut raw = false;
    while let Some(open) = ["{{", "{%", "{#"].iter().filter(|opener| !raw || **opener == "{%").filter_map(|opener| rest.find(opener)).min() {
        out.push_str(&rest[..open]);
        let tag = &rest[open..];
        let (whole, after) = tag.split_at(tag_end(tag, raw)?);
        let name = whole[2..whole.len() - 2].trim_matches(|c: char| c == '-' || c == '+' || c.is_whitespace()).split_whitespace().next();
        let cut_here = match &whole[..2] {
            "{%" if raw => {
                raw = name != Some("endraw");
                !raw
            }
            _ if raw => false,
            "{#" => false,
            "{%" => {
                raw = name == Some("raw");
                true
            }
            _ => !template::parse(whole, Kind::Text).map_err(|_| diag::err_internal("a display text expression does not parse"))?.variables.is_empty(),
        };
        if cut_here {
            let before = if whole[2..].starts_with('-') { out.trim_end().len() } else { out.len() };
            out.insert_str(before, &cut);
            out.push_str(whole);
            let blank = if whole[..whole.len() - 2].ends_with('-') { after.len() - after.trim_start().len() } else { 0 };
            out.push_str(&after[..blank]);
            out.push_str(&cut);
            rest = &after[blank..];
        } else {
            out.push_str(whole);
            rest = after;
        }
    }
    out.push_str(rest);
    Ok(out)
}

fn render_masked(
    masked: &str,
    variables: &IndexMap<String, VariableValue>,
    builtins: &serde_json::Map<String, Json>,
    queries: &IndexMap<String, Dataset>,
    listings: &TextListings,
    formats: &IndexMap<String, Alias>,
    probe: Option<&Arc<ChunkProbe>>,
) -> Result<String, Diagnostic> {
    if !masked.contains("{{") && !masked.contains("{%") {
        return Ok(masked.to_string());
    }
    let info = template::parse(masked, Kind::Text).map_err(|errors| {
        let message = errors.first().map_or_else(String::new, |e| e.message.clone());
        Diagnostic::refused(refuse!("display text that does not parse is not supported: {message}"))
    })?;
    if let Some(construct) = info.unanalyzed {
        return Err(Diagnostic::refused(refuse!("display text with {construct} is not supported")));
    }
    // `~` prints its operands through minijinja, not Python's `str`.
    if !info.concats.is_empty() {
        return Err(Diagnostic::refused(refuse!("`~` in display text is not supported")));
    }
    if info.orderings.iter().any(|site| site.ops.len() > 1) {
        return Err(Diagnostic::refused(refuse!("a chained ordering comparison in display text is not supported")));
    }
    let source = with_python_operators(masked, &info)?;
    let source = with_attribute_reads(&source, masked, &info)?;
    let source = with_typed_sequences(&source)?;
    let mut context = IndexMap::new();
    for (name, value) in builtins {
        if info.variables.contains(name) && !variables.contains_key(name) {
            context.insert(name.clone(), Value::from_serialize(value));
        }
    }
    for (name, value) in variables {
        if !info.variables.contains(name) {
            continue;
        }
        context.insert(name.clone(), variable(value));
    }
    let raised = Arc::new(Raised::default());
    let mut results = IndexMap::new();
    for (name, dataset) in queries {
        results.insert(name.clone(), Arc::new(QueryResult::new(name, dataset, &raised)?));
    }
    context.insert("queries".to_string(), Value::from_object(QueryResults { results, raised: raised.clone() }));

    let mut env = environment(Kind::Text).map_err(engine)?;
    env.set_undefined_behavior(UndefinedBehavior::Chainable);
    let sink = raised.clone();
    env.set_formatter(move |out, _state, value| {
        if let Some(text) = printed(value, &sink) {
            out.write_str(&text).map_err(|e| Error::new(ErrorKind::WriteFailure, e.to_string()))?;
        }
        Ok(())
    });
    for name in ["first", "last"] {
        let sink = raised.clone();
        env.add_filter(name, move |state: &minijinja::State, value: Value| -> Result<Value, Error> {
            if value.len() == Some(0) {
                sink.raise(diag::err_text_empty_sequence(format!("No {name} item, sequence was empty.")));
                return Ok(Value::UNDEFINED);
            }
            builtin(state, name, &value)
        });
    }
    // The filters that order or compare, over a list or dict cell or a sequence the text built, are Python's `min`,
    // `max`, `sorted` and a `set` (`py_cell::{extreme, sorted, unique}`): minijinja orders items of any two kinds,
    // Python raises.
    for (name, want_max) in [("min", false), ("max", true)] {
        let sink = raised.clone();
        env.add_filter(name, move |state: &minijinja::State, value: Value, kwargs: Kwargs| -> Result<Value, Error> {
            if value.len() == Some(0) {
                sink.raise(diag::err_text_empty_sequence(format!("No {name} item, sequence was empty.")));
                return Ok(Value::UNDEFINED);
            }
            let Some(items) = py_cell::iterated(&value) else {
                kwargs.assert_all_used()?;
                return builtin(state, name, &value);
            };
            if items.is_empty() {
                sink.raise(diag::err_text_empty_sequence(format!("No {name} item, sequence was empty.")));
                return Ok(Value::UNDEFINED);
            }
            let (spec, case_sensitive) = ordering_kwargs(&kwargs)?;
            let found = attribute_of(spec, false).and_then(|attribute| py_cell::extreme(&items, attribute.as_ref(), want_max, case_sensitive));
            Ok(match found {
                Ok(found) => found.unwrap_or(Value::UNDEFINED),
                Err(why) => unordered(&sink, why),
            })
        });
    }
    // A list cell is an iterable to minijinja (`get_value` sees a subscript as written), which its `sequence` test
    // reads as no sequence: the answer for a `Seq` stays the one it was.
    env.add_test("sequence", |value: Value| value.kind() == minijinja::value::ValueKind::Seq || py_cell::cell(&value).is_some_and(|cell| matches!(cell, py_cell::Cell::List(_))));
    let sink = raised.clone();
    env.add_filter("sort", move |state: &minijinja::State, value: Value, kwargs: Kwargs| -> Result<Value, Error> {
        let Some(items) = py_cell::iterated(&value) else { return minijinja::filters::sort(state, value, kwargs) };
        let reverse = kwargs.get::<Option<bool>>("reverse")?.unwrap_or(false);
        let (spec, case_sensitive) = ordering_kwargs(&kwargs)?;
        let found = attribute_of(spec, true).and_then(|attribute| py_cell::sorted(&items, attribute.as_ref(), reverse, case_sensitive));
        Ok(match found {
            Ok(items) => py_list(items),
            Err(why) => unordered(&sink, why),
        })
    });
    let sink = raised.clone();
    env.add_filter("unique", move |state: &minijinja::State, value: Value, kwargs: Kwargs| -> Result<Value, Error> {
        let Some(items) = py_cell::iterated(&value) else { return minijinja::filters::unique(state, value, kwargs).and_then(|items| Ok(generator("unique", items.try_iter()?.collect()))) };
        let (spec, case_sensitive) = ordering_kwargs(&kwargs)?;
        let found = attribute_of(spec, false).and_then(|attribute| py_cell::unique(&items, attribute.as_ref(), case_sensitive));
        Ok(match found {
            Ok(items) => generator("unique", items),
            Err(why) => unordered(&sink, why),
        })
    });
    let sink = raised.clone();
    env.add_filter("dictsort", move |value: Value, kwargs: Kwargs| -> Result<Value, Error> {
        let Some(entries) = py_cell::entries(&value).or_else(|| literal_entries(&value)) else {
            if py_cell::cell(&value).is_some() {
                sink.raise(Diagnostic::refused(refuse!("`dictsort` of a list cell in display text is not supported")));
                return Ok(Value::UNDEFINED);
            }
            return minijinja::filters::dictsort(&value, kwargs);
        };
        let by_value = match kwargs.get::<Option<String>>("by")?.as_deref() {
            None | Some("key") => false,
            Some("value") => true,
            // jinja2's `FilterArgumentError`, which production words as `ERR-JINJA-ERROR` (see `engine`).
            Some(_) => return Err(Error::new(ErrorKind::MissingArgument, DICTSORT_BY)),
        };
        let reverse = kwargs.get::<Option<bool>>("reverse")?.unwrap_or(false);
        let (spec, case_sensitive) = ordering_kwargs(&kwargs)?;
        if spec.is_some() {
            return Err(Error::new(ErrorKind::TooManyArguments, "dictsort takes no attribute"));
        }
        Ok(match py_cell::dict_sorted(&entries, by_value, reverse, case_sensitive) {
            Ok(entries) => py_list(entries.into_iter().map(|(name, item)| py_tuple(vec![name, item])).collect()),
            Err(why) => unordered(&sink, why),
        })
    });
    // The filters Jinja writes as generators print as one, their memory address and all: `{{ xs | map('string') }}` is
    // `<generator object sync_do_map at 0x…>`.
    env.add_filter("map", |state: &minijinja::State, value: Value, args: minijinja::value::Rest<Value>| Ok::<_, Error>(generator("map", minijinja::filters::map(state, value, args)?)));
    env.add_filter("select", |state: &minijinja::State, value: Value, test: Option<String>, args: minijinja::value::Rest<Value>| Ok::<_, Error>(generator("select", minijinja::filters::select(state, value, test.map(Into::into), args)?)));
    env.add_filter("reject", |state: &minijinja::State, value: Value, test: Option<String>, args: minijinja::value::Rest<Value>| Ok::<_, Error>(generator("reject", minijinja::filters::reject(state, value, test.map(Into::into), args)?)));
    env.add_filter("selectattr", |state: &minijinja::State, value: Value, attr: String, test: Option<String>, args: minijinja::value::Rest<Value>| Ok::<_, Error>(generator("selectattr", minijinja::filters::selectattr(state, value, attr.into(), test.map(Into::into), args)?)));
    env.add_filter("rejectattr", |state: &minijinja::State, value: Value, attr: String, test: Option<String>, args: minijinja::value::Rest<Value>| Ok::<_, Error>(generator("rejectattr", minijinja::filters::rejectattr(state, value, attr.into(), test.map(Into::into), args)?)));
    // A batch or a slice is a generator of lists.
    for (name, batch) in [("batch", true), ("slice", false)] {
        env.add_filter(name, move |state: &minijinja::State, value: Value, count: usize, fill: Option<Value>| -> Result<Value, Error> {
            let chunks = if batch { minijinja::filters::batch(state, value, count, fill)? } else { minijinja::filters::slice(state, value, count, fill)? };
            Ok(generator(name, chunks.try_iter()?.map(|chunk| py_list(chunk.try_iter().map(Iterator::collect).unwrap_or_default())).collect()))
        });
    }
    // `reversed(x)` over a list or a tuple is an iterator; a string reverses to a string.
    env.add_filter("reverse", |value: Value| -> Result<Value, Error> {
        let (kind, items) = if let Some(items) = py_cell::iterated(&value).filter(|_| py_cell::cell(&value).is_some_and(|cell| matches!(cell, py_cell::Cell::List(_)))) {
            ("list_reverseiterator object", items)
        } else if let Some(list) = value.downcast_object_ref::<PyList>() {
            ("list_reverseiterator object", list.0.clone())
        } else if let Some(tuple) = value.downcast_object_ref::<PyTuple>() {
            ("reversed object", tuple.0.clone())
        } else {
            return minijinja::filters::reverse(&value);
        };
        Ok(py_lazy(kind, items.into_iter().rev().collect()))
    });
    env.add_function("range", |lower: i64, upper: Option<i64>, step: Option<i64>| -> Result<Value, Error> {
        let (start, stop) = upper.map_or((0, lower), |upper| (lower, upper));
        let step = step.unwrap_or(1);
        if step == 0 {
            return Err(Error::new(ErrorKind::InvalidOperation, "range() arg 3 must not be zero"));
        }
        Ok(Value::from_object(PyRange { start, stop, step }))
    });
    let sink = raised.clone();
    env.add_filter("items", move |value: Value| -> Result<Value, Error> {
        match py_cell::entries(&value).or_else(|| literal_entries(&value)) {
            Some(entries) => Ok(generator("items", entries.into_iter().map(|(name, item)| py_tuple(vec![name, item])).collect())),
            None => {
                sink.raise(diag::err_text_type_error("Can only get item pairs from a mapping."));
                Ok(Value::UNDEFINED)
            }
        }
    });
    // A group is a `(grouper, list)` pair.
    env.add_filter("groupby", |value: Value, attribute: Option<String>, kwargs: Kwargs| -> Result<Value, Error> {
        let groups = minijinja::filters::groupby(value, attribute.as_deref(), kwargs)?;
        let mut pairs = Vec::new();
        for group in groups.try_iter()? {
            let items = group.get_attr("list")?.try_iter()?.collect();
            pairs.push(Value::from_object(PyGroup(vec![group.get_attr("grouper")?, py_list(items)])));
        }
        Ok(py_list(pairs))
    });
    // `string` and `join` print values, so they print them as the formatter does.
    let sink = raised.clone();
    env.add_filter("string", move |value: Value| python_str(&value, &sink).map_or(Value::UNDEFINED, Value::from));
    let sink = raised.clone();
    env.add_filter("join", move |value: Value, separator: Option<String>| -> Result<Value, Error> {
        let mut parts = Vec::new();
        for item in value.try_iter()? {
            match python_str(&item, &sink) {
                Some(text) => parts.push(text),
                None => return Ok(Value::UNDEFINED),
            }
        }
        Ok(Value::from(parts.join(separator.as_deref().unwrap_or_default())))
    });
    let sink = raised.clone();
    env.add_filter("random", move |value: Value| {
        if py_cell::iterated(&value).is_some_and(|items| items.is_empty()) || value.len() == Some(0) {
            sink.raise(diag::err_text_empty_sequence("No random item, sequence was empty."));
            return Value::UNDEFINED;
        }
        // `random.choice` takes a sequence: a list, tuple, string or range; a number, a generator or a mapping raises.
        let sequence = py_cell::cell(&value).is_some_and(|cell| matches!(cell, py_cell::Cell::List(_)))
            || matches!(value.kind(), ValueKind::String)
            || value.downcast_object_ref::<PyList>().is_some()
            || value.downcast_object_ref::<PyTuple>().is_some()
            || value.downcast_object_ref::<PyRange>().is_some()
            || value.downcast_object_ref::<PyGroup>().is_some()
            || value.downcast_object_ref::<QueryItems>().is_some();
        if !sequence {
            match py_cell::py_type(&value).or(match value.kind() {
                ValueKind::Number => Some(if value.is_integer() { "int" } else { "float" }),
                ValueKind::Bool => Some("bool"),
                ValueKind::None => Some("NoneType"),
                _ => None,
            }) {
                Some(kind) if value.as_object().is_none() => sink.raise(diag::err_text_type_error(format!("object of type '{kind}' has no len()"))),
                _ if value.downcast_object_ref::<PyLazy>().is_some() => sink.raise(diag::err_text_type_error("object of type 'generator' has no len()")),
                _ => sink.raise(Diagnostic::refused(refuse!("the `random` filter over a mapping in display text is not supported"))),
            }
            return Value::UNDEFINED;
        }
        let items: Vec<Value> = py_cell::iterated(&value).or_else(|| Some(value.try_iter().ok()?.collect())).unwrap_or_default();
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |elapsed| elapsed.subsec_nanos() as usize);
        items.get(nanos % items.len().max(1)).cloned().unwrap_or(Value::UNDEFINED)
    });
    let sink = raised.clone();
    let aliases = Arc::new(formats.clone());
    env.add_filter("format", move |value: Value, args: minijinja::value::Rest<Value>| {
        match format_filter(&value, &args, Formats::new(Some(&aliases))) {
            Ok(text) => Value::from(text),
            Err(diagnostic) => {
                sink.raise(diagnostic);
                Value::UNDEFINED
            }
        }
    });
    listing_function(&mut env, "glob_boards", &listings.boards, &raised);
    listing_function(&mut env, "glob_folders", &listings.folders, &raised);
    env.add_function(LIST, |items: Value| py_list(items.try_iter().map(Iterator::collect).unwrap_or_default()));
    env.add_function(TUPLE, |items: Value| py_tuple(items.try_iter().map(Iterator::collect).unwrap_or_default()));
    // Python's `list(x)` is a list, so what it returns prints as one.
    env.add_filter("list", |state: &minijinja::State, value: Value| -> Result<Value, Error> {
        let listed = minijinja::filters::list(state, value)?;
        Ok(if listed.kind() == ValueKind::Seq { py_list(listed.try_iter()?.collect()) } else { listed })
    });
    let sink = raised.clone();
    env.add_function(ATTR, move |base: Value, name: String| underscore_attribute(&sink, &base, &name));
    let sink = raised.clone();
    env.add_function(FUNCTION_ATTR, move |_base: Value, name: String, line: usize, text: String| {
        let hint = format!("access to attribute {} of 'function' object is unsafe.", diagnostic::py_str_repr(&name));
        Value::from_object(UnsafeAttribute { message: format!("{hint} (template line {line}: {text})"), raised: sink.clone() })
    });
    let sink = raised.clone();
    env.add_function(py_order::ARITH, move |left: Value, op: String, right: Value| arithmetic(&sink, &left, &op, &right));
    let sink = raised.clone();
    env.add_function(py_order::ORDER, move |left: Value, op: String, right: Value| match order(&left, &op, &right) {
        Ok(holds) => holds,
        Err(diagnostic) => {
            sink.raise(diagnostic);
            false
        }
    });

    let rendered = match probe {
        None => env.render_str(&source, Value::from_iter(context)),
        Some(probe) => {
            let cutter = probe.clone();
            env.add_function(CHUNK_CUT, move || {
                cutter.cut();
                ""
            });
            env.template_from_str(&source).and_then(|template| template.render_captured_to(Value::from_iter(context), &mut &**probe).map(|_| String::new()))
        }
    };
    if let Some(error) = raised.take() {
        return Err(error);
    }
    rendered.map_err(|error| render_error(error, masked))
}

/// `name(pattern)` over the host's `rows` for that literal pattern; a pattern the host listed nothing for is its bug.
fn listing_function<T: serde::Serialize>(env: &mut minijinja::Environment<'_>, name: &'static str, rows: &IndexMap<String, Vec<T>>, raised: &Arc<Raised>) {
    let rows: Arc<IndexMap<String, Value>> = Arc::new(rows.iter().map(|(pattern, rows)| (pattern.clone(), Value::from_serialize(rows))).collect());
    let sink = raised.clone();
    env.add_function(name, move |pattern: String| match rows.get(&pattern) {
        Some(found) => found.clone(),
        None => {
            sink.raise(diag::err_internal(format!("the host listed nothing for {name}({})", diagnostic::py_str_repr(&pattern))));
            Value::UNDEFINED
        }
    });
}

/// The one `FilterArgumentError` text a filter here raises itself; minijinja raises `MissingArgument` for others too.
const DICTSORT_BY: &str = "You can only sort by either \"key\" or \"value\"";

/// A render's minijinja error: `dictsort`'s own jinja2 error is production's `ERR-JINJA-ERROR`, with its message and the
/// line it came from (`template_error_location`); any other is [`engine`]'s.
fn render_error(error: Error, source: &str) -> Diagnostic {
    if error.kind() != ErrorKind::MissingArgument || error.detail() != Some(DICTSORT_BY) {
        return engine(error);
    }
    let detail = error.detail().map_or_else(|| error.to_string(), str::to_string);
    let line = error.line().and_then(|n| Some((n, source.replace("\r\n", "\n").replace('\r', "\n").split('\n').nth(n.checked_sub(1)?)?.trim().to_string())));
    diag::err_jinja_error(match line {
        Some((n, text)) => format!("{detail} (template line {n}: {text})"),
        None => detail,
    })
}

/// A minijinja error: an invalid operation production raises as `ERR-TEXT-TYPE-ERROR`,
/// anything else refused by name.
fn engine(error: Error) -> Diagnostic {
    match error.kind() {
        ErrorKind::InvalidOperation => {
            diag::err_text_type_error(error.detail().map_or_else(|| error.to_string(), str::to_string))
        }
        _ => Diagnostic::refused(refuse!("display text that minijinja cannot render is not supported: {error}")),
    }
}

/// The `attribute` and `case_sensitive` an ordering filter reads, after refusing any keyword it does not know.
fn ordering_kwargs(kwargs: &Kwargs) -> Result<(Option<Value>, bool), Error> {
    let attribute = kwargs.get::<Option<Value>>("attribute")?.filter(|spec| !spec.is_none());
    let case_sensitive = kwargs.get::<Option<bool>>("case_sensitive")?.unwrap_or(false);
    kwargs.assert_all_used()?;
    Ok((attribute, case_sensitive))
}

fn attribute_of(spec: Option<Value>, several: bool) -> Result<Option<py_cell::Attribute>, py_cell::Unordered> {
    spec.map(|spec| py_cell::Attribute::parse(&spec, several)).transpose()
}

/// The entries of a dict the text wrote, as `dictsort` reads them; `None` for anything else, a result's row included.
fn literal_entries(value: &Value) -> Option<Vec<(Value, Value)>> {
    let plain = value.as_object().is_none_or(|object| object.downcast_ref::<QueryRow>().is_none() && object.downcast_ref::<QueryResult>().is_none());
    if value.kind() != ValueKind::Map || !plain || py_cell::cell(value).is_some() {
        return None;
    }
    value.try_iter().ok()?.map(|key| value.get_item(&key).ok().map(|item| (key, item))).collect()
}

/// Python's `left op right` (`py_arith`); a `TypeError` is `ERR-TEXT-TYPE-ERROR`, an `ArithmeticError` (zero division, overflow,
/// any `decimal` signal) is `ERR-TEXT-ARITHMETIC`.
fn arithmetic(raised: &Raised, left: &Value, op: &str, right: &Value) -> Value {
    let kinds = |value: &Value| match value.kind() {
        ValueKind::Undefined => "an undefined name in arithmetic",
        _ => "arithmetic over this kind of value",
    };
    let modeled = |value: &Value| {
        let plain = value.downcast_object_ref::<Unreadable>().is_none() && value.downcast_object_ref::<VariableList>().is_none();
        plain.then(|| py_arith::operand(value)).flatten().ok_or_else(|| kinds(value))
    };
    let failure = match (modeled(left), modeled(right)) {
        (Ok(l), Ok(r)) => match py_arith::py_arith(&l, op, &r) {
            Ok(value) => return value,
            Err(failure) => failure,
        },
        (Err(what), _) | (_, Err(what)) => py_arith::Failure::Unmodeled(what),
    };
    match failure {
        py_arith::Failure::Type(detail) => raised.raise(diag::err_text_type_error(detail)),
        py_arith::Failure::ZeroDivision(_) | py_arith::Failure::Overflow(_) | py_arith::Failure::Raised(_) => raised.raise(diag::err_text_arithmetic()),
        py_arith::Failure::Unmodeled(what) => return unordered(raised, py_cell::Unordered::Unmodeled(what.to_string())),
    }
    Value::UNDEFINED
}

/// An ordering filter's failure over a cell, as production words it (`jinja.py`).
fn unordered(raised: &Raised, why: py_cell::Unordered) -> Value {
    match why {
        py_cell::Unordered::Null => raised.raise(diag::err_text_null_comparison()),
        py_cell::Unordered::Type(detail) => raised.raise(diag::err_text_type_error(detail)),
        py_cell::Unordered::Unmodeled(what) => raised.raise(Diagnostic::refused(refuse!("{what} in display text is not supported"))),
    }
    Value::UNDEFINED
}

fn builtin(state: &minijinja::State, name: &str, value: &Value) -> Result<Value, Error> {
    match name {
        "first" => minijinja::filters::first(value),
        "last" => minijinja::filters::last(value.clone()),
        "min" => minijinja::filters::min(state, value.clone()),
        _ => minijinja::filters::max(state, value.clone()),
    }
}

/// A variable's value as the text reads it: the Python value production's Jinja holds.
fn variable(value: &VariableValue) -> Value {
    let slot = |slot: &Option<Atom>| slot.as_ref().map_or(Value::from(()), atom);
    match value {
        VariableValue::Unset => Value::from(()),
        VariableValue::One(one) => atom(one),
        VariableValue::Multiselect(members) => list(ListKind::Multiselect, members.iter().map(slot).collect()),
        VariableValue::Daterange { start, end } => list(ListKind::Daterange, vec![slot(start), slot(end)]),
        VariableValue::EmptyRange => list(ListKind::Daterange, Vec::new()),
    }
}

fn atom(atom: &Atom) -> Value {
    match atom {
        Atom::Text(text) => Value::from(text.as_str()),
        Atom::Int(int) => Value::from(*int),
        Atom::Float(float) => Value::from(*float),
        Atom::Bool(flag) => Value::from(*flag),
        // A variable's `date` is the same Python `date` a date cell restores to.
        Atom::Date(iso) => py_cell::cell_value(&Json::String(iso.clone()), &ColumnType::Date, (None, false)),
    }
}

fn list(kind: ListKind, items: Vec<Value>) -> Value {
    Value::from_object(VariableList { kind, items })
}

#[derive(Debug, Clone, Copy)]
enum ListKind {
    /// `MultiselectValue`: `{{ v }}` prints it as a natural list.
    Multiselect,
    /// `DaterangeValue`: `{{ v }}` raises; its ends are indexable.
    Daterange,
}

/// A multiselect or daterange variable: a Python list subclass whose whole print
/// (`jinja._print_text_value`) differs from a plain list's.
#[derive(Debug)]
struct VariableList {
    kind: ListKind,
    items: Vec<Value>,
}

impl Object for VariableList {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Seq
    }

    fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
        self.items.get(key.as_usize()?).cloned()
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::Seq(self.items.len())
    }
}

/// What `{{ value }}` prints: `jinja._print_text_value` finalizes each expression, then
/// Python's `str` prints what is left. A multiselect reads as "A and B" or "A, B, and C".
fn printed(value: &Value, raised: &Raised) -> Option<String> {
    // `jinja._print_text_value`, the formatter of `{{ }}`: a mapping has no single reading. `string` and
    // `join` print it as `str` does.
    if matches!(py_cell::cell(value), Some(py_cell::Cell::Dict(_))) {
        raised.raise(diag::err_text_mapping_value("mapping"));
        return None;
    }
    let Some(list) = value.downcast_object_ref::<VariableList>() else {
        return python_str(value, raised);
    };
    match list.kind {
        ListKind::Daterange => {
            raised.raise(diag::err_text_mapping_value("date range"));
            None
        }
        ListKind::Multiselect => {
            let names: Option<Vec<String>> = list.items.iter().map(|item| python_str(item, raised)).collect();
            let names = names?;
            Some(match names.as_slice() {
                [.., last] if names.len() > 2 => format!("{}, and {last}", names[..names.len() - 1].join(", ")),
                _ => names.join(" and "),
            })
        }
    }
}

/// What Python's `str` prints for `value`, or `None` when the print raised.
fn python_str(value: &Value, raised: &Raised) -> Option<String> {
    if let Some(cell) = py_cell::cell(value) {
        return Some(cell.py_str());
    }
    if value.downcast_object_ref::<UnsafeAttribute>().is_some() {
        return Some(String::new());
    }
    if let Some(Unreadable(why)) = value.downcast_object_ref::<Unreadable>() {
        raised.raise(Diagnostic::refused(refuse!("printing {why} in display text is not supported")));
        return None;
    }
    match value.kind() {
        ValueKind::Undefined => Some(String::new()),
        ValueKind::None => Some("None".to_string()),
        ValueKind::Bool => Some(if value.is_true() { "True" } else { "False" }.to_string()),
        ValueKind::Number if !value.is_integer() => f64::try_from(value.clone()).ok().map(float_repr),
        ValueKind::Number | ValueKind::String => Some(value.to_string()),
        ValueKind::Map if value.as_object().is_none_or(|o| o.downcast_ref::<QueryRow>().is_none() && o.downcast_ref::<QueryResult>().is_none()) => {
            raised.raise(diag::err_text_mapping_value("mapping"));
            None
        }
        _ => match value.as_object() {
            Some(object) => {
                if let Some(row) = object.downcast_ref::<QueryRow>() {
                    raised.raise(diag::err_text_query_access(row.query.as_str(), "cannot print a row directly", "row.<col>"));
                    return None;
                }
                if let Some(result) = object.downcast_ref::<QueryResult>() {
                    raised.raise(diag::err_text_query_access(
                        result.name.as_str(),
                        "cannot be printed directly",
                        ".one.<col>, .rows or .columns",
                    ));
                    return None;
                }
                if object.downcast_ref::<VariableList>().is_some() {
                    raised.raise(Diagnostic::refused(refuse!(
                        "converting a multiselect or daterange variable to a string in display text is not supported"
                    )));
                    return None;
                }
                list_text(value, raised)
            }
            None => list_text(value, raised),
        },
    }
}

/// `str(list)` or `str(tuple)`: Python's `repr` of each item, in brackets or parentheses. A row prints nowhere, a list of them
/// included. A list the text built carries its type ([`PyList`], [`PyTuple`]) and a query's own `rows` and `columns` are lists;
/// any other sequence (a lazy filter's result, whose Python text holds a memory address) has no text here.
fn list_text(value: &Value, raised: &Raised) -> Option<String> {
    let (items, open, close): (Vec<Value>, &str, &str) = if let Some(items) = value.downcast_object_ref::<QueryItems>() {
        (items.items.clone(), "[", "]")
    } else if let Some(list) = value.downcast_object_ref::<PyList>() {
        (list.0.clone(), "[", "]")
    } else if let Some(tuple) = value.downcast_object_ref::<PyTuple>() {
        (tuple.0.clone(), "(", ")")
    } else if let Some(group) = value.downcast_object_ref::<PyGroup>() {
        (group.0.clone(), "(", ")")
    } else if let Some(range) = value.downcast_object_ref::<PyRange>() {
        let step = if range.step == 1 { String::new() } else { format!(", {}", range.step) };
        return Some(format!("range({}, {}{step})", range.start, range.stop));
    } else if let Some(lazy) = value.downcast_object_ref::<PyLazy>() {
        return Some(format!("<{} at {:#x}>", lazy.kind, std::ptr::from_ref(lazy) as usize));
    } else {
        raised.raise(Diagnostic::refused(refuse!("printing a list in display text is not supported")));
        return None;
    };
    let mut parts = Vec::with_capacity(items.len());
    for item in &items {
        parts.push(item_repr(item, raised)?);
    }
    // A one-item tuple keeps its comma.
    let comma = if open == "(" && parts.len() == 1 { "," } else { "" };
    Some(format!("{open}{}{comma}{close}", parts.join(", ")))
}

/// Python's `repr` of one item a printed list holds: a scalar, a nested list or tuple, a dict the text wrote. A row prints nowhere.
fn item_repr(item: &Value, raised: &Raised) -> Option<String> {
    if let Some(row) = item.downcast_object_ref::<QueryRow>() {
        raised.raise(diag::err_text_query_access(row.query.as_str(), "cannot print a row directly", "row.<col>"));
        return None;
    }
    if item.downcast_object_ref::<PyList>().is_some() || item.downcast_object_ref::<PyTuple>().is_some() || item.downcast_object_ref::<PyLazy>().is_some() || item.downcast_object_ref::<PyRange>().is_some() || item.downcast_object_ref::<PyGroup>().is_some() {
        return list_text(item, raised);
    }
    if py_cell::cell(item).is_some() || matches!(item.kind(), ValueKind::None | ValueKind::Bool | ValueKind::Number | ValueKind::String) {
        return Some(py_cell::repr(item));
    }
    if item.kind() == ValueKind::Map && item.as_object().is_none_or(|object| object.downcast_ref::<QueryResult>().is_none()) {
        let mut entries = Vec::new();
        for key in item.try_iter().ok()? {
            let value = item.get_item(&key).ok()?;
            entries.push(format!("{}: {}", item_repr(&key, raised)?, item_repr(&value, raised)?));
        }
        return Some(format!("{{{}}}", entries.join(", ")));
    }
    raised.raise(Diagnostic::refused(refuse!("printing a list holding a value that is no number, text, boolean, null or dict in display text is not supported")));
    None
}

/// `queries` in board text: names resolve only to the results the text references.
#[derive(Debug)]
struct QueryResults {
    results: IndexMap<String, Arc<QueryResult>>,
    raised: Arc<Raised>,
}

impl Object for QueryResults {
    fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
        let name = key.as_str()?;
        if name.starts_with("__") {
            return None;
        }
        match self.results.get(name) {
            Some(result) => Some(Value::from_dyn_object(result.clone())),
            None => {
                self.raised.raise(diag::err_text_query_access(
                    name,
                    "is not a query this text references",
                    "queries.<name> with a query the board defines",
                ));
                None
            }
        }
    }
}

/// A query's rows as templates read them: `.rows`, `.one`, `.columns`.
#[derive(Debug)]
struct QueryResult {
    name: String,
    rows: Vec<Value>,
    columns: Vec<Value>,
    raised: Arc<Raised>,
}

impl QueryResult {
    /// Every cell decodes by its column's declared type; an undeclared column is an
    /// engine error, as the dataset contract declares every column.
    fn new(name: &str, dataset: &Dataset, raised: &Arc<Raised>) -> Result<Self, Diagnostic> {
        let mut rows = Vec::with_capacity(dataset.rows.len());
        for (at, row) in dataset.rows.iter().enumerate() {
            let mut cells = IndexMap::new();
            for (column, cell) in row {
                let declared = dataset.schema.get(column).map_err(|e| diag::err_internal(format!("query {name:?}: {e}")))?;
                cells.insert(column.clone(), py_cell::cell_value(cell, declared, (crate::rows::tag_at(&dataset.cell_text, at, column), dataset.lost.get(at).is_some_and(|lost| lost.contains(column)))));
            }
            rows.push(Value::from_object(QueryRow { query: name.to_string(), cells, raised: raised.clone() }));
        }
        // Columns in the first row's order, as production lists them; none without rows.
        let columns = dataset.rows.first().map_or_else(Vec::new, |row| row.keys().map(|c| Value::from(c.as_str())).collect());
        Ok(Self { name: name.to_string(), rows, columns, raised: raised.clone() })
    }
}

impl Object for QueryResult {
    fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
        let attribute = key.as_str()?;
        match attribute {
            "rows" => Some(items(&self.name, "row", &self.rows, format!("returned {} rows", self.rows.len()), &self.raised)),
            "columns" => Some(items(&self.name, "column", &self.columns, format!("{} columns", self.columns.len()), &self.raised)),
            "one" if self.rows.len() == 1 => self.rows.first().cloned(),
            "one" => {
                self.raised.raise(diag::err_text_query_row_count(self.name.as_str(), self.rows.len()));
                None
            }
            _ if attribute.starts_with("__") => None,
            _ => {
                let access = format!("has no attribute {}", diagnostic::py_str_repr(attribute));
                let usage = if attribute.starts_with('_') { format!(".one['{attribute}'], .rows or .columns") } else { format!(".one.{attribute}, .rows or .columns") };
                self.raised.raise(diag::err_text_query_access(self.name.as_str(), access, usage));
                None
            }
        }
    }
}

fn items(query: &str, noun: &'static str, items: &[Value], extent: String, raised: &Arc<Raised>) -> Value {
    Value::from_object(QueryItems { query: query.to_string(), noun, items: items.to_vec(), extent, raised: raised.clone() })
}

/// A query's rows or column names: an index it does not have raises.
#[derive(Debug)]
struct QueryItems {
    query: String,
    noun: &'static str,
    items: Vec<Value>,
    extent: String,
    raised: Arc<Raised>,
}

impl Object for QueryItems {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Seq
    }

    fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
        let index = key.as_i64()?;
        let len = i64::try_from(self.items.len()).ok()?;
        let at = if index < 0 { index + len } else { index };
        match usize::try_from(at).ok().and_then(|at| self.items.get(at)) {
            Some(item) => Some(item.clone()),
            None => {
                self.raised.raise(diag::err_text_query_index(self.query.as_str(), self.noun, index, self.extent.as_str()));
                None
            }
        }
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::Seq(self.items.len())
    }
}

/// One result row: cells reached by column name only.
#[derive(Debug)]
pub(crate) struct QueryRow {
    query: String,
    cells: IndexMap<String, Value>,
    raised: Arc<Raised>,
}

impl Object for QueryRow {
    fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
        let column = key.as_str()?;
        if column.starts_with("__") {
            return None;
        }
        match self.cells.get(column) {
            // A cell the wire could not carry is refused where it is read, so no operation sees it as a value.
            Some(cell) if cell.downcast_object_ref::<Unreadable>().is_some() => {
                let why = cell.downcast_object_ref::<Unreadable>().map_or("", |u| u.0.as_str());
                self.raised.raise(Diagnostic::refused(refuse!("reading {why} in display text is not supported")));
                None
            }
            Some(cell) => Some(cell.clone()),
            None => {
                let available: Vec<&str> = self.cells.keys().map(String::as_str).collect();
                self.raised.raise(diag::err_text_query_unknown_column(self.query.as_str(), column, available));
                None
            }
        }
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::NonEnumerable
    }
}

/// The function an underscore attribute read (`base._name`) is rewritten to call. A subscript of the same name is no attribute read.
const ATTR: &str = "__attr";

/// The function an underscore read off one of the two helpers every text context holds (`filter`, `filter_date_range`) is rewritten to
/// call: the sandbox answers it with an undefined that carries its reason and raises it once anything is done with it.
const FUNCTION_ATTR: &str = "__fnattr";

/// The names production's text context binds to a function.
const HELPERS: [&str; 2] = ["filter", "filter_date_range"];

/// What a Python function holds under an underscore (`dir(function)`): the only names the sandbox answers as unsafe rather than as missing.
const FUNCTION_DUNDERS: [&str; 33] = [
    "__annotations__", "__builtins__", "__call__", "__class__", "__closure__", "__code__", "__defaults__", "__delattr__", "__dict__", "__dir__", "__doc__",
    "__eq__", "__format__", "__ge__", "__get__", "__getattribute__", "__getstate__", "__globals__", "__gt__", "__hash__", "__init__", "__init_subclass__",
    "__kwdefaults__", "__le__", "__lt__", "__module__", "__name__", "__ne__", "__new__", "__qualname__", "__reduce__", "__reduce_ex__", "__repr__",
];

/// `jinja2.sandbox.unsafe_undefined`'s result: it prints as nothing, and a call or an item read raises `ERR-JINJA-ERROR` with its reason.
#[derive(Debug)]
struct UnsafeAttribute {
    message: String,
    raised: Arc<Raised>,
}

impl Object for UnsafeAttribute {
    fn get_value(self: &Arc<Self>, _key: &Value) -> Option<Value> {
        self.raised.raise(diag::err_jinja_error(self.message.as_str()));
        None
    }

    fn call(self: &Arc<Self>, _state: &minijinja::State, _args: &[Value]) -> Result<Value, Error> {
        self.raised.raise(diag::err_jinja_error(self.message.as_str()));
        Ok(Value::UNDEFINED)
    }

    /// Jinja's undefined is false.
    fn is_true(self: &Arc<Self>) -> bool {
        false
    }
}

/// The functions a list or tuple literal is rewritten to call, so what prints knows which of the two it is: minijinja keeps both as a list.
const LIST: &str = "__list";
const TUPLE: &str = "__tuple";

/// A Python `list` a text built (a literal, `list(x)`, `sort`, `dictsort`), which prints in brackets.
#[derive(Debug)]
struct PyList(Vec<Value>);

/// A Python `tuple` (a literal, a `dictsort` pair), which prints in parentheses.
#[derive(Debug)]
struct PyTuple(Vec<Value>);

macro_rules! sequence_object {
    ($type:ty) => {
        impl Object for $type {
            fn repr(self: &Arc<Self>) -> ObjectRepr {
                ObjectRepr::Seq
            }

            fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
                self.0.get(key.as_usize()?).cloned()
            }

            fn enumerate(self: &Arc<Self>) -> Enumerator {
                Enumerator::Seq(self.0.len())
            }
        }
    };
}
sequence_object!(PyList);
sequence_object!(PyTuple);

fn py_list(items: Vec<Value>) -> Value {
    Value::from_object(PyList(items))
}

fn py_tuple(items: Vec<Value>) -> Value {
    Value::from_object(PyTuple(items))
}

/// A group `groupby` yields: a `(grouper, list)` tuple that also answers `.grouper` and `.list` (jinja2's namedtuple).
#[derive(Debug)]
struct PyGroup(Vec<Value>);

impl Object for PyGroup {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Seq
    }

    fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
        match key.as_str() {
            Some("grouper") => self.0.first().cloned(),
            Some("list") => self.0.get(1).cloned(),
            _ => self.0.get(key.as_usize()?).cloned(),
        }
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::Seq(self.0.len())
    }
}

/// What a Python iterator prints as: `<NAME object at 0x…>`, the address a memory location no two runs share. The engine prints the
/// one its own value lives at. `kind` is Python's class name (`generator object sync_do_map`, `list_reverseiterator object`).
#[derive(Debug)]
struct PyLazy {
    kind: &'static str,
    items: Vec<Value>,
}

impl Object for PyLazy {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Iterable
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::Values(self.items.clone())
    }
}

/// Python's `range`, which prints as its arguments and iterates as the numbers.
#[derive(Debug)]
struct PyRange {
    start: i64,
    stop: i64,
    step: i64,
}

impl PyRange {
    fn items(&self) -> Vec<Value> {
        let mut at = self.start;
        let mut items = Vec::new();
        while (self.step > 0 && at < self.stop) || (self.step < 0 && at > self.stop) {
            items.push(Value::from(at));
            at += self.step;
        }
        items
    }
}

impl Object for PyRange {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Iterable
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::Values(self.items())
    }
}

fn py_lazy(kind: &'static str, items: Vec<Value>) -> Value {
    Value::from_object(PyLazy { kind, items })
}

/// A lazy result of a Jinja filter: `<generator object NAME at 0x…>`.
fn generator(name: &'static str, items: Vec<Value>) -> Value {
    let kind = match name {
        "map" => "generator object sync_do_map",
        "items" => "generator object do_items",
        "unique" => "generator object sync_do_unique",
        "slice" => "generator object sync_do_slice",
        "batch" => "generator object do_batch",
        _ => "generator object select_or_reject",
    };
    py_lazy(kind, items)
}

/// `source` with each list literal calling [`LIST`] and each tuple literal [`TUPLE`] over the list it parses to: `[a]` is
/// `__list([a])` and `(a, b)` is `__tuple([a, b])`. A parenthesized single expression is no sequence and has no site.
fn with_typed_sequences(source: &str) -> Result<String, Diagnostic> {
    let info = template::parse(source, Kind::Text).map_err(|_| diag::err_internal("rewritten display text does not parse"))?;
    if info.sequences.is_empty() {
        return Ok(source.to_string());
    }
    // Insertions and one-character replacements at distinct offsets; at one offset the outer literal's edit comes first.
    let mut edits: Vec<(usize, usize, usize, String)> = Vec::new();
    for (order, site) in info.sequences.iter().enumerate() {
        let (start, end) = (site.start as usize, site.end as usize);
        match source.get(start..end).and_then(|text| text.chars().next()) {
            _ if site.bare => {
                edits.push((start, start, order, format!("{TUPLE}([")));
                edits.push((end, end, usize::MAX - order, "])".to_string()));
            }
            Some('[') => {
                edits.push((start, start, order, format!("{LIST}(")));
                edits.push((end, end, usize::MAX - order, ")".to_string()));
            }
            Some('(') => {
                edits.push((start, start + 1, order, format!("{TUPLE}([")));
                edits.push((end - 1, end, usize::MAX - order, "])".to_string()));
            }
            _ => return Err(diag::err_internal("a sequence literal's span is outside its text")),
        }
    }
    edits.sort_by_key(|(start, _, order, _)| (*start, *order));
    let mut out = String::new();
    let mut at = 0;
    for (start, end, _, text) in edits {
        out.push_str(source.get(at..start).ok_or_else(|| diag::err_internal("a sequence literal's span is outside its text"))?);
        out.push_str(&text);
        at = end;
    }
    out.push_str(source.get(at..).ok_or_else(|| diag::err_internal("a sequence literal's span is outside its text"))?);
    Ok(out)
}

/// `source` with each `base._name` read calling [`ATTR`]: the sandbox hides an underscore attribute off a query result type and
/// words it (`underscore_access_error`), where `base['_name']` reads the item, and minijinja sends both through `get_value`.
fn with_attribute_reads(source: &str, masked: &str, outer: &template::TemplateInfo) -> Result<String, Diagnostic> {
    if !source.contains("._") {
        return Ok(source.to_string());
    }
    let info = template::parse(source, Kind::Text).map_err(|_| diag::err_internal("rewritten display text does not parse"))?;
    // Every edit is an insertion or a replacement of a range no other edit touches; equal offsets keep source order.
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for site in &info.underscore_attrs {
        // The attribute's own `.`, then the base widened over the parentheses that close between them (`(a)._x`).
        let end = site.end as usize;
        let name_start = end.checked_sub(site.name.len()).ok_or_else(|| diag::err_internal("an attribute read's span is outside its text"))?;
        let dot = source.get(..name_start).map(str::trim_end).map(str::len).and_then(|len| len.checked_sub(1)).ok_or_else(|| diag::err_internal("an attribute read's span is outside its text"))?;
        let (mut start, mut base_end) = (site.base.0 as usize, site.base.1 as usize);
        let closers = source.get(base_end..dot).map_or(0, |gap| gap.chars().filter(|c| *c == ')').count());
        for _ in 0..closers {
            let opened = source.get(..start).map(str::trim_end).filter(|before| before.ends_with('(')).map(str::len);
            let closed = source.get(base_end..dot).and_then(|gap| gap.find(')')).map(|at| base_end + at + 1);
            match (opened, closed) {
                (Some(open), Some(close)) => (start, base_end) = (open - 1, close),
                _ => break,
            }
        }
        let name = serde_json::Value::String(site.name.clone());
        // The sandbox answers only what a Python function holds, and only off the helper the context binds (not a template's own `filter`).
        let helper = !site.declared && FUNCTION_DUNDERS.contains(&site.name.as_str()) && source.get(start..base_end).is_some_and(|base| HELPERS.contains(&base.trim()));
        // A dunder off anything else is the sandbox's plain undefined, which the read already is.
        if site.name.starts_with("__") && !helper {
            continue;
        }
        if helper {
            // An undefined's own tests and its default are not modeled by the object that stands for it.
            if ["defined", "undefined"].iter().any(|test| outer.tests.contains(*test)) || ["default", "d"].iter().any(|filter| outer.filters.contains(*filter)) {
                return Err(Diagnostic::refused(refuse!("`is defined` or `default` over an underscore attribute of a text helper is not supported")));
            }
            // The quoted line is the masked original's, as `template_error_location` reads it.
            let line = source.get(..end).unwrap_or_default().matches('\n').count() + 1;
            let text = masked.replace("\r\n", "\n").replace('\r', "\n").split('\n').nth(line - 1).unwrap_or_default().trim().to_string();
            let text = text.as_str();
            edits.push((start, start, format!("{FUNCTION_ATTR}(")));
            edits.push((base_end, end, format!(", {name}, {line}, {})", serde_json::Value::String(text.to_string()))));
        } else {
            edits.push((start, start, format!("{ATTR}(")));
            edits.push((base_end, end, format!(", {name})")));
        }
    }
    edits.sort_by_key(|(start, end, _)| (*start, *end));
    let mut out = String::new();
    let mut at = 0;
    for (start, end, text) in edits {
        out.push_str(source.get(at..start).ok_or_else(|| diag::err_internal("an attribute read's span is outside its text"))?);
        out.push_str(&text);
        at = end;
    }
    out.push_str(source.get(at..).ok_or_else(|| diag::err_internal("an attribute read's span is outside its text"))?);
    Ok(out)
}

/// `base._name` (`underscore_access_error`): a query result type words the hidden attribute; any other base reads it as jinja does.
fn underscore_attribute(raised: &Raised, base: &Value, name: &str) -> Value {
    let fallback = || base.get_attr(name).unwrap_or(Value::UNDEFINED);
    let Some(object) = base.as_object() else { return fallback() };
    // Python's `getattr` runs first: a name the object does not hold raises its own error (`__getattr__`), one it holds is then
    // refused as an underscore attribute.
    let (query, access, usage) = if let Some(results) = object.downcast_ref::<QueryResults>() {
        if name != "_results" && !results.results.contains_key(name) {
            return fallback_through(base, name);
        }
        (name.to_string(), "cannot be read as an attribute".to_string(), format!("queries['{name}']"))
    } else if let Some(result) = object.downcast_ref::<QueryResult>() {
        if !["_columns", "_name", "_rows"].contains(&name) {
            return fallback_through(base, name);
        }
        (result.name.clone(), format!("cannot read {} as an attribute", diagnostic::py_str_repr(name)), format!(".one['{name}'], .rows or .columns"))
    } else if let Some(row) = object.downcast_ref::<QueryRow>() {
        if !["_cells", "_match", "_query_name"].contains(&name) && !row.cells.contains_key(name) {
            return fallback_through(base, name);
        }
        (row.query.clone(), format!("cannot read {} as an attribute", diagnostic::py_str_repr(name)), format!("row['{name}']"))
    } else {
        return fallback();
    };
    raised.raise(diag::err_text_query_access(query, access, usage));
    Value::UNDEFINED
}

/// The read of `name` through the object's own `get_value`, which raises the error Python's `__getattr__` does.
fn fallback_through(base: &Value, name: &str) -> Value {
    base.get_item(&Value::from(name)).unwrap_or(Value::UNDEFINED)
}

/// `source` with each ordering comparison calling [`py_order::ORDER`] and each arithmetic operation [`py_order::ARITH`], so it
/// runs Python's rules rather than minijinja's. `~` is refused before this runs.
fn with_python_operators(source: &str, info: &template::TemplateInfo) -> Result<String, Diagnostic> {
    let sites = &info.orderings;
    let within = |inner: &template::OperatorSite, outer: &template::OperatorSite| {
        let (start, end) = (outer.operands[0].0, outer.operands[outer.operands.len() - 1].1);
        !std::ptr::eq(inner, outer) && inner.operands[0].0 >= start && inner.operands[inner.operands.len() - 1].1 <= end
    };
    if sites.iter().any(|outer| sites.iter().any(|inner| within(inner, outer))) {
        return Err(Diagnostic::refused(refuse!("an ordering comparison inside another in display text is not supported")));
    }
    py_order::with_python_operators(source, sites, &[], &py_order::widened(source, &info.arithmetics)).map_err(|why| match why {
        Unrewritable::Span => diag::err_internal("an ordering comparison's span is outside its text"),
        Unrewritable::Parenthesized => {
            Diagnostic::refused(refuse!("a parenthesized ordering operand in display text is not supported"))
        }
    })
}

/// Python's ordering of two values ([`py_order::order`]). `None` on either side is
/// `ERR-TEXT-NULL-COMPARISON` and any other unordered pair `ERR-TEXT-TYPE-ERROR`, as
/// production words a `TypeError`. Lists, which Python orders item by item, are refused by name.
fn order(left: &Value, op: &str, right: &Value) -> Result<bool, Diagnostic> {
    let modeled = |v: &Value| match v.kind() {
        ValueKind::Undefined => Err(Diagnostic::refused(refuse!("ordering an undefined name in display text is not supported"))),
        _ if py_cell::cell(v).is_some() || v.downcast_object_ref::<Unreadable>().is_some() => {
            Err(Diagnostic::refused(refuse!("ordering a decimal, date or time cell in display text is not supported")))
        }
        ValueKind::Seq | ValueKind::Iterable => {
            Err(Diagnostic::refused(refuse!("ordering a list in display text is not supported")))
        }
        _ => Ok(()),
    };
    modeled(left)?;
    modeled(right)?;
    py_order::order(left, op, right).map_err(|why| match why {
        Unordered::Null => diag::err_text_null_comparison(),
        Unordered::Kinds => diag::err_text_type_error(format!("'{op}' between {} and {}", left.kind(), right.kind())),
    })
}

/// The `format` filter (`display_text._text_format_filter`): a number or date through
/// one spec, as a table cell prints it, in the narrative register unless an alias
/// names its own notation. Anything else is `ERR-TEXT-FORMAT-USAGE`.
fn format_filter(value: &Value, args: &[Value], formats: Formats<'_>) -> Result<String, Diagnostic> {
    let usage = |problem: String| Err(diag::err_text_format_usage(problem));
    let [spec, extra @ ..] = args else {
        return usage("no spec".to_string());
    };
    if spec.is_none() {
        return usage("no spec".to_string());
    }
    if !extra.is_empty() {
        return usage(format!("{} extra argument(s)", extra.len()));
    }
    // An engine grain name the board did not redefine is its own error, not a misused filter.
    if let Some(name) = spec.as_str().filter(|name| !formats.defines(name)) {
        if let Err(error) = resolve_format(&AuthoredFormat::named(name), formats) {
            if error.code == diagnostic::codes::ERR_FORMAT_GRAIN_NAME_NOT_REDEFINED.id {
                return Err(error);
            }
        }
    }
    let Some(spec) = spec.as_str().filter(|spec| is_format_spec(spec, formats)) else {
        return usage(format!("spec {}", python_repr(spec)?));
    };
    let cell = match cell_of(value)? {
        Some(cell) => cell,
        None => return usage(format!("value of type '{}' is not a number or date", python_type(value))),
    };
    if let CellText::Text(text) = &cell {
        if !is_temporal_text(text) && python_float(text)?.is_none() {
            return usage(format!("value {} is not a number or date", diagnostic::py_str_repr(text)));
        }
    }
    let narrative = if formats.alias_notation(spec).is_some() {
        AuthoredFormat::named(spec)
    } else {
        AuthoredFormat { notation: Some(Notation::Narrative), ..AuthoredFormat::named(spec) }
    };
    cell_text(&cell, &narrative, formats)
}

/// A value as `format_table_cell_value` reads it; `None` for one `format` refuses.
enum CellText {
    Null,
    Number(f64),
    Decimal(String),
    Temporal(String, ColumnType),
    Text(String),
}

fn cell_of(value: &Value) -> Result<Option<CellText>, Diagnostic> {
    if let Some(Unreadable(why)) = value.downcast_object_ref::<Unreadable>() {
        return Err(Diagnostic::refused(refuse!("formatting {why} in display text is not supported")));
    }
    if let Some(cell) = py_cell::cell(value) {
        let decimal = cell.decimal_text().map(|wire| CellText::Decimal(wire.to_string()));
        return Ok(decimal.or_else(|| cell.temporal_wire().map(|(wire, declared)| CellText::Temporal(wire, declared))));
    }
    Ok(match value.kind() {
        ValueKind::None => Some(CellText::Null),
        ValueKind::Number => Some(CellText::Number(f64::try_from(value.clone()).map_err(engine)?)),
        ValueKind::String => value.as_str().map(|s| CellText::Text(s.to_string())),
        _ => None,
    })
}

/// Python's `repr` of a scalar argument; any other value is named by its kind.
fn python_repr(value: &Value) -> Result<String, Diagnostic> {
    match value.kind() {
        ValueKind::String => Ok(diagnostic::py_str_repr(value.as_str().unwrap_or_default())),
        ValueKind::Bool => Ok(if value.is_true() { "True" } else { "False" }.to_string()),
        ValueKind::Number if value.is_integer() => Ok(value.to_string()),
        ValueKind::Number => Ok(float_repr(f64::try_from(value.clone()).map_err(engine)?)),
        kind => Ok(kind.to_string()),
    }
}

/// `type(value).__name__` for a value `format` takes as no number or date, where
/// the value maps to one Python type; any other (a bytes, JSON, list or struct cell,
/// an undefined name) is named by its minijinja kind, a wording production lacks.
fn python_type(value: &Value) -> String {
    if let Some(cell) = py_cell::cell(value) {
        return cell.py_type().rsplit('.').next().unwrap_or_default().to_string();
    }
    if let Some(list) = value.downcast_object_ref::<VariableList>() {
        return match list.kind {
            ListKind::Multiselect => "MultiselectValue",
            ListKind::Daterange => "DaterangeValue",
        }
        .to_string();
    }
    match value.kind() {
        ValueKind::Bool => "bool".to_string(),
        ValueKind::Seq => "list".to_string(),
        ValueKind::Map => "dict".to_string(),
        kind => kind.to_string(),
    }
}

/// `_is_format_spec`: an alias the board defines, a predefined name, a time spec with
/// only the directives the painter knows, or a d3 spec.
fn is_format_spec(spec: &str, formats: Formats<'_>) -> bool {
    if formats.defines(spec) {
        return true;
    }
    let Ok(resolved) = resolve_format(&AuthoredFormat::named(spec), formats) else {
        return false;
    };
    if resolved.is_empty() {
        return false;
    }
    if is_predefined_name(&resolved) {
        return true;
    }
    if is_time_format(&resolved) {
        return table_dates::validate_spec(&resolved).is_ok();
    }
    d3rs::format::parse_parts(&resolved).is_ok()
}

/// `is_temporal_value` over text: an ISO date or timestamp on a real calendar day.
pub(crate) fn is_temporal_text(text: &str) -> bool {
    text.len() >= 10 && matches!(table_dates::parse_temporal(text.trim(), &ColumnType::String), Ok(Some(_)))
}

/// Number text as production's `_is_number_text` reads it (recorded probes),
/// `None` where it is no number: ASCII whitespace (`\t\n\v\f\r` and space)
/// stripped, PEP 515 underscores between digits; `\x1c`-`\x1f` are no whitespace.
/// Production also reads Unicode digits and spaces, which `str::parse` does not,
/// so text holding one is refused by name; any other non-ASCII character makes
/// text no number in both.
pub(crate) fn python_float(text: &str) -> Result<Option<f64>, Diagnostic> {
    if text.chars().any(|c| !c.is_ascii() && (c.is_numeric() || c.is_whitespace())) {
        return Err(Diagnostic::refused(refuse!("number text with a non-ASCII digit or space is not supported")));
    }
    let trimmed = text.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\x0b');
    let bytes = trimmed.as_bytes();
    let digit = |i: Option<usize>| i.and_then(|i| bytes.get(i)).is_some_and(u8::is_ascii_digit);
    let mut plain = String::with_capacity(trimmed.len());
    for (i, c) in trimmed.char_indices() {
        if c != '_' {
            plain.push(c);
        } else if !(digit(i.checked_sub(1)) && digit(Some(i + 1))) {
            return Ok(None);
        }
    }
    Ok(plain.parse().ok())
}

const NULL_DISPLAY: &str = "\u{2014}";

/// `format_table_cell_value` for the values text can hand it.
fn cell_text(cell: &CellText, format: &AuthoredFormat, formats: Formats<'_>) -> Result<String, Diagnostic> {
    let temporal = match cell {
        CellText::Null => return Ok(NULL_DISPLAY.to_string()),
        CellText::Text(text) if text.trim().is_empty() => return Ok(NULL_DISPLAY.to_string()),
        CellText::Temporal(wire, declared) => Some((wire.as_str(), declared.clone())),
        CellText::Text(text) if is_temporal_text(text) => Some((text.as_str(), ColumnType::String)),
        _ => None,
    };
    if let Some((wire, declared)) = temporal {
        return temporal_text(wire, &declared, Tiers { own: Some(format), ..Tiers::default() }, formats);
    }
    let resolved = resolve_format(format, formats)?;
    let number = match cell {
        CellText::Number(value) => *value,
        CellText::Decimal(wire) => python_float(wire)?.ok_or_else(|| diag::err_internal(format!("decimal cell {wire:?}")))?,
        CellText::Text(text) => match python_float(text)? {
            Some(value) if !(column_types::is_date_like(text) && is_time_format(&resolved)) => value,
            _ => return Ok(text.clone()),
        },
        CellText::Null | CellText::Temporal(..) => return Err(diag::err_internal("a temporal or null cell reached the number path")),
    };
    if TEXT_NAMES.contains(&resolved.as_str()) {
        return Err(crate::table_text_format::numbers_under_text_name(resolved.as_str()));
    }
    if is_time_format(&resolved) {
        return Err(diag::err_table_format_kind_mismatch(
            resolved,
            table_dates::NUMERIC_REMEDY,
        ));
    }
    format_value(number, format, formats, &active_number_locale())
}

/// A temporal cell as `format_table_cell_value` prints it: through the time format `tiers` name, `date_short` by default.
pub(crate) fn temporal_text(wire: &str, declared: &ColumnType, tiers: Tiers<'_>, formats: Formats<'_>) -> Result<String, Diagnostic> {
    let dated = column_format(FormatKind::Time, tiers, formats, None, None, &[])?;
    if !is_time_format(&dated.spec) {
        return Err(diag::err_table_format_kind_mismatch(dated.spec, table_dates::STRFTIME_REMEDY));
    }
    let parsed = table_dates::parse_temporal(wire.trim(), declared);
    match table_dates::paint_cell(parsed, &dated.spec, &dated.prefix, &dated.suffix) {
        Ok(Some(text)) => Ok(text),
        Ok(None) => Err(diag::err_internal(format!("temporal cell {wire:?} holds no date"))),
        Err(table_dates::TemporalError::Invalid(reason)) => {
            Err(diag::err_table_temporal_format_invalid(wire, dated.spec.as_str(), reason))
        }
        Err(table_dates::TemporalError::Unported(why)) => {
            Err(Diagnostic::refused(refuse!("a timestamp or strftime directive the painter does not reach is not supported: {why}")))
        }
    }
}
