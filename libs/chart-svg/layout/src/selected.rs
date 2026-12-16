//! Sticky emphasis for click-to-filter. A chart whose `link:` is `?name={{ ch }}`
//! sets the board variable `name`; once that variable holds a value, the marks
//! keyed by that value (a category on a single-series bar, a pie's slice) keep their ink and every
//! other mark recedes: its fill, outline, label, and its series' legend entry and direct label
//! (`recede_of_series`) are
//! mixed toward the chart canvas to the theme's recede contrast, as the hover runtime mixes them
//! (`color-mix(in srgb, paint share, canvas)`, share solved per color), but baked into the SVG
//! so a PNG or PDF carries it. A receded mark's anchor is stamped
//! `data-dbt-receded`, which the hover runtime reads to put hover on top.
//!
//! A mark is selected iff its own href is the link law applied to the variable's value, so
//! the guard, the value and every mark read one law. A link keyed by anything else (a multi-series
//! bar's category) selects nothing. An area recedes only its series' legend entries and names; lines and
//! scatter points never recede: too thin to read statically.
//!
//! The one copy of the law: every family reads it. What a caller
//! hands in is plain data (the held value, the recede, whether the color is a magnitude); what a legend
//! entry or an anchor is made of stays its own.

use std::cell::Cell;

use bind::links::expand_channels;
use board_model::primitives::link_setter;
use d3rs::color::{byte, format_hex, parse_color, parse_hex, Color};
use dbt_charts_color::{recede_share, wcag_contrast};
use scene::Attrs;

/// How far a receded mark's ink moves toward the canvas: until its WCAG contrast against it
/// is `contrast`, so a light and a dark canvas get the same separation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recede {
    canvas: (f64, f64, f64),
    contrast: f64,
}

impl Recede {
    /// The recede toward `canvas`, a `#rrggbb` the caller has already validated.
    pub fn new(canvas: &str, contrast: f64) -> Self {
        let (r, g, b) = parse_hex(canvas).expect("a chart's canvas is #rrggbb");
        Recede { canvas: (f64::from(r), f64::from(g), f64::from(b)), contrast }
    }

    /// `paint` mixed toward the canvas as a solid hex; `none`, a `url()` pattern and a
    /// translucent color have no solid ink to mix and pass through.
    pub fn paint(self, paint: &str) -> String {
        match parse_color(paint) {
            Some(color) if color.a == 1.0 => {
                let (r, g, b) = self.canvas;
                let hex = |(r, g, b): (f64, f64, f64)| format_hex(Color { r, g, b, a: 1.0 });
                let share = recede_share(&hex((color.r, color.g, color.b)), &hex(self.canvas), self.contrast)
                    .expect("both colors are #rrggbb");
                let mix = |mark: f64, ground: f64| share * mark + (1.0 - share) * ground;
                format_hex(Color { r: mix(color.r, r), g: mix(color.g, g), b: mix(color.b, b), a: 1.0 })
            }
            _ => paint.to_string(),
        }
    }

    /// `paint` at the contrast halfway between its own against the canvas and the receded one.
    pub fn halfway(self, paint: &str) -> String {
        let hex = |(r, g, b): (f64, f64, f64)| format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b));
        match parse_color(paint) {
            Some(color) if color.a == 1.0 => {
                let own = wcag_contrast(&hex((color.r, color.g, color.b)), &hex(self.canvas)).expect("both colors are #rrggbb");
                Recede { contrast: (own + self.contrast) / 2.0, ..self }.paint(paint)
            }
            _ => paint.to_string(),
        }
    }

    /// `attrs` with each of `names` that it paints receded, the paint it had kept as `data-dbt-rest-{name}`: a
    /// per-color mix cannot be undone, and the hover runtime lights the mark back up from its own color.
    pub fn recede_attrs(self, attrs: Attrs, names: &[&str]) -> Attrs {
        names.iter().fold(attrs.clone(), |receded, name| match attrs.get(name) {
            Some(rest) => receded.map_values(&[name], |paint| self.paint(paint)).set(format!("data-dbt-rest-{name}"), rest),
            None => receded,
        })
    }
}

/// The variable value a chart's marks are keyed by, if its link sets one that is held.
#[derive(Clone, Debug, Default)]
pub struct Selection {
    active: Option<Active>,
    series_link: Option<SeriesLink>,
}

/// A link of exactly `?name={{ color }}`: every legend entry sets `name` to its series, as the
/// series' marks do, and the entry the held value names clears it.
#[derive(Clone, Debug)]
struct SeriesLink {
    link: String,
    /// The href the held value's own entry would carry, `None` when nothing is held.
    held: Option<String>,
}

/// What a color legend entry links to: its series, or nothing once its series is the held one.
#[derive(Clone, Copy, Debug)]
pub struct LegendLink<'a> {
    link: &'a str,
    key: &'a str,
    clears: bool,
}

impl LegendLink<'_> {
    pub fn href(&self) -> String {
        if self.clears {
            let (name, _) = link_setter(self.link).expect("a series link sets one variable");
            return format!("?{name}=");
        }
        series_href(self.link, self.key)
    }
}

fn series_href(link: &str, series: &str) -> String {
    expand_channels(link, |_| Ok::<_, std::convert::Infallible>(series.to_string())).expect("the channel value is infallible")
}

impl SeriesLink {
    fn of<E>(link: Option<&str>, keys: &[(&str, &str)], held: impl Fn(&str) -> Result<Option<String>, E>) -> Result<Option<Self>, E> {
        let Some(link) = link else { return Ok(None) };
        let Some((name, "color")) = link_setter(link) else { return Ok(None) };
        if !keys.iter().any(|(key, _)| *key == "color") {
            return Ok(None);
        }
        let held = held(name)?.map(|value| series_href(link, &value));
        Ok(Some(SeriesLink { link: link.to_string(), held }))
    }
}

#[derive(Clone, Debug)]
struct Active {
    /// The chart's link template and the channel its one placeholder names.
    link: String,
    channel: String,
    /// The href a mark carries when it is the one the variable names: the link law
    /// applied to the variable's own value, so a mark is selected iff its own href is this.
    href: String,
    recede: Recede,
}

impl Selection {
    /// The selection a chart's `link` makes over the variable it sets. Whether a drawn mark carries it is learned
    /// from the marks themselves ([`settled`]), so a facet panel with none of the selected data recedes like
    /// the rest. `keys` pairs each channel whose marks may be selected with the data field it reads; the link
    /// must set its variable from one. `held` reads a variable's value as a link writes it, `None` when it
    /// holds nothing; `recede` is asked only once a value is held, and `None` is a theme with no visible
    /// hover emphasis. A `magnitude_colored` chart's color names no series, so nothing recedes.
    pub fn of<E>(
        link: Option<&str>,
        keys: &[(&str, &str)],
        magnitude_colored: bool,
        held: impl Fn(&str) -> Result<Option<String>, E>,
        recede: impl FnOnce() -> Result<Option<Recede>, E>,
    ) -> Result<Self, E> {
        let series_link = SeriesLink::of(link, keys, &held)?;
        Ok(Selection { active: Self::active(link, keys, magnitude_colored, held, recede)?, series_link })
    }

    /// A chart whose marks never recede (a line): its legend entries still set the variable.
    pub fn linking<E>(link: Option<&str>, keys: &[(&str, &str)], held: impl Fn(&str) -> Result<Option<String>, E>) -> Result<Self, E> {
        Ok(Selection { active: None, series_link: SeriesLink::of(link, keys, held)? })
    }

    fn active<E>(
        link: Option<&str>,
        keys: &[(&str, &str)],
        magnitude_colored: bool,
        held: impl Fn(&str) -> Result<Option<String>, E>,
        recede: impl FnOnce() -> Result<Option<Recede>, E>,
    ) -> Result<Option<Active>, E> {
        let Some(link) = link else { return Ok(None) };
        let Some((name, channel)) = link_setter(link) else { return Ok(None) };
        if !keys.iter().any(|(key, _)| *key == channel) || PROBE.get().off || magnitude_colored {
            return Ok(None);
        }
        let Some(value) = held(name)? else { return Ok(None) };
        let Some(recede) = recede()? else { return Ok(None) };
        PROBE.set(Probe { active: true, ..PROBE.get() });
        Ok(Some(Active { link: link.to_string(), channel: channel.to_string(), href: series_href(link, &value), recede }))
    }

    /// How a mark linking to `href` recedes, `None` when it is the selected one, unlinked, or nothing is selected.
    pub fn recede_of(&self, href: Option<&str>) -> Option<Recede> {
        let active = self.active.as_ref()?;
        let recede = Self::recede_href(active, href?);
        if recede.is_none() {
            PROBE.set(Probe { matched: true, ..PROBE.get() });
        }
        recede
    }

    fn recede_href(active: &Active, href: &str) -> Option<Recede> {
        (href != active.href).then_some(active.recede)
    }

    /// How the legend entry or direct label naming `series` recedes: as the series' own marks do,
    /// by the same link law. Only a link keyed by color names a series. Whether a mark carries the
    /// selection is the marks' to say, so this never settles it.
    pub fn recede_of_series(&self, series: &str) -> Option<Recede> {
        let active = self.active.as_ref().filter(|active| active.channel == "color")?;
        Self::recede_href(active, &series_href(&active.link, series))
    }

    /// What clicking the legend entry of `series` does, `None` when the chart's link sets no variable from its color.
    pub fn legend_link<'a>(&'a self, series: &'a str) -> Option<LegendLink<'a>> {
        let series_link = self.series_link.as_ref()?;
        let clears = series_link.held.as_deref() == Some(series_href(&series_link.link, series).as_str());
        Some(LegendLink { link: &series_link.link, key: series, clears })
    }
}

/// `paint` as a mark that recedes by `recede` draws it.
pub fn ink(recede: Option<Recede>, paint: &str) -> String {
    recede.map_or_else(|| paint.to_string(), |recede| recede.paint(paint))
}

/// What the marks of the chart being drawn have said about its selection.
#[derive(Clone, Copy, Default)]
struct Probe {
    /// A selection was built.
    active: bool,
    /// A drawn mark carries the selected value.
    matched: bool,
    /// Draw as if no variable were held.
    off: bool,
}

thread_local! {
    static PROBE: Cell<Probe> = const { Cell::new(Probe { active: false, matched: false, off: false }) };
}

/// `draw`, then once more with no selection if it built one that no drawn mark carries (a stale
/// value, or a mark the family never draws): the chart is then as authored, never washed out.
/// The marks are the one source, so every panel of a facet answers together.
pub fn settled<T, E>(draw: impl Fn() -> Result<T, E>) -> Result<T, E> {
    let outer = PROBE.replace(Probe::default());
    let mut drawn = draw();
    let probe = PROBE.get();
    if drawn.is_ok() && probe.active && !probe.matched {
        PROBE.set(Probe { off: true, ..Probe::default() });
        drawn = draw();
    }
    PROBE.set(outer);
    drawn
}
