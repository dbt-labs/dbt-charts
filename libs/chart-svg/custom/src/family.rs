//! The custom chart as a family (D-45): a minijinja template draws the body from the chart's rows,
//! and the shared chart frame around it (root `<svg>`, background, Vega's title band) hands the
//! template the box inside the padding. The chart-root `link:` is an `<a>` around the body.
//!
//! The template is user code and its output lands inline in a page that may be shared, so the
//! output is checked against the SVG allowlist and refused whole on the first violation; nothing is
//! stripped. What ships is the checked tree, never the template's own string: XML and HTML disagree
//! about comments, processing instructions and attribute-name case, so a string that passes an XML
//! check can still carry live markup to a browser.
//!
//! The title band is
//! Vega's (`layout::chrome::vega_title`), which the chart's frame reserves ink for.

use std::collections::BTreeMap;

use bind::bound::Custom;
use diagnostic::{diag, Diagnostic};
use layout::board::band::TitleShift;
use layout::chrome::font::Font;
use layout::chrome::frame::{fit_from, ChartFrame, FitMargins, AUTOSIZE_PADDING_PASSES};
use layout::chrome::title_style::TitleStyle;
use layout::chrome::vega_title::FrameTitle;
use layout::contract::link;
use layout::family::{Constraints, Family, Layout};
use layout::geom::Rect;
use measure::shaped::FontBook;
use scene::{Attrs, Child, Node, Role, Shape};
use serde::Deserialize;
use serde_json::{Map, Value as Json};

use crate::allowlist::{checked_svg_content, scope_template_ids};
use crate::template::{self, unknown_placeholder, LINK_CHANNELS};

/// Why a custom chart did not draw: its template's output outgrew the budget left to it (whose accounting
/// belongs to the host), or anything else. Either way `diagnostic` is what the render raises.
#[derive(Debug)]
pub struct DrawError {
    pub diagnostic: Diagnostic,
    pub over_budget: bool,
}

impl From<Diagnostic> for Box<DrawError> {
    fn from(diagnostic: Diagnostic) -> Self {
        Box::new(DrawError { diagnostic, over_budget: false })
    }
}

/// What layout reads from the style: the width-tiered title font and style and the card's padding.
#[derive(Clone)]
pub struct CustomStyle {
    pub title_font: Font,
    pub title_style: TitleStyle,
    /// `(left, right, top, bottom)`.
    pub padding: (f64, f64, f64, f64),
}

/// `(left, right, top, bottom)`.
type Padding = (f64, f64, f64, f64);

/// What one render reads beyond the bound chart: the template [`template::Job`]'s inputs and the
/// namespace the chart's ids are minted in.
#[derive(Clone)]
pub struct CustomRun<'a> {
    pub variables: &'a Map<String, Json>,
    pub link_context: Option<&'a bind::links::LinkContext>,
    /// The board's font family list, which `text_width()` measures with.
    pub family: &'a str,
    /// The numeral slot's features, which `text_width()` measures a digit with.
    pub numeral_features: &'a [String],
    /// The board's plain-digit siblings of its adaptive money and number formats.
    pub sub_unit_specs: &'a BTreeMap<String, String>,
    /// The board's hex `style.roles.ink`, which `label_ink()` returns as set.
    pub board_ink: Option<&'a str>,
    /// What the board's output budget has left for this chart.
    pub budget: u64,
    /// The chart's id namespace (`contract.rs::scoped_id`), which its clip id is minted in.
    pub scope: &'a str,
    /// The suffix a later placement adds to every id the template defines, `""` for the first.
    pub placement_suffix: &'a str,
}

/// A custom chart in its card.
#[derive(Clone)]
pub struct CustomCard<'a> {
    pub custom: &'a Custom,
    /// The title as authored, before `font.case`; an empty title is `None`.
    pub title: Option<&'a str>,
    pub subtitle: Option<&'a str>,
    pub style: &'a CustomStyle,
    pub run: &'a CustomRun<'a>,
    /// The height the card draws at under [`Height::Natural`](layout::family::Height::Natural): the
    /// chart's authored height, which comes from the style and `slot.chart` as a KPI's does.
    pub natural_height: f64,
}

/// The fonts the chart always carries (title, subtitle and the body text the wrapper paints): a
/// missing slot would fall back to a default.
fn require_font<'a>(font: &'a Font, what: &str) -> Result<(&'a str, f64, &'a str), Diagnostic> {
    let absent = |field: &str| diag::err_internal(format!("custom: {what}.{field} absent"));
    let size = font.size.ok_or_else(|| absent("size"))?;
    let family = font.family.as_deref().ok_or_else(|| absent("family"))?;
    let color = font.color.as_deref().ok_or_else(|| absent("color"))?;
    Ok((family, size, color))
}

/// The chart-root `link` wrapped around the whole body when it has no placeholder: a per-row link is
/// the template's to draw with `href(row)`, and a `{{ ... }}` that is no placeholder, or names a column
/// the rows lack, refuses rather than shipping as text. A per-row link opens only as a page.
fn chart_anchor(custom: &Custom, run: &CustomRun) -> Result<Option<String>, Diagnostic> {
    let Some(chart_link) = &custom.link else { return Ok(None) };
    let render = |reason: String| diag::err_custom_render(custom.id.as_str(), reason);
    if chart_link.template.contains("{{") {
        let mut named = false;
        let first = custom.rows.first();
        bind::links::expand_channels(&chart_link.template, |name| {
            named = true;
            match first {
                Some(row) if !LINK_CHANNELS.contains(&name) && !row.contains_key(name) => Err(diag::err_link_placeholder_unknown(name)),
                _ => Ok(String::new()),
            }
        })
        .map_err(|refusal| render(refusal.to_string()))?;
        if !named {
            return Err(render(unknown_placeholder("link", &chart_link.template)));
        }
        let open = chart_link.open.as_str();
        if open != "page" {
            return Err(render(format!(
                "link.open: {open} needs a link that names no channel; a per-row \
                 link is the template's own <a>, which always navigates the page"
            )));
        }
        return Ok(None);
    }
    let resolved = match run.link_context {
        Some(ctx) => ctx.resolve(&chart_link.template),
        None => chart_link.template.clone(),
    };
    bind::links::checked_href(&resolved).map(|href| Some(href.to_string()))
}

impl CustomCard<'_> {
    fn frame_at(&self, width: f64, height: f64, pad: (f64, f64, f64, f64)) -> ChartFrame<'_> {
        ChartFrame::new(width, height, pad, self.custom.card.text.as_str())
    }

    /// The card's padding and title style under a `cols` row's title shift (`title_shift.rs::shift_vega_payload`):
    /// the top padding grows by `body_dy` and the title rises back by `round(body_dy - title_dy)`, which its offset
    /// takes, so title and body move down together.
    fn shifted(&self, band: TitleShift) -> Result<(Padding, TitleStyle), Diagnostic> {
        let (pad, lift) = band.padded(self.style.padding);
        let mut title_style = self.style.title_style.clone();
        if band != TitleShift::default() {
            let offset = title_style.position.as_mut().and_then(|position| position.offset.as_mut()).ok_or_else(|| diag::err_internal("custom: title_style.position.offset absent"))?;
            *offset += lift;
        }
        Ok(((pad.0, pad.1, pad.2 - lift, pad.3), title_style))
    }

    /// The Vega title block in a card `width` wide, its fonts checked.
    fn title(&self, width: f64, fonts: &FontBook, title_style: &TitleStyle, pad: (f64, f64, f64, f64)) -> Result<FrameTitle, Diagnostic> {
        let style = self.style;
        require_font(&style.title_font, "style.title_font")?;
        if self.subtitle.is_some() {
            let subtitle = style.title_style.subtitle.as_ref().map(|s| &s.font);
            require_font(subtitle.ok_or_else(|| diag::err_internal("custom: title_style.subtitle absent"))?, "title_style.subtitle.font")?;
        }
        Ok(FrameTitle::new(self.title, self.subtitle, Some(&style.title_font), Some(title_style), self.frame_at(width, 0.0, pad).avail_w(), fonts)?)
    }

    /// A body with no axes fits with no ink; the title is the only margin.
    fn fit(frame: &ChartFrame, title: &FrameTitle) -> FitMargins {
        fit_from((frame.view_w, frame.h), frame.pad, AUTOSIZE_PADDING_PASSES, false, (frame.view_w, frame.h), None, |_, _, _| {}, title.ink())
    }

    /// The least height a card `width` wide draws at: its padding and its title band. A board plans
    /// its row with this before the template draws.
    pub fn min_height(&self, width: f64, band: TitleShift, fonts: &FontBook) -> Result<f64, Diagnostic> {
        let (pad, title_style) = self.shifted(band)?;
        let natural = self.frame_at(width, self.natural_height, pad);
        Ok(natural.pad.2 + natural.pad.3 + Self::fit(&natural, &self.title(width, fonts, &title_style, pad)?).top)
    }
}

impl Family for CustomCard<'_> {
    type Decisions = ();

    /// The Vega title wraps in the pre-pass's raw advances and clips in Vega's shaped ones; the
    /// template's `text_width()` sums raw advances, a width its own output bakes in.
    fn layout(&self, constraints: &Constraints<()>, fonts: &FontBook) -> Result<Layout<()>, Diagnostic> {
        self.draw(constraints, fonts).map_err(|error| error.diagnostic)
    }
}

impl CustomCard<'_> {
    /// [`Layout::layout`], saying whether a failure is the template outgrowing its budget.
    pub fn draw(&self, constraints: &Constraints<()>, fonts: &FontBook) -> Result<Layout<()>, Box<DrawError>> {
        constraints.align.refuse_unhonored("custom")?;
        let band = constraints.band.unwrap_or_default();
        let (custom, run) = (self.custom, self.run);
        let id = custom.id.as_str();
        let (pad, title_style) = self.shifted(band)?;
        let title = self.title(constraints.width, fonts, &title_style, pad)?;
        let body_font = Font::deserialize(&custom.style["font"]).map_err(|e| diag::err_internal(format!("custom: style.font: {e}")))?;
        let (body_family, body_size, body_color) = require_font(&body_font, "style.font")?;
        let width = constraints.width;
        let frame_at = |height: f64| self.frame_at(width, height, pad);
        let warnings = title.truncations(id);
        let fail = |error: Diagnostic| {
            for warning in warnings.iter().cloned() {
                diagnostic::warn(warning);
            }
            error
        };
        let fit = |frame: &ChartFrame| Self::fit(frame, &title);
        let natural = frame_at(self.natural_height + band.body_dy);
        let min_height = natural.pad.2 + natural.pad.3 + fit(&natural).top;
        let height = constraints.height.resolve(id, self.natural_height + band.body_dy, min_height).map_err(&fail)?;
        let frame = frame_at(height);
        let m = fit(&frame);
        // Too small a box is the chart's sizing, not an engine gap.
        if m.plot_w <= 0.0 || m.plot_h <= 0.0 {
            return Err(fail(diag::err_custom_render(id, format!("a chart box {}×{} too small for its content", frame.w, frame.h))).into());
        }
        let origin = frame.origin(&m);
        let anchor = chart_anchor(custom, run).map_err(&fail)?;
        let channels: Map<String, Json> = custom.channels.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let options: Map<String, Json> = custom.options.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let chart = template::Chart {
            id,
            link: custom.link.as_ref().map(|link| link.template.as_str()),
            template_name: &custom.template_name,
            template_source: &custom.template_source,
            channels: &channels,
            options: &options,
            column_options: &custom.column_options,
            column_formats: &custom.column_formats,
            category_pins: &custom.category_pins,
            palette: &custom.palette,
            canvas: &custom.canvas,
            style: &custom.style,
        };
        let job = template::Job {
            rows: &custom.rows,
            variables: run.variables,
            link_context: run.link_context,
            family: run.family,
            numeral_features: run.numeral_features,
            width: m.plot_w,
            height: m.plot_h,
            budget: run.budget,
            sub_unit_specs: run.sub_unit_specs,
            board_ink: run.board_ink,
        };
        let rendered = template::render(&chart, &job, fonts).map_err(|failure| match failure {
            template::RenderError::Failed(reason) => Box::<DrawError>::from(fail(diag::err_custom_render(id, reason))),
            template::RenderError::Budget(reason) => Box::new(DrawError { diagnostic: fail(diag::err_custom_render(id, reason)), over_budget: true }),
        })?;
        // The template's elements keep their authored attribute text; only the chrome around them is typed.
        let content: Vec<Node> = checked_svg_content(&rendered.svg)
            .map_err(|reason| fail(diag::err_custom_svg(id, reason)))?
            .into_iter()
            .map(|child| match child {
                Child::Element(element) => Node::element(element),
                Child::Text(text) => Node::chars(text),
            })
            .collect();
        let content = scope_template_ids(content, run.placement_suffix);
        let clip_id = format!("custom-clip-{}", run.scope);
        let clip = Node::new(
            Role::Chrome,
            Attrs::new(),
            Shape::Defs(vec![Node::new(
                Role::Chrome,
                Attrs::new().set("id", clip_id.as_str()),
                Shape::ClipPath(vec![Node::rect(Role::Chrome, (0.0, 0.0, m.plot_w, m.plot_h), Attrs::new())]),
            )]),
        );
        let body = Node::group(
            Role::Chrome,
            Attrs::new().set("clip-path", format!("url(#{clip_id})")).vega("font-family", body_family).num("font-size", body_size).set("fill", body_color),
            content,
        )
        .translate(origin.0, origin.1);
        let body = match (anchor, &custom.link) {
            (Some(href), Some(chart_link)) => link(Attrs::new().set("href", href), chart_link.open, vec![body]),
            _ => body,
        };
        let nodes = std::iter::once(clip).chain(title.nodes(m.title_pos, origin)).chain([body]).collect();
        let data_box = Rect { x: origin.0, y: origin.1, width: m.plot_w, height: m.plot_h };
        let mut warnings = warnings;
        warnings.extend(color_mismatch(custom, &rendered.color_for));
        note_color_for(id, &rendered.color_for);
        Layout::boxed(vec![frame.svg(nodes)], |_| data_box, min_height, None, (), warnings).map_err(Into::into)
    }
}

/// `WARN-CUSTOM-COLOR-MISMATCH` naming each `color_for(value, column)` call whose color differs from the one the board's category
/// plan paints that value of that column with; `None` when every call agrees, or names no column the plan seats.
fn color_mismatch(custom: &Custom, calls: &[template::ColorFor]) -> Option<Diagnostic> {
    let values: Vec<String> = calls
        .iter()
        .filter_map(|call| {
            let board = custom.board_colors.get(call.column.as_ref()?)?.get(&call.value)?;
            (!board.eq_ignore_ascii_case(&call.color)).then(|| format!("`{}` {} (the board's charts: {board})", call.value, call.color))
        })
        .collect();
    (!values.is_empty()).then(|| diag::warn_custom_color_mismatch(custom.id.as_str(), values.join(", ")))
}

/// The chart's `color_for` calls, noted for the text document's record of what it drew (`layout::observed`).
fn note_color_for(chart: &str, calls: &[template::ColorFor]) {
    if calls.is_empty() {
        return;
    }
    let calls = calls.iter().map(|c| serde_json::json!({"column": c.column, "value": c.value, "color": c.color})).collect();
    layout::observed::note(chart, "color_for", Json::Array(calls));
}
