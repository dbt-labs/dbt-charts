//! Python's `+ - * / // % **` and unary `-` over the scalars, lists, `Decimal`s, dates and `timedelta`s an
//! expression of board text holds. minijinja divides without Python's zero error, floors and signs its remainders
//! its own way and prints its own text for a number; jinja2 runs CPython's operators, so [`py_arith`] does
//! (`py_order::with_python_operators` rewrites each operation to call it). What CPython raises for a pair of kinds
//! is [`Failure`], worded as it words it; a pair this module does not evaluate is [`Failure::Unmodeled`].

use minijinja::value::{Value, ValueKind};

use crate::parity::py_cell::{self, Instant};
use crate::parity::py_decimal::{Dec, Raise};

/// What an arithmetic operation did not answer.
#[derive(Debug, PartialEq)]
pub enum Failure {
    /// `TypeError: <message>`.
    Type(String),
    /// `ZeroDivisionError: <message>`.
    ZeroDivision(&'static str),
    /// `OverflowError: <message>`.
    Overflow(&'static str),
    /// A `decimal` signal, as `<type>: <message>`.
    Raised(String),
    /// A pair of kinds this module does not evaluate, named.
    Unmodeled(&'static str),
}

impl From<Raise> for Failure {
    fn from(raise: Raise) -> Failure {
        match raise {
            Raise::Raised(text) => Failure::Raised(text),
            Raise::Unmodeled(what) => Failure::Unmodeled(what),
        }
    }
}

/// An operand as CPython holds it.
#[derive(Clone)]
pub enum Operand {
    None,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(String),
    List(Vec<Value>),
    Tuple(Vec<Value>),
    Bytes(Vec<u8>),
    Decimal(Dec),
    /// A `timedelta`, in microseconds.
    Delta(i128),
    /// A `date`, in days since `0001-01-01`.
    Date(i64),
    /// A `datetime`, in microseconds since `0001-01-01`, and whether it carries a zone.
    Datetime { micros: i128, aware: bool },
    /// A `time` or a `dict`: no arithmetic, only the name a `TypeError` gives it.
    Inert(&'static str),
}

impl Operand {
    /// The operand's type name, as a `TypeError` words it.
    fn type_name(&self) -> &'static str {
        match self {
            Self::None => "NoneType",
            Self::Bool(_) => "bool",
            Self::Int(_) => "int",
            Self::Float(_) => "float",
            Self::Str(_) => "str",
            Self::List(_) => "list",
            Self::Tuple(_) => "tuple",
            Self::Bytes(_) => "bytes",
            Self::Decimal(_) => "decimal.Decimal",
            Self::Delta(_) => "datetime.timedelta",
            Self::Date(_) => "datetime.date",
            Self::Datetime { .. } => "datetime.datetime",
            Self::Inert(name) => name,
        }
    }

    /// An int, a bool among them.
    fn int(&self) -> Option<i128> {
        match self {
            Self::Bool(flag) => Some(i128::from(*flag)),
            Self::Int(int) => Some(*int),
            _ => None,
        }
    }

    /// An int or float, as a float.
    fn number(&self) -> Option<f64> {
        match self {
            Self::Float(float) => Some(*float),
            _ => self.int().map(|int| int as f64),
        }
    }

    /// What `Decimal(x)` takes exactly: a `Decimal`, an int, a bool.
    fn decimal(&self) -> Option<Dec> {
        match self {
            Self::Decimal(d) => Some(d.clone()),
            _ => self.int().map(Dec::from_int),
        }
    }

    fn sequence(&self) -> bool {
        matches!(self, Self::Str(_) | Self::List(_) | Self::Tuple(_) | Self::Bytes(_))
    }
}

/// The largest sequence a repeat builds before it is left to CPython's memory error.
pub(crate) const REPEAT_CAP: usize = 1 << 26;

const MICROS_PER_DAY: i128 = 86_400_000_000;

/// `left op right` as CPython evaluates it; `op` `"neg"` is unary `-right`, its `left` unread.
pub fn py_arith(left: &Operand, op: &str, right: &Operand) -> Result<Value, Failure> {
    if op == "neg" {
        return negate(right);
    }
    if let (Some(a), Some(b)) = (left.int(), right.int()) {
        return int_op(a, op, b);
    }
    if let (Some(a), Some(b)) = (left.number(), right.number()) {
        return float_op(a, op, b);
    }
    if let (Some(a), Some(b), true) = (left.decimal(), right.decimal(), matches!(left, Operand::Decimal(_)) || matches!(right, Operand::Decimal(_))) {
        return decimal_op(&a, op, &b);
    }
    match (left, op, right) {
        (Operand::Str(a), "+", Operand::Str(b)) => Ok(Value::from(format!("{a}{b}"))),
        (Operand::List(a), "+", Operand::List(b)) | (Operand::Tuple(a), "+", Operand::Tuple(b)) => Ok(Value::from(a.iter().chain(b).cloned().collect::<Vec<_>>())),
        (Operand::Bytes(a), "+", Operand::Bytes(b)) => Ok(py_cell::bytes_value(a.iter().chain(b).copied().collect())),
        (Operand::Str(_), "+", other) => Err(Failure::Type(format!("can only concatenate str (not \"{}\") to str", other.type_name()))),
        (sequence @ (Operand::List(_) | Operand::Tuple(_)), "+", other) => {
            let name = sequence.type_name();
            Err(Failure::Type(format!("can only concatenate {name} (not \"{}\") to {name}", other.type_name())))
        }
        (Operand::Str(_), "%", _) => Err(Failure::Unmodeled("a `%` string format")),
        (Operand::Bytes(_), "%", _) => Err(Failure::Unmodeled("a `%` bytes format")),
        (sequence, "*", count) | (count, "*", sequence) if sequence.sequence() => repeat(sequence, count),
        _ => temporal_op(left, op, right),
    }
}

fn unsupported(left: &Operand, op: &str, right: &Operand) -> Failure {
    let op = if op == "**" { "** or pow()" } else { op };
    Failure::Type(format!("unsupported operand type(s) for {op}: '{}' and '{}'", left.type_name(), right.type_name()))
}

/// Unary `-`: a number, a `Decimal` or a `timedelta` negates; any other kind is a `TypeError`.
fn negate(operand: &Operand) -> Result<Value, Failure> {
    match operand {
        Operand::Float(x) => Ok(Value::from(-x)),
        Operand::Decimal(d) => Ok(py_cell::decimal_value(&d.neg()?.text())),
        Operand::Delta(micros) => Ok(py_cell::delta_value(-micros)),
        other => match other.int() {
            Some(int) => int.checked_neg().map(Value::from).ok_or(Failure::Unmodeled("an integer past 128 bits")),
            None => Err(Failure::Type(format!("bad operand type for unary -: '{}'", other.type_name()))),
        },
    }
}

/// A `Decimal` operation over two operands `Decimal(x)` takes exactly.
fn decimal_op(a: &Dec, op: &str, b: &Dec) -> Result<Value, Failure> {
    let result = match op {
        "+" => a.add(b),
        "-" => a.sub(b),
        "*" => a.mul(b),
        "/" => a.div(b),
        "//" => a.floordiv(b),
        "%" => a.rem(b),
        _ => a.pow(b),
    }?;
    Ok(py_cell::decimal_value(&result.text()))
}

/// What dates and `timedelta`s do: a difference of two dates (or of two datetimes) is a `timedelta`, which adds,
/// subtracts, scales by an int and divides; every other pair of kinds here is a `TypeError`.
fn temporal_op(left: &Operand, op: &str, right: &Operand) -> Result<Value, Failure> {
    use Operand::{Date, Datetime, Delta};
    match (left, op, right) {
        (Date(a), "-", Date(b)) => Ok(py_cell::delta_value(i128::from(a - b) * MICROS_PER_DAY)),
        (Datetime { micros: a, aware: x }, "-", Datetime { micros: b, aware: y }) => {
            if x != y {
                return Err(Failure::Type("can't subtract offset-naive and offset-aware datetimes".to_string()));
            }
            Ok(py_cell::delta_value(a - b))
        }
        (Delta(a), "+", Delta(b)) => Ok(py_cell::delta_value(a + b)),
        (Delta(a), "-", Delta(b)) => Ok(py_cell::delta_value(a - b)),
        (Delta(a), "*", count) | (count, "*", Delta(a)) if count.int().is_some() => Ok(py_cell::delta_value(a * count.int().unwrap_or(0))),
        (Delta(_), "*", Operand::Float(_)) | (Operand::Float(_), "*", Delta(_)) => Err(Failure::Unmodeled("a timedelta scaled by a float")),
        (Delta(a), "/", Delta(b)) => {
            if *b == 0 {
                return Err(Failure::ZeroDivision("division by zero"));
            }
            Ok(Value::from(*a as f64 / *b as f64))
        }
        (Delta(a), "//", Delta(b)) => {
            if *b == 0 {
                return Err(Failure::ZeroDivision("integer division or modulo by zero"));
            }
            Ok(Value::from(a.div_euclid(*b) - i128::from(*b < 0 && a.rem_euclid(*b) != 0)))
        }
        (Delta(a), "//", divisor) if divisor.int().is_some() => {
            let b = divisor.int().unwrap_or(1);
            if b == 0 {
                return Err(Failure::ZeroDivision("integer division or modulo by zero"));
            }
            Ok(py_cell::delta_value(a.div_euclid(b) - i128::from(b < 0 && a.rem_euclid(b) != 0)))
        }
        (Delta(_), "/", Operand::Float(_)) => Err(Failure::Unmodeled("a timedelta divided by a float")),
        (Delta(a), "/", divisor) if divisor.int().is_some() => {
            let b = divisor.int().unwrap_or(1);
            if b == 0 {
                return Err(Failure::ZeroDivision("integer division or modulo by zero"));
            }
            let (quotient, remainder) = (a / b, a % b);
            // The quotient truncated toward zero; a remainder past half, or at half beside an odd quotient, moves it away from zero.
            let twice = remainder.abs() * 2;
            let away = twice > b.abs() || (twice == b.abs() && quotient % 2 != 0);
            Ok(py_cell::delta_value(quotient + if away { a.signum() * b.signum() } else { 0 }))
        }
        (Delta(a), "%", Delta(b)) => {
            if *b == 0 {
                return Err(Failure::ZeroDivision("integer division or modulo by zero"));
            }
            let floor = a.div_euclid(*b) - i128::from(*b < 0 && a.rem_euclid(*b) != 0);
            Ok(py_cell::delta_value(a - floor * b))
        }
        (Date(_) | Datetime { .. }, "+" | "-", Delta(_)) | (Delta(_), "+", Date(_) | Datetime { .. }) => Err(Failure::Unmodeled("a date shifted by a timedelta")),
        _ => Err(unsupported(left, op, right)),
    }
}

/// A sequence repeated: `count` must be an int, and a count below one leaves it empty.
fn repeat(sequence: &Operand, count: &Operand) -> Result<Value, Failure> {
    let Some(times) = count.int() else {
        return Err(Failure::Type(format!("can't multiply sequence by non-int of type '{}'", count.type_name())));
    };
    let times = usize::try_from(times.max(0)).map_err(|_| Failure::Unmodeled("a sequence repeated past memory"))?;
    match sequence {
        Operand::Str(text) if text.len().saturating_mul(times) <= REPEAT_CAP => Ok(Value::from(text.repeat(times))),
        Operand::List(items) | Operand::Tuple(items) if items.len().saturating_mul(times) <= REPEAT_CAP => Ok(Value::from(items.iter().cycle().take(items.len() * times).cloned().collect::<Vec<_>>())),
        Operand::Bytes(bytes) if bytes.len().saturating_mul(times) <= REPEAT_CAP => Ok(py_cell::bytes_value(bytes.repeat(times))),
        _ => Err(Failure::Unmodeled("a sequence repeated past memory")),
    }
}

fn int_op(a: i128, op: &str, b: i128) -> Result<Value, Failure> {
    const WIDE: Failure = Failure::Unmodeled("an integer past 128 bits");
    let checked = |result: Option<i128>| result.map(Value::from).ok_or(WIDE);
    match op {
        "+" => checked(a.checked_add(b)),
        "-" => checked(a.checked_sub(b)),
        "*" => checked(a.checked_mul(b)),
        "/" => {
            if b == 0 {
                return Err(Failure::ZeroDivision("division by zero"));
            }
            // Python rounds the exact quotient once; two floats that hold their ints exactly give the same.
            if a.unsigned_abs() > 1 << 53 || b.unsigned_abs() > 1 << 53 {
                return Err(Failure::Unmodeled("an integer quotient past 53 bits"));
            }
            Ok(Value::from(a as f64 / b as f64))
        }
        "//" | "%" => {
            if b == 0 {
                return Err(Failure::ZeroDivision("division by zero"));
            }
            let (quotient, remainder) = (a.checked_div_euclid(b).ok_or(WIDE)?, a.checked_rem_euclid(b).ok_or(WIDE)?);
            // Euclid's remainder is never negative; Python's takes the divisor's sign.
            let (floor, modulo) = if b < 0 && remainder != 0 { (quotient - 1, remainder + b) } else { (quotient, remainder) };
            Ok(Value::from(if op == "//" { floor } else { modulo }))
        }
        _ => int_pow(a, b),
    }
}

fn int_pow(a: i128, b: i128) -> Result<Value, Failure> {
    if b < 0 {
        if a == 0 {
            return Err(Failure::ZeroDivision("zero to a negative power"));
        }
        return float_op(a as f64, "**", b as f64);
    }
    let exponent = match u32::try_from(b) {
        Ok(exponent) => exponent,
        Err(_) if matches!(a, 0 | 1) => return Ok(Value::from(a)),
        Err(_) if a == -1 => return Ok(Value::from(if b % 2 == 0 { 1 } else { -1 })),
        Err(_) => return Err(Failure::Unmodeled("an integer past 128 bits")),
    };
    a.checked_pow(exponent).map(Value::from).ok_or(Failure::Unmodeled("an integer past 128 bits"))
}

fn float_op(a: f64, op: &str, b: f64) -> Result<Value, Failure> {
    let zero = |what| if b == 0.0 { Err(Failure::ZeroDivision(what)) } else { Ok(()) };
    let float = |x: f64| Ok(Value::from(x));
    match op {
        "+" => float(a + b),
        "-" => float(a - b),
        "*" => float(a * b),
        "/" => {
            zero("division by zero")?;
            float(a / b)
        }
        "//" | "%" => {
            zero("division by zero")?;
            let (floor, modulo) = float_divmod(a, b);
            float(if op == "//" { floor } else { modulo })
        }
        _ => float_pow(a, b),
    }
}

/// `float_divmod` of CPython's `floatobject.c`: the floor quotient and the remainder, which takes the divisor's sign.
fn float_divmod(a: f64, b: f64) -> (f64, f64) {
    let mut modulo = a % b;
    let mut div = (a - modulo) / b;
    if modulo != 0.0 {
        if (b < 0.0) != (modulo < 0.0) {
            modulo += b;
            div -= 1.0;
        }
    } else {
        modulo = 0.0_f64.copysign(b);
    }
    let floor = if div != 0.0 {
        let floor = div.floor();
        if div - floor > 0.5 { floor + 1.0 } else { floor }
    } else {
        0.0_f64.copysign(a / b)
    };
    (floor, modulo)
}

/// `float_pow`: a negative base to a fractional power is a `complex` there, which this module does not print.
fn float_pow(a: f64, b: f64) -> Result<Value, Failure> {
    if b == 0.0 || a == 1.0 {
        return Ok(Value::from(1.0));
    }
    if a.is_nan() || b.is_nan() {
        return Ok(Value::from(f64::NAN));
    }
    if a == 0.0 && b < 0.0 {
        return Err(Failure::ZeroDivision("zero to a negative power"));
    }
    if a < 0.0 && a.is_finite() && b.is_finite() && b.fract() != 0.0 {
        return Err(Failure::Unmodeled("a negative base to a fractional power"));
    }
    let result = a.powf(b);
    if result.is_infinite() && a.is_finite() && b.is_finite() {
        return Err(Failure::Overflow("(34, 'Numerical result out of range')"));
    }
    Ok(Value::from(result))
}

/// The operand a value is, or why it is none of the kinds this module evaluates.
pub fn operand(value: &Value) -> Option<Operand> {
    if let Some(cell) = py_cell::cell(value) {
        return Some(match cell.instant() {
            Some(Instant::Date(days)) => Operand::Date(days),
            Some(Instant::Datetime { micros, aware }) => Operand::Datetime { micros, aware },
            None => match (cell.decimal_text_any(), cell.delta(), cell.bytes(), cell.list()) {
                (Some(text), _, _, _) => Operand::Decimal(Dec::parse(text)?),
                (_, Some(micros), _, _) => Operand::Delta(micros),
                (_, _, Some(bytes), _) => Operand::Bytes(bytes.to_vec()),
                (_, _, _, Some(items)) => Operand::List(items.to_vec()),
                _ => match cell.py_type() {
                    "decimal.Decimal" => return None,
                    name => Operand::Inert(name),
                },
            },
        });
    }
    match value.kind() {
        ValueKind::None => Some(Operand::None),
        ValueKind::Bool => Some(Operand::Bool(value.is_true())),
        ValueKind::Number if value.is_integer() => i128::try_from(value.clone()).ok().map(Operand::Int),
        ValueKind::Number => f64::try_from(value.clone()).ok().map(Operand::Float),
        ValueKind::String => value.as_str().map(|text| Operand::Str(text.to_string())),
        ValueKind::Seq => value.try_iter().ok().map(|items| Operand::List(items.collect())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(left: Operand, op: &str, right: Operand) -> Result<String, Failure> {
        py_arith(&left, op, &right).map(|value| value.to_string())
    }

    /// CPython: `-7 // 2 == -4`, `-7 % 2 == 1`, `7 // -2 == -4`, `7 % -2 == -1`, `-7.5 // 2 == -4.0`, `-7.5 % 2 == 0.5`.
    #[test]
    fn floor_division_and_remainder_follow_the_divisors_sign() {
        use Operand::{Float, Int};
        assert_eq!(run(Int(-7), "//", Int(2)), Ok("-4".into()));
        assert_eq!(run(Int(-7), "%", Int(2)), Ok("1".into()));
        assert_eq!(run(Int(7), "//", Int(-2)), Ok("-4".into()));
        assert_eq!(run(Int(7), "%", Int(-2)), Ok("-1".into()));
        assert_eq!(run(Float(-7.5), "//", Int(2)), Ok("-4.0".into()));
        assert_eq!(run(Float(-7.5), "%", Int(2)), Ok("0.5".into()));
    }

    #[test]
    fn what_cpython_raises_it_is_worded_as_cpython_words_it() {
        use Operand::{Bool, Int, List, None, Str};
        assert_eq!(run(Int(1), "/", Int(0)), Err(Failure::ZeroDivision("division by zero")));
        assert_eq!(run(Int(0), "**", Int(-1)), Err(Failure::ZeroDivision("zero to a negative power")));
        assert_eq!(run(Int(1), "+", Str("a".into())), Err(Failure::Type("unsupported operand type(s) for +: 'int' and 'str'".into())));
        assert_eq!(run(Str("a".into()), "+", Int(1)), Err(Failure::Type("can only concatenate str (not \"int\") to str".into())));
        assert_eq!(run(List(vec![]), "+", Bool(true)), Err(Failure::Type("can only concatenate list (not \"bool\") to list".into())));
        assert_eq!(run(Str("a".into()), "*", None), Err(Failure::Type("can't multiply sequence by non-int of type 'NoneType'".into())));
        assert_eq!(run(Int(2), "**", Str("a".into())), Err(Failure::Type("unsupported operand type(s) for ** or pow(): 'int' and 'str'".into())));
    }

    #[test]
    fn a_sequence_repeats_and_a_bool_is_an_int() {
        use Operand::{Bool, Int, Str};
        assert_eq!(run(Str("ab".into()), "*", Int(3)), Ok("ababab".into()));
        assert_eq!(run(Int(-1), "*", Str("ab".into())), Ok("".into()));
        assert_eq!(run(Bool(true), "+", Int(1)), Ok("2".into()));
        assert_eq!(run(Int(7), "/", Int(2)), Ok("3.5".into()));
        assert_eq!(run(Int(2), "**", Int(-2)), Ok("0.25".into()));
    }

    /// CPython 3.14: `Decimal('12.50') / 3`, and what its zero divisors raise.
    #[test]
    fn a_decimal_divides_rounds_and_raises_as_decimal_does() {
        use Operand::{Float, Int};
        let d = |text: &str| Operand::Decimal(Dec::parse(text).unwrap());
        assert_eq!(run(d("12.50"), "/", Int(3)), Ok("4.166666666666666666666666667".into()));
        assert_eq!(run(d("12.50"), "*", d("3")), Ok("37.50".into()));
        assert_eq!(run(d("12.50"), "**", Int(2)), Ok("156.2500".into()));
        assert_eq!(run(d("12.50"), "/", d("0")), Err(Failure::Raised("DivisionByZero: [<class 'decimal.DivisionByZero'>]".into())));
        assert_eq!(run(d("0"), "/", d("0")), Err(Failure::Raised("InvalidOperation: [<class 'decimal.DivisionUndefined'>]".into())));
        assert_eq!(run(d("12.50"), "%", d("0")), Err(Failure::Raised("InvalidOperation: [<class 'decimal.InvalidOperation'>]".into())));
        assert_eq!(run(d("12.50"), "+", Float(1.5)), Err(Failure::Type("unsupported operand type(s) for +: 'decimal.Decimal' and 'float'".into())));
    }

    /// CPython: `date(2024,3,10) - date(2024,3,1)` prints `9 days, 0:00:00`; a naive and an aware datetime do not subtract; a time
    /// does not subtract at all; a date plus an int is a `TypeError`.
    #[test]
    fn dates_and_datetimes_subtract_to_a_timedelta_and_nothing_else_is_arithmetic() {
        use Operand::{Date, Datetime, Inert, Int};
        let day = 86_400_000_000_i128;
        assert_eq!(run(Date(100), "-", Date(91)), Ok("9 days, 0:00:00".into()));
        let (later, earlier) = (9 * day + 12 * 3_600_000_000, 6 * 3_600_000_000 + 30 * 60_000_000);
        assert_eq!(run(Datetime { micros: later, aware: false }, "-", Datetime { micros: earlier, aware: false }), Ok("9 days, 5:30:00".into()));
        assert_eq!(
            run(Datetime { micros: later, aware: true }, "-", Datetime { micros: earlier, aware: false }),
            Err(Failure::Type("can't subtract offset-naive and offset-aware datetimes".into()))
        );
        assert_eq!(run(Date(100), "+", Int(1)), Err(Failure::Type("unsupported operand type(s) for +: 'datetime.date' and 'int'".into())));
        assert_eq!(run(Inert("datetime.time"), "-", Inert("datetime.time")), Err(Failure::Type("unsupported operand type(s) for -: 'datetime.time' and 'datetime.time'".into())));
    }

    /// CPython: `0 ** 0 == 1`, `1 / 0` and `5 % 0` raise `ZeroDivisionError`, `2.0 ** 10000` raises `OverflowError`, and `None + 1` is a `TypeError`.
    #[test]
    fn zero_powers_zero_divisors_overflow_and_none() {
        use Operand::{Float, Int, None};
        assert_eq!(run(Int(0), "**", Int(0)), Ok("1".into()));
        assert_eq!(run(Int(1), "/", Int(0)), Err(Failure::ZeroDivision("division by zero")));
        assert_eq!(run(Int(5), "%", Int(0)), Err(Failure::ZeroDivision("division by zero")));
        assert_eq!(run(Float(2.0), "**", Float(10000.0)), Err(Failure::Overflow("(34, 'Numerical result out of range')")));
        assert_eq!(run(None, "+", Int(1)), Err(Failure::Type("unsupported operand type(s) for +: 'NoneType' and 'int'".into())));
    }
}
