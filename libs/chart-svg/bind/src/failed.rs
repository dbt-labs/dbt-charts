//! A failed chart's error card, as text: what the card says, before any width decides how it wraps.
//! The card carries the code, the docs href, the message with its query, the diagnostic's hint
//! and the link words. A code whose hint generator is not ported and that carries none is
//! refused by name.

use board_model::chart::Chart;
use board_model::facet::DisplayText;
use board_model::style::board::ChartTitleStyle;
use board_model::style::style::Style;
use model_core::{Patch, Tri};
use diagnostic::{codes, diag, refuse, Code, Diagnostic, Level};
use indexmap::IndexMap;
use serde_json::Value;

use crate::bound::Failure;
use crate::style::title::walked_title;
use crate::style::{set, Tier, Tiers};

/// The site production links error codes to when the host sets none (`_docs_site.py::DEFAULT_DOCS_SITE_URL`).
pub const DEFAULT_DOCS_SITE: &str = "https://docs.dbtcharts.com";

/// The words of a failed chart's card.
#[derive(Debug, Clone, PartialEq)]
pub struct FailedText {
    pub code: String,
    /// The code's own anchor on its topic page of the error reference; `http`, `https`, `mailto` or scheme-less.
    pub href: String,
    /// The diagnostic's message, with the query it ran appended when the message does not end in it.
    pub message: String,
    pub hint: Option<String>,
    /// The closing link's words, in the board language.
    pub link_text: String,
}

impl FailedText {
    /// The card's text for `failure`. `docs_site` is the resolved docs site URL (production reads
    /// `DCT_DOCS_URL` for it; bind reads no environment), without a trailing slash.
    ///
    /// The hint is the diagnostic's own: set where it was raised, else written by the code's
    /// generator. A code whose generator is not ported (`diagnostic::hints::PORTED`) and that
    /// carries no hint is refused: Python would write one, and a card without it would not be
    /// production's.
    pub fn of(failure: &Failure, docs_site: &str) -> Result<Self, Diagnostic> {
        let diagnostic = &failure.diagnostic;
        let code = diagnostic.registered().ok_or_else(|| {
            Diagnostic::from(format!("failed card: {} is not a registered code", diagnostic.code))
        })?;
        let hint = diagnostic.hint();
        if let Some(generator) = code.hint.filter(|_| hint.is_none() && !diagnostic::hints::PORTED.contains(&code.id)) {
            return Err(refuse!("the hint of {} (written by {generator}) is not supported", code.id).into());
        }
        let message = diagnostic.message().map_err(|e| Diagnostic::from(e.to_string()))?;
        let href = doc_url(code, docs_site);
        crate::links::checked_href(&href)?;
        Ok(FailedText {
            code: code.id.to_string(),
            href,
            message: display_message(message, query_of(diagnostic)?),
            hint: hint.map(str::to_string),
            link_text: display_text::language::tr("placard.about_this_error", None, &[])?,
        })
    }
}

/// `registry.py::build_doc_url`: the code's anchor on its topic page of the generated reference.
pub fn doc_url(code: &Code, docs_site: &str) -> String {
    let page = match code.level {
        Level::Error => "errors",
        Level::Warning => "warnings",
    };
    format!("{docs_site}/reference/{page}/{}/#{}", code.docs_topic, code.id.to_lowercase())
}

/// The query a failure ran: its `query_name` field (`diagnostic.py::build_diagnostic`).
fn query_of(diagnostic: &Diagnostic) -> Result<Option<&str>, Diagnostic> {
    match diagnostic.params.get("query_name") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(query)) => Ok(Some(query)),
        Some(other) => Err(format!("failed card: query_name {other} is not text").into()),
    }
}

/// `diagnostic.py::display_message`: the query a failure ran, appended unless the message already
/// ends in it; no query, or an empty one, leaves the message as it is.
pub fn display_message(message: String, query: Option<&str>) -> String {
    match query.filter(|query| !query.is_empty()) {
        Some(query) => {
            let suffix = format!(" (query: {query})");
            if message.ends_with(&suffix) {
                message
            } else {
                message + &suffix
            }
        }
        None => message,
    }
}

/// The authored texts production resolves when it resolves `chart`, in the order its family does (`_resolve_text`): a table's, pie's,
/// cartesian's and custom chart's title then subtitle, a KPI's label then its support label, a callout's message then title. A pie
/// resolves its slice labels first ([`crate::run::Ledger::Labels`]). A family with no templated text of its own here resolves none.
pub fn resolve_texts(chart: &Chart) -> Vec<&str> {
    fn texts<'a>(title: Option<&'a DisplayText>, subtitle: Option<&'a DisplayText>) -> Vec<&'a str> {
        [title, subtitle].into_iter().flatten().map(DisplayText::as_str).collect()
    }
    match chart {
        Chart::Kpi(kpi) => [kpi.label.as_ref(), kpi.support.as_ref().and_then(|support| support.label.as_ref())].into_iter().flatten().map(DisplayText::as_str).collect(),
        Chart::Callout(callout) => [Some(&callout.message), callout.title.as_ref()].into_iter().flatten().map(DisplayText::as_str).collect(),
        Chart::Table(table) => texts(table.shared.title.as_ref(), table.shared.subtitle.as_ref()),
        Chart::Pie(pie) | Chart::Donut(pie) => texts(pie.radial.shared.title.as_ref(), pie.radial.shared.subtitle.as_ref()),
        Chart::Scatter(scatter) => texts(scatter.cartesian.shared.title.as_ref(), scatter.cartesian.shared.subtitle.as_ref()),
        Chart::Bar(bar) | Chart::Histogram(bar) | Chart::Funnel(bar) => texts(bar.cartesian.shared.title.as_ref(), bar.cartesian.shared.subtitle.as_ref()),
        Chart::Line(line) => texts(line.cartesian.shared.title.as_ref(), line.cartesian.shared.subtitle.as_ref()),
        Chart::Area(area) => texts(area.cartesian.shared.title.as_ref(), area.cartesian.shared.subtitle.as_ref()),
        Chart::Heatmap(heatmap) => texts(heatmap.cartesian.shared.title.as_ref(), heatmap.cartesian.shared.subtitle.as_ref()),
        Chart::SparkBar(spark) => texts(spark.shared.title.as_ref(), spark.shared.subtitle.as_ref()),
        Chart::Custom(custom) => texts(custom.shared.title.as_ref(), custom.shared.subtitle.as_ref()),
        Chart::Geoshape(_) | Chart::Map(_) | Chart::PointMap(_) | Chart::BubbleMap(_) => Vec::new(),
    }
}

/// The authored title a failed chart draws above its card, as it is written.
pub fn authored_title(chart: &Chart) -> Option<&str> {
    match chart {
        Chart::Kpi(kpi) => kpi.label.as_ref().map(DisplayText::as_str),
        Chart::Callout(callout) => callout.title.as_ref().map(DisplayText::as_str),
        Chart::Table(table) => table.shared.title.as_ref().map(DisplayText::as_str),
        Chart::Pie(pie) | Chart::Donut(pie) => pie.radial.shared.title.as_ref().map(DisplayText::as_str),
        Chart::Scatter(scatter) => scatter.cartesian.shared.title.as_ref().map(DisplayText::as_str),
        Chart::Bar(bar) | Chart::Histogram(bar) | Chart::Funnel(bar) => bar.cartesian.shared.title.as_ref().map(DisplayText::as_str),
        Chart::Line(line) => line.cartesian.shared.title.as_ref().map(DisplayText::as_str),
        Chart::Heatmap(heatmap) => heatmap.cartesian.shared.title.as_ref().map(DisplayText::as_str),
        Chart::SparkBar(spark) => spark.shared.title.as_ref().map(DisplayText::as_str),
        _ => None,
    }
}

/// A failed chart's authored title (a KPI's label, a callout's title), filled from the board's
/// variables alone as production fills it (`title_band.py::failed_title_text`): none when it has
/// none, and none when filling it fails (it reads a query result), because the card reports the
/// failure and raw template text is never drawn. A construct the engine does not fill stays the
/// chart's refusal, as a healthy chart's title does.
pub fn title(id: &board_model::ids::ChartId, chart: &Chart, run: &crate::run::RunResult) -> Result<Option<String>, Diagnostic> {
    let authored = authored_title(chart);
    let Some(text) = authored.filter(|text| !text.is_empty()) else { return Ok(None) };
    match crate::display_text::render_text_in(text, &run.variables, &run.builtins, &IndexMap::new(), &Default::default(), &IndexMap::new()) {
        Ok(filled) => {
            let chunks = crate::display_text::text_chunks(text, &run.variables, &run.builtins, &IndexMap::new(), &Default::default(), &IndexMap::new())?;
            run.env.record(crate::run::Ledger::FailedTitle(id.clone()), chunks);
            Ok(Some(filled).filter(|filled| !filled.is_empty()))
        }
        Err(refusal) if refusal.code == codes::ERR_ENGINE_REFUSED.id => Err(refusal),
        Err(_) => Ok(None),
    }
}

/// The title face a failed chart draws in over `scope` (`own_title_fonts`): the scope's `charts.title`
/// with each leaf taken from the chart's own tier, then its family's, their named fonts expanded. A
/// donut's title (which tier a donut's own or family title merges from is not walked) is refused by name.
pub fn title_style(chart: &Chart, own: &Patch<Style>, scope: &Style, public_id: &str) -> Result<ChartTitleStyle, Diagnostic> {
    let charts = &scope.charts;
    let (own_title, family_title) = match chart {
        Chart::Table(_) => (set(&own.charts.table.titled.title), charts.table.titled.title.as_ref()),
        Chart::Pie(_) => (set(&own.charts.pie.titled.title), charts.pie.titled.title.as_ref()),
        Chart::Bar(_) | Chart::Funnel(_) => (set(&own.charts.bar.cartesian.titled.title), charts.bar.cartesian.titled.title.as_ref()),
        // `family_slots!` folds a histogram's own style into `charts.bar`.
        Chart::Histogram(_) => (set(&own.charts.bar.cartesian.titled.title), charts.histogram.cartesian.titled.title.as_ref()),
        Chart::Line(_) => (set(&own.charts.line.cartesian.titled.title), charts.line.cartesian.titled.title.as_ref()),
        Chart::Scatter(_) => (set(&own.charts.scatter.cartesian.titled.title), charts.scatter.cartesian.titled.title.as_ref()),
        Chart::Heatmap(_) => (set(&own.charts.heatmap.cartesian.titled.title), charts.heatmap.cartesian.titled.title.as_ref()),
        Chart::Donut(_) => {
            let sets = !matches!(own.charts.pie.titled.title, Tri::Unset)
                || charts.pie.titled.title.is_some()
                || matches!(own.charts.donut.as_ref(), Tri::Value(d) if !matches!(d.titled.title, Tri::Unset))
                || charts.donut.as_ref().is_some_and(|d| !matches!(d.titled.title, Tri::Unset));
            if sets {
                return Err(Diagnostic::refused(refuse!("a failed chart whose own or family style sets its title is not supported")));
            }
            (None, None)
        }
        _ => (None, None),
    };
    let tiers = Tiers { own: Tier { title: own_title, ..Tier::default() }, family: Tier { title: family_title, ..Tier::default() }, charts };
    let (own_at, family_at) = (format!("charts.{public_id}.style.title"), format!("style.charts.{}.title", crate::board::family(chart)));
    walked_title(&tiers, &scope.fonts, (&own_at, &family_at))?.ok_or_else(|| diag::err_internal("the total style ends every title walk"))
}
