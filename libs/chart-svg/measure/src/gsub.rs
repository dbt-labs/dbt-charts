//! The GSUB glyph substitution a set of OpenType features makes, for the unshaped sum.
//!
//! Only single substitutions are modeled (`tnum`, `onum`, `lnum`, `pnum` in the vendored faces are all
//! one); a feature whose lookup is any other type is an `Err`, never a skipped feature.

use ttf_parser::gsub::{SingleSubstitution, SubstitutionSubtable};
use ttf_parser::{Face, GlyphId, Tag};

/// The single substitutions of the requested features' lookups, in lookup order.
#[derive(Default)]
pub(crate) struct Substitution<'a>(Vec<Vec<SingleSubstitution<'a>>>);

/// The tag `feature` names: four ASCII bytes.
pub(crate) fn parse_tag(feature: &str) -> Result<Tag, String> {
    match feature.as_bytes() {
        &[a, b, c, d] if feature.is_ascii() => Ok(Tag::from_bytes(&[a, b, c, d])),
        _ => Err(format!("OpenType feature {feature:?} is not a 4-character tag")),
    }
}

/// The tags among `features` that `face` carries in GSUB or GPOS, sorted and de-duplicated: the only ones that
/// change a shaped run, so the only part of an authored list worth keying a shape plan on.
pub(crate) fn carried(face: &Face<'_>, features: &[String]) -> Result<Vec<String>, String> {
    let tables = face.tables();
    let has = |tag: Tag| {
        [tables.gsub, tables.gpos]
            .into_iter()
            .flatten()
            .any(|table| (0..table.features.len()).any(|i| table.features.get(i).is_some_and(|f| f.tag == tag)))
    };
    let mut kept = Vec::new();
    for feature in features {
        if has(parse_tag(feature)?) {
            kept.push(feature.clone());
        }
    }
    kept.sort();
    kept.dedup();
    Ok(kept)
}

impl<'a> Substitution<'a> {
    /// What `features` substitute in `face`; a feature the face lacks substitutes nothing, as in a renderer.
    pub(crate) fn of(face: &Face<'a>, features: &[String]) -> Result<Self, String> {
        let tags = features.iter().map(|f| parse_tag(f)).collect::<Result<Vec<_>, _>>()?;
        let Some(gsub) = face.tables().gsub.filter(|_| !tags.is_empty()) else {
            return Ok(Self::default());
        };
        let mut indices = std::collections::BTreeSet::new();
        for i in 0..gsub.features.len() {
            let feature = gsub.features.get(i).expect("index within len");
            if tags.contains(&feature.tag) {
                indices.extend(feature.lookup_indices);
            }
        }
        let mut lookups = Vec::new();
        for index in indices {
            let lookup = gsub.lookups.get(index).ok_or_else(|| format!("GSUB lookup {index} does not parse"))?;
            let mut singles = Vec::new();
            for subtable in lookup.subtables.into_iter::<SubstitutionSubtable>() {
                match subtable {
                    SubstitutionSubtable::Single(single) => singles.push(single),
                    other => return Err(format!("GSUB lookup {index} is a {} substitution, which measuring does not model", kind(&other))),
                }
            }
            if singles.len() != usize::from(lookup.subtables.len()) {
                return Err(format!("GSUB lookup {index} has a subtable that does not parse"));
            }
            lookups.push(singles);
        }
        Ok(Substitution(lookups))
    }

    /// `glyph` after every lookup in turn.
    pub(crate) fn apply(&self, glyph: GlyphId) -> GlyphId {
        self.0.iter().fold(glyph, |glyph, subtables| {
            subtables
                .iter()
                .find_map(|single| {
                    let at = single.coverage().get(glyph)?;
                    match single {
                        SingleSubstitution::Format1 { delta, .. } => Some(GlyphId((i32::from(glyph.0) + i32::from(*delta)) as u16)),
                        SingleSubstitution::Format2 { substitutes, .. } => substitutes.get(at),
                    }
                })
                .unwrap_or(glyph)
        })
    }
}

fn kind(subtable: &SubstitutionSubtable) -> &'static str {
    match subtable {
        SubstitutionSubtable::Single(_) => "single",
        SubstitutionSubtable::Multiple(_) => "multiple",
        SubstitutionSubtable::Alternate(_) => "alternate",
        SubstitutionSubtable::Ligature(_) => "ligature",
        SubstitutionSubtable::Context(_) => "context",
        SubstitutionSubtable::ChainContext(_) => "chained context",
        SubstitutionSubtable::ReverseChainSingle(_) => "reverse chaining single",
    }
}
