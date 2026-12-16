//! The engine's predefined format tables, the one source: every Rust stage reads them here and
//! Python reads them through `_engine.predefined_formats`. A renamed or re-specced member is an
//! edit to this file alone; never copy a member's spec into a stage.

/// An engine d3 spec and the unit glued after the digits.
pub struct PredefinedSpec {
    pub name: &'static str,
    pub d3: &'static str,
    pub suffix: &'static str,
    /// Names a kind of value (an id, a rating, a coordinate) rather than a look, so another name may
    /// share its spec without the two being interchangeable.
    pub kind: bool,
}

/// The engine's d3 spec for each predefined number member; the natives bypass this table.
///
/// The SI members carry an explicit `.3` because d3's `s` type defaults to six significant digits and
/// `~` only trims trailing zeros: a bare `~s` renders 50752.9 as `50.7529K`, six significant figures
/// under a name that promises brevity. Three, not two: `.2~s` rounds 999 up to a false `1K`, and
/// prints 412K and 406K both as `410K`. `compact` is the deliberate two-figure exception: "1.2M" and
/// "45K" for a headline where the third digit is noise. `latitude` and `longitude` carry `~` so a
/// whole-degree axis tick reads `-122°`, not `-122.0000°`.
pub const PREDEFINED_SPECS: &[PredefinedSpec] = &[
    PredefinedSpec { name: "currency", d3: "$.3~s", suffix: "", kind: false },
    PredefinedSpec { name: "currency_whole", d3: "$,.0f", suffix: "", kind: false },
    PredefinedSpec { name: "currency_full", d3: "$,.2f", suffix: "", kind: false },
    PredefinedSpec { name: "currency_compact", d3: "$.3~s", suffix: "", kind: false },
    PredefinedSpec { name: "percent", d3: ".1%", suffix: "", kind: false },
    PredefinedSpec { name: "percent_whole", d3: ".0%", suffix: "", kind: false },
    PredefinedSpec { name: "percent_delta", d3: "+.1%", suffix: "", kind: false },
    PredefinedSpec { name: "integer", d3: ",.0f", suffix: "", kind: false },
    PredefinedSpec { name: "delta", d3: "+,d", suffix: "", kind: false },
    PredefinedSpec { name: "number", d3: ".3~s", suffix: "", kind: false },
    PredefinedSpec { name: "number_full", d3: ",~f", suffix: "", kind: false },
    PredefinedSpec { name: "compact", d3: ".2~s", suffix: "", kind: false },
    PredefinedSpec { name: "year", d3: "d", suffix: "", kind: false },
    PredefinedSpec { name: "id", d3: "d", suffix: "", kind: true },
    PredefinedSpec { name: "latitude", d3: ".4~f", suffix: "°", kind: true },
    PredefinedSpec { name: "longitude", d3: ".4~f", suffix: "°", kind: true },
    PredefinedSpec { name: "rating", d3: ".1f", suffix: "", kind: true },
];

/// The formats that bypass d3: the value is already in the caller's unit (whole-number percent, point
/// delta, seconds, bytes), where d3's `%` would multiply by 100.
pub const PREDEFINED_NATIVE: &[&str] = &[
    "percent_number",
    "percent_number_delta",
    "percentage_points_delta",
    "duration",
    "bytes",
];

/// The strftime spec each predefined time member stands for. The `date_<grain>` names carry none: they
/// mean the engine's own labels for that grain (`format_spec::GRAIN_NAMES`).
pub const PREDEFINED_TIME_SPECS: &[(&str, &str)] = &[
    ("date_short", "%-d %b %Y"),
    ("time_short", "%H:%M"),
];

/// Predefined SI members never print an SI prefix below 1: d3's milli (`m`) collides case-only with the
/// house million grammar, so $0.67 as "$670m" or 0.2 as "200m" reads as a magnitude. From the sub-unit
/// floor up to 1, the member falls back to this plain-digit sibling.
pub const PREDEFINED_SUB_UNIT_FALLBACK: &[(&str, &str)] = &[
    ("currency", "currency_full"),
    ("number", "number_full"),
    ("currency_compact", "currency_full"),
    ("compact", "number_full"),
];
