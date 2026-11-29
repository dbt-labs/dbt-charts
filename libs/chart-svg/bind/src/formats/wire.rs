//! chart-renderer's payload wire form of a [`ResolvedFormat`] (`ResolvedFormat` in
//! `compile/models/primitives.py`): a bare d3 spec, or an object once the format carries an
//! affix, a notation, a sign placement, a repeat or its authored name (`raw`). Unset fields
//! arrive as null; `spec` defaults to empty.

use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::locale::active_number_locale;
use super::{BareRun, Notation, Repeat, ResolvedFormat, SignPlacement};

impl<'de> Deserialize<'de> for ResolvedFormat {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let map = match Value::deserialize(d)? {
            Value::String(spec) => return Ok(ResolvedFormat { spec, ..ResolvedFormat::default() }),
            Value::Object(map) => map,
            other => return Err(D::Error::custom(format!("format must be a string or object, got {other}"))),
        };
        let mut format = ResolvedFormat::default();
        let (mut exponent, mut decimals, mut ordinary_digits, mut pad) = (None, None, None, None);
        let bare_count = |val: &Value, key: &str| -> Result<u32, D::Error> {
            val.as_u64().and_then(|e| u32::try_from(e).ok()).ok_or_else(|| D::Error::custom(format!("format {key} must be a count, got {val}")))
        };
        for (key, val) in map {
            let text = |val: &Value| match val {
                Value::Null => Ok(None),
                Value::String(s) => Ok(Some(s.clone())),
                other => Err(D::Error::custom(format!("format {key:?} must be a string, got {other}"))),
            };
            match key.as_str() {
                "spec" => format.spec = text(&val)?.unwrap_or_default(),
                "prefix" => format.prefix = text(&val)?.unwrap_or_default(),
                "suffix" => format.suffix = text(&val)?.unwrap_or_default(),
                "raw" => format.raw = text(&val)?,
                "notation" => {
                    format.notation = match text(&val)? {
                        None => None,
                        Some(name) => {
                            active_number_locale().magnitude_word("k", &name).map_err(D::Error::custom)?;
                            Some(Notation::deserialize(Value::String(name)).map_err(D::Error::custom)?)
                        }
                    };
                }
                "repeat" => {
                    format.repeat = match text(&val)?.as_deref() {
                        None => None,
                        Some("anchor") => Some(Repeat::Anchor),
                        Some("every") => Some(Repeat::Every),
                        Some(_) => {
                            return Err(D::Error::custom(format!("format repeat {val} is neither anchor nor every")))
                        }
                    };
                }
                "sign_placement" => {
                    format.sign_placement = Option::<SignPlacement>::deserialize(val).map_err(D::Error::custom)?;
                }
                "bare_exponent" => {
                    exponent = Some(
                        val.as_i64()
                            .and_then(|e| i32::try_from(e).ok())
                            .ok_or_else(|| D::Error::custom(format!("format bare_exponent must be an integer, got {val}")))?,
                    );
                }
                "bare_decimals" => decimals = Some(bare_count(&val, "bare_decimals")?),
                "bare_ordinary_digits" => ordinary_digits = Some(bare_count(&val, "bare_ordinary_digits")?),
                "bare_pad" => pad = Some(bare_count(&val, "bare_pad")?),
                other => return Err(D::Error::custom(format!("unknown format key {other:?}"))),
            }
        }
        format.bare = match (exponent, decimals, ordinary_digits, pad) {
            (Some(exponent), Some(decimals), Some(ordinary_digits), Some(pad)) => Some(BareRun { exponent, decimals, ordinary_digits, pad }),
            (None, None, None, None) => None,
            _ => return Err(D::Error::custom("format bare_exponent, bare_decimals, bare_ordinary_digits and bare_pad come together")),
        };
        Ok(format)
    }
}

/// The wire's bare-string form, for tests that need a spec-only format.
#[cfg(any(test, feature = "test-support"))]
impl From<&str> for ResolvedFormat {
    fn from(spec: &str) -> Self {
        ResolvedFormat { spec: spec.to_string(), ..ResolvedFormat::default() }
    }
}
