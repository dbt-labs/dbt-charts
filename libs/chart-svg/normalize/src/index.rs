//! `BoardIndex`, first slice: the layout facts `bind` needs, read from the authored board before
//! ids are filled (whether an `id:` was written decides a variable's name).
//!
//! Names are Python's, exactly. A board's Python id is the root's
//! `id` / slugified title / `untitled_board`, then `{parent}_{row|col|grid}{n}` for an item and
//! `{parent}_tab{n}` for a tab pane, whatever `id:` a nested board writes. The facts are keyed by
//! tree position, the YAML path of the board (`@`, `@rows[1]`, `@rows[1].tabs[0]`).
//!
//! [`LayoutFacts`] reads the authored board for each tabs layout's variable, slugs and default
//! tab, each details board's variable and default, each board's structural title level, and the
//! visible variables each board declares with their defaults, by [`ItemId`] (tree position),
//! matching Python's. The `fixtures` feature builds the shared `host_inputs` for tests.

use crate::files::ProjectFiles;
use crate::hoist::BoardScope;
use crate::names::under;
use crate::rhythm;
use crate::slug::slugify;
use crate::variables::{default_of, Var, VariableFacts};
use board_model::board::layout::{LayoutPatch, LayoutItemPatch, NestedBoardPatch};
use indexmap::IndexMap;
use board_model::board::{Board, BoardBodyPatch};
use board_model::board::value::VisiblePatch;
use board_model::facet::DisplayText;
use board_model::ids::{BoardId, ChartId, ItemId, QueryId};
use diagnostic::{diag, Diagnostic};
use migrate::{read_board, Date};
use model_core::{parse, Leaf, Tri};
use project::ProjectPath;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use template::environment::RESERVED_VARIABLE_NAMES;

/// What the board's charts carry that no single chart can know: a fact of the tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChartFacts {
    /// The place of a single-series chart in the rhythm of the theme's single-series palette
    /// (render reads `palette[slot % len]`): charts that paint one ink, numbered in document
    /// order across the root's whole tree. `None` for a chart that does not paint one ink; it
    /// takes no slot and does not move the others. A chart authored with its own ink still
    /// holds its slot.
    pub rhythm_slot: Option<u32>,
}

/// What users see of the board's charts, derived from the board and kept out of the spine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardIndex {
    /// The id a chart goes by wherever a user reads it (SVG `data-chart-id`, `dct describe`,
    /// a diagnostic's `chart_id`, search; those readers take it from here as they move onto the
    /// spine), by the chart's [`ChartId`] (a name, or a position for an
    /// inline chart): a named chart keeps its name, an inline chart's is slugged from its title
    /// (a KPI's label), made unique within its board, else its item id ([`crate::public_id`]).
    pub public_ids: BTreeMap<ChartId, String>,
    /// The charts declared below the root board or in an imported file, by their key: Python
    /// resolves what they read against the board or file that declares them.
    pub declared_below: BTreeSet<String>,
    /// Each board's cache and incremental settings as its queries inherit them, by position
    /// (`@` is the root).
    pub boards: BTreeMap<ItemId, BoardScope>,
    /// The board each query of the root's map belongs to, by key: every hoisted query, the root's
    /// included (cache and incremental resolve through it).
    pub query_owners: BTreeMap<String, ItemId>,
    /// The queries written in another file, by key: no board's `incremental:` reaches them, while
    /// their owner's `cache:` does.
    pub imported_queries: BTreeSet<String>,
    /// The nested board's position (`@rows[1]`) that declared each query under its own `queries:`:
    /// a query of the root has no entry.
    pub query_boards: BTreeMap<String, String>,
    /// The nested board that declares each chart of one, by key; a chart of the root (or an
    /// imported one) has no entry.
    pub chart_boards: BTreeMap<String, ItemId>,
    /// The nested board that declares each variable of one, by name; a variable of the root has
    /// no entry.
    pub variable_boards: BTreeMap<String, ItemId>,
    /// The query each `queries.<name>` the display text of an imported chart reads stands for, by
    /// the chart's key: the chart's own file declares it. A chart of this board reads its own.
    pub text_queries: BTreeMap<String, BTreeMap<String, QueryId>>,
    /// How a chart wrote each query of another file (`file#name`, as authored), by key: the name
    /// `dct exposures` and `dct impact` store it under.
    pub query_refs: BTreeMap<String, String>,
    /// The source a root-board SQL query naming none runs on: the board's own `source:` (through
    /// `meta.yml` and `extends:`), else the project's implicit one.
    pub default_source: Option<String>,
    /// What search and listings read of the root board.
    pub facts: crate::search::BoardFacts,
    /// The variables whose `input` was left to detection and detected as a select
    /// (`input_auto_detected`), by name, in the whole tree: only these may have the control their
    /// options settle on drawn in place of the select compile gave them. Set by the fill pass, so a [`compile_index`] result has none.
    pub input_auto_detected: BTreeSet<String>,
    /// The directory of the file each placed board file was read from, by the position it is placed
    /// at: the board's own content, and every board written inline below it, resolves relative
    /// paths from there. A board with no entry (and none above it) was written in the root's file.
    pub board_dirs: BTreeMap<ItemId, String>,
    /// The directory of the file each chart a `charts:` ref brought in is declared in, by its key.
    pub chart_dirs: BTreeMap<String, String>,
}

/// A tabs layout: the variable that selects a tab, and each tab's slug: its `id`, else its title's slug.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabsFacts {
    pub variable: String,
    pub slugs: Vec<String>,
    /// Each tab's `visible:` where it is a literal, `None` where a condition decides it at render time.
    pub shown: Vec<Option<bool>>,
}

/// A collapsible nested board: the variable that holds its state and whether it starts open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailsFacts {
    pub variable: String,
    pub expanded: bool,
}

/// Layout facts by board position: `tabs` by the board that owns the tabs layout, `details` by
/// the nested board that carries `details:`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayoutFacts {
    pub tabs: BTreeMap<ItemId, TabsFacts>,
    pub details: BTreeMap<ItemId, DetailsFacts>,
    /// The heading level of every board's title by the board's position (the root, each nested or
    /// imported board, each tab pane): the count of titled ancestors plus its own, as Python's
    /// `parent_level + (1 if title else 0)`. A text-only or empty tab pane sits one level below
    /// its tabs board, and a pane with a layout of its own at its level. It is structural: an
    /// integer `style.title.level` overrides it, and layout applies that from the board's resolved
    /// style (`style.title.level.unwrap_or(structural_title_level)`).
    pub structural_title_level: BTreeMap<ItemId, u32>,
    /// The variables each board declares that its variables bar shows (`visible`, the default), in
    /// declaration order, by the declaring board's position. A board with none has no entry. The
    /// tab and details variables Python generates are hidden and live in `tabs` and `details`.
    pub variables: BTreeMap<ItemId, Vec<VariableFacts>>,
    /// The id Python gives every board by its position: the root's `id` / slugified title /
    /// `untitled_board`, then `{parent}_{row|col|grid}{n}` for an item and `{parent}_tab{n}` for a
    /// tab pane, whatever `id:` a nested board writes. Imported boards are included.
    pub board_ids: BTreeMap<ItemId, String>,
    /// The chart each chart item places, by position: the name it was authored under, or the id
    /// hoisting gave an inline chart (run after hoisting, every chart item is a name).
    pub charts: BTreeMap<ItemId, String>,
    /// The imported boards that are a passage of prose, by the position of the import: a row
    /// Python counts toward a run of text-only rows but cannot point at, as it has no coordinates
    /// in this file.
    pub prose_imports: BTreeSet<ItemId>,
    /// The boards placed from another file, by position: an item at or below one has no
    /// coordinates in this file, so Python stamps no authored path on it.
    pub imported_boards: BTreeSet<ItemId>,
    /// The facts of each chart a layout item places, by position: Python compiles a copy of a chart
    /// per place, so a chart placed twice has two. Read from the merged root
    /// ([`Self::of_patch`]), which holds the chart definitions; empty from [`Self::of`].
    pub chart_facts: BTreeMap<ItemId, ChartFacts>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FactsError {
    /// A tab title with no letter, digit or underscore.
    EmptySlug {
        title: String,
    },
    DuplicateSlug {
        slug: String,
    },
    /// A variable default the index cannot read as a value.
    Variable {
        name: String,
        why: String,
    },
    /// A board the layout walk did not give an id: the facts and the board disagree on its place.
    NoBoardId {
        pos: ItemId,
    },
    /// An import the index cannot follow yet, or cannot read.
    Import {
        path: String,
        why: String,
    },
    /// A layout item id that is not `row<n>`, `col<n>` or `grid<n>`.
    ItemId(String),
    /// A variable name the tree refuses: declared in two boards (`ERR-DUPLICATE-VARIABLE-NAME`) or reserved (`ERR-RESERVED-VARIABLE-NAME`).
    VariableName(Box<Diagnostic>),
    /// The host could not read a file an import names.
    Unreadable(crate::files::ReadError),
}

impl From<crate::files::ReadError> for FactsError {
    fn from(e: crate::files::ReadError) -> Self {
        Self::Unreadable(e)
    }
}

impl FactsError {
    pub(crate) fn diagnostics(&self) -> Vec<Diagnostic> {
        vec![match self {
            Self::VariableName(d) => (**d).clone(),
            Self::EmptySlug { title } => diag::err_tab_title_empty_slug(title.as_str()),
            Self::DuplicateSlug { slug } => diag::err_tab_title_duplicate_slug(slug.as_str()),
            Self::Variable { name, why } => {
                diag::err_variable_default_invalid(name.as_str(), why.as_str())
            }
            Self::Import { path, why } => {
                diag::err_board_import_unresolved(path.as_str(), why.as_str())
            }
            Self::Unreadable(e) => e.diagnostic(),
            Self::NoBoardId { .. } | Self::ItemId(_) => diag::err_internal(self.to_string()),
        }]
    }
}

impl fmt::Display for FactsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptySlug { .. }
            | Self::DuplicateSlug { .. }
            | Self::Variable { .. }
            | Self::Import { .. }
            | Self::Unreadable(_) => {
                self.diagnostics()
                    .iter()
                    .try_for_each(|d| match d.message() {
                        Ok(text) => f.write_str(&text),
                        Err(_) => f.write_str(d.code),
                    })
            }
            Self::NoBoardId { pos } => {
                write!(f, "the board at {pos} has no id in the layout facts")
            }
            Self::ItemId(id) => write!(f, "layout item id '{id}' is not row<n>, col<n> or grid<n>"),
            Self::VariableName(d) => match d.message() {
                Ok(text) => f.write_str(&text),
                Err(_) => f.write_str(d.code),
            },
        }
    }
}

impl std::error::Error for FactsError {}

type Authored = <Board as Leaf>::Patch;

type Patch = <Board as Leaf>::Patch;

impl LayoutFacts {
    /// The facts of `board`, the authored root of `file` with its `extends:` already merged in; `files` serves the boards it imports.
    pub fn of(
        board: &Authored,
        file: &ProjectPath,
        files: &dyn ProjectFiles,
        today: Date,
    ) -> Result<Self, FactsError> {
        let body = &board.body;
        let vars = body.variables.declared.iter().map(|(n, v)| (n, v.visible, v.into()));
        let (facts, _) = Self::root(
            &body.id,
            &body.title,
            vars.collect(),
            &body.variables.listed,
            &body.layout,
            file,
            files,
            today,
            0,
        )?;
        Ok(facts)
    }

    /// The facts of the merged root, the form [`crate::merged_patch`] returns.
    /// `first_row` is the position the root's rows start at: 0 for a board as written, the authored
    /// position of the one item of a board a host narrowed to a fence, which keeps the ids Python derived.
    pub fn of_patch(
        board: &Patch,
        file: &ProjectPath,
        files: &dyn ProjectFiles,
        today: Date,
        first_row: usize,
    ) -> Result<Self, FactsError> {
        let body = &board.body;
        let vars = body.variables.declared.iter().map(|(n, v)| (n, v.visible, v.into()));
        let (mut facts, order) = Self::root(
            &body.id,
            &body.title,
            vars.collect(),
            &body.variables.listed,
            &body.layout,
            file,
            files,
            today,
            first_row,
        )?;
        facts.chart_facts = rhythm::allocate(&order, &|name| {
            body.charts
                .get(name)
                .and_then(Option::as_ref)
                .is_some_and(rhythm::single_ink)
        });
        Ok(facts)
    }

    #[allow(clippy::too_many_arguments)]
    fn root(
        id: &Option<BoardId>,
        title: &Tri<DisplayText>,
        vars: Vec<(&String, Option<bool>, Var<'_>)>,
        listed: &[String],
        layout: &Option<LayoutPatch>,
        file: &ProjectPath,
        files: &dyn ProjectFiles,
        today: Date,
        first_row: usize,
    ) -> Result<(Self, Vec<Placement>), FactsError> {
        let mut w = Walk {
            first_row,
            files,
            today,
            facts: Self::default(),
            importing: vec![file.clone()],
            order: Vec::new(),
            prefix: Some(String::new()),
            declared: BTreeMap::new(),
            authored: BTreeSet::new(),
            listed: Vec::new(),
            refused: None,
        };
        let id = match (id, title) {
            (Some(id), _) => id.as_str().to_string(),
            (None, Tri::Value(t)) => match slugify(t.as_str()) {
                s if s.is_empty() => "untitled_board".to_string(),
                s => s,
            },
            _ => "untitled_board".to_string(),
        };
        let shell = Shell {
            titled: titled(title),
            vars,
            listed,
            layout: layout.as_ref(),
        };
        w.shell(shell, &id, parent_dir(file), &ItemId::root(), 0)?;
        w.check_listed();
        match w.refused {
            Some(d) => Err(FactsError::VariableName(Box::new(d))),
            None => Ok((w.facts, w.order)),
        }
    }
}

/// What the walk reads of a board, whichever form the board was read in.
struct Shell<'a> {
    titled: bool,
    vars: Vec<(&'a String, Option<bool>, Var<'a>)>,
    /// The names its `variables:` list draws.
    listed: &'a [String],
    layout: Option<&'a LayoutPatch>,
}

fn titled(title: &Tri<DisplayText>) -> bool {
    matches!(title, Tri::Value(t) if !t.as_str().is_empty())
}

impl<'a> Shell<'a> {
    fn of(body: &'a BoardBodyPatch) -> Self {
        Shell {
            titled: titled(&body.title),
            vars: body
                .variables.declared
                .iter()
                .map(|(n, v)| (n, v.visible, v.into()))
                .collect(),
            listed: &body.variables.listed,
            layout: body.layout.as_ref(),
        }
    }
}

/// A layout item that names a file rather than a chart of the board.
pub(crate) fn is_board_file(name: &str) -> bool {
    [".yml", ".yaml", ".md"]
        .iter()
        .any(|ext| name.ends_with(ext))
}

/// A chart placement: the id of the board that holds it, its place, the chart's name.
type Placement = (String, ItemId, String);

struct Walk<'a> {
    /// Where the root's rows start numbering their ids (see `LayoutFacts::of_patch`).
    first_row: usize,
    files: &'a dyn ProjectFiles,
    today: Date,
    facts: LayoutFacts,
    importing: Vec<ProjectPath>,
    /// The chart placements as (owning board's id, place, chart name), in the order the walk met
    /// them.
    order: Vec<Placement>,
    /// Where the board being walked sits in its file's authored tree (`rows.0.tabs.1`, empty
    /// at the root), `None` under an imported board, whose keys have no path in this file.
    prefix: Option<String>,
    /// Where each variable name of the tree was first declared (Python's `declared_at`).
    declared: BTreeMap<String, String>,
    /// The names the tree's boards declare under `variables:`, without the hidden ones a layout
    /// generates: the names a `variables:` list may draw.
    authored: BTreeSet<String>,
    /// Each name a `variables:` list draws, with where the list is written.
    listed: Vec<(String, String)>,
    /// The first name declared twice. Python builds its variable registry after every board of the
    /// tree compiled, so it is reported once the walk found nothing else wrong.
    refused: Option<Diagnostic>,
}

/// The authored path of the layout item `item_id` (`row2`, `col0`, `grid1`) of a board at
/// `prefix`.
fn item_path(prefix: &Option<String>, item_id: &str) -> Result<Option<String>, FactsError> {
    let unknown = || FactsError::ItemId(item_id.to_string());
    let (kind, n) = item_id
        .split_at_checked(
            item_id
                .find(|c: char| c.is_ascii_digit())
                .ok_or_else(unknown)?,
        )
        .ok_or_else(unknown)?;
    let key = match kind {
        "grid" => "grid.items",
        "row" => "rows",
        "col" => "cols",
        _ => return Err(unknown()),
    };
    Ok(under(prefix, &format!("{key}.{n}")))
}

/// The hidden checkbox variable a nested board with `details:` holds its state in.
fn details_variable(body: &BoardBodyPatch, item_id: &str) -> Option<String> {
    matches!(body.details, Tri::Value(_)).then(|| match &body.id {
        Some(own) => own.as_str().to_string(),
        None => format!("_details_{item_id}"),
    })
}

fn item_details_variable(item: &LayoutItemPatch, item_id: &str) -> Option<String> {
    match item {
        LayoutItemPatch::Board(nested) => details_variable(&nested.body, item_id),
        _ => None,
    }
}

/// The hidden select variable that holds the open tab of a tabs layout of the board `id`.
fn tab_variable(id: &str) -> String {
    format!("_tab_{id}")
}

/// The hidden variables Python generates for the layout of board `id`: the tab selector, or the
/// state of each direct child with `details:`.
fn layout_variables(layout: Option<&LayoutPatch>, id: &str, first_row: usize) -> Vec<String> {
    match layout {
        Some(LayoutPatch::Rows(items)) => items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| item_details_variable(item, &format!("row{}", i + first_row)))
            .collect(),
        Some(LayoutPatch::Cols(items)) => items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| item_details_variable(item, &format!("col{i}")))
            .collect(),
        Some(LayoutPatch::Grid(g)) => g
            .items
            .iter()
            .flatten()
            .enumerate()
            .filter_map(|(i, cell)| item_details_variable(cell.item.as_ref()?, &format!("grid{i}")))
            .collect(),
        Some(LayoutPatch::Tabs(t)) if t.values().next().is_some() => {
            std::iter::once(tab_variable(id))
                .chain(
                    t.values()
                        .enumerate()
                        .filter_map(|(i, tab)| details_variable(&tab.body, &format!("tab{i}"))),
                )
                .collect()
        }
        _ => Vec::new(),
    }
}

fn parent_dir(path: &ProjectPath) -> &str {
    path.as_str().rsplit_once('/').map_or("", |(d, _)| d)
}

impl Walk<'_> {
    fn body(
        &mut self,
        body: &BoardBodyPatch,
        id: &str,
        dir: &str,
        pos: &ItemId,
        parent_level: u32,
    ) -> Result<(), FactsError> {
        self.shell(Shell::of(body), id, dir, pos, parent_level)
    }

    /// Records the names the `variables:` list of the board at `pos` draws. The root board declares
    /// every variable it draws, so a list there is the refusal.
    fn list(&mut self, names: &[String], pos: &ItemId) {
        if names.is_empty() {
            return;
        }
        if *pos == ItemId::root() {
            self.refused.get_or_insert_with(|| diag::err_root_variables_list(names.join(", ")));
            return;
        }
        let location = match under(&self.prefix, "variables") {
            Some(path) => format!("`{path}`"),
            None => "An imported board".to_string(),
        };
        self.listed.extend(names.iter().map(|name| (location.clone(), name.clone())));
    }

    /// The first listed name no board of the tree declares is the refusal, once the walk found
    /// nothing else wrong.
    fn check_listed(&mut self) {
        if self.refused.is_some() {
            return;
        }
        if let Some((location, name)) = self.listed.iter().find(|(_, name)| !self.authored.contains(name)) {
            let available: Vec<&str> = self.authored.iter().map(String::as_str).collect();
            self.refused = Some(diag::err_unknown_listed_variable(location.as_str(), name.as_str(), available));
        }
    }

    /// Records the variables of the board being walked: the ones it declares, then the hidden ones
    /// its layout generates, which replace a declared one of the same name (Python's
    /// `local_variables.update`). The first reserved name, hidden ones included, or name met
    /// before in the tree is the refusal, in Python's per-name order.
    fn declare(&mut self, authored: &[&String], hidden: &[String]) {
        let mut names: Vec<&str> = authored.iter().map(|n| n.as_str()).collect();
        for name in hidden {
            if !names.contains(&name.as_str()) {
                names.push(name);
            }
        }
        for name in names {
            if self.refused.is_none() && RESERVED_VARIABLE_NAMES.contains(&name) {
                self.refused = Some(diag::err_reserved_variable_name(name));
            }
            let location = match &self.prefix {
                None => "an imported board".to_string(),
                Some(p) if p.is_empty() => format!("variables.{name}"),
                Some(p) => format!("{p}.variables.{name}"),
            };
            match self.declared.get(name) {
                None => {
                    self.declared.insert(name.to_string(), location);
                }
                Some(first) if self.refused.is_none() => {
                    self.refused = Some(diag::err_duplicate_variable_name(
                        name,
                        first.as_str(),
                        location.as_str(),
                    ));
                }
                Some(_) => {}
            }
        }
    }

    fn shell(
        &mut self,
        shell: Shell<'_>,
        id: &str,
        dir: &str,
        pos: &ItemId,
        parent_level: u32,
    ) -> Result<(), FactsError> {
        self.facts.board_ids.insert(pos.clone(), id.to_string());
        let level = parent_level + u32::from(shell.titled);
        self.facts.structural_title_level.insert(pos.clone(), level);
        let authored: Vec<&String> = shell.vars.iter().map(|(name, _, _)| *name).collect();
        let first = if *pos == ItemId::root() { self.first_row } else { 0 };
        self.declare(&authored, &layout_variables(shell.layout, id, first));
        self.authored.extend(authored.into_iter().cloned());
        self.list(shell.listed, pos);
        let mut shown = Vec::new();
        for (name, visible, var) in shell.vars {
            if visible.unwrap_or(true) {
                let default = default_of(var).map_err(|why| FactsError::Variable {
                    name: name.clone(),
                    why,
                })?;
                shown.push(VariableFacts {
                    name: name.clone(),
                    default,
                });
            }
        }
        if !shown.is_empty() {
            self.facts.variables.insert(pos.clone(), shown);
        }
        match shell.layout {
            Some(l) => self.layout(l, id, dir, pos, level),
            None => Ok(()),
        }
    }

    fn layout(
        &mut self,
        layout: &LayoutPatch,
        id: &str,
        dir: &str,
        pos: &ItemId,
        level: u32,
    ) -> Result<(), FactsError> {
        match layout {
            LayoutPatch::Rows(items) => {
                self.items(items, "row", id, dir, &pos.key("rows"), level)
            }
            LayoutPatch::Cols(items) => {
                self.items(items, "col", id, dir, &pos.key("cols"), level)
            }
            LayoutPatch::Grid(g) => {
                let base = pos.key("grid").key("items");
                for (i, cell) in g.items.iter().flatten().enumerate() {
                    if let Some(item) = &cell.item {
                        let p = base.index(i).key("item");
                        self.item(item, &format!("grid{i}"), id, dir, &p, level)?;
                    }
                }
                Ok(())
            }
            LayoutPatch::Tabs(t) => self.tabs(t, id, dir, pos, level),
        }
    }

    fn items(
        &mut self,
        items: &[LayoutItemPatch],
        prefix: &str,
        id: &str,
        dir: &str,
        base: &ItemId,
        level: u32,
    ) -> Result<(), FactsError> {
        // Only the root's own rows are renumbered; a nested board's are its own.
        let first = if prefix == "row" && *base == ItemId::root().key("rows") { self.first_row } else { 0 };
        for (i, item) in items.iter().enumerate() {
            self.item(
                item,
                &format!("{prefix}{}", i + first),
                id,
                dir,
                &base.index(i),
                level,
            )?;
        }
        Ok(())
    }

    /// One layout item; `item_id` is its position-local id (`row0`, `grid2`).
    fn item(
        &mut self,
        item: &LayoutItemPatch,
        item_id: &str,
        parent: &str,
        dir: &str,
        pos: &ItemId,
        level: u32,
    ) -> Result<(), FactsError> {
        let id = format!("{parent}_{item_id}");
        match item {
            LayoutItemPatch::Chart(name) => {
                let name = name.as_str();
                if is_board_file(name) {
                    self.import(name, &id, dir, pos, level)?;
                } else {
                    self.facts.charts.insert(pos.clone(), name.to_string());
                    self.order
                        .push((parent.to_string(), pos.clone(), name.to_string()));
                }
                Ok(())
            }
            LayoutItemPatch::Board(nested) => {
                let inner = item_path(&self.prefix, item_id)?;
                self.nested(&nested.body, item_id, inner, &id, dir, pos, level)
            }
            LayoutItemPatch::InlineChart(_) => Ok(()),
        }
    }

    /// `inner` is the nested board's authored path.
    #[allow(clippy::too_many_arguments)]
    fn nested(
        &mut self,
        body: &BoardBodyPatch,
        item_id: &str,
        inner: Option<String>,
        id: &str,
        dir: &str,
        pos: &ItemId,
        parent_level: u32,
    ) -> Result<(), FactsError> {
        if let (Tri::Value(d), Some(variable)) = (&body.details, details_variable(body, item_id))
        {
            // `expanded` fills `false` (BoardDetails) when unwritten.
            let expanded = d.expanded.unwrap_or(false);
            self.facts
                .details
                .insert(pos.clone(), DetailsFacts { variable, expanded });
        }
        let outer = std::mem::replace(&mut self.prefix, inner);
        let walked = self.body(body, id, dir, pos, parent_level);
        self.prefix = outer;
        walked
    }

    fn tabs(
        &mut self,
        t: &IndexMap<String, NestedBoardPatch>,
        id: &str,
        dir: &str,
        pos: &ItemId,
        level: u32,
    ) -> Result<(), FactsError> {
        let base = pos.key("tabs");
        let mut slugs = Vec::new();
        for (i, (title, tab)) in t.iter().enumerate() {
            let inner = under(&self.prefix, &diagnostic::dotted(&["tabs", title.as_str()]));
            self.nested(&tab.body, &format!("tab{i}"), inner, &format!("{id}_tab{i}"), dir, &base.index(i), level)?;
            let slug = match &tab.body.id {
                Some(own) => own.as_str().to_string(),
                None => slugify(title),
            };
            if slug.is_empty() {
                return Err(FactsError::EmptySlug {
                    title: title.to_string(),
                });
            }
            slugs.push(slug);
        }
        for (i, s) in slugs.iter().enumerate() {
            if slugs.iter().take(i).any(|p| p == s) {
                return Err(FactsError::DuplicateSlug { slug: s.clone() });
            }
        }
        self.facts.tabs.insert(
            pos.clone(),
            TabsFacts {
                variable: tab_variable(id),
                slugs,
                shown: t
                    .values()
                    .map(|tab| match &tab.visible {
                        Tri::Value(VisiblePatch::Flag(drawn)) => Some(*drawn),
                        Tri::Value(VisiblePatch::Expression(_) | VisiblePatch::Probe(_)) => None,
                        _ => Some(true),
                    })
                    .collect(),
            },
        );
        Ok(())
    }

    fn import(
        &mut self,
        name: &str,
        id: &str,
        dir: &str,
        pos: &ItemId,
        parent_level: u32,
    ) -> Result<(), FactsError> {
        let fail = |why: String| FactsError::Import {
            path: name.to_string(),
            why,
        };
        if matches!(
            ProjectPath::try_from(name),
            Err(project::PathError::NotRelative(_) | project::PathError::Empty(_))
        ) {
            return Err(fail("an import path must be relative".into()));
        }
        let joined = if dir.is_empty() {
            name.to_string()
        } else {
            format!("{dir}/{name}")
        };
        let path = ProjectPath::try_from(joined.as_str()).map_err(|e| fail(e.to_string()))?;
        if self.importing.contains(&path) {
            return Err(fail(format!("{path} imports itself")));
        }
        let text = self
            .files
            .read(&path)?
            .ok_or_else(|| fail(format!("{path} does not exist")))?;
        let parsed_text = if crate::markdown::is_markdown(&path) {
            crate::markdown::read(&text, &path, true, false)
        } else {
            yaml::parse_node(&text)
        };
        let node = parsed_text
            .map_err(|d| fail(d.iter().map(|d| d.code).collect::<Vec<_>>().join(", ")))?;
        let node = read_board(node, self.today).node;
        crate::shape::refuse(&node).map_err(|d| fail(d.code.to_string()))?;
        crate::names::refuse(&node, false).map_err(|d| fail(d.code.to_string()))?;
        let mut node = node;
        crate::expressions::apply(&mut node, None)
            .map_err(|d| fail(d.iter().map(|d| d.code).collect::<Vec<_>>().join(", ")))?;
        let parsed = parse::<Board>(&node, None);
        if let Some(e) = parsed.errors.first() {
            return Err(fail(format!("{} at {:?}", e.diagnostic.code, e.path())));
        }
        if !crate::hoist::has_content!(parsed.twin.body) {
            return Err(fail(crate::hoist::NO_CONTENT.into()));
        }
        self.importing.push(path.clone());
        let outer = self.prefix.take();
        let r = self.body(&parsed.twin.body, id, parent_dir(&path), pos, parent_level);
        self.prefix = outer;
        self.importing.pop();
        r
    }
}
