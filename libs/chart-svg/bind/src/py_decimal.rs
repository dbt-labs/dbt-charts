//! Python's `decimal.Decimal` arithmetic under the default context (28 digits, round-half-even, `InvalidOperation`,
//! `DivisionByZero` and `Overflow` trapped), ported from `_pydecimal`: a finite `Decimal` is `(sign, coefficient,
//! exponent)`, and `+ - * / // %` and an integer `**` give the coefficient and exponent CPython gives, so a result
//! prints (`Dec::text`) as `str(Decimal)` does. What this module does not evaluate is [`Raise::Unmodeled`].

use std::cmp::Ordering;

/// The context's precision.
const PREC: usize = 28;
/// `Emax`, and `Etiny` (`Emin - prec + 1`): an exponent outside them is left to CPython.
const EMAX: i64 = 999_999;
const ETINY: i64 = -1_000_026;
/// The widest gap between two addends' exponents this module aligns exactly.
const MAX_GAP: i64 = 4_000;
/// The largest integer power this module computes.
const MAX_POWER: u32 = 1_000;

/// A natural number: decimal digits, least significant first, with no zero above the lowest digit.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Nat(Vec<u8>);

impl Nat {
    fn from_digits(msd_first: &[u8]) -> Nat {
        let mut digits: Vec<u8> = msd_first.iter().rev().copied().collect();
        while digits.last() == Some(&0) {
            digits.pop();
        }
        Nat(digits)
    }

    fn from_u128(mut n: u128) -> Nat {
        let mut digits = Vec::new();
        while n > 0 {
            digits.push((n % 10) as u8);
            n /= 10;
        }
        Nat(digits)
    }

    fn is_zero(&self) -> bool {
        self.0.is_empty()
    }

    /// `len(str(n))`: a zero is one digit.
    fn len(&self) -> usize {
        self.0.len().max(1)
    }

    fn is_even(&self) -> bool {
        self.0.first().is_none_or(|d| d % 2 == 0)
    }

    fn text(&self) -> String {
        if self.0.is_empty() {
            return "0".to_string();
        }
        self.0.iter().rev().map(|d| char::from(b'0' + d)).collect()
    }

    fn cmp(&self, other: &Nat) -> Ordering {
        self.0.len().cmp(&other.0.len()).then_with(|| self.0.iter().rev().cmp(other.0.iter().rev()))
    }

    fn add(&self, other: &Nat) -> Nat {
        let mut out = Vec::with_capacity(self.0.len().max(other.0.len()) + 1);
        let mut carry = 0;
        for i in 0..self.0.len().max(other.0.len()) {
            let sum = self.0.get(i).copied().unwrap_or(0) + other.0.get(i).copied().unwrap_or(0) + carry;
            out.push(sum % 10);
            carry = sum / 10;
        }
        if carry > 0 {
            out.push(carry);
        }
        Nat(out)
    }

    /// `self - other`, `other` no larger.
    fn sub(&self, other: &Nat) -> Nat {
        let mut out = Vec::with_capacity(self.0.len());
        let mut borrow = 0;
        for i in 0..self.0.len() {
            let take = other.0.get(i).copied().unwrap_or(0) + borrow;
            let (digit, next) = if self.0[i] >= take { (self.0[i] - take, 0) } else { (self.0[i] + 10 - take, 1) };
            out.push(digit);
            borrow = next;
        }
        while out.last() == Some(&0) {
            out.pop();
        }
        Nat(out)
    }

    fn mul(&self, other: &Nat) -> Nat {
        if self.is_zero() || other.is_zero() {
            return Nat::default();
        }
        let mut cells = vec![0u32; self.0.len() + other.0.len()];
        for (i, a) in self.0.iter().enumerate() {
            for (j, b) in other.0.iter().enumerate() {
                cells[i + j] += u32::from(*a) * u32::from(*b);
            }
        }
        let mut carry = 0;
        let mut out = Vec::with_capacity(cells.len());
        for cell in cells {
            let total = cell + carry;
            out.push((total % 10) as u8);
            carry = total / 10;
        }
        while out.last() == Some(&0) {
            out.pop();
        }
        Nat(out)
    }

    /// `self * 10**places`.
    fn shift(&self, places: usize) -> Nat {
        if self.is_zero() {
            return Nat::default();
        }
        let mut out = vec![0; places];
        out.extend_from_slice(&self.0);
        Nat(out)
    }

    /// `(self // divisor, self % divisor)`, `divisor` not zero.
    fn divmod(&self, divisor: &Nat) -> (Nat, Nat) {
        let mut quotient = vec![0u8; self.0.len()];
        let mut remainder = Nat::default();
        for i in (0..self.0.len()).rev() {
            remainder = remainder.shift(1).add(&Nat::from_digits(&[self.0[i]]));
            while remainder.cmp(divisor) != Ordering::Less {
                remainder = remainder.sub(divisor);
                quotient[i] += 1;
            }
        }
        while quotient.last() == Some(&0) {
            quotient.pop();
        }
        (Nat(quotient), remainder)
    }

    /// `self // 10**places`, and whether a nonzero digit was dropped with the rest of the number and which one
    /// leads them: `(kept, leading dropped digit, any lower dropped digit nonzero)`.
    fn split(&self, places: usize) -> (Nat, u8, bool) {
        let leading = self.0.get(places - 1).copied().unwrap_or(0);
        let lower = self.0.iter().take(places - 1).any(|d| *d != 0);
        let kept = Nat(self.0.iter().skip(places).copied().collect());
        (kept, leading, lower)
    }

    fn pow(&self, exponent: u32) -> Nat {
        let mut result = Nat::from_u128(1);
        for _ in 0..exponent {
            result = result.mul(self);
        }
        result
    }
}

/// What an operation does not answer.
#[derive(Debug, PartialEq)]
pub enum Raise {
    /// An exception CPython raises, as `<type>: <message>` (an uncoded error to the caller).
    Raised(String),
    /// A case this module does not evaluate, named.
    Unmodeled(&'static str),
}

fn raised(class: &str, signal: &str) -> Raise {
    Raise::Raised(format!("{class}: [<class 'decimal.{signal}'>]"))
}

/// A finite `Decimal`: `(-1)**neg * coef * 10**exp`.
#[derive(Clone, Debug, PartialEq)]
pub struct Dec {
    neg: bool,
    coef: Nat,
    exp: i64,
}

impl Dec {
    /// The `Decimal` an int is converted to: exactly.
    pub fn from_int(n: i128) -> Dec {
        Dec { neg: n < 0, coef: Nat::from_u128(n.unsigned_abs()), exp: 0 }
    }

    /// `Decimal(text)` for the text `str(Decimal)` writes; `None` for a non-finite one.
    pub fn parse(text: &str) -> Option<Dec> {
        let (neg, unsigned) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
            Some((m, e)) => (m, e.parse::<i64>().ok()?),
            None => (unsigned, 0),
        };
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let digits: Vec<u8> = whole.bytes().chain(fraction.bytes()).map(|b| b.is_ascii_digit().then_some(b - b'0')).collect::<Option<_>>()?;
        if digits.is_empty() {
            return None;
        }
        Some(Dec { neg, coef: Nat::from_digits(&digits), exp: exponent - fraction.len() as i64 })
    }

    fn is_zero(&self) -> bool {
        self.coef.is_zero()
    }

    /// `str(Decimal)`.
    pub fn text(&self) -> String {
        let digits = self.coef.text();
        let leftdigits = self.exp + digits.len() as i64;
        let dotplace = if self.exp <= 0 && leftdigits > -6 { leftdigits } else { 1 };
        let (int, frac) = if dotplace <= 0 {
            ("0".to_string(), format!(".{}{digits}", "0".repeat((-dotplace) as usize)))
        } else if dotplace as usize >= digits.len() {
            (format!("{digits}{}", "0".repeat(dotplace as usize - digits.len())), String::new())
        } else {
            (digits[..dotplace as usize].to_string(), format!(".{}", &digits[dotplace as usize..]))
        };
        let exponent = if leftdigits == dotplace { String::new() } else { format!("E{:+}", leftdigits - dotplace) };
        format!("{}{int}{frac}{exponent}", if self.neg { "-" } else { "" })
    }

    fn adjusted(&self) -> i64 {
        self.exp + self.coef.len() as i64 - 1
    }

    /// `self` rescaled to exponent `exp` (not above its own), which only appends zeros.
    fn rescaled(&self, exp: i64) -> Dec {
        Dec { neg: self.neg, coef: self.coef.shift((self.exp - exp) as usize), exp }
    }

    /// `_fix`: the result rounded to the context's precision, or the signal a range violation raises.
    fn fix(neg: bool, coef: Nat, exp: i64) -> Result<Dec, Raise> {
        if coef.is_zero() {
            if !(ETINY..=EMAX).contains(&exp) {
                return Err(Raise::Unmodeled("a Decimal zero whose exponent leaves the context's range"));
            }
            return Ok(Dec { neg, coef, exp });
        }
        let digits = coef.len();
        let (coef, exp) = if digits > PREC {
            let drop = digits - PREC;
            let (kept, leading, lower) = coef.split(drop);
            let up = leading > 5 || (leading == 5 && (lower || !kept.is_even()));
            let kept = if up { kept.add(&Nat::from_u128(1)) } else { kept };
            // A carry out of the top digit leaves a one with trailing zeros: one digit fewer, one place higher.
            if kept.len() > PREC { (Nat(kept.0[1..].to_vec()), exp + drop as i64 + 1) } else { (kept, exp + drop as i64) }
        } else {
            (coef, exp)
        };
        if exp + coef.len() as i64 - 1 > EMAX {
            return Err(raised("Overflow", "Overflow"));
        }
        if exp < ETINY {
            return Err(Raise::Unmodeled("a Decimal below the context's smallest exponent"));
        }
        Ok(Dec { neg, coef, exp })
    }

    /// `-self`: a zero is its absolute value, then rounded.
    pub fn neg(&self) -> Result<Dec, Raise> {
        Dec::fix(!self.neg && !self.is_zero(), self.coef.clone(), self.exp)
    }

    pub fn add(&self, other: &Dec) -> Result<Dec, Raise> {
        let exp = self.exp.min(other.exp);
        if self.is_zero() && other.is_zero() {
            return Dec::fix(self.neg && other.neg, Nat::default(), exp);
        }
        if (self.exp - other.exp).abs() > MAX_GAP {
            return Err(Raise::Unmodeled("a Decimal sum whose exponents lie thousands of places apart"));
        }
        let (a, b) = (self.rescaled(exp), other.rescaled(exp));
        let (neg, coef) = if a.neg == b.neg {
            (a.neg, a.coef.add(&b.coef))
        } else {
            match a.coef.cmp(&b.coef) {
                Ordering::Equal => (false, Nat::default()),
                Ordering::Greater => (a.neg, a.coef.sub(&b.coef)),
                Ordering::Less => (b.neg, b.coef.sub(&a.coef)),
            }
        };
        Dec::fix(neg, coef, exp)
    }

    /// `self - other` is `self + other.copy_negate()`: the sign of a zero is kept.
    pub fn sub(&self, other: &Dec) -> Result<Dec, Raise> {
        self.add(&Dec { neg: !other.neg, ..other.clone() })
    }

    pub fn mul(&self, other: &Dec) -> Result<Dec, Raise> {
        Dec::fix(self.neg != other.neg, self.coef.mul(&other.coef), self.exp + other.exp)
    }

    pub fn div(&self, other: &Dec) -> Result<Dec, Raise> {
        let neg = self.neg != other.neg;
        if other.is_zero() {
            return Err(if self.is_zero() { raised("InvalidOperation", "DivisionUndefined") } else { raised("DivisionByZero", "DivisionByZero") });
        }
        let (coef, exp) = if self.is_zero() {
            (Nat::default(), self.exp - other.exp)
        } else {
            let shift = other.coef.len() as i64 - self.coef.len() as i64 + PREC as i64 + 1;
            let mut exp = self.exp - other.exp - shift;
            let (mut coef, remainder) = if shift >= 0 { self.coef.shift(shift as usize).divmod(&other.coef) } else { self.coef.divmod(&other.coef.shift((-shift) as usize)) };
            if !remainder.is_zero() {
                // Inexact: a quotient ending in 0 or 5 is nudged off the tie it could be mistaken for.
                if coef.0.first().is_none_or(|d| d % 5 == 0) {
                    coef = coef.add(&Nat::from_u128(1));
                }
            } else {
                let ideal = self.exp - other.exp;
                while exp < ideal && coef.0.first().is_some_and(|d| *d == 0) {
                    coef = Nat(coef.0[1..].to_vec());
                    exp += 1;
                }
            }
            (coef, exp)
        };
        Dec::fix(neg, coef, exp)
    }

    /// `(self // other, self % other)`, `_divide`: the quotient truncated toward zero and the remainder with the dividend's sign.
    fn divide(&self, other: &Dec) -> Result<(Dec, Dec), Raise> {
        let neg = self.neg != other.neg;
        let ideal = self.exp.min(other.exp);
        let expdiff = self.adjusted() - other.adjusted();
        if self.is_zero() || expdiff <= -2 {
            return Ok((Dec { neg, coef: Nat::default(), exp: 0 }, self.rescaled(ideal)));
        }
        if expdiff <= PREC as i64 {
            let (a, b) = if self.exp >= other.exp { (self.coef.shift((self.exp - other.exp) as usize), other.coef.clone()) } else { (self.coef.clone(), other.coef.shift((other.exp - self.exp) as usize)) };
            let (quotient, remainder) = a.divmod(&b);
            if quotient.len() <= PREC {
                return Ok((Dec { neg, coef: quotient, exp: 0 }, Dec { neg: self.neg, coef: remainder, exp: ideal }));
            }
        }
        Err(raised("InvalidOperation", "DivisionImpossible"))
    }

    pub fn floordiv(&self, other: &Dec) -> Result<Dec, Raise> {
        if other.is_zero() {
            return Err(if self.is_zero() { raised("InvalidOperation", "DivisionUndefined") } else { raised("DivisionByZero", "DivisionByZero") });
        }
        self.divide(other).map(|(quotient, _)| quotient)
    }

    pub fn rem(&self, other: &Dec) -> Result<Dec, Raise> {
        if other.is_zero() {
            return Err(if self.is_zero() { raised("InvalidOperation", "DivisionUndefined") } else { raised("InvalidOperation", "InvalidOperation") });
        }
        let (_, remainder) = self.divide(other)?;
        Dec::fix(remainder.neg, remainder.coef, remainder.exp)
    }

    /// `self ** other` for a whole, non-negative `other`: the exact power, rounded once.
    pub fn pow(&self, other: &Dec) -> Result<Dec, Raise> {
        const NEGATIVE_OR_FRACTIONAL: Raise = Raise::Unmodeled("a Decimal raised to a negative or fractional power");
        const TOO_LARGE: Raise = Raise::Unmodeled("a Decimal raised to a power past the largest this module computes");
        let whole = if other.exp >= 0 {
            other.coef.shift(other.exp as usize)
        } else {
            let (quotient, remainder) = other.coef.divmod(&Nat::from_u128(1).shift((-other.exp) as usize));
            if !remainder.is_zero() {
                return Err(NEGATIVE_OR_FRACTIONAL);
            }
            quotient
        };
        if other.neg && !whole.is_zero() {
            return Err(NEGATIVE_OR_FRACTIONAL);
        }
        let n = whole.text().parse::<u32>().ok().filter(|n| *n <= MAX_POWER).ok_or(TOO_LARGE)?;
        if self.is_zero() {
            if n == 0 {
                return Err(raised("InvalidOperation", "InvalidOperation"));
            }
            return Ok(Dec { neg: self.neg && n % 2 == 1, coef: Nat::default(), exp: 0 });
        }
        if n == 0 {
            return Ok(Dec { neg: false, coef: Nat::from_u128(1), exp: 0 });
        }
        Dec::fix(self.neg && n % 2 == 1, self.coef.pow(n), self.exp * i64::from(n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Dec {
        Dec::parse(text).unwrap_or_else(|| panic!("{text}"))
    }

    fn text(result: Result<Dec, Raise>) -> String {
        match result {
            Ok(value) => value.text(),
            Err(Raise::Raised(message)) => format!("!! {message}"),
            Err(Raise::Unmodeled(what)) => format!("?? {what}"),
        }
    }

    /// Each line is `str(...)` of the Python expression above it, recorded from CPython's `decimal`.
    #[test]
    fn arithmetic_prints_what_cpython_prints() {
        assert_eq!(text(d("12.50").add(&Dec::from_int(1))), "13.50");
        assert_eq!(text(d("12.50").mul(&d("3"))), "37.50");
        assert_eq!(text(d("12.50").div(&d("3"))), "4.166666666666666666666666667");
        assert_eq!(text(d("12.50").floordiv(&d("3"))), "4");
        assert_eq!(text(d("12.50").rem(&d("3"))), "0.50");
        assert_eq!(text(d("12.50").pow(&Dec::from_int(2))), "156.2500");
        assert_eq!(text(d("1.1").pow(&Dec::from_int(30))), "17.44940226888640731855880375");
        assert_eq!(text(d("2").pow(&Dec::from_int(100))), "1.267650600228229401496703205E+30");
        assert_eq!(text(d("-2").pow(&Dec::from_int(3))), "-8");
        assert_eq!(text(d("2").pow(&Dec::from_int(0))), "1");
        assert_eq!(text(d("10").pow(&Dec::from_int(30))), "1.000000000000000000000000000E+30");
        assert_eq!(text(d("0.00").pow(&Dec::from_int(3))), "0");
        assert_eq!(text(d("-0").pow(&Dec::from_int(3))), "-0");
        assert_eq!(text(d("7").floordiv(&d("-2"))), "-3");
        assert_eq!(text(d("-7").rem(&d("2"))), "-1");
        assert_eq!(text(d("7").rem(&d("-2"))), "1");
        assert_eq!(text(d("-7.5").floordiv(&d("2"))), "-3");
        assert_eq!(text(d("7.50").rem(&d("2"))), "1.50");
        assert_eq!(text(d("1E+2").add(&d("1"))), "101");
        assert_eq!(text(d("0.000001").mul(&d("1"))), "0.000001");
        assert_eq!(text(d("0.0000001").mul(&d("1"))), "1E-7");
        assert_eq!(text(d("1234567890123456789012345678901").add(&d("1"))), "1.234567890123456789012345679E+30");
        assert_eq!(text(d("123456789").mul(&d("987654321")).and_then(|x| x.mul(&d("1234567")))), "150534002594832786143523");
    }

    #[test]
    fn a_zero_keeps_the_sign_and_exponent_cpython_gives_it() {
        assert_eq!(text(d("-0").add(&d("0"))), "0");
        assert_eq!(text(d("0.00").sub(&d("0.0"))), "0.00");
        assert_eq!(text(d("-1").mul(&d("0"))), "-0");
        assert_eq!(text(d("1").sub(&d("1"))), "0");
        assert_eq!(text(d("0").neg()), "0");
        assert_eq!(text(d("0.00").neg()), "0.00");
        assert_eq!(text(d("-0").neg()), "0");
        assert_eq!(text(d("12.50").neg()), "-12.50");
    }

    #[test]
    fn a_quotient_takes_the_exponent_closest_to_the_ideal() {
        assert_eq!(text(d("5").div(&d("2"))), "2.5");
        assert_eq!(text(d("1").div(&d("3"))), "0.3333333333333333333333333333");
        assert_eq!(text(d("10").div(&d("4"))), "2.5");
        assert_eq!(text(d("100").div(&d("4"))), "25");
        assert_eq!(text(d("1.50").div(&d("0.5"))), "3.0");
        assert_eq!(text(d("0").div(&d("5"))), "0");
        assert_eq!(text(d("0.00").div(&d("5"))), "0.00");
    }

    #[test]
    fn what_cpython_raises_it_is_worded_as_it_words_it() {
        assert_eq!(text(d("1").div(&d("0"))), "!! DivisionByZero: [<class 'decimal.DivisionByZero'>]");
        assert_eq!(text(d("0").div(&d("0"))), "!! InvalidOperation: [<class 'decimal.DivisionUndefined'>]");
        assert_eq!(text(d("1").floordiv(&d("0"))), "!! DivisionByZero: [<class 'decimal.DivisionByZero'>]");
        assert_eq!(text(d("0").floordiv(&d("0"))), "!! InvalidOperation: [<class 'decimal.DivisionUndefined'>]");
        assert_eq!(text(d("1").rem(&d("0"))), "!! InvalidOperation: [<class 'decimal.InvalidOperation'>]");
        assert_eq!(text(d("0").rem(&d("0"))), "!! InvalidOperation: [<class 'decimal.DivisionUndefined'>]");
        assert_eq!(text(d("1E+27").floordiv(&d("0.000001"))), "!! InvalidOperation: [<class 'decimal.DivisionImpossible'>]");
        assert_eq!(text(d("1E+999999").mul(&d("10"))), "!! Overflow: [<class 'decimal.Overflow'>]");
        assert_eq!(text(d("0").pow(&Dec::from_int(0))), "!! InvalidOperation: [<class 'decimal.InvalidOperation'>]");
    }
}
