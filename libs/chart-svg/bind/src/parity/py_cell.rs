//! The Python objects `label_data.prepare_label_data` holds in a `where`'s scope, which
//! `result_codec.decode_cell` restores from a column's declared type: `Decimal`, `date`,
//! `datetime`, `time`, `bytes`, and the `dict`/`list` of a JSON, struct or list column. Each is a
//! [`Cell`] that answers the operations a `where` applies as CPython does: `str`/`repr`,
//! truth, `==`, ordering, `in` and `float()`. [`compare`] is the one entry for a comparison
//! operator; a pair of plain scalars is [`py_order`]'s.
//!
//! The engine is handed the wire (`rows_wire.dataset_wire`), not `result_codec`'s document: a
//! `Decimal` is its tagged `str`, a date or datetime its ISO text, a time its `str`, bytes the
//! `str(bytes)` repr. [`decode`] reads each back by the declared type. A cell the wire loses (a
//! decimal nested in a list, a null that may stand for a non-finite float) is refused by name.

use std::cmp::Ordering::{self, Equal, Greater, Less};
use std::fmt;
use std::sync::Arc;

use column_types::{CellStep, CellTag, CellTags, ColumnType};
use minijinja::value::{Enumerator, Object, ObjectRepr, Value, ValueKind};
use serde_json::Value as Json;

use crate::parity::py_order;

/// Why a Python operation cannot produce a value.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// The exception the engine raises, as `<type>: <message>`.
    Raised(String),
    /// An operation this engine does not evaluate, named.
    Unmodeled(String),
}

fn type_error(message: String) -> Failure {
    Failure::Raised(format!("TypeError: {message}"))
}

/// A cell holding a Python object other than a scalar.
#[derive(Debug)]
pub enum Cell {
    Decimal(Decimal),
    Date(Date),
    Datetime(Stamp),
    Time(Time),
    /// A `timedelta`, in microseconds: what two dates or two datetimes subtract to.
    Delta(i128),
    Bytes(Vec<u8>),
    List(Vec<Value>),
    Dict(Vec<(String, Value)>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    year: u16,
    month: u8,
    day: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Time {
    hour: u8,
    minute: u8,
    second: u8,
    micro: u32,
}

/// A `datetime`: naive wall-clock time, or an instant in UTC (the `datetime_tz` column's restored
/// value).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    date: Date,
    time: Time,
    utc: bool,
}

/// A finite `Decimal` as `0.DIGITS x 10^point`, its `str` kept for printing.
#[derive(Debug, Clone)]
pub struct Decimal {
    text: String,
    negative: bool,
    /// Without leading or trailing zeros; empty for zero.
    digits: String,
    point: i64,
    /// `NaN`, `sNaN` or an infinity: printed, but compared and formatted by no rule here.
    non_finite: bool,
}

impl Decimal {
    /// `str(Decimal)` or Rust's `{:e}`: `[-]int[.frac][e[+-]exp]`.
    fn parse(text: &str) -> Result<Decimal, String> {
        let bad = || format!("a decimal cell {text:?} the engine cannot read");
        let (negative, unsigned) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
            Some((m, e)) => (m, e.parse::<i64>().map_err(|_| bad())?),
            None => (unsigned, 0),
        };
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let all = format!("{whole}{fraction}");
        if whole.is_empty() && fraction.is_empty() || !all.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        let leading = all.len() - all.trim_start_matches('0').len();
        let digits = all.trim_matches('0').to_string();
        let point = whole.len() as i64 - leading as i64 + exponent;
        Ok(Decimal { text: text.to_string(), negative, digits, point, non_finite: false })
    }

    /// The `str` of a non-finite Decimal (`NaN`, `sNaN`, `Infinity`, `-Infinity`).
    fn non_finite(text: &str) -> Decimal {
        Decimal { text: text.to_string(), negative: false, digits: String::new(), point: 0, non_finite: true }
    }

    /// A finite float, exactly (a float is a dyadic rational: 800 digits hold any).
    fn from_float(x: f64) -> Decimal {
        Decimal::parse(&format!("{x:.800e}")).expect("Rust prints a finite float as digits")
    }

    fn is_zero(&self) -> bool {
        self.digits.is_empty()
    }

    fn cmp(&self, other: &Decimal) -> Ordering {
        match (self.is_zero(), other.is_zero()) {
            (true, true) => Equal,
            (true, false) => if other.negative { Greater } else { Less },
            (false, true) => if self.negative { Less } else { Greater },
            (false, false) if self.negative != other.negative => if self.negative { Less } else { Greater },
            (false, false) => {
                let magnitude = self.point.cmp(&other.point).then_with(|| self.digits.cmp(&other.digits));
                if self.negative { magnitude.reverse() } else { magnitude }
            }
        }
    }

    fn to_float(&self) -> f64 {
        self.text.parse().expect("a decimal's text is a float's")
    }
}

/// What CPython raises for a comparison a NaN `Decimal` cannot answer, as `<type>: <message>`.
pub const INVALID_OPERATION: &str = "InvalidOperation: [<class 'decimal.InvalidOperation'>]";

/// A number a `Decimal` meets: a bool or int exactly, a float by value.
enum Num {
    Finite(Decimal),
    Infinite { negative: bool },
    Nan,
}

fn number(value: &Value) -> Option<Num> {
    match value.kind() {
        ValueKind::Bool => Some(Num::Finite(Decimal::parse(if value.is_true() { "1" } else { "0" }).ok()?)),
        ValueKind::Number if value.is_integer() => Decimal::parse(&value.to_string()).ok().map(Num::Finite),
        ValueKind::Number => Some(match f64::try_from(value.clone()).ok()? {
            x if x.is_nan() => Num::Nan,
            x if x.is_infinite() => Num::Infinite { negative: x < 0.0 },
            x => Num::Finite(Decimal::from_float(x)),
        }),
        _ => None,
    }
}

/// The `Decimal` whose `str` is `text`.
pub fn decimal_value(text: &str) -> Value {
    Value::from_object(Cell::Decimal(Decimal::parse(text).expect("a Decimal result prints as a Decimal reads")))
}

/// A `timedelta` of `micros` microseconds.
pub fn delta_value(micros: i128) -> Value {
    Value::from_object(Cell::Delta(micros))
}

/// A `bytes` value.
pub fn bytes_value(bytes: Vec<u8>) -> Value {
    Value::from_object(Cell::Bytes(bytes))
}

/// What a cell is to arithmetic: the instant a date or datetime stands for, counted from `0001-01-01`.
pub enum Instant {
    /// A `date`, in days.
    Date(i64),
    /// A `datetime`, in microseconds, and whether it carries a zone.
    Datetime { micros: i128, aware: bool },
}

impl Cell {
    pub fn instant(&self) -> Option<Instant> {
        match self {
            Cell::Date(d) => Some(Instant::Date(d.ordinal())),
            Cell::Datetime(s) => Some(Instant::Datetime { micros: i128::from(s.date.ordinal()) * MICROS_PER_DAY + s.time.micros_of_day(), aware: s.utc }),
            _ => None,
        }
    }

    pub fn decimal_text_any(&self) -> Option<&str> {
        match self {
            Cell::Decimal(d) if !d.non_finite => Some(&d.text),
            _ => None,
        }
    }

    pub fn bytes(&self) -> Option<&[u8]> {
        match self {
            Cell::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    pub fn delta(&self) -> Option<i128> {
        match self {
            Cell::Delta(micros) => Some(*micros),
            _ => None,
        }
    }

    pub fn list(&self) -> Option<&[Value]> {
        match self {
            Cell::List(items) => Some(items),
            _ => None,
        }
    }
}

pub fn cell(value: &Value) -> Option<&Cell> {
    value.downcast_object_ref::<Cell>()
}

const MICROS_PER_DAY: i128 = 86_400_000_000;

impl Object for Cell {
    // A list is a sequence and a dict a mapping to every filter and loop that reads one as Python does.
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        match &**self {
            // An iterable, not a `Seq`: minijinja turns a whole-number float key into an index before a `Seq`'s
            // `get_value`, where Python raises, and hands an iterable's the key as written (then still falls back
            // to `nth` after a `None`, so a read is refused by the recorded `unanswered_read`, not by the `None`).
            // Its `is sequence` is display text's own test.
            Cell::List(_) => ObjectRepr::Iterable,
            Cell::Dict(_) => ObjectRepr::Map,
            _ => ObjectRepr::Plain,
        }
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        match &**self {
            Cell::List(items) => Enumerator::Seq(items.len()),
            Cell::Dict(pairs) => Enumerator::Values(pairs.iter().map(|(key, _)| Value::from(key.as_str())).collect()),
            _ => Enumerator::NonEnumerable,
        }
    }

    fn render(self: &Arc<Self>, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.py_str())
    }

    fn is_true(self: &Arc<Self>) -> bool {
        match &**self {
            Cell::Decimal(d) => d.non_finite || !d.is_zero(),
            Cell::Bytes(b) => !b.is_empty(),
            Cell::List(items) => !items.is_empty(),
            Cell::Dict(pairs) => !pairs.is_empty(),
            Cell::Date(_) | Cell::Datetime(_) | Cell::Time(_) => true,
            Cell::Delta(micros) => *micros != 0,
        }
    }

    fn call_method(self: &Arc<Self>, _state: &minijinja::State, method: &str, args: &[Value]) -> Result<Value, minijinja::Error> {
        match (&**self, method, args) {
            (Cell::Delta(micros), "total_seconds", []) => Ok(Value::from(*micros as f64 / 1e6)),
            _ => Err(minijinja::Error::from(minijinja::ErrorKind::UnknownMethod)),
        }
    }

    fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
        match &**self {
            // Jinja2's `getattr` answers a dict's method before its item: the key is not read. A method is no
            // value a `Cell` holds, so a read of one is recorded like a typed cell's.
            Cell::Dict(pairs) => match key.as_str() {
                Some(name) if DICT_ATTRIBUTES.contains(&name) => Self::unanswered(self),
                name => name.and_then(|name| pairs.iter().find(|(k, _)| k == name)).map(|(_, v)| v.clone()),
            },
            Cell::List(items) => match key.as_i64().filter(|_| key.is_integer()) {
                Some(i) => usize::try_from(if i < 0 { i + items.len() as i64 } else { i }).ok().and_then(|i| items.get(i)).cloned(),
                None => Self::unanswered(self),
            },
            Cell::Delta(micros) => match key.as_str() {
                Some("days") => Some(Value::from(micros.div_euclid(MICROS_PER_DAY) as i64)),
                Some("seconds") => Some(Value::from((micros.rem_euclid(MICROS_PER_DAY) / 1_000_000) as i64)),
                Some("microseconds") => Some(Value::from((micros.rem_euclid(1_000_000)) as i64)),
                _ => Self::unanswered(self),
            },
            // Python answers a date's `year` or a Decimal's `real`, which a `Cell` cannot: the read is recorded
            // and the evaluation refused, wherever the receiver sits (`days[0].year`, `(a or d).year`).
            other => Self::unanswered(other),
        }
    }
}

thread_local! {
    static UNANSWERED: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// The type of the last cell an attribute or item was read off that has none to answer (a date, a Decimal,
/// bytes), cleared by this call: read it before and after an evaluation to know whether it asked.
pub fn unanswered_read() -> Option<&'static str> {
    UNANSWERED.with(std::cell::Cell::take)
}

/// What `dir({})` names, which `getattr` finds before any key.
const DICT_ATTRIBUTES: [&str; 11] = ["clear", "copy", "fromkeys", "get", "items", "keys", "pop", "popitem", "setdefault", "update", "values"];

impl Cell {
    fn unanswered(&self) -> Option<Value> {
        UNANSWERED.with(|read| read.set(Some(self.py_type())));
        None
    }

    /// `type(cell).__name__` as a `TypeError` names it.
    pub fn py_type(&self) -> &'static str {
        match self {
            Cell::Decimal(_) => "decimal.Decimal",
            Cell::Date(_) => "datetime.date",
            Cell::Datetime(_) => "datetime.datetime",
            Cell::Time(_) => "datetime.time",
            Cell::Delta(_) => "datetime.timedelta",
            Cell::Bytes(_) => "bytes",
            Cell::List(_) => "list",
            Cell::Dict(_) => "dict",
        }
    }

    /// A date or datetime as the wire writes it (`isoformat`) with the type that declares it, which
    /// the table-cell formats read.
    pub fn temporal_wire(&self) -> Option<(String, ColumnType)> {
        match self {
            Cell::Date(d) => Some((d.iso(), ColumnType::Date)),
            Cell::Datetime(s) if s.utc => Some((format!("{}T{}+00:00", s.date.iso(), s.time.iso()), ColumnType::DatetimeTz)),
            Cell::Datetime(s) => Some((format!("{}T{}", s.date.iso(), s.time.iso()), ColumnType::Datetime)),
            _ => None,
        }
    }

    /// A `Decimal`'s `str`, which the table-cell formats read as the number it spells.
    pub fn decimal_text(&self) -> Option<&str> {
        match self {
            Cell::Decimal(d) => Some(&d.text),
            _ => None,
        }
    }

    /// `str(cell)`.
    pub fn py_str(&self) -> String {
        match self {
            Cell::Decimal(d) => d.text.clone(),
            Cell::Date(d) => d.iso(),
            Cell::Time(t) => t.iso(),
            Cell::Delta(micros) => delta_str(*micros),
            Cell::Datetime(s) => format!("{} {}{}", s.date.iso(), s.time.iso(), if s.utc { "+00:00" } else { "" }),
            _ => self.py_repr(),
        }
    }

    /// `repr(cell)`.
    pub fn py_repr(&self) -> String {
        match self {
            Cell::Decimal(d) => format!("Decimal('{}')", d.text),
            Cell::Date(d) => format!("datetime.date({}, {}, {})", d.year, d.month, d.day),
            Cell::Time(t) => format!("datetime.time({})", t.args()),
            Cell::Delta(micros) => delta_repr(*micros),
            Cell::Datetime(s) => {
                let zone = if s.utc { ", tzinfo=datetime.timezone.utc" } else { "" };
                format!("datetime.datetime({}, {}, {}, {}{zone})", s.date.year, s.date.month, s.date.day, s.time.args())
            }
            Cell::Bytes(bytes) => bytes_repr(bytes),
            Cell::List(items) => format!("[{}]", items.iter().map(repr).collect::<Vec<_>>().join(", ")),
            Cell::Dict(pairs) => {
                let shown: Vec<_> = pairs.iter().map(|(k, v)| format!("{}: {}", pyrepr::py_str_repr(k), repr(v))).collect();
                format!("{{{}}}", shown.join(", "))
            }
        }
    }

    /// `float(cell)`: a `Decimal` converts; bytes are read as text; anything else is a `TypeError`.
    pub fn py_float(&self) -> Result<f64, Failure> {
        match self {
            Cell::Decimal(d) if d.non_finite => Err(Failure::Unmodeled(format!("`format` of the non-finite Decimal {}", d.text))),
            Cell::Decimal(d) => Ok(d.to_float()),
            // CPython reads bytes as ASCII number text: no Unicode digit or space.
            Cell::Bytes(bytes) => match std::str::from_utf8(bytes).ok().filter(|text| text.is_ascii()).and_then(crate::display_text::python_float) {
                Some(_) => Err(Failure::Unmodeled("`format` of bytes `float` reads".to_string())),
                None => Err(Failure::Raised(format!("ValueError: could not convert string to float: {}", bytes_repr(bytes)))),
            },
            other => Err(type_error(format!("float() argument must be a string or a real number, not '{}'", other.py_type()))),
        }
    }
}

impl Date {
    /// Days since `0001-01-01` (`date.toordinal() - 1`), by the proleptic Gregorian calendar.
    fn ordinal(&self) -> i64 {
        let (y, m, d) = (i64::from(self.year), i64::from(self.month), i64::from(self.day));
        let y = if m <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 306
    }

    fn iso(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    fn parse(text: &str) -> Result<Date, String> {
        match d3rs::calendar::parse_ymd(text) {
            Some((year, month, day)) if year >= 1 => Ok(Date { year: year as u16, month, day }),
            _ => Err(format!("a date cell {text:?} the engine cannot read")),
        }
    }
}

impl Time {
    fn micros_of_day(&self) -> i128 {
        ((i128::from(self.hour) * 60 + i128::from(self.minute)) * 60 + i128::from(self.second)) * 1_000_000 + i128::from(self.micro)
    }

    fn iso(&self) -> String {
        let micro = if self.micro == 0 { String::new() } else { format!(".{:06}", self.micro) };
        format!("{:02}:{:02}:{:02}{micro}", self.hour, self.minute, self.second)
    }

    /// The arguments `repr` shows: seconds and microseconds only when they are not zero.
    fn args(&self) -> String {
        match (self.second, self.micro) {
            (0, 0) => format!("{}, {}", self.hour, self.minute),
            (s, 0) => format!("{}, {}, {s}", self.hour, self.minute),
            (s, us) => format!("{}, {}, {s}, {us}", self.hour, self.minute),
        }
    }

    fn parse(text: &str) -> Result<Time, String> {
        let bad = || format!("a time cell {text:?} the engine cannot read");
        let (clock, fraction) = text.split_once('.').map_or((text, None), |(c, f)| (c, Some(f)));
        let b = clock.as_bytes();
        if b.len() != 8 || b[2] != b':' || b[5] != b':' || !b.iter().enumerate().all(|(i, c)| i == 2 || i == 5 || c.is_ascii_digit()) {
            return Err(bad());
        }
        let micro = match fraction {
            None => 0,
            Some(f) if f.len() == 6 && f.bytes().all(|c| c.is_ascii_digit()) => f.parse().map_err(|_| bad())?,
            Some(_) => return Err(bad()),
        };
        let field = |range: std::ops::Range<usize>| clock[range].parse::<u8>().map_err(|_| bad());
        let time = Time { hour: field(0..2)?, minute: field(3..5)?, second: field(6..8)?, micro };
        if time.hour > 23 || time.minute > 59 || time.second > 59 {
            return Err(bad());
        }
        Ok(time)
    }
}

impl Stamp {
    fn parse(text: &str, utc: bool) -> Result<Stamp, String> {
        let bad = || format!("a datetime cell {text:?} the engine cannot read");
        let local = if utc { text.strip_suffix("+00:00").ok_or_else(|| format!("a datetime_tz cell {text:?} that is not in UTC")) } else { Ok(text) }?;
        let (date, time) = local.split_once('T').ok_or_else(bad)?;
        Ok(Stamp { date: Date::parse(date)?, time: Time::parse(time)?, utc })
    }
}

/// `str(timedelta)`: `[N day[s], ]H:MM:SS[.ffffff]`, the days floored so the clock part is never negative.
fn delta_str(micros: i128) -> String {
    let days = micros.div_euclid(MICROS_PER_DAY);
    let rest = micros.rem_euclid(MICROS_PER_DAY);
    let (seconds, micro) = (rest / 1_000_000, rest % 1_000_000);
    let clock = format!("{}:{:02}:{:02}{}", seconds / 3600, seconds / 60 % 60, seconds % 60, if micro == 0 { String::new() } else { format!(".{micro:06}") });
    match days {
        0 => clock,
        1 | -1 => format!("{days} day, {clock}"),
        _ => format!("{days} days, {clock}"),
    }
}

/// `repr(timedelta)`: the nonzero fields of `(days, seconds, microseconds)`, or `0`.
fn delta_repr(micros: i128) -> String {
    let rest = micros.rem_euclid(MICROS_PER_DAY);
    let fields = [("days", micros.div_euclid(MICROS_PER_DAY)), ("seconds", rest / 1_000_000), ("microseconds", rest % 1_000_000)];
    let shown: Vec<String> = fields.iter().filter(|(_, n)| *n != 0).map(|(name, n)| format!("{name}={n}")).collect();
    format!("datetime.timedelta({})", if shown.is_empty() { "0".to_string() } else { shown.join(", ") })
}

/// `repr(bytes)`: the quote Python picks, and its escapes.
fn bytes_repr(bytes: &[u8]) -> String {
    let quote = if bytes.contains(&b'\'') && !bytes.contains(&b'"') { '"' } else { '\'' };
    let mut out = format!("b{quote}");
    for &b in bytes {
        match b {
            b'\\' => out.push_str("\\\\"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b if b as char == quote => {
                out.push('\\');
                out.push(quote);
            }
            0x20..=0x7e => out.push(b as char),
            b => out.push_str(&format!("\\x{b:02x}")),
        }
    }
    out.push(quote);
    out
}

/// `repr(value)` of a scalar or a cell.
pub fn repr(value: &Value) -> String {
    if let Some(cell) = cell(value) {
        return cell.py_repr();
    }
    match value.kind() {
        ValueKind::String => pyrepr::py_str_repr(value.as_str().unwrap_or_default()),
        _ => py_order::py_str(value).expect("a cell's items are scalars or cells"),
    }
}

/// `type(value).__name__`, or `None` for a value with no single Python type here (a list or dict
/// literal is a list or tuple, a dict or a set).
pub fn py_type(value: &Value) -> Option<&'static str> {
    if let Some(cell) = cell(value) {
        return Some(cell.py_type());
    }
    if value.downcast_object_ref::<crate::display_text::QueryRow>().is_some() {
        return Some("QueryRow");
    }
    match value.kind() {
        ValueKind::None => Some("NoneType"),
        ValueKind::Bool => Some("bool"),
        ValueKind::String => Some("str"),
        ValueKind::Number if value.is_integer() => Some("int"),
        ValueKind::Number => Some("float"),
        _ => None,
    }
}

fn named(value: &Value, what: &str) -> Result<&'static str, Failure> {
    py_type(value).ok_or_else(|| Failure::Unmodeled(format!("{what} a list, tuple, dict or set literal")))
}

/// A cell the wire cannot carry faithfully: reading it is a named refusal, whatever the cell is
/// read for.
#[derive(Debug)]
pub struct Unreadable(pub String);

impl Object for Unreadable {
    fn render(self: &Arc<Self>, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// [`decode`]'s cell, or an [`Unreadable`] saying why it cannot be.
pub fn cell_value(cell: &Json, declared: &ColumnType, tags: Option<&CellTags>) -> Value {
    decode(cell, declared, tags).unwrap_or_else(|why| Value::from_object(Unreadable(why)))
}

/// A cell as the scope holds it: by the column's declared type, from the wire's JSON and the tags the wire put
/// on each Decimal or non-finite value in it.
pub fn decode(cell: &Json, declared: &ColumnType, tags: Option<&CellTags>) -> Result<Value, String> {
    decode_at(cell, declared, tags, &mut Vec::new())
}

/// The value a non-finite tag stands for: its text is the value's `str`, which tells a float from a `Decimal`.
fn non_finite_value(tag: &CellTag) -> Value {
    match tag.non_finite {
        Some(x) if matches!(tag.text.as_str(), "nan" | "inf" | "-inf") => Value::from(x),
        _ => Value::from_object(Cell::Decimal(Decimal::non_finite(&tag.text))),
    }
}

/// [`decode`] of the value at `path` in the cell.
fn decode_at(cell: &Json, declared: &ColumnType, tags: Option<&CellTags>, path: &mut Vec<CellStep>) -> Result<Value, String> {
    let tag = tags.and_then(|tags| tags.at(path));
    // The wire tags a non-finite value under any declared type.
    if let Some(tag) = tag.filter(|tag| tag.non_finite.is_some()) {
        return Ok(non_finite_value(tag));
    }
    let object = |cell: Cell| Value::from_object(cell);
    let text = |what: &str| cell.as_str().ok_or_else(|| format!("a {what} cell that is not text"));
    Ok(match (cell, declared) {
        (Json::Null, _) => Value::from(()),
        (Json::Number(n), ColumnType::Float) => n.as_f64().map(Value::from).ok_or_else(|| format!("a float cell {n} out of range"))?,
        (Json::Number(_), ColumnType::Integer) if let Some(tag) = tag => big_int(&tag.text)?,
        (Json::Number(_), ColumnType::Decimal) => {
            let tag = tag.ok_or("a decimal cell the wire carried without its text")?;
            object(Cell::Decimal(Decimal::parse(&tag.text)?))
        }
        (_, ColumnType::String | ColumnType::Integer | ColumnType::Float | ColumnType::Boolean) => scalar(cell)?,
        (_, ColumnType::Date) => object(Cell::Date(Date::parse(text("date")?)?)),
        (_, ColumnType::Datetime) => object(Cell::Datetime(Stamp::parse(text("datetime")?, false)?)),
        (_, ColumnType::DatetimeTz) => object(Cell::Datetime(Stamp::parse(text("datetime_tz")?, true)?)),
        (_, ColumnType::Time) => object(Cell::Time(Time::parse(text("time")?)?)),
        (_, ColumnType::Bytes) => object(Cell::Bytes(parse_bytes_repr(text("bytes")?)?)),
        (_, ColumnType::Json) => json(cell, tags, path)?,
        (Json::Array(items), ColumnType::List(element)) => {
            let mut decoded = Vec::with_capacity(items.len());
            for (at, item) in items.iter().enumerate() {
                path.push(CellStep::Item(at));
                decoded.push(decode_at(item, element, tags, path)?);
                path.pop();
            }
            object(Cell::List(decoded))
        }
        (Json::Object(fields), ColumnType::Struct(declared)) => {
            let mut pairs = Vec::with_capacity(fields.len());
            for (name, item) in fields {
                let (_, field) = declared.iter().find(|(n, _)| n == name).ok_or_else(|| format!("a struct field {name:?} it does not declare"))?;
                path.push(CellStep::Field(name.clone()));
                pairs.push((name.clone(), decode_at(item, field, tags, path)?));
                path.pop();
            }
            object(Cell::Dict(pairs))
        }
        (_, declared) => return Err(format!("a cell that is not the {declared} its column declares")),
    })
}

fn scalar(cell: &Json) -> Result<Value, String> {
    Ok(match cell {
        Json::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => Value::from(i),
            (None, Some(u)) => Value::from(u),
            // The wire tags an int past 64 bits (`decode_at`), so an untagged number past them is a float.
            _ => n.as_f64().map(Value::from).ok_or_else(|| format!("a number {n} out of range"))?,
        },
        other => Value::from_serialize(other),
    })
}

/// A JSON column's value at `path`: its leaves, `list`s and `dict`s, as the wire left them, a tagged non-finite
/// float read back (`decode_cells` does not read a Decimal marker inside a JSON cell, which holds no Decimal, so an
/// object of the user's shaped like one stays theirs).
fn json(cell: &Json, tags: Option<&CellTags>, path: &mut Vec<CellStep>) -> Result<Value, String> {
    if let Some(tag) = tags.and_then(|tags| tags.at(path)).filter(|tag| tag.non_finite.is_some()) {
        return Ok(non_finite_value(tag));
    }
    Ok(match cell {
        Json::Array(items) => {
            let mut decoded = Vec::with_capacity(items.len());
            for (at, item) in items.iter().enumerate() {
                path.push(CellStep::Item(at));
                decoded.push(json(item, tags, path)?);
                path.pop();
            }
            Value::from_object(Cell::List(decoded))
        }
        Json::Object(fields) => {
            let mut pairs = Vec::with_capacity(fields.len());
            for (name, item) in fields {
                path.push(CellStep::Field(name.clone()));
                pairs.push((name.clone(), json(item, tags, path)?));
                path.pop();
            }
            Value::from_object(Cell::Dict(pairs))
        }
        Json::Number(_) if let Some(tag) = tags.and_then(|tags| tags.at(path)) => big_int(&tag.text)?,
        leaf => scalar(leaf)?,
    })
}

/// An int past 64 bits, from the digits the wire tagged it with.
fn big_int(digits: &str) -> Result<Value, String> {
    digits.parse::<i128>().map(Value::from).map_err(|_| format!("the int {digits}, past 128 bits"))
}

/// The bytes `str(bytes)` printed: a Python bytes literal.
fn parse_bytes_repr(text: &str) -> Result<Vec<u8>, String> {
    let bad = || format!("a bytes cell {text:?} that is no Python bytes literal");
    let body = text.strip_prefix('b').ok_or_else(bad)?;
    let quote = body.chars().next().filter(|q| *q == '\'' || *q == '"').ok_or_else(bad)?;
    let inner = body[1..].strip_suffix(quote).ok_or_else(bad)?;
    let mut out = Vec::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next().ok_or_else(bad)? {
                '\\' => b'\\',
                '\'' if quote == '\'' => b'\'',
                't' => b'\t',
                'n' => b'\n',
                'r' => b'\r',
                'x' => {
                    let hex: Vec<char> = chars.by_ref().take(2).collect();
                    match hex[..] {
                        [high, low] if high.is_ascii_digit() | matches!(high, 'a'..='f') && low.is_ascii_digit() | matches!(low, 'a'..='f') => (high.to_digit(16).ok_or_else(bad)? * 16 + low.to_digit(16).ok_or_else(bad)?) as u8,
                        _ => return Err(bad()),
                    }
                }
                _ => return Err(bad()),
            },
            c if c == quote || !(' '..='~').contains(&c) => return Err(bad()),
            c => c as u8,
        });
    }
    Ok(out)
}

/// Python's `left op right` for a comparison operator `op`: `==`, `!=`, `<`, `<=`, `>`, `>=` or
/// `in`.
pub fn compare(left: &Value, op: &str, right: &Value) -> Result<bool, Failure> {
    match op {
        "==" => equal(left, right),
        "!=" => equal(left, right).map(|same| !same),
        "in" => contains(left, right),
        _ => ordered(left, op, right),
    }
}

/// The number a `Decimal` is, an infinity or NaN included.
fn decimal_num(d: &Decimal) -> Num {
    match d.text.trim_start_matches(['+', '-']).to_ascii_lowercase() {
        _ if !d.non_finite => Num::Finite(d.clone()),
        text if text.contains("nan") => Num::Nan,
        _ => Num::Infinite { negative: d.text.starts_with('-') },
    }
}

/// `a` against `b` as `Decimal` orders numbers; `None` when either is a NaN, which raises `decimal.InvalidOperation`.
fn num_order(a: &Num, b: &Num) -> Option<Ordering> {
    let rank = |n: &Num| match n {
        Num::Infinite { negative: true } => Some(0),
        Num::Finite(_) => Some(1),
        Num::Infinite { negative: false } => Some(2),
        Num::Nan => None,
    };
    match (a, b) {
        (Num::Finite(x), Num::Finite(y)) => Some(x.cmp(y)),
        _ => Some(rank(a)?.cmp(&rank(b)?)),
    }
}

/// A signaling NaN `Decimal` (`sNaN`), which raises `decimal.InvalidOperation` even under `==` with a number.
fn signaling(value: &Value) -> bool {
    matches!(cell(value), Some(Cell::Decimal(d)) if d.non_finite && d.text.trim_start_matches(['+', '-']).to_ascii_lowercase().starts_with("snan"))
}

fn equal(left: &Value, right: &Value) -> Result<bool, Failure> {
    let numeric = |v: &Value| number(v).is_some() || matches!(cell(v), Some(Cell::Decimal(_)));
    if (signaling(left) || signaling(right)) && numeric(left) && numeric(right) {
        return Err(Failure::Raised(INVALID_OPERATION.to_string()));
    }
    match (cell(left), cell(right)) {
        (None, None) => Ok(left == right),
        (Some(a), Some(b)) => equal_cells(a, b),
        (Some(c), None) => equal_scalar(c, right),
        (None, Some(c)) => equal_scalar(c, left),
    }
}

fn equal_cells(a: &Cell, b: &Cell) -> Result<bool, Failure> {
    Ok(match (a, b) {
        (Cell::Decimal(a), Cell::Decimal(b)) => num_order(&decimal_num(a), &decimal_num(b)) == Some(Equal),
        (Cell::Date(a), Cell::Date(b)) => a == b,
        (Cell::Datetime(a), Cell::Datetime(b)) => a == b,
        (Cell::Time(a), Cell::Time(b)) => a == b,
        (Cell::Delta(a), Cell::Delta(b)) => a == b,
        (Cell::Bytes(a), Cell::Bytes(b)) => a == b,
        (Cell::List(a), Cell::List(b)) => {
            if a.len() != b.len() {
                return Ok(false);
            }
            for (x, y) in a.iter().zip(b) {
                if !equal(x, y)? {
                    return Ok(false);
                }
            }
            true
        }
        (Cell::Dict(a), Cell::Dict(b)) => {
            if a.len() != b.len() {
                return Ok(false);
            }
            for (key, x) in a {
                match b.iter().find(|(k, _)| k == key) {
                    Some((_, y)) if equal(x, y)? => {}
                    _ => return Ok(false),
                }
            }
            true
        }
        _ => false,
    })
}

fn equal_scalar(cell: &Cell, other: &Value) -> Result<bool, Failure> {
    match cell {
        Cell::Decimal(d) => Ok(number(other).is_some_and(|x| num_order(&decimal_num(d), &x) == Some(Equal))),
        Cell::List(_) if other.kind() == ValueKind::Seq => Err(Failure::Unmodeled("`==` of a list cell and a list or tuple literal, which Python tells apart".to_string())),
        Cell::Dict(_) if other.kind() == ValueKind::Map => Err(Failure::Unmodeled("`==` of a dict cell and a dict literal".to_string())),
        _ => Ok(false),
    }
}

fn holds(op: &str, ordering: Ordering) -> bool {
    match op {
        "<" => ordering == Less,
        "<=" => ordering != Greater,
        ">" => ordering == Greater,
        _ => ordering != Less,
    }
}

fn ordered(left: &Value, op: &str, right: &Value) -> Result<bool, Failure> {
    let unordered = || -> Result<bool, Failure> {
        let (a, b) = (named(left, "ordering")?, named(right, "ordering")?);
        Err(type_error(format!("'{op}' not supported between instances of '{a}' and '{b}'")))
    };
    match (cell(left), cell(right)) {
        (None, None) => py_order::order(left, op, right).map_or_else(unordered, Ok),
        (Some(a), Some(b)) => match (a, b) {
            (Cell::Decimal(a), Cell::Decimal(b)) => num_order(&decimal_num(a), &decimal_num(b)).map(|o| holds(op, o)).ok_or_else(|| Failure::Raised(INVALID_OPERATION.to_string())),
            (Cell::Date(a), Cell::Date(b)) => Ok(holds(op, a.cmp(b))),
            (Cell::Datetime(a), Cell::Datetime(b)) if a.utc != b.utc => Err(type_error("can't compare offset-naive and offset-aware datetimes".to_string())),
            (Cell::Datetime(a), Cell::Datetime(b)) => Ok(holds(op, (a.date, a.time).cmp(&(b.date, b.time)))),
            (Cell::Time(a), Cell::Time(b)) => Ok(holds(op, a.cmp(b))),
            (Cell::Delta(a), Cell::Delta(b)) => Ok(holds(op, a.cmp(b))),
            (Cell::Bytes(a), Cell::Bytes(b)) => Ok(holds(op, a.cmp(b))),
            (Cell::List(a), Cell::List(b)) => {
                // The first pair that differs decides, by the operator itself; none, the lengths.
                for (x, y) in a.iter().zip(b) {
                    if !equal(x, y)? {
                        return compare(x, op, y);
                    }
                }
                Ok(holds(op, a.len().cmp(&b.len())))
            }
            _ => unordered(),
        },
        (Some(Cell::Decimal(d)), None) => decimal_against(d, op, right, false).unwrap_or_else(unordered),
        (None, Some(Cell::Decimal(d))) => decimal_against(d, op, left, true).unwrap_or_else(unordered),
        _ => unordered(),
    }
}

/// A `Decimal` ordered against a number, exactly; `None` for anything else. `flipped` when the
/// number is the left operand.
fn decimal_against(d: &Decimal, op: &str, other: &Value, flipped: bool) -> Option<Result<bool, Failure>> {
    let Some(ordering) = num_order(&decimal_num(d), &number(other)?) else { return Some(Err(Failure::Raised(INVALID_OPERATION.to_string()))) };
    Some(Ok(holds(op, if flipped { ordering.reverse() } else { ordering })))
}

fn contains(item: &Value, container: &Value) -> Result<bool, Failure> {
    let item_type = || named(item, "`in` of");
    match cell(container) {
        Some(Cell::List(items)) => {
            for candidate in items {
                if equal(item, candidate)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Some(Cell::Dict(pairs)) => match cell(item) {
            Some(Cell::List(_) | Cell::Dict(_)) => {
                let kind = item_type()?;
                Err(type_error(format!("cannot use '{kind}' as a dict key (unhashable type: '{kind}')")))
            }
            _ if item.kind() == ValueKind::Seq || item.kind() == ValueKind::Map => Err(Failure::Unmodeled("`in` of a list or dict literal over a dict cell".to_string())),
            _ => Ok(item.as_str().is_some_and(|key| pairs.iter().any(|(k, _)| k == key))),
        },
        Some(Cell::Bytes(bytes)) => match (cell(item), item.kind()) {
            (Some(Cell::Bytes(needle)), _) => Ok(needle.is_empty() || bytes.windows(needle.len()).any(|w| w == needle.as_slice())),
            (None, ValueKind::Number) if item.is_integer() => byte_in(item, bytes),
            (None, ValueKind::Bool) => byte_in(&Value::from(i64::from(item.is_true())), bytes),
            _ => Err(type_error(format!("a bytes-like object is required, not '{}'", item_type()?))),
        },
        Some(other) => Err(type_error(format!("argument of type '{}' is not a container or iterable", other.py_type()))),
        None => match container.kind() {
            ValueKind::String => match item.as_str() {
                Some(needle) => Ok(container.as_str().unwrap_or_default().contains(needle)),
                None => Err(type_error(format!("'in <string>' requires string as left operand, not {}", item_type()?))),
            },
            ValueKind::None | ValueKind::Bool | ValueKind::Number => {
                Err(type_error(format!("argument of type '{}' is not a container or iterable", named(container, "`in` over")?)))
            }
            // A `range(...)` is an iterable, and `get_item` on one is `nth`, a position: membership walks it.
            ValueKind::Seq | ValueKind::Iterable => {
                for candidate in container.try_iter().map_err(|e| Failure::Unmodeled(e.to_string()))? {
                    if equal(item, &candidate)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            _ => container.get_item(item).map(|found| !found.is_undefined()).map_err(|e| Failure::Unmodeled(e.to_string())),
        },
    }
}

fn byte_in(item: &Value, bytes: &[u8]) -> Result<bool, Failure> {
    match u8::try_from(item.as_i64().unwrap_or(-1)) {
        Ok(b) => Ok(bytes.contains(&b)),
        Err(_) => Err(Failure::Raised("ValueError: byte must be in range(0, 256)".to_string())),
    }
}

/// Why jinja2's ordering filters raise on a list's items: `ERR-TEXT-NULL-COMPARISON` for a comparison with
/// `None`, `ERR-TEXT-TYPE-ERROR` for any other `TypeError` (`_is_none_ordering_error`).
#[derive(Debug, PartialEq)]
pub enum Unordered {
    Null,
    Type(String),
    /// An `ArithmeticError`: a NaN `Decimal` ordered.
    Arithmetic,
    /// A shape this engine does not answer, named.
    Unmodeled(String),
}

/// The items jinja2's filters iterate over a list cell, or a dict cell's keys, or a sequence built in the template.
pub fn iterated(value: &Value) -> Option<Vec<Value>> {
    match cell(value) {
        Some(Cell::List(items)) => Some(items.clone()),
        Some(Cell::Dict(pairs)) => Some(pairs.iter().map(|(key, _)| Value::from(key.as_str())).collect()),
        Some(_) => None,
        // A sequence a template built (`rows | map(attribute='x')`) orders as Python does too.
        None if matches!(value.kind(), ValueKind::Seq | ValueKind::Iterable) => Some(value.try_iter().ok()?.collect()),
        None => None,
    }
}

/// A dict cell's entries, in order.
pub fn entries(value: &Value) -> Option<Vec<(Value, Value)>> {
    match cell(value)? {
        Cell::Dict(pairs) => Some(pairs.iter().map(|(key, item)| (Value::from(key.as_str()), item.clone())).collect()),
        _ => None,
    }
}

/// The most items an ordering filter compares pair by pair.
const MAX_ORDERED: usize = 512;

/// A sort key: jinja2's `sort` keys an item as the list of its attributes (`make_multi_attrgetter`, `[item]` with
/// none), where `min`, `max` and `unique` key it by the one attribute (`make_attrgetter`), the item itself with none.
type Key = Vec<Value>;

/// An `attribute=` as jinja2 reads it: dotted, a part of digits an index. `sort`
/// takes several, comma-separated.
pub struct Attribute(Vec<Vec<Value>>);

impl Attribute {
    pub fn parse(spec: &Value, several: bool) -> Result<Attribute, Unordered> {
        let named = |text: &str| -> Result<Vec<Value>, Unordered> {
            text.split('.')
                .map(|part| match part {
                    digits if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) => {
                        digits.parse::<i64>().map(Value::from).map_err(|_| Unordered::Unmodeled(format!("the attribute index {digits}")))
                    }
                    other if other.chars().any(|c| !c.is_ascii() && c.is_numeric()) => Err(Unordered::Unmodeled(format!("the attribute part {other:?}, which Python reads as a number or refuses"))),
                    other => Ok(Value::from(other)),
                })
                .collect()
        };
        match (spec.as_str(), spec.kind()) {
            (Some(text), _) if several => text.split(',').map(named).collect::<Result<_, _>>().map(Attribute),
            (Some(text), _) => named(text).map(|path| Attribute(vec![path])),
            (None, ValueKind::Number) if spec.is_integer() => Ok(Attribute(vec![vec![spec.clone()]])),
            (None, ValueKind::None) => Ok(Attribute(vec![Vec::new()])),
            _ => Err(Unordered::Unmodeled("an attribute that is no name or index".to_string())),
        }
    }
}

/// `environment.getitem`: the item's part, or `None` where Python would hand back an undefined.
fn getitem(item: &Value, part: &Value) -> Option<Value> {
    item.get_item(part).ok().filter(|found| !found.is_undefined())
}

/// jinja2's `ignore_case`: a string compares lowercased unless `case_sensitive`.
fn folded(value: Value, case_sensitive: bool) -> Value {
    match value.as_str() {
        Some(text) if !case_sensitive => Value::from(text.to_lowercase()),
        _ => value,
    }
}

/// Each item's key: its attributes (the item itself with none), each folded.
fn keys_of(items: &[Value], attribute: Option<&Attribute>, case_sensitive: bool) -> Result<Vec<Key>, Unordered> {
    let own = Attribute(vec![Vec::new()]);
    let paths = &attribute.unwrap_or(&own).0;
    items
        .iter()
        .map(|item| {
            paths
                .iter()
                .map(|path| {
                    let mut found = item.clone();
                    for part in path {
                        // An undefined attribute is the engine's text undefined: it orders against nothing and is
                        // unhashable, and no further part reads into it.
                        if found.is_undefined() {
                            return Err(Unordered::Unmodeled("an attribute read past one the items lack".to_string()));
                        }
                        found = match getitem(&found, part) {
                            Some(next) => next,
                            // A name no key answers is a `getattr` in Python: only a dict or a row has none to find, bar
                            // a dict's own methods.
                            None if part.as_str().is_some_and(|name| found.kind() != ValueKind::Map || DICT_ATTRIBUTES.contains(&name)) => {
                                return Err(Unordered::Unmodeled(format!("the attribute {part} of a value Python reads by `getattr`")));
                            }
                            None => Value::UNDEFINED,
                        };
                    }
                    Ok(folded(found, case_sensitive))
                })
                .collect()
        })
        .collect()
}

/// `a < b` as sort keys compare: lists `<` find the first pair that differs by `==` and order that pair (so equal
/// items are never ordered), a plain key orders itself.
fn precedes(a: &[Value], b: &[Value], listed: bool) -> Result<bool, Failure> {
    if !listed {
        return order_keys(&a[0], "<", &b[0]);
    }
    for (x, y) in a.iter().zip(b) {
        if !equal(x, y)? {
            return order_keys(x, "<", y);
        }
    }
    Ok(a.len() < b.len())
}

/// `compare` of two keys, an undefined one refused: jinja2's `Undefined` raises on any ordering.
fn order_keys(a: &Value, op: &str, b: &Value) -> Result<bool, Failure> {
    if a.is_undefined() || b.is_undefined() {
        return Err(Failure::Unmodeled("ordering an attribute the items lack".to_string()));
    }
    compare(a, op, b)
}

/// Why Python's comparison raised, as the filter's error.
pub(crate) fn unordered(failure: Failure) -> Unordered {
    match failure {
        Failure::Raised(message) if message == INVALID_OPERATION => Unordered::Arithmetic,
        Failure::Raised(message) if message.contains("NoneType") => Unordered::Null,
        Failure::Raised(message) => Unordered::Type(message.trim_start_matches("TypeError: ").to_string()),
        Failure::Unmodeled(what) => Unordered::Unmodeled(what),
    }
}

/// The items below which CPython's `list.sort` is one run: `count_run`, then a binary insertion sort.
const MIN_MERGE: usize = 64;

/// The order of `keys` as CPython's `list.sort` leaves it, by the indices into them. Below [`MIN_MERGE`] items it
/// runs the comparisons of CPython 3.12's `count_run` and `binarysort` in order, so the first pair that raises is
/// its pair. (3.13 and later change which comparisons `count_run` makes; the order and the error class are the
/// same, checked over every list of up to nine mixed items and 280,000 random ones.) From [`MIN_MERGE`] the merges
/// and their galloping are not ported, and a list of which two items do not order is refused. Stability is Python's,
/// and `reverse` reverses the list before and after, as `sort(reverse=True)` does.
fn sort_order(keys: &[Key], reverse: bool, listed: bool) -> Result<Vec<usize>, Unordered> {
    let n = keys.len();
    let mut at: Vec<usize> = (0..n).collect();
    if reverse {
        at.reverse();
    }
    let lt = |a: usize, b: usize| precedes(&keys[a], &keys[b], listed).map_err(unordered);
    if n >= MIN_MERGE {
        pairs_order(keys, listed)?;
        at.sort_by(|&a, &b| match (lt(a, b), lt(b, a)) {
            (Ok(true), _) => std::cmp::Ordering::Less,
            (_, Ok(true)) => std::cmp::Ordering::Greater,
            _ => std::cmp::Ordering::Equal,
        });
    } else if n >= 2 {
        // `count_run`: an ascending run, or a strictly descending one that is reversed in place.
        let mut run = 2;
        if lt(at[1], at[0])? {
            while run < n && lt(at[run], at[run - 1])? {
                run += 1;
            }
            at[..run].reverse();
        } else {
            while run < n && !lt(at[run], at[run - 1])? {
                run += 1;
            }
        }
        // `binarysort`: each later item to its place among the sorted ones before it.
        for start in run..n {
            let pivot = at[start];
            let (mut low, mut high) = (0, start);
            while low < high {
                let middle = low + ((high - low) >> 1);
                if lt(pivot, at[middle])? {
                    high = middle;
                } else {
                    low = middle + 1;
                }
            }
            at.copy_within(low..start, low + 1);
            at[low] = pivot;
        }
    }
    if reverse {
        at.reverse();
    }
    Ok(at)
}

/// Every pair of `keys` orders, else the failure of the first pair that does not (for the lists too long to run
/// CPython's comparisons in order).
fn pairs_order(keys: &[Key], listed: bool) -> Result<(), Unordered> {
    if keys.len() > MAX_ORDERED {
        return Err(Unordered::Unmodeled(format!("ordering more than {MAX_ORDERED} items")));
    }
    for (at, a) in keys.iter().enumerate() {
        for b in &keys[at + 1..] {
            if let Err(failure) = precedes(a, b, listed) {
                return Err(match unordered(failure) {
                    Unordered::Null | Unordered::Type(_) => Unordered::Unmodeled("ordering 64 or more items of which two do not order".to_string()),
                    other => other,
                });
            }
        }
    }
    Ok(())
}

/// jinja2's `sort` over `items`.
pub fn sorted(items: &[Value], attribute: Option<&Attribute>, reverse: bool, case_sensitive: bool) -> Result<Vec<Value>, Unordered> {
    let order = sort_order(&keys_of(items, attribute, case_sensitive)?, reverse, true)?;
    Ok(order.into_iter().map(|i| items[i].clone()).collect())
}

/// jinja2's `dictsort` over a dict's entries, by key or by value: `sorted` over the entries, each keyed by its
/// (lowercased) key or value, itself and not as a list.
pub fn dict_sorted(entries: &[(Value, Value)], by_value: bool, reverse: bool, case_sensitive: bool) -> Result<Vec<(Value, Value)>, Unordered> {
    let keys: Vec<Key> = entries.iter().map(|(key, item)| vec![folded(if by_value { item.clone() } else { key.clone() }, case_sensitive)]).collect();
    Ok(sort_order(&keys, reverse, false)?.into_iter().map(|i| entries[i].clone()).collect())
}

/// jinja2's `min` (`want_max` false) or `max` over `items`, CPython's scan: each item against the best so far
/// (`item > best` for `max`), the first comparison that raises deciding the error; `None` for no item.
pub fn extreme(items: &[Value], attribute: Option<&Attribute>, want_max: bool, case_sensitive: bool) -> Result<Option<Value>, Unordered> {
    let keys = keys_of(items, attribute, case_sensitive)?;
    let mut best = 0;
    for at in 1..items.len() {
        let beats = order_keys(&keys[at][0], if want_max { ">" } else { "<" }, &keys[best][0]).map_err(unordered)?;
        if beats {
            best = at;
        }
    }
    Ok(items.get(best).cloned())
}

/// jinja2's `unique`: the first of each item (by attribute) by Python's `==` and hash, which equal numbers share;
/// a list, a dict or an undefined attribute among the keys is unhashable (`set.add`).
pub fn unique(items: &[Value], attribute: Option<&Attribute>, case_sensitive: bool) -> Result<Vec<Value>, Unordered> {
    let keys = keys_of(items, attribute, case_sensitive)?;
    let mut out: Vec<usize> = Vec::new();
    for (at, key) in keys.iter().enumerate() {
        let key = &key[0];
        if key.is_undefined() {
            return Err(Unordered::Type("cannot use 'dbt_charts.core.template.jinja._TextUndefined' as a set element (unhashable type: '_TextUndefined')".to_string()));
        }
        if let Some(Cell::List(_) | Cell::Dict(_)) = cell(key) {
            let kind = py_type(key).unwrap_or_default();
            return Err(Unordered::Type(format!("cannot use '{kind}' as a set element (unhashable type: '{kind}')")));
        }
        match key.kind() {
            // A template's list and tuple are one value here, and a tuple hashes.
            ValueKind::Seq | ValueKind::Iterable if cell(key).is_none() => return Err(Unordered::Unmodeled("deduplicating lists or tuples built in the text".to_string())),
            // A dict the text wrote; a result's row has no length and hashes as the object it is.
            ValueKind::Map if cell(key).is_none() && key.len().is_some() => return Err(Unordered::Type("cannot use 'dict' as a set element (unhashable type: 'dict')".to_string())),
            _ => {}
        }
        let mut seen = false;
        for &earlier in &out {
            match equal(&keys[earlier][0], key) {
                Ok(same) => seen |= same,
                Err(Failure::Unmodeled(what) | Failure::Raised(what)) => return Err(Unordered::Unmodeled(what)),
            }
        }
        if !seen {
            out.push(at);
        }
    }
    Ok(out.into_iter().map(|i| items[i].clone()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_bytes_literal_is_read_only_as_python_writes_it() {
        assert_eq!(parse_bytes_repr(r"b'a\x00\n\\'").unwrap(), b"a\x00\n\\");
        assert_eq!(parse_bytes_repr(r#"b"it's""#).unwrap(), b"it's");
        assert_eq!(parse_bytes_repr(r"b'it\'s'").unwrap(), b"it's");
        for bad in [r"b'\xa'", r"b'\x+a'", r"b'\xAB'", "b'a'b'", r#"b"a"b""#, r#"b"\'""#, r"b'\q'", "b'é'", "b'a", "'a'"] {
            assert!(parse_bytes_repr(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_date_the_calendar_lacks_is_unreadable() {
        for bad in ["0000-01-01", "2024-02-30", "2023-02-29", "2024-13-01", "2024-1-01"] {
            assert!(decode(&json!(bad), &ColumnType::Date, None).is_err(), "{bad}");
        }
        assert!(decode(&json!("2024-02-29"), &ColumnType::Date, None).is_ok());
    }

    #[test]
    fn an_int_past_64_bits_reads_from_its_tag_and_an_untagged_number_that_size_is_a_float() {
        let tag = |digits: &str| CellTags::Own(CellTag { text: digits.into(), non_finite: None });
        assert_eq!(py_order::py_str(&decode(&json!(1e20), &ColumnType::Integer, Some(&tag("100000000000000000000"))).unwrap()).unwrap(), "100000000000000000000");
        let nested = CellTags::Nested(vec![(vec![CellStep::Field("n".into())], CellTag { text: "-10000000000000000000".into(), non_finite: None })]);
        assert_eq!(py_order::py_str(&decode(&json!({"n": -1e19}), &ColumnType::Json, Some(&nested)).unwrap()).unwrap(), "{'n': -10000000000000000000}");
        assert_eq!(repr(&decode(&json!({"n": [1e20]}), &ColumnType::Json, None).unwrap()), "{'n': [1e+20]}");
        assert!(decode(&json!(i64::MIN), &ColumnType::Integer, None).is_ok());
        assert!(decode(&json!(u64::MAX), &ColumnType::Integer, None).is_ok());
    }

    #[test]
    fn a_json_cell_keeps_an_object_shaped_like_a_decimal_marker() {
        let kept = decode(&json!({"decimal": "1.5"}), &ColumnType::Json, None).unwrap();
        assert_eq!(py_order::py_str(&kept).unwrap(), "{'decimal': '1.5'}");
        let nan = CellTags::Nested(vec![(vec![CellStep::Field("a".into())], CellTag { text: "nan".into(), non_finite: Some(f64::NAN) })]);
        assert_eq!(py_order::py_str(&decode(&json!({"a": null}), &ColumnType::Json, Some(&nan)).unwrap()).unwrap(), "{'a': nan}");
        assert_eq!(py_order::py_str(&decode(&json!({"a": null}), &ColumnType::Json, None).unwrap()).unwrap(), "{'a': None}", "a plain null is data");
    }

    #[test]
    fn a_list_or_struct_reads_each_nested_value_by_its_tag() {
        let list = ColumnType::List(Box::new(ColumnType::Decimal));
        let tags = CellTags::Nested(vec![
            (vec![CellStep::Item(0)], CellTag { text: "1.50".into(), non_finite: None }),
            (vec![CellStep::Item(1)], CellTag { text: "-Infinity".into(), non_finite: Some(f64::NEG_INFINITY) }),
        ]);
        assert_eq!(repr(&decode(&json!([1.5, null, null]), &list, Some(&tags)).unwrap()), "[Decimal('1.50'), Decimal('-Infinity'), None]");
        let fields = ColumnType::Struct(vec![("x".to_string(), ColumnType::Float)]);
        let nan = CellTags::Nested(vec![(vec![CellStep::Field("x".into())], CellTag { text: "nan".into(), non_finite: Some(f64::NAN) })]);
        assert_eq!(repr(&decode(&json!({"x": null}), &fields, Some(&nan)).unwrap()), "{'x': nan}");
        assert_eq!(repr(&decode(&json!({"x": null}), &fields, None).unwrap()), "{'x': None}");
    }

    #[test]
    fn a_tagged_cell_in_any_column_reads_back_as_the_float_or_decimal_its_text_spells() {
        let tag = CellTag { text: "nan".into(), non_finite: Some(f64::NAN) };
        for declared in [ColumnType::Float, ColumnType::Integer, ColumnType::Json] {
            let float = decode(&Json::Null, &declared, Some(&CellTags::Own(tag.clone()))).unwrap();
            assert!(f64::try_from(float).unwrap().is_nan(), "{declared}");
        }
        let tag = CellTag { text: "-Infinity".into(), non_finite: Some(f64::NEG_INFINITY) };
        assert_eq!(repr(&decode(&Json::Null, &ColumnType::Json, Some(&CellTags::Own(tag.clone()))).unwrap()), "Decimal('-Infinity')");
    }

    #[test]
    fn a_non_finite_decimal_prints_its_text_and_compares_as_python_does() {
        let decimal = |text: &str, value: f64| decode(&Json::Null, &ColumnType::Decimal, Some(&CellTags::Own(CellTag { text: text.into(), non_finite: Some(value) }))).unwrap();
        let (inf, nan, snan) = (decimal("Infinity", f64::INFINITY), decimal("NaN", f64::NAN), decimal("sNaN", f64::NAN));
        assert_eq!(py_order::py_str(&inf).unwrap(), "Infinity");
        assert_eq!(repr(&inf), "Decimal('Infinity')");
        assert!(inf.is_true());
        let one = Value::from(1);
        let answers = [(&inf, "==", &one), (&inf, "!=", &one), (&inf, ">", &one), (&inf, "==", &Value::from(f64::INFINITY)), (&nan, "==", &nan), (&nan, "!=", &one), (&snan, "==", &Value::from("a"))]
            .map(|(a, op, b)| compare(a, op, b));
        assert_eq!(answers, [Ok(false), Ok(true), Ok(true), Ok(true), Ok(false), Ok(true), Ok(false)]);
        let invalid = Err(Failure::Raised(INVALID_OPERATION.to_string()));
        assert_eq!([compare(&nan, "<", &one), compare(&one, ">", &snan), compare(&snan, "==", &one), compare(&inf, "<", &nan)], [invalid.clone(), invalid.clone(), invalid.clone(), invalid]);
    }
}
