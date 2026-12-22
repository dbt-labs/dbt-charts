//! The authoring warnings that read the board file as written (Python's `authoring_warnings`):
//! a Title Case label, a heading ending in a period, and a flat `cols:` row of too many unsized
//! cells; and the ones that read the merged root: a name board text reads that no variable declares
//! (Python's `board_warnings`), and a chart whose link sets a variable its own query reads.
//!
//! The first three walk the file's own node, so a `meta.yml` or `extends:` layer is never judged
//! and a finding lands on the author's key. A `queries:` or `query:` subtree is data: a values
//! row's `label` column is a value, not a label.

use crate::board_warnings::{authored, placed, text_of};
use crate::deps::{query_variables, text_variables};
use crate::sql::QueryFacts;
use model_core::Tri;
use board_model::chart::ChartLink;
use board_model::ids::QueryId;
use board_model::primitives::{link_setter, LinkSpec};
use crate::merge_warnings::{MARGIN_BOTTOM, MARGIN_TOP};
use board_model::board::layout::{LayoutPatch, LayoutItemPatch};
use board_model::board::BoardBodyPatch;
use board_model::chart::ChartPatch;
use board_model::ids::ItemId;
use diagnostic::{diag, Diagnostic, ModelPath};
use pyrepr::py_str_repr;
use std::collections::{BTreeMap, BTreeSet};
use template::Kind as TemplateKind;
use yaml::{Kind, Node, Value};

type Patch = <board_model::board::Board as model_core::Leaf>::Patch;

/// Beyond this many unsized *growable* cells a flat `cols:` row loses layout predictability: each
/// cell inherits the row's full vertical budget. KPI cards are height-stable, so a row of them is
/// a deliberate scorecard and is not counted.
const MAX_UNSIZED_FLAT_COLS: usize = 4;

/// Keys whose string value is label-tier text (sentence case, printed as typed).
const LABEL_KEYS: [&str; 3] = ["label", "x_label", "y_label"];

const DATA_KEYS: [&str; 2] = ["queries", "query"];

/// Lists whose mapping items are layout sections.
const LAYOUT_LISTS: [&str; 3] = ["rows", "cols", "items"];

fn string(node: &Node) -> Option<&str> {
    match &node.kind {
        Kind::Scalar(Value::Str(s)) => Some(s),
        _ => None,
    }
}

/// A plain Title Case word: one capital then lowercase only (`Region`, not `iOS`, `ARR` or `Q3`).
fn title_word(word: &str) -> bool {
    let mut chars = word.chars();
    matches!(chars.next(), Some('A'..='Z')) && {
        let rest = chars.as_str();
        !rest.is_empty() && rest.chars().all(|c| c.is_ascii_lowercase())
    }
}

/// Title-case-shaped: a headline, not prose with proper nouns. The second word is a plain
/// capitalized word, every later word that is not a small word is one too, and at least two words
/// after the first are. `Avg Order Value` fires; `Sales in North America` does not.
fn title_case(text: &str, small: &BTreeSet<&str>) -> bool {
    let words: Vec<&str> = text
        .split_whitespace()
        .skip(1)
        .map(|w| w.trim_matches(|c| "()[]{}\"'.,:;!?".contains(c)))
        .collect();
    words.first().is_some_and(|w| title_word(w))
        && words
            .iter()
            .filter(|w| !small.contains(w.to_lowercase().as_str()))
            .all(|w| title_word(w))
        && words.iter().filter(|w| title_word(w)).count() >= 2
}

/// Whether a `title` key at mapping `path` is a heading: the board's own, a chart's, or a layout
/// item's. Any other `title` is a label (axis, legend) or a style block.
fn heading_title(path: &[String]) -> bool {
    match path {
        [] => true,
        [.., list, index] => {
            *list == "charts"
                || (!index.is_empty()
                    && index.chars().all(|c| c.is_ascii_digit())
                    && LAYOUT_LISTS.contains(&list.as_str()))
        }
        [_] => false,
    }
}

struct Walk<'a> {
    small: BTreeSet<&'a str>,
    chart_types: BTreeMap<String, String>,
    out: Vec<Diagnostic>,
}

impl Walk<'_> {
    fn casing(&mut self, node: &Node, path: &mut Vec<String>) {
        match &node.kind {
            Kind::Seq(items) => {
                for (index, item) in items.iter().enumerate() {
                    path.push(index.to_string());
                    self.casing(item, path);
                    path.pop();
                }
            }
            Kind::Map(entries) => {
                for (key, entry) in entries.iter().filter(|(k, _)| !DATA_KEYS.contains(&k.as_str())) {
                    let value = &entry.value;
                    if key == "field_labels" {
                        if let Kind::Map(labels) = &value.kind {
                            for (name, label) in labels {
                                path.extend([key.clone(), name.clone()]);
                                self.label(string(&label.value), path);
                                path.truncate(path.len() - 2);
                            }
                        }
                        continue;
                    }
                    if key == "title" && heading_title(path) {
                        if let Some(text) = string(value).filter(|t| t.ends_with('.') && !t.ends_with("..")) {
                            path.push(key.clone());
                            self.out
                                .push(diag::warn_heading_trailing_period(text).at_path(ModelPath(path.clone())));
                            path.pop();
                        }
                    }
                    path.push(key.clone());
                    if LABEL_KEYS.contains(&key.as_str()) {
                        self.label(string(value), path);
                    }
                    self.casing(value, path);
                    path.pop();
                }
            }
            Kind::Scalar(_) => {}
        }
    }

    fn label(&mut self, text: Option<&str>, path: &[String]) {
        if let Some(text) = text.filter(|t| title_case(t, &self.small)) {
            let found = diag::warn_label_title_case(text).at_path(ModelPath(path.to_vec()));
            // A chart named under the root's `charts:` is public by that name; an inline cell's id is
            // hoisted later, so its label stays on the board.
            self.out.push(match path {
                [charts, name, ..] if charts == "charts" => found.with_sink_param("chart_id", name.as_str().into()),
                _ => found,
            });
        }
    }

    /// Every named chart in the document with its `type:`, which classifies a bare-name `cols:`
    /// cell. Names resolve board-globally, so one flat map is the resolution model.
    fn collect_chart_types(&mut self, node: &Node) {
        match &node.kind {
            Kind::Map(entries) => {
                if let Some(Kind::Map(charts)) = entries.get("charts").map(|e| &e.value.kind) {
                    for (name, chart) in charts {
                        if let Some(kind) = member(&chart.value, "type").and_then(string) {
                            self.chart_types.insert(name.clone(), kind.to_string());
                        }
                    }
                }
                for entry in entries.values() {
                    self.collect_chart_types(&entry.value);
                }
            }
            Kind::Seq(items) => items.iter().for_each(|item| self.collect_chart_types(item)),
            Kind::Scalar(_) => {}
        }
    }

    fn kpi(&self, cell: &Node) -> bool {
        match &cell.kind {
            Kind::Scalar(Value::Str(name)) => self.chart_types.get(name).is_some_and(|t| t == "kpi"),
            Kind::Map(_) => {
                member(cell, "type").and_then(string) == Some("kpi")
                    || only_value(cell).is_some_and(|inner| member(inner, "type").and_then(string) == Some("kpi"))
            }
            _ => false,
        }
    }

    /// A cell claims an explicit share of the row only through a nested board's `width:`: an
    /// inline chart's own `width:` is a render hint that does not size its column.
    fn sized(cell: &Node) -> bool {
        matches!(cell.kind, Kind::Map(_))
            && member(cell, "type").is_none()
            && only_value(cell).is_none()
            && member(cell, "width").is_some_and(|w| !matches!(w.kind, Kind::Scalar(Value::Null)))
    }

    fn board_like(&mut self, node: &Node, path: &mut Vec<String>) {
        let Kind::Map(entries) = &node.kind else {
            return;
        };
        for key in ["rows", "cols"] {
            let Some(Kind::Seq(items)) = entries.get(key).map(|e| &e.value.kind) else {
                continue;
            };
            path.push(key.to_string());
            if key == "cols" {
                let growable = items.iter().filter(|c| !Self::sized(c) && !self.kpi(c)).count();
                if growable > MAX_UNSIZED_FLAT_COLS {
                    self.out.push(
                        diag::warn_flat_cols_unsized_overflow(growable, MAX_UNSIZED_FLAT_COLS)
                            .at_path(ModelPath(path.clone())),
                    );
                }
            }
            self.items(items, path);
            path.pop();
        }
        if let Some(Kind::Seq(items)) = member(node, "grid")
            .and_then(|grid| member(grid, "items"))
            .map(|n| &n.kind)
        {
            path.extend(["grid".to_string(), "items".to_string()]);
            self.items(items, path);
            path.truncate(path.len() - 2);
        }
        if let Some(Kind::Map(tabs)) = member(node, "tabs").map(|n| &n.kind) {
            path.push("tabs".to_string());
            for (label, tab) in tabs {
                path.push(label.clone());
                self.item(&tab.value, path);
                path.pop();
            }
            path.pop();
        }
    }

    fn items(&mut self, items: &[Node], path: &mut Vec<String>) {
        for (index, item) in items.iter().enumerate() {
            path.push(index.to_string());
            self.item(item, path);
            path.pop();
        }
    }

    fn item(&mut self, item: &Node, path: &mut Vec<String>) {
        match &item.kind {
            Kind::Map(_) => self.board_like(item, path),
            Kind::Seq(children) => self.items(children, path),
            Kind::Scalar(_) => {}
        }
    }
}

fn member<'a>(node: &'a Node, key: &str) -> Option<&'a Node> {
    match &node.kind {
        Kind::Map(entries) => entries.get(key).map(|e| &e.value),
        _ => None,
    }
}

/// The one value of a single-key mapping that is itself a mapping: the named-chart shorthand.
fn only_value(node: &Node) -> Option<&Node> {
    match &node.kind {
        Kind::Map(entries) if entries.len() == 1 => entries
            .values()
            .next()
            .map(|e| &e.value)
            .filter(|v| matches!(v.kind, Kind::Map(_))),
        _ => None,
    }
}

/// An authored `style.text.heading` margin, whose meaning moved in place, on the board or any board below it.
fn heading_margins(node: &Node, path: &mut Vec<String>, out: &mut Vec<Diagnostic>) {
    match &node.kind {
        Kind::Seq(items) => {
            for (index, item) in items.iter().enumerate() {
                path.push(index.to_string());
                heading_margins(item, path, out);
                path.pop();
            }
        }
        Kind::Map(entries) => {
            let in_heading = path.ends_with(&["style".into(), "text".into(), "heading".into()]);
            for (key, entry) in entries.iter().filter(|(k, _)| !DATA_KEYS.contains(&k.as_str())) {
                path.push(key.clone());
                let meaning = match (in_heading, key.as_str()) {
                    (true, "margin_top") => Some(MARGIN_TOP),
                    (true, "margin_bottom") => Some(MARGIN_BOTTOM),
                    _ => None,
                };
                out.extend(meaning.map(|m| {
                    diag::warn_heading_margin_redefined("", key.as_str(), m).at_path(ModelPath(path.clone()))
                }));
                heading_margins(&entry.value, path, out);
                path.pop();
            }
        }
        Kind::Scalar(_) => {}
    }
}

/// The Title Case label, trailing-period and flat-`cols:` findings of the board file `root`.
pub(crate) fn of_file(root: &Node) -> Result<Vec<Diagnostic>, String> {
    let small = [
        display_text::language::text("en", "case.small_words")?,
        display_text::language::text("en", "case.extra_small_words")?,
    ]
    .into_iter()
    .flat_map(|list| list.split(','))
    .collect();
    let mut walk = Walk {
        small,
        chart_types: BTreeMap::new(),
        out: Vec::new(),
    };
    walk.collect_chart_types(root);
    walk.board_like(root, &mut Vec::new());
    walk.casing(root, &mut Vec::new());
    heading_margins(root, &mut Vec::new(), &mut walk.out);
    Ok(walk.out)
}

/// A board's `title:` and `text:`.
type Texts<'a> = (Option<&'a str>, Option<&'a str>);

/// The boards below `layout`, each with its position: a nested board placed in this file, tab
/// panes included. An imported board has no coordinates here and is judged when its own file
/// compiles, and nothing under it is reached.
fn boards_below<'a>(
    layout: &'a LayoutPatch,
    at: &ItemId,
    imported: &BTreeSet<ItemId>,
    out: &mut Vec<(ItemId, Texts<'a>)>,
) {
    let mut place = |pos: ItemId, body: &'a BoardBodyPatch| {
        if !imported.contains(&pos) {
            out.push((pos.clone(), (text_of(&body.title), text_of(&body.text))));
            if let Some(inner) = &body.layout {
                boards_below(inner, &pos, imported, out);
            }
        }
    };
    match layout {
        LayoutPatch::Tabs(tabs) => {
            for (i, tab) in tabs.values().enumerate() {
                place(at.key("tabs").index(i), &tab.body);
            }
        }
        _ => {
            for (pos, item) in placed(layout, at) {
                if let LayoutItemPatch::Board(b) = item {
                    place(pos, &b.body);
                }
            }
        }
    }
}

/// The first line outside fenced code with a Jinja tag naming `name`: it narrows the mark to that
/// line. A tag spanning lines keeps the block's.
fn line_reading(text: &str, name: &str) -> Option<String> {
    let masked = template::mask::mask_fenced_code(text);
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let reads = |line: &str| {
        line.match_indices('{').any(|(at, _)| {
            let tag = line.get(at + 1..).unwrap_or_default();
            let Some(inside) = tag.strip_prefix(['{', '%']) else {
                return false;
            };
            let inside = inside.split('}').next().unwrap_or_default();
            inside.match_indices(name).any(|(i, _)| {
                !inside.get(..i).is_some_and(|b| b.ends_with(word))
                    && !inside.get(i + name.len()..).is_some_and(|a| a.starts_with(word))
            })
        })
    };
    masked
        .lines()
        .zip(text.lines())
        .find(|(masked, _)| reads(masked))
        .map(|(_, line)| line.to_string())
}

/// The fields the board file pins under `style.charts.<key>` (`category_colors`, `category_patterns`), on the board or
/// any board below it, in file order.
fn own_pins(node: &Node, key: &str, path: &mut Vec<String>, out: &mut Vec<String>) {
    match &node.kind {
        Kind::Seq(items) => items.iter().for_each(|item| own_pins(item, key, path, out)),
        Kind::Map(entries) => {
            for (name, entry) in entries.iter().filter(|(k, _)| !DATA_KEYS.contains(&k.as_str())) {
                if name == key && path.ends_with(&["style".into(), "charts".into()]) {
                    if let Kind::Map(pins) = &entry.value.kind {
                        out.extend(pins.keys().cloned());
                    }
                }
                path.push(name.clone());
                own_pins(&entry.value, key, path, out);
                path.pop();
            }
        }
        Kind::Scalar(_) => {}
    }
}

/// ERR-CATEGORY-PATTERN-PIN-UNDRAWN for each `category_patterns` pin the board file writes whose field no bar, area,
/// pie, donut or heatmap splits its series by, with `color:` or, lacking one, `pattern:`.
pub(crate) fn undrawn_pattern_pins(as_written: &Node, patch: &Patch) -> Vec<Diagnostic> {
    let patterned: BTreeSet<&str> = patch
        .body
        .charts
        .values()
        .flatten()
        .filter_map(|c| {
            let pattern = match c {
                ChartPatch::Bar(c) => &c.pattern.pattern,
                ChartPatch::Area(c) => &c.pattern.pattern,
                ChartPatch::Pie(c) | ChartPatch::Donut(c) => &c.pattern.pattern,
                ChartPatch::Heatmap(c) => &c.pattern.pattern,
                _ => return None,
            };
            c.categorical_color_field().or(match pattern {
                model_core::Tri::Value(field) => Some(field.as_str()),
                model_core::Tri::Unset | model_core::Tri::Null => None,
            })
        })
        .collect();
    let mut pins = Vec::new();
    own_pins(as_written, "category_patterns", &mut Vec::new(), &mut pins);
    let mut seen = BTreeSet::new();
    pins.into_iter()
        .filter(|field| !patterned.contains(field.as_str()) && seen.insert(field.clone()))
        .map(|field| {
            let at = ModelPath(["style", "charts", "category_patterns", field.as_str()].map(str::to_string).to_vec());
            diag::err_category_pattern_pin_undrawn(field).at_path(at)
        })
        .collect()
}

/// WARN-CATEGORY-COLOR-PIN-ORPHAN for each `category_colors` pin the board file writes whose field no
/// chart of the tree, nor a layer of one, colors by. A pin inherited from a `meta.yml` is a shared default most boards
/// never draw, and a custom chart reads pins by any of its columns, so a board with one judges none.
pub(crate) fn orphan_pins(as_written: &Node, patch: &Patch) -> Vec<Diagnostic> {
    let charts = || patch.body.charts.values().flatten();
    if charts().any(|c| matches!(c, ChartPatch::Custom(_))) {
        return Vec::new();
    }
    let colored: BTreeSet<&str> = charts().flat_map(ChartPatch::color_fields).collect();
    let mut pins = Vec::new();
    own_pins(as_written, "category_colors", &mut Vec::new(), &mut pins);
    let mut seen = BTreeSet::new();
    pins.into_iter()
        .filter(|field| !colored.contains(field.as_str()) && seen.insert(field.clone()))
        .map(|field| {
            let at = ModelPath(["style", "charts", "category_colors", field.as_str()].map(str::to_string).to_vec());
            diag::warn_category_color_pin_orphan(field).at_path(at)
        })
        .collect()
}

/// Each name a board's `title:` or `text:` reads that no variable declares (`declared`) and that
/// is not a built-in. Board text renders an unknown name as nothing so that it can render before a
/// variable has a value; "unknown" therefore means declared nowhere in the tree, never "unset".
pub(crate) fn undeclared_text_names(
    patch: &Patch,
    imported: &BTreeSet<ItemId>,
    declared: &BTreeSet<String>,
    queries: &BTreeSet<&str>,
) -> Result<Vec<Diagnostic>, Diagnostic> {
    let layout = patch.body.layout.as_ref();
    let mut boards = vec![(ItemId::root(), (text_of(&patch.body.title), text_of(&patch.body.text)))];
    if let Some(layout) = layout {
        boards_below(layout, &ItemId::root(), imported, &mut boards);
    }
    let candidates: Vec<String> = declared
        .iter()
        .cloned()
        .chain(queries.iter().map(|name| format!("queries.{name}")))
        .collect();
    let mut out = Vec::new();
    for (pos, (title, text)) in boards {
        let prefix = match pos == ItemId::root() {
            true => ModelPath(Vec::new()),
            false => authored(layout, &pos)?,
        };
        for (field, text) in [("title", title), ("text", text)] {
            let Some(text) = text else { continue };
            for name in text_variables(text, TemplateKind::Markdown)
                .iter()
                .filter(|name| !declared.contains(*name))
            {
                let suggestion = match queries.contains(name.as_str()) {
                    true => Some(format!("queries.{name}")),
                    false => model_core::nearest(name, &candidates),
                };
                let mut found = diag::warn_text_undeclared_name(field, name.as_str())
                    .at_path(ModelPath([prefix.0.clone(), vec![field.to_string()]].concat()));
                if let Some(suggestion) = suggestion {
                    found = found.with_hint(format!("Did you mean {}?", py_str_repr(&suggestion)));
                }
                if let Some(line) = line_reading(text, name) {
                    found = found.with_sink_param("source_needle", line.into());
                }
                out.push(found);
            }
        }
    }
    Ok(out)
}

/// A chart whose link is `?name={{ channel }}` while its own query (or one it embeds, or a layer's)
/// reads `name`: a click re-runs it filtered to the clicked value, which then reads as the whole.
pub fn self_filtering_links(
    patch: &Patch,
    queries: &BTreeMap<QueryId, QueryFacts>,
    public: &dyn Fn(&str) -> Option<String>,
) -> Vec<Diagnostic> {
    patch
        .body
        .charts
        .iter()
        .filter_map(|(key, chart)| {
            let chart = chart.as_ref()?;
            let template = match &chart.base()?.link {
                Tri::Value(ChartLink::On(LinkSpec::Url(url))) => url.as_str(),
                Tri::Value(ChartLink::On(LinkSpec::Block(block))) => block.url.as_deref()?,
                _ => return None,
            };
            let (name, _) = link_setter(template)?;
            let reads = chart.hoisted_queries().iter().any(|id| query_variables(id, queries).contains(name));
            reads.then_some(())?;
            Some(diag::warn_link_filters_own_query(public(key)?, name))
        })
        .collect()
}
