//! The CSS font-weight keywords and the `wght` axis value production reads them at
//! (`core/font_measure.py`'s `_CSS_WEIGHT_KEYWORDS`): `normal` and `bold` are absolute;
//! `bolder` and `lighter` are relative to an inherited weight resolve does not track, so
//! production reads them at the fixed 700 and 300. The one table `measure` and `bind` share.

pub const CSS_WEIGHT_KEYWORDS: [(&str, f32); 4] = [("normal", 400.0), ("bold", 700.0), ("bolder", 700.0), ("lighter", 300.0)];
