//! Chart-mark `link` templates (`ResolvedChart.link`): the per-mark href law
//! production's `features/click_interactivity.py` compiles into a Vega
//! calculate expression, shared by every family that paints `<a href>` around
//! its marks. Vega evaluates that expression per datum, so each substitution
//! below is JS `'' + datum[field]` followed by `_vega_encode_field`'s chain.

use bind::links::{checked_href, row_link, LinkContext, LinkFields};
use serde_json::Value;

pub(crate) use bind::links::{LinkField, LinkText};

/// A Vega-Lite family's per-datum `link` (`ClickInteractivityFeature`): the
/// template, how it opens, and the column each channel placeholder reads.
/// A channel the chart does not encode is a template error.
pub(crate) struct DatumLink<'a> {
    pub(crate) template: &'a str,
    pub(crate) open: LinkOpen,
    pub(crate) x: LinkField<'a>,
    pub(crate) y: Option<LinkField<'a>>,
    pub(crate) color: Option<LinkField<'a>>,
    /// The host that serves boards: rewrites the resolved href when present.
    pub(crate) context: Option<&'a LinkContext>,
}

/// The link of the first datum at each x, keyed `(x, "")`: what a plain support-table
/// cell reads.
pub(crate) fn first_datum_links(
    link: Option<&DatumLink>,
    rows: &[serde_json::Map<String, Value>],
    x_field: &str,
) -> Result<std::collections::HashMap<(String, String), String>, String> {
    let mut links = std::collections::HashMap::new();
    let Some(link) = link else { return Ok(links) };
    for row in rows {
        if let std::collections::hash_map::Entry::Vacant(slot) = links.entry((::bind::rows::row_str(row, x_field), String::new())) {
            slot.insert(link.href(row)?);
        }
    }
    Ok(links)
}

/// The anchor around a datum's mark: `href` is the link's value for it.
pub(crate) fn anchor_for<'h>(link: Option<&DatumLink>, href: &'h Option<String>) -> Option<Anchor<'h>> {
    link.and_then(|link| link.open.anchor(href.as_deref()))
}

impl DatumLink<'_> {
    /// The href of `row`'s datum, resolved in the host's link context, its scheme checked.
    pub(crate) fn href(&self, row: &serde_json::Map<String, Value>) -> Result<String, String> {
        let fields = LinkFields { x: Some(self.x), y: self.y, color: self.color, theta: None };
        let href = row_link(self.template, &fields, row).map_err(|refusal| refusal.to_string())?;
        hosted(href, self.context)
    }
}

/// Refuses a placeholder naming a column on a mark that stands for several rows (`mark`): no one
/// row holds the value.
pub(crate) fn refuse_row_columns(template: &str, mark: &str) -> Result<(), String> {
    ::bind::links::expand_channels(template, |name| {
        if ::bind::links::MARK_CHANNELS.contains(&name) {
            Ok(String::new())
        } else {
            Err(diagnostic::Diagnostic::refused(format!("link placeholder '{{{{ {name} }}}}' reads a row's column, but {mark} stands for several rows")))
        }
    })
    .map(drop)
    .map_err(|refusal| refusal.to_string())
}

/// An expanded mark href as the host serves it: resolved in its link context, and refused when a row
/// filled it with a navigable script scheme, as a table cell's is (`checked_href`).
pub(crate) fn hosted(href: String, context: Option<&LinkContext>) -> Result<String, String> {
    let href = context.map_or(href.clone(), |ctx| ctx.resolve(&href));
    checked_href(&href).map_err(|refusal| refusal.to_string())?;
    Ok(href)
}

/// Whether a link navigates the page, opens its target in a modal or preview,
/// or opens it in a new tab (`ResolvedChart.link_open`, a table column's
/// `link_open` / `header_link_open`).
/// An unknown value is a deserialization error.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LinkOpen {
    #[default]
    Page,
    Modal,
    Preview,
    NewTab,
}

/// A link target plus how it opens.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Anchor<'a> {
    pub url: &'a str,
    pub open: LinkOpen,
    /// The mark is one a board variable does not select: its ink is mixed toward
    /// the canvas (`selected::Selection`), and the hover runtime reads the flag.
    pub recede: Option<crate::selected::Recede>,
}

impl Anchor<'_> {
    pub(crate) fn attrs(&self) -> scene::Attrs {
        let attrs = scene::Attrs::new().set("href", self.url);
        let attrs = self.open.open_attr().map_or(attrs.clone(), |v| attrs.set("data-dbt-link-open", v));
        let attrs = self.open.target().map_or(attrs.clone(), |v| attrs.set("target", v));
        if self.recede.is_some() { attrs.set("data-dbt-receded", "true") } else { attrs }
    }
}

impl LinkOpen {
    pub(crate) fn anchor(self, href: Option<&str>) -> Option<Anchor<'_>> {
        href.map(|url| Anchor { url, open: self, recede: None })
    }

    /// `anchor`, stamped receded unless `href` is the selected mark's.
    pub(crate) fn marked<'h>(self, selection: &crate::selected::Selection, href: Option<&'h str>) -> Option<Anchor<'h>> {
        Some(Anchor { recede: selection.recede_of(href), ..self.anchor(href)? })
    }

    /// The `data-dbt-link-open` value a link's `<a>` carries; a page link
    /// emits no attribute.
    pub(crate) fn open_attr(self) -> Option<&'static str> {
        match self {
            Self::Page => None,
            Self::Modal => Some("modal"),
            Self::Preview => Some("preview"),
            Self::NewTab => Some("new_tab"),
        }
    }

    /// The `target` a link's `<a>` carries: a new-tab link opens one even
    /// where no script runs (an exported file).
    pub(crate) fn target(self) -> Option<&'static str> {
        match self {
            Self::NewTab => Some("_blank"),
            Self::Page | Self::Modal | Self::Preview => None,
        }
    }
}

/// `mark` inside its datum's `<a>`, or alone when the datum carries no link.
///
/// A receded datum's `fill` and `stroke` are mixed toward the canvas here, once, and the paint
/// each had is stamped beside it (`data-dbt-rest-fill`): a per-color mix cannot be undone, and
/// the hover runtime lights the datum back up from its own color.
pub(crate) fn linked(anchor: Option<Anchor<'_>>, mark: scene::Node) -> scene::Node {
    match anchor {
        Some(a) => {
            let mark = match a.recede {
                Some(recede) => mark.map_attrs(&|attrs| recede.recede_attrs(attrs, &["fill", "stroke"])),
                None => mark,
            };
            scene::Node::new(scene::Role::Chrome, a.attrs(), scene::Shape::Link(vec![mark]))
        }
        None => mark,
    }
}

/// [`linked`] for a chart whose marks link (`open` is its `link_open`), or the identity for one
/// that does not: what layout's strip painters call around each cell, label and rule.
pub(crate) fn linker(open: Option<LinkOpen>) -> impl Fn(Option<&str>, scene::Node) -> scene::Node {
    move |href, mark| linked(open.and_then(|open| open.anchor(href)), mark)
}
