//! The board document: what a person or an agent reads of a compiled board, as versioned JSON.
//!
//! It is authored-level: the board's title, notes and tags, its queries under the names they are
//! stored by (`host_facts`), its charts as authored (family, title, the columns its channels name,
//! a custom chart's template), its variables with the input the fill pass settled, and the layout
//! tree down to the chart each item places. It holds no resolved style beyond the root's `frame`, and no run: `describe`,
//! `get_board` and the playground read it, and the render documents extend it.

use crate::compile::Structure;
use crate::host_facts::{HostQuery, QueryKind};
use board_model::board::layout::{LayoutPatch, LayoutItemPatch};
use board_model::chart::custom_template::INLINE;
use board_model::ids::ItemId;
use diagnostic::{diag, Diagnostic};
use indexmap::IndexMap;
use model_core::Spell;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

/// The wire version; a reader refuses another.
pub const VERSION: u32 = 2;

/// The channels a chart names a column by (Python's describe `_ENCODING_FIELDS`).
const ENCODING: [&str; 7] = ["x", "y", "color", "size", "shape", "theta", "value"];

#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Document {
    pub version: u32,
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::host_facts::nullable_text")
    )]
    pub title: Option<String>,
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::host_facts::nullable_text")
    )]
    pub notes: Option<String>,
    pub tags: Vec<String>,
    /// The Markdown block under the title, as authored.
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::host_facts::nullable_text")
    )]
    pub text: Option<String>,
    /// The built-in theme the board or its `meta.yml` chain names; `null` where none does (the
    /// host's default theme applies).
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::host_facts::nullable_text")
    )]
    pub theme: Option<String>,
    /// The root board's resolved frame, where a host lines its own chrome up with the board.
    pub frame: DocumentFrame,
    /// The source a query naming none runs on: the board's own `source:`, else the project's
    /// implicit one.
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::host_facts::nullable_text")
    )]
    pub default_source: Option<String>,
    pub queries: Vec<DocumentQuery>,
    /// By public id, in declaration order.
    pub charts: Vec<DocumentChart>,
    pub variables: Vec<DocumentVariable>,
    /// The board's `style.variables.presets`: the daterange presets a variable that names none offers.
    pub variable_presets: Vec<String>,
    pub layout: DocumentLayout,
}

/// The root board's `style.frame`, in pixels.
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DocumentFrame {
    pub margin: f64,
    pub card_padding: f64,
}

#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DocumentQuery {
    /// The key the plan holds it under.
    pub key: String,
    /// The name `dct exposures` and `dct impact` store it under.
    pub name: String,
    #[serde(rename = "type")]
    pub kind: QueryKind,
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::host_facts::nullable_text")
    )]
    pub source: Option<String>,
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::host_facts::nullable_text")
    )]
    pub sql: Option<String>,
    /// What search reads: what the query answers. Never run.
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::host_facts::nullable_text")
    )]
    pub notes: Option<String>,
    /// Where the query is declared.
    pub origin: QueryOrigin,
}

#[derive(Serialize, Clone, Copy)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum QueryOrigin {
    /// The board's own `queries:`, or a variable's options.
    Board,
    /// Written in a chart (or layer) in place.
    Chart,
    /// Another file's query, named by `<file>#<name>`.
    File,
    /// Declared under its own `queries:` by a nested board, or by a board file placed whole.
    Nested,
}

#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DocumentChart {
    pub id: String,
    #[serde(rename = "type")]
    pub family: String,
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::host_facts::nullable_text")
    )]
    pub title: Option<String>,
    /// The words under the title, as authored.
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::host_facts::nullable_text")
    )]
    pub subtitle: Option<String>,
    /// The chart's `notes:`, as authored.
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::host_facts::nullable_text")
    )]
    pub notes: Option<String>,
    /// A callout's message, as authored.
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::host_facts::nullable_text")
    )]
    pub message: Option<String>,
    /// The stored name of its own query; `None` for a chart with no query of its own.
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::host_facts::nullable_text")
    )]
    pub query: Option<String>,
    /// The columns its channels name, as authored, by channel.
    pub encoding: IndexMap<String, Value>,
    /// The variables the chart's query and text read, by name.
    pub variable_dependencies: Vec<String>,
    /// `type: custom` only.
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "nullable_of::<DocumentTemplate>")
    )]
    pub template: Option<DocumentTemplate>,
}

#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DocumentTemplate {
    /// The template's name; `None` for an inline `svg:`.
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::host_facts::nullable_text")
    )]
    pub name: Option<String>,
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::host_facts::nullable_text")
    )]
    pub description: Option<String>,
}

#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DocumentVariable {
    pub name: String,
    pub input: String,
    /// The authored `label:`; `None` where the variable bar names it from its name.
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::host_facts::nullable_text")
    )]
    pub label: Option<String>,
    /// A daterange's own preset menu, in order; `None` where it takes the board's.
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "nullable_of::<Vec<String>>")
    )]
    pub presets: Option<Vec<String>>,
    #[cfg_attr(feature = "schema", schemars(required, schema_with = "any_value"))]
    pub default: Option<Value>,
    /// The static option values; empty when it declares none.
    pub options: Vec<Value>,
}

#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DocumentLayout {
    /// `rows`, `cols`, `grid` or `tabs`.
    pub primitive: String,
    pub items: Vec<DocumentItem>,
    /// The hidden select a `tabs` layout generates; `None` for any other.
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "nullable_of::<DocumentTabs>")
    )]
    pub tabs: Option<DocumentTabs>,
}

#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DocumentTabs {
    /// The variable holding the shown tab's slug.
    pub variable: String,
    /// One slug per pane, in order.
    pub slugs: Vec<String>,
}

impl DocumentLayout {
    /// A board that places nothing.
    fn empty() -> Self {
        Self {
            primitive: "rows".to_string(),
            items: Vec::new(),
            tabs: None,
        }
    }
}

#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum DocumentItem {
    /// The chart a position places, by public id.
    Chart { id: String },
    /// A nested board or a tab pane, with the layout of its own (empty for a board with none).
    Board {
        id: String,
        /// Where the board stands in the file that authored it, dotted (`rows.1`, `rows.2.tabs.One`);
        /// `None` for an imported board or one below it, whose keys live in another file.
        #[cfg_attr(
            feature = "schema",
            schemars(required, schema_with = "crate::host_facts::nullable_text")
        )]
        path: Option<String>,
        /// The header it draws, as authored.
        #[cfg_attr(
            feature = "schema",
            schemars(required, schema_with = "crate::host_facts::nullable_text")
        )]
        title: Option<String>,
        #[cfg_attr(
            feature = "schema",
            schemars(required, schema_with = "crate::host_facts::nullable_text")
        )]
        text: Option<String>,
        layout: DocumentLayout,
    },
}

fn text(spelled: &Value, key: &str) -> Option<String> {
    spelled
        .get(key)
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(String::from)
}

impl Structure {
    /// The board document.
    pub fn document(&self, frame: DocumentFrame, variable_presets: Vec<String>) -> Result<Document, Diagnostic> {
        let (facts, chart_queries) = self.facts_and_chart_queries()?;
        let public: BTreeMap<&str, &str> = self
            .index
            .public_ids
            .iter()
            .map(|(id, public)| (id.as_ref(), public.as_str()))
            .collect();
        let body = &self.patch.body;
        let charts = body
            .charts
            .iter()
            .filter_map(|(name, chart)| Some((name, chart.as_ref()?)))
            .map(|(name, chart)| -> Result<DocumentChart, Diagnostic> {
                let id = public.get(name.as_str()).copied().unwrap_or(name.as_str());
                let spelled = chart.spell();
                let family = chart.family().to_string();
                let template = self
                    .templates
                    .iter()
                    .find(|(key, _)| key.as_ref() == name.as_str())
                    .map(|(_, t)| DocumentTemplate {
                        name: (t.name != INLINE).then(|| t.name.clone()),
                        description: Some(t.header.description.clone()).filter(|d| !d.is_empty()),
                    });
                let deps = self.deps.charts.get(name.as_str()).ok_or_else(|| diag::err_internal(format!("the chart {name} has no dependency entry")))?;
                Ok(DocumentChart {
                    id: id.to_string(),
                    title: text(&spelled, "title").or_else(|| text(&spelled, "label")),
                    subtitle: text(&spelled, "subtitle"),
                    notes: text(&spelled, "notes"),
                    message: text(&spelled, "message"),
                    query: chart_queries.get(id).cloned(),
                    encoding: ENCODING
                        .iter()
                        .filter_map(|c| Some((c.to_string(), spelled.get(*c)?.clone())))
                        .filter(|(_, v)| !matches!(v, Value::Null) && v != &Value::from(""))
                        .collect(),
                    variable_dependencies: deps.iter().cloned().collect(),
                    template,
                    family,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let generated = self.generated_variables();
        let mut variables = Vec::new();
        for (name, var) in &body.variables.declared {
            // The root layout's generated variables replace a declared one of the same name.
            if generated.iter().any(|g| &g.name == name) {
                continue;
            }
            let var = var.spell();
            let input = var
                .get("input")
                .and_then(Value::as_str)
                .ok_or_else(|| diag::err_internal(format!("the variable {name} has no input")))?;
            variables.push(DocumentVariable {
                name: name.clone(),
                input: input.to_string(),
                label: text(&var, "label"),
                presets: var
                    .get("presets")
                    .and_then(Value::as_array)
                    .map(|presets| presets.iter().filter_map(Value::as_str).map(String::from).collect()),
                default: var.get("default").cloned().filter(|d| !d.is_null()),
                options: var
                    .get("options")
                    .and_then(|o| o.get("static"))
                    .and_then(Value::as_array)
                    .map(|entries| entries.iter().map(crate::host_facts::option_value).collect())
                    .unwrap_or_default(),
            });
        }
        variables.extend(generated);
        let layout = match &body.layout {
            Some(layout) => self.layout_document(layout, &ItemId::root(), &public)?,
            None => DocumentLayout::empty(),
        };
        Ok(Document {
            version: VERSION,
            title: self.index.facts.title.clone(),
            notes: self.index.facts.notes.clone(),
            tags: self.index.facts.tags.clone(),
            text: text(&body.spell(), "text"),
            theme: self.themes.last().cloned(),
            frame,
            default_source: self.index.default_source.clone(),
            queries: facts
                .queries
                .into_iter()
                .map(|(key, q): (String, HostQuery)| DocumentQuery {
                    origin: if self.index.query_boards.contains_key(&key) {
                        QueryOrigin::Nested
                    } else {
                        match (
                            key.starts_with('@') && !key.starts_with("@variables."),
                            key.contains('#'),
                        ) {
                            (true, _) => QueryOrigin::Chart,
                            (_, true) => QueryOrigin::File,
                            _ => QueryOrigin::Board,
                        }
                    },
                    notes: body
                        .queries
                        .get(&key)
                        .and_then(Option::as_ref)
                        .and_then(|query| query.spell().get("notes")?.as_str().map(String::from)),
                    key,
                    name: q.name,
                    kind: q.kind,
                    source: q.source,
                    sql: q.sql.map(|s| s.sql),
                })
                .collect(),
            charts,
            variables,
            variable_presets,
            layout,
        })
    }

    /// The hidden variables the root's own layout generates, which replace a declared one of the
    /// same name: a select over the tab slugs when it is `tabs`, and a checkbox for each direct
    /// item that carries `details:`.
    fn generated_variables(&self) -> Vec<DocumentVariable> {
        let root = ItemId::root();
        let mut out = Vec::new();
        if let Some(tabs) = self.layout.tabs.get(&root) {
            out.push(DocumentVariable {
                name: tabs.variable.clone(),
                input: "select".to_string(),
                label: None,
                presets: None,
                default: tabs.slugs.first().map(|s| Value::from(s.as_str())),
                options: tabs.slugs.iter().map(|s| Value::from(s.as_str())).collect(),
            });
        }
        let direct = |pos: &ItemId| {
            let at = pos.as_str();
            let item = |open: &str| {
                at.strip_prefix(open)
                    .and_then(|r| r.strip_suffix(']'))
                    .is_some_and(|n| n.parse::<usize>().is_ok())
            };
            item("@rows[") || item("@cols[") || item("@tabs[") || {
                at.strip_prefix("@grid.items[")
                    .and_then(|r| r.strip_suffix("].item"))
                    .is_some_and(|n| n.parse::<usize>().is_ok())
            }
        };
        let mut details: Vec<(&ItemId, &crate::index::DetailsFacts)> = self
            .layout
            .details
            .iter()
            .filter(|(pos, _)| direct(pos))
            .collect();
        details.sort_by_key(|(pos, _)| {
            pos.as_str()
                .split(['[', ']'])
                .filter_map(|n| n.parse::<usize>().ok())
                .collect::<Vec<_>>()
        });
        out.extend(details.into_iter().map(|(_, d)| DocumentVariable {
            name: d.variable.clone(),
            input: "checkbox".to_string(),
            label: None,
            presets: None,
            default: Some(Value::from(d.expanded)),
            options: Vec::new(),
        }));
        out
    }

    fn layout_document(
        &self,
        layout: &LayoutPatch,
        pos: &ItemId,
        public: &BTreeMap<&str, &str>,
    ) -> Result<DocumentLayout, Diagnostic> {
        let (primitive, base): (&str, ItemId) = match layout {
            LayoutPatch::Rows(_) => ("rows", pos.key("rows")),
            LayoutPatch::Cols(_) => ("cols", pos.key("cols")),
            LayoutPatch::Grid(_) => ("grid", pos.key("grid").key("items")),
            LayoutPatch::Tabs(_) => ("tabs", pos.key("tabs")),
        };
        let items = match layout {
            LayoutPatch::Rows(items) | LayoutPatch::Cols(items) => items
                .iter()
                .enumerate()
                .map(|(i, item)| self.item_document(item, &base.index(i), public))
                .collect::<Result<_, _>>()?,
            LayoutPatch::Grid(g) => g
                .items
                .iter()
                .flatten()
                .enumerate()
                .filter_map(|(i, cell)| {
                    let item = cell.item.as_ref()?;
                    Some(self.item_document(item, &base.index(i).key("item"), public))
                })
                .collect::<Result<_, _>>()?,
            LayoutPatch::Tabs(tabs) => tabs
                .values()
                .enumerate()
                .map(|(i, tab)| self.board_document(&tab.body.spell(), &tab.body.layout, &base.index(i), public))
                .collect::<Result<_, _>>()?,
        };
        Ok(DocumentLayout {
            primitive: primitive.to_string(),
            items,
            tabs: self.layout.tabs.get(pos).map(|tabs| DocumentTabs {
                variable: tabs.variable.clone(),
                slugs: tabs.slugs.clone(),
            }),
        })
    }

    fn board_document(
        &self,
        spelled: &Value,
        layout: &Option<LayoutPatch>,
        pos: &ItemId,
        public: &BTreeMap<&str, &str>,
    ) -> Result<DocumentItem, Diagnostic> {
        let id = self
            .layout
            .board_ids
            .get(pos)
            .ok_or_else(|| diag::err_internal(format!("the board at {pos} has no board id")))?;
        let imported = self.layout.imported_boards.iter().any(|board| {
            pos.as_str()
                .strip_prefix(board.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        });
        let path = if imported {
            None
        } else {
            let at = crate::board_warnings::authored(self.patch.body.layout.as_ref(), pos)?;
            Some(diagnostic::dotted(&at.0))
        };
        Ok(DocumentItem::Board {
            id: id.clone(),
            path,
            title: text(spelled, "title"),
            text: text(spelled, "text"),
            layout: match layout {
                Some(layout) => self.layout_document(layout, pos, public)?,
                None => DocumentLayout::empty(),
            },
        })
    }

    fn item_document(
        &self,
        item: &LayoutItemPatch,
        pos: &ItemId,
        public: &BTreeMap<&str, &str>,
    ) -> Result<DocumentItem, Diagnostic> {
        match item {
            LayoutItemPatch::Chart(name) => {
                let chart = self.layout.charts.get(pos).ok_or_else(|| {
                    diag::err_internal(format!(
                        "the item {name} at {pos} places no chart of this board"
                    ))
                })?;
                Ok(DocumentItem::Chart {
                    id: public
                        .get(chart.as_str())
                        .copied()
                        .unwrap_or(chart)
                        .to_string(),
                })
            }
            LayoutItemPatch::Board(nested) => {
                self.board_document(&nested.body.spell(), &nested.body.layout, pos, public)
            }
            LayoutItemPatch::InlineChart(_) => Err(diag::err_internal(format!(
                "the chart written in place at {pos} was not hoisted"
            ))),
        }
    }
}

/// `T` or `null`, a field the wire always carries.
#[cfg(feature = "schema")]
pub(crate) fn nullable_of<T: schemars::JsonSchema>(g: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"anyOf": [g.subschema_for::<T>(), {"type": "null"}]})
}

/// Any value, `null` included: a field the wire always carries.
#[cfg(feature = "schema")]
pub(crate) fn any_value(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!(true)
}
