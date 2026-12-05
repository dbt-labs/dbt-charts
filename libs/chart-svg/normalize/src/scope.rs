//! The style scope of every nested board and tab.
//!
//! Each nested board resolves over its theme the patch `nested::in_force` gives it from its
//! parent's: the parent's authored style without its `nested = drop` fields, this board's own on
//! top, an unauthored background pinned transparent, the layout's gap applied. A tab is a nested
//! board of its own layout (rows when it has none) carrying the tab's `style:`. The result is keyed
//! by the board's position, as every other per-board fact is.

use crate::files::is_path_ref;
use crate::merge_warnings::leaves;
use crate::restated::dotted;
use board_model::board::layout::{LayoutAuthored, LayoutItemAuthored};
use board_model::board::theme::{built_in_theme, is_built_in, resolve_over_theme, BASE_THEME};
use board_model::board::BoardBodyAuthored;
use model_core::{Refused, Why};
use board_model::facet::Color;
use board_model::ids::{ItemId, Step};
use board_model::names::ThemeName;
use board_model::nested::{
    family_reaches_recipe, in_force, scope_patch, with_compact_variable_controls, GapLayout,
};
use board_model::style::style::Style;
use diagnostic::{diag, restated_text, Diagnostic, ModelPath};
use model_core::{CascadeError, Leaf, Resolved, ToAuthored, ToPatch, Tri};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

type StylePatch = <Style as Leaf>::Patch;

/// What went wrong resolving a nested scope.
#[derive(Debug, Clone, PartialEq)]
pub enum ScopeError {
    /// The style of the board or tab refused, coded.
    Invalid(Vec<Diagnostic>),
    /// A nested board names a theme that is not a built-in one.
    Theme(Box<Diagnostic>),
}

impl std::fmt::Display for ScopeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(d) => f.write_str(d.first().map_or("", |d| d.code)),
            Self::Theme(d) => f.write_str(d.code),
        }
    }
}

fn style_err(e: impl std::fmt::Display) -> ScopeError {
    ScopeError::Invalid(vec![diag::err_internal(e.to_string())])
}

/// Where a refused cascade's style was authored, which decides how a color refusal is worded.
pub(crate) enum StyleAt<'a> {
    /// A board's own `style:`, root or nested: the walk raises on
    /// the first refusal in walk order, scoped by the leaf's path under `style` (a token's scope
    /// adds the token) with a bare reason. The engine's order is its color sites': across a keyed
    /// collection it finishes one field over every entry before the next, where the walk
    /// finishes each entry first. Any other refusal is scoped by this label.
    Board(&'a str),
    /// A chart's style, under this scope: the chart-local walk names an unknown word's
    /// field in the reason.
    Chart(&'a str),
}

/// A refused cascade as diagnostics, as Python raises them: an unknown font is `ERR-FONT-UNKNOWN`,
/// a font cycle or a fill literal its type refuses (a model bug) `ERR-INTERNAL`, and every other
/// refusal comes from resolving a color token or palette, `ERR-COLOR-TOKEN`.
pub(crate) fn cascade_diagnostics(at: StyleAt, e: &CascadeError) -> Vec<Diagnostic> {
    let scope = match at {
        StyleAt::Board(scope) | StyleAt::Chart(scope) => scope,
    };
    let refused = match e {
        CascadeError::Refused(refused) => refused,
        CascadeError::Unset(unset) => {
            // The base layer is total, so a leaf left unset is a partly authored block (a cap naming
            // one side) that no layer below completes.
            return unset
                .paths
                .iter()
                .map(|leaf| {
                    let path = match &at {
                        StyleAt::Board(_) => format!("style.{leaf}"),
                        StyleAt::Chart(scope) => chart_slot_path(scope, leaf),
                    };
                    diag::err_validation_field(path, "Field required")
                })
                .collect();
        }
    };
    let mut first_color = true;
    refused
        .iter()
        .filter_map(|r| match (&r.why, &at) {
            (Why::Color(c), StyleAt::Board(_)) => std::mem::take(&mut first_color).then(|| {
                let path = if c.word { format!("style.{}", r.at) } else { format!("style.{} ({})", r.at, c.text) };
                diag::err_color_token(path, c.reason.clone())
            }),
            (Why::Color(_), StyleAt::Chart(scope)) => Some(diag::err_color_token(*scope, chart_reason(r))),
            (Why::Other(why), StyleAt::Chart(scope)) if why.starts_with("Unknown font") && r.at.starts_with("charts.") => Some(diag::err_font_unknown(chart_local_font_path(why, scope, &r.at))),
            (Why::Other(why), _) if why.starts_with("Unknown font") => Some(diag::err_font_unknown(why.as_str())),
            (Why::Other(why), _) if r.at == "fonts" && !why.starts_with("the fill literal") => Some(diag::err_font_registry(why.as_str())),
            (Why::Other(why), _) if why.starts_with("the fill literal") => {
                Some(diag::err_internal(format!("{scope}.{}: {why}", r.at)))
            }
            (Why::Other(why), _) => Some(diag::err_color_token(scope, why.as_str())),
        })
        .collect()
}

/// An unknown font's message with the slot named where the chart authored it: `charts.c1.style.title.font`
/// for the cascade's `style.charts.bar.title.font` (the family tier the chart's own style folds into).
fn chart_local_font_path(why: &str, scope: &str, at: &str) -> String {
    why.replacen(&format!("style.{at}"), &chart_slot_path(scope, at), 1)
}

/// Where the chart authored the cascade's `charts.<family>.<slot>`: `charts.c1.style.<slot>`.
fn chart_slot_path(scope: &str, at: &str) -> String {
    let slot = at.splitn(3, '.').nth(2).unwrap_or(at);
    let chart = match scope.strip_prefix("chart '").and_then(|id| id.strip_suffix('\'')) {
        Some(id) => format!("charts.{id}.style"),
        None => scope.to_string(),
    };
    format!("{chart}.{slot}")
}

/// A color refusal's reason as the chart-local walk words it: an unknown word names its
/// field (`color: 'nonsense' …`), a token's reason is its own.
pub(crate) fn chart_reason(r: &Refused) -> String {
    match &r.why {
        Why::Color(c) if c.word => {
            let field = r.at.rsplit('.').next().unwrap_or(&r.at);
            format!("{field}: {}", c.reason)
        }
        why => why.to_string(),
    }
}

/// The theme a nested board declares: the last built-in name among its `extends:` entries and
/// `theme:`, `None` when it names none. A path entry is a board reference
/// nothing folds for a nested board; a plain name that is no authorable theme is refused, as
/// `validate_theme_names` does.
fn declared_theme(body: &BoardBodyAuthored) -> Result<Option<String>, ScopeError> {
    let mut entries: Vec<&str> = Vec::new();
    if let Tri::Value(e) = &body.extends {
        entries.extend(e.0.iter().map(String::as_str));
    }
    if let Tri::Value(t) = &body.theme {
        entries.push(t.as_str());
    }
    let mut declared = None;
    for entry in entries {
        if is_path_ref(entry) {
            continue;
        }
        if entry == BASE_THEME || !is_built_in(entry) || entry.starts_with('_') {
            return Err(ScopeError::Theme(Box::new(diag::err_unknown_theme(
                entry,
                ThemeName::VALUES.to_vec(),
            ))));
        }
        declared = Some(entry.to_string());
    }
    Ok(declared)
}

/// What a nested scope inherits: its parent's authored patch and effective theme name.
/// Its patch as nested scopes see it, the same before the pinned background and the prose font a
/// block's font sets (which the restated-style comparison leaves out), and its theme.
type Parent<'p> = (Option<&'p StylePatch>, Option<&'p StylePatch>, &'p str);

struct Walk {
    transparent: Color,
    out: BTreeMap<String, Resolved<Style>>,
    /// Each nested board's restated-style findings, by position.
    restated: BTreeMap<String, Vec<Diagnostic>>,
    /// Each nested board's own authored style, by position.
    authored: BTreeMap<String, StylePatch>,
    /// The leaves each theme the walk met sets, spelled once.
    themes: HashMap<String, HashMap<String, Value>>,
    /// Scopes that author no style of their own, by what they resolve from.
    plain: Vec<PlainScope>,
}

/// A scope with no `style:` of its own resolves from its parent's patches, its theme and its
/// layout's gap alone, so a later scope with the same inputs takes the same answer.
struct PlainScope {
    inputs: (
        String,
        bool,
        Option<GapLayout>,
        Option<StylePatch>,
        Option<StylePatch>,
    ),
    resolved: Resolved<Style>,
    children: Option<StylePatch>,
    plain_children: Option<StylePatch>,
}

/// The scopes of a board's nested boards and tabs, and each nested board's restated-style findings.
pub struct Scopes {
    pub styles: BTreeMap<String, Resolved<Style>>,
    pub restated: BTreeMap<String, Vec<Diagnostic>>,
    /// What each nested board's `style:` itself authors, by position.
    pub authored: BTreeMap<String, StylePatch>,
}

/// Every nested board's and tab's resolved style under `layout`, given the style the root board
/// authored and the theme it resolves over. The root's own style is the first parent.
pub fn nested_styles(
    layout: Option<&LayoutAuthored>,
    root_style: Option<&StylePatch>,
    theme: &str,
) -> Result<Scopes, ScopeError> {
    let transparent = Color::try_from("transparent".to_string()).map_err(style_err)?;
    let mut walk = Walk {
        transparent,
        out: BTreeMap::new(),
        restated: BTreeMap::new(),
        authored: BTreeMap::new(),
        themes: HashMap::new(),
        plain: Vec::new(),
    };
    if let Some(layout) = layout {
        let children = scope_patch(None, root_style);
        walk.layout(
            layout,
            &mut Vec::new(),
            (children.as_ref(), children.as_ref(), theme),
        )?;
    }
    Ok(Scopes {
        styles: walk.out,
        restated: walk.restated,
        authored: walk.authored,
    })
}

/// The layout a nested board's `layout.<type>.gap` is read from: rows when it has none, and none
/// for tabs.
fn gap_layout(layout: Option<&LayoutAuthored>) -> Option<GapLayout> {
    match layout {
        None | Some(LayoutAuthored::Rows(_)) => Some(GapLayout::Rows),
        Some(LayoutAuthored::Cols(_)) => Some(GapLayout::Cols),
        Some(LayoutAuthored::Grid(_)) => Some(GapLayout::Grid),
        Some(LayoutAuthored::Tabs(_)) => None,
    }
}

pub(crate) fn own_patch<T>(style: &Tri<Box<T>>) -> Option<StylePatch>
where
    T: ToPatch<Out = StylePatch> + Clone,
{
    match style {
        Tri::Value(own) => Some((**own).clone().to_patch()),
        Tri::Unset | Tri::Null => None,
    }
}

impl Walk {
    fn layout<'k>(
        &mut self,
        layout: &'k LayoutAuthored,
        at: &mut Vec<Step<'k>>,
        parent: Parent<'_>,
    ) -> Result<(), ScopeError> {
        match layout {
            LayoutAuthored::Rows(items) => self.list("rows", items, at, parent),
            LayoutAuthored::Cols(items) => self.list("cols", items, at, parent),
            LayoutAuthored::Grid(g) => {
                at.push(Step::Key("grid"));
                at.push(Step::Key("items"));
                for (i, cell) in g.items.iter().flatten().enumerate() {
                    if let Some(item) = &cell.item {
                        at.push(Step::Index(i));
                        at.push(Step::Key("item"));
                        self.item(item, at, parent)?;
                        at.truncate(at.len() - 2);
                    }
                }
                at.truncate(at.len() - 2);
                Ok(())
            }
            LayoutAuthored::Tabs(t) => {
                at.push(Step::Key("tabs"));
                for (i, tab) in t.values().enumerate() {
                    at.push(Step::Index(i));
                    self.board(&tab.body, at, parent)?;
                    at.pop();
                }
                at.pop();
                Ok(())
            }
        }
    }

    fn list<'k>(
        &mut self,
        key: &'k str,
        items: &'k [LayoutItemAuthored],
        at: &mut Vec<Step<'k>>,
        parent: Parent<'_>,
    ) -> Result<(), ScopeError> {
        at.push(Step::Key(key));
        for (i, it) in items.iter().enumerate() {
            at.push(Step::Index(i));
            self.item(it, at, parent)?;
            at.pop();
        }
        at.pop();
        Ok(())
    }

    fn item<'k>(
        &mut self,
        item: &'k LayoutItemAuthored,
        at: &mut Vec<Step<'k>>,
        parent: Parent<'_>,
    ) -> Result<(), ScopeError> {
        match item {
            LayoutItemAuthored::Board(nested) => self.board(&nested.body, at, parent),
            _ => Ok(()),
        }
    }

    fn board<'k>(
        &mut self,
        body: &'k BoardBodyAuthored,
        at: &mut Vec<Step<'k>>,
        parent: Parent<'_>,
    ) -> Result<(), ScopeError> {
        let layout = body.layout.as_ref();
        let declared = declared_theme(body)?;
        let (children, plain, theme) =
            self.scope(&body.style, declared, gap_layout(layout), at, parent)?;
        if let Some(layout) = layout {
            self.layout(layout, at, (children.as_ref(), plain.as_ref(), &theme))?;
        }
        Ok(())
    }

    /// The leaves of a nested board's own style that its parent's scope over its theme already
    /// gives it (Python's `tree_restated`, nested branch). Its background is pinned, never
    /// inherited, so restating the parent's changes the render and is not judged.
    fn restated(
        &mut self,
        own: &StylePatch,
        parent: Option<&StylePatch>,
        theme: &str,
        base: &StylePatch,
        at: &[Step],
    ) {
        let position = ItemId::at(at);
        let kept: HashMap<String, Value> = scope_patch(parent, None)
            .map(|kept| leaves(&kept).into_iter().collect())
            .unwrap_or_default();
        let below = self
            .themes
            .entry(theme.to_string())
            .or_insert_with(|| leaves(base).into_iter().collect());
        let prefix = dotted(&position);
        let found: Vec<Diagnostic> = leaves(own)
            .into_iter()
            .filter(|(path, value)| {
                path.split('.').next() != Some("background")
                    && !path.ends_with(".extends")
                    && kept.get(path).or_else(|| below.get(path)) == Some(value)
            })
            .map(|(path, value)| {
                let at = format!("{prefix}.style.{path}");
                let model_path = ModelPath(at.split('.').map(str::to_string).collect());
                diag::warn_restated_style(
                    at,
                    restated_text(&value),
                    "what this board inherits from its parent",
                )
                .with_sink_param("why", "inherited".into())
                .at_path(model_path)
            })
            .collect();
        if !found.is_empty() {
            self.restated.insert(position.as_str().to_string(), found);
        }
    }

    /// Resolve the board at `at`, under the theme it `declared` (else its parent's), and return
    /// the patch its own children inherit with the theme they inherit. A scope that switches theme
    /// paints that theme's own canvas where it authors no background.
    fn scope<T>(
        &mut self,
        style: &Tri<Box<T>>,
        declared: Option<String>,
        layout: Option<GapLayout>,
        at: &[Step],
        (parent_patch, plain_parent, parent_theme): Parent<'_>,
    ) -> Result<(Option<StylePatch>, Option<StylePatch>, String), ScopeError>
    where
        T: ToPatch<Out = StylePatch> + Clone,
    {
        let own = own_patch(style);
        if let Some(own) = &own {
            self.authored
                .insert(ItemId::at(at).as_str().to_string(), own.clone());
        }
        let theme = declared.unwrap_or_else(|| parent_theme.to_string());
        let switched = theme != parent_theme;
        let inputs = own.is_none().then(|| {
            (
                theme.clone(),
                switched,
                layout,
                parent_patch.cloned(),
                plain_parent.cloned(),
            )
        });
        if let Some(inputs) = &inputs {
            if let Some(same) = self.plain.iter().find(|p| &p.inputs == inputs) {
                self.out
                    .insert(ItemId::at(at).as_str().to_string(), same.resolved.clone());
                return Ok((same.children.clone(), same.plain_children.clone(), theme));
            }
        }
        let built_in = built_in_theme(&theme).map_err(style_err)?;
        let Tri::Value(base) = &built_in.style else {
            return Err(style_err(format!("theme {theme} has no style")));
        };
        if let Some(own) = &own {
            if let Some(d) = crate::palette_checks::rebind_error(own) {
                return Err(ScopeError::Invalid(vec![d]));
            }
            self.restated(own, plain_parent, &theme, base, at);
        }
        let canvas = match (&base.background, switched) {
            (Some(own), true) => own,
            _ => &self.transparent,
        };
        let force = in_force(parent_patch, own.as_ref(), canvas, layout);
        let mut resolve = with_compact_variable_controls(force.resolve, base.variables.compact_height.ok_or_else(|| style_err(format!("theme {theme} sets no variables.compact_height")))?);
        family_reaches_recipe(&mut resolve);
        let resolved = resolve_over_theme(&theme, base, resolve).map_err(|e| {
            ScopeError::Invalid(cascade_diagnostics(
                StyleAt::Board(&format!("{}.style", ItemId::at(at).as_str())),
                &e,
            ))
        })?;
        let plain_children = scope_patch(plain_parent, own.as_ref());
        if let Some(inputs) = inputs {
            self.plain.push(PlainScope {
                inputs,
                resolved: resolved.clone(),
                children: force.children.clone(),
                plain_children: plain_children.clone(),
            });
        }
        self.out
            .insert(ItemId::at(at).as_str().to_string(), resolved);
        Ok((force.children, plain_children, theme))
    }
}

/// Write each nested board's and tab's resolved style into its `style:` slot, so the board built
/// from the patch holds the scope it is drawn in, and give a tab with no layout its empty `rows`.
pub fn install(layout: &mut LayoutAuthored, nested: &BTreeMap<String, Resolved<Style>>) {
    install_layout(layout, &mut Vec::new(), nested);
}

fn install_layout<'k>(
    layout: &'k mut LayoutAuthored,
    at: &mut Vec<Step<'k>>,
    nested: &BTreeMap<String, Resolved<Style>>,
) {
    match layout {
        LayoutAuthored::Rows(items) => install_list("rows", items, at, nested),
        LayoutAuthored::Cols(items) => install_list("cols", items, at, nested),
        LayoutAuthored::Grid(g) => {
            at.push(Step::Key("grid"));
            at.push(Step::Key("items"));
            for (i, cell) in g.items.iter_mut().flatten().enumerate() {
                if let Some(item) = &mut cell.item {
                    at.push(Step::Index(i));
                    at.push(Step::Key("item"));
                    install_item(item, at, nested);
                    at.truncate(at.len() - 2);
                }
            }
            at.truncate(at.len() - 2);
        }
        LayoutAuthored::Tabs(t) => {
            at.push(Step::Key("tabs"));
            for (i, tab) in t.values_mut().enumerate() {
                at.push(Step::Index(i));
                install_board(&mut tab.body, at, nested);
                at.pop();
            }
            at.pop();
        }
    }
}

fn install_list<'k>(
    key: &'k str,
    items: &'k mut [LayoutItemAuthored],
    at: &mut Vec<Step<'k>>,
    nested: &BTreeMap<String, Resolved<Style>>,
) {
    at.push(Step::Key(key));
    for (i, it) in items.iter_mut().enumerate() {
        at.push(Step::Index(i));
        install_item(it, at, nested);
        at.pop();
    }
    at.pop();
}

fn install_item<'k>(
    item: &'k mut LayoutItemAuthored,
    at: &mut Vec<Step<'k>>,
    nested: &BTreeMap<String, Resolved<Style>>,
) {
    if let LayoutItemAuthored::Board(board) = item {
        install_board(&mut board.body, at, nested);
    }
}

fn install_board<'k>(
    body: &'k mut BoardBodyAuthored,
    at: &mut Vec<Step<'k>>,
    nested: &BTreeMap<String, Resolved<Style>>,
) {
    set_style(&mut body.style, at, nested);
    if let Some(layout) = &mut body.layout {
        install_layout(layout, at, nested);
    }
}

fn set_style<T>(slot: &mut Tri<Box<T>>, at: &[Step], nested: &BTreeMap<String, Resolved<Style>>)
where
    StylePatch: ToAuthored<Out = T>,
{
    if let Some(resolved) = nested.get(ItemId::at(at).as_str()) {
        *slot = Tri::Value(Box::new((*resolved.inherited).to_authored_ref()));
    }
}
