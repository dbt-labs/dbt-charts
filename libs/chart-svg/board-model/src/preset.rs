//! Daterange presets: the names a daterange value may hold instead of two dates
//! (`template/daterange.py::parse_daterange_preset`), the one grammar normalize resolves to a window
//! and bind labels a button with.

pub const GRAMMAR: &str = "today, yesterday, last_<N>_<unit>, previous_<N>_<unit>, \
before_previous_<N>_<unit>, trailing_<N>_<unit>, this_<unit>, <unit>_to_date, all_time (units: \
days, weeks, months, quarters, years, singular or plural; this_ and _to_date take week, month, \
quarter or year; fiscal_ may precede quarter or year except after trailing_, e.g. \
this_fiscal_quarter, last_4_fiscal_quarters)";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Today,
    Yesterday,
    Last,
    Previous,
    BeforePrevious,
    Trailing,
    This,
    ToDate,
    AllTime,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Unit {
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

impl Kind {
    /// The kind as the catalog and the grammar spell it.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Today => "today",
            Kind::Yesterday => "yesterday",
            Kind::Last => "last",
            Kind::Previous => "previous",
            Kind::BeforePrevious => "before_previous",
            Kind::Trailing => "trailing",
            Kind::This => "this",
            Kind::ToDate => "to_date",
            Kind::AllTime => "all_time",
        }
    }
}

impl Unit {
    /// The singular unit name of the grammar and the catalog.
    pub fn name(self) -> &'static str {
        match self {
            Unit::Day => "day",
            Unit::Week => "week",
            Unit::Month => "month",
            Unit::Quarter => "quarter",
            Unit::Year => "year",
        }
    }

    pub fn months(self) -> i64 {
        match self {
            Unit::Quarter => 3,
            Unit::Year => 12,
            _ => 1,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Preset {
    pub kind: Kind,
    pub unit: Unit,
    pub n: i64,
    pub fiscal: bool,
}

const UNITS: [(&str, Unit); 5] = [
    ("day", Unit::Day),
    ("week", Unit::Week),
    ("month", Unit::Month),
    ("quarter", Unit::Quarter),
    ("year", Unit::Year),
];

/// `unit`, or with `plural` its `unit` + `s`.
fn unit_of(text: &str, plural: bool) -> Option<Unit> {
    UNITS.iter().find_map(|&(name, unit)| {
        let whole = text == name || (plural && text.strip_prefix(name) == Some("s"));
        whole.then_some(unit)
    })
}

/// The rest of `this_` and of `_to_date`: `[fiscal_]` and a unit from week up.
fn calendar_unit(text: &str) -> Option<(Unit, bool)> {
    let (fiscal, unit) = match text.strip_prefix("fiscal_") {
        Some(unit) => (true, unit),
        None => (false, text),
    };
    let unit = unit_of(unit, false).filter(|u| *u != Unit::Day)?;
    (!fiscal || matches!(unit, Unit::Quarter | Unit::Year)).then_some((unit, fiscal))
}

/// The rest of `last_`, `previous_`, `before_previous_` and `trailing_`: `<N>_[fiscal_]<unit>[s]`.
/// `trailing_` ends today wherever a fiscal period opens, so it takes no `fiscal_`.
fn rolling(text: &str, kind: Kind) -> Option<Preset> {
    let (n, tail) = text.split_once('_')?;
    let mut digits = n.chars();
    let first_ok = digits.next().is_some_and(|c| ('1'..='9').contains(&c));
    if !first_ok || !digits.all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (fiscal, unit) = match tail.strip_prefix("fiscal_") {
        Some(unit) => (true, unit),
        None => (false, tail),
    };
    let unit = unit_of(unit, true)?;
    let allowed = !fiscal || (kind != Kind::Trailing && matches!(unit, Unit::Quarter | Unit::Year));
    allowed.then_some(Preset {
        kind,
        unit,
        n: n.parse().ok()?,
        fiscal,
    })
}

pub fn parse(name: &str) -> Option<Preset> {
    let calendar = |kind, (unit, fiscal)| Preset {
        kind,
        unit,
        n: 1,
        fiscal,
    };
    match name {
        "today" => return Some(calendar(Kind::Today, (Unit::Day, false))),
        "yesterday" => return Some(calendar(Kind::Yesterday, (Unit::Day, false))),
        "all_time" => return Some(calendar(Kind::AllTime, (Unit::Day, false))),
        _ => {}
    }
    if let Some(rest) = name.strip_prefix("before_previous_") {
        return rolling(rest, Kind::BeforePrevious);
    }
    if let Some(rest) = name.strip_prefix("previous_") {
        return rolling(rest, Kind::Previous);
    }
    if let Some(rest) = name.strip_prefix("last_") {
        return rolling(rest, Kind::Last);
    }
    if let Some(rest) = name.strip_prefix("trailing_") {
        return rolling(rest, Kind::Trailing);
    }
    if let Some(rest) = name.strip_prefix("this_") {
        return calendar_unit(rest).map(|u| calendar(Kind::This, u));
    }
    let rest = name.strip_suffix("_to_date")?;
    calendar_unit(rest).map(|u| calendar(Kind::ToDate, u))
}

/// What Python's `parse_daterange_preset` says of a name outside the grammar.
pub fn not_a_preset(name: &str) -> String {
    format!(
        "daterange value must be [start, end] or a preset ({GRAMMAR}), got {}",
        pyrepr::py_str_repr(name)
    )
}

pub fn refusal(name: &str) -> Option<String> {
    parse(name).is_none().then(|| not_a_preset(name))
}
