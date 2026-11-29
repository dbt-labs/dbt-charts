//! Which vendored font file measures a CSS family stack for markdown and plain
//! wrapped text: the files mdsvg loads, apart from [`FontBook`](crate::FontBook)'s
//! face matching.

use crate::weighted::registry_family;

/// `fonts.py::get_font_path` restricted to the one branch markdown measuring ever reaches
/// (`numeric=False`): a "Source Serif" stack measures against the vendored Source Serif 4 file, every
/// other family, including one we do not vendor, falls back to Inter Variable, the documented
/// "closest honest estimate" default.
pub fn font_file(family_css: &str) -> &'static str {
    if registry_family(family_css) == "Source Serif 4" {
        "SourceSerif4Variable.ttf"
    } else {
        "InterVariable.ttf"
    }
}

// legacy: the chart-renderer measures from a font directory.
pub fn font_path(fonts_dir: &str, family_css: &str) -> String {
    format!("{fonts_dir}/{}", font_file(family_css))
}

/// One measured row of production's `FONT_REGISTRY`: the file a family's style is measured against and whether it is a
/// variable font, which a run is instanced at its weight on (`weight_range`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegistryFace {
    pub file: &'static str,
    pub variable: bool,
}

/// `FONT_REGISTRY`'s rows: (family, italic, measure file, variable). Pinned to production by
/// `tests/fixtures/registry_faces.json` (`tests/test_registry_faces_fixture.py`).
pub const REGISTRY_FACES: &[(&str, bool, &str, bool)] = &[
    ("Inter Variable", false, "InterVariable.ttf", true),
    ("Inter Variable", true, "InterVariable-Italic.ttf", true),
    ("dbt Sans Tabular", false, "DBTSansTabular-Regular.ttf", true),
    ("Source Serif 4", false, "SourceSerif4Variable.ttf", true),
    ("Source Serif 4", true, "SourceSerif4-Italic.ttf", true),
    ("dbt Serif Medium", false, "SourceSerif4-Medium.ttf", false),
    ("dbt Serif Medium", true, "SourceSerif4-MediumItalic.ttf", false),
    ("dbt Serif SemiBold", false, "SourceSerif4-SemiBold.ttf", false),
    ("dbt Serif SemiBold", true, "SourceSerif4-SemiBoldItalic.ttf", false),
    ("dbt Sans Tabular Medium", false, "DBTSansTabular-Medium.ttf", false),
    ("dbt Sans Tabular SemiBold", false, "DBTSansTabular-SemiBold.ttf", false),
    ("dbt Sans Tabular Bold", false, "DBTSansTabular-Bold.ttf", false),
    ("Inter Variable Medium", false, "InterVariable-Medium.ttf", false),
    ("Inter Variable Medium", true, "InterVariable-MediumItalic.ttf", false),
    ("Inter Variable SemiBold", false, "InterVariable-SemiBold.ttf", false),
    ("Inter Variable SemiBold", true, "InterVariable-SemiBoldItalic.ttf", false),
    ("Inter Variable Bold", false, "InterVariable-Bold.ttf", false),
    ("Inter Variable Bold", true, "InterVariable-BoldItalic.ttf", false),
    ("Noto Emoji", false, "NotoEmoji-Regular.ttf", false),
    ("Source Code Pro", false, "SourceCodePro-Regular.ttf", false),
    ("dbt Serif Oldstyle Tabular", false, "DBTSerifOldstyleTabular-Regular.ttf", false),
    ("dbt Serif Oldstyle Proportional", false, "DBTSerifOldstyleProportional-Regular.ttf", false),
];

/// `font_measure.py::_face_for(registry_family(family), style, ..)`: the registry row a CSS stack's primary family has for
/// the style, or `None` when it ships none (a family outside the registry, or one with no italic): mdsvg then estimates
/// that run from the regular face.
pub fn registry_face(family_css: &str, italic: bool) -> Option<RegistryFace> {
    let primary = registry_family(family_css);
    REGISTRY_FACES
        .iter()
        .find(|(family, row_italic, ..)| *family == primary && *row_italic == italic)
        .map(|&(_, _, file, variable)| RegistryFace { file, variable })
}

/// `fonts.py::get_mono_font_path` — always Source Code Pro, no family input.
pub const MONO_FILE: &str = "SourceCodePro-Regular.ttf";

// legacy: the chart-renderer measures from a font directory.
pub fn mono_font_path(fonts_dir: &str) -> String {
    format!("{fonts_dir}/{MONO_FILE}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_serif_stack_measures_with_its_file_and_every_other_family_with_inter() {
        assert_eq!(font_path("/f", "'Source Serif 4', serif"), "/f/SourceSerif4Variable.ttf");
        assert_eq!(font_path("/f", "Georgia, serif"), "/f/InterVariable.ttf");
        assert_eq!(mono_font_path("/f"), "/f/SourceCodePro-Regular.ttf");
        assert_eq!(registry_face("'Source Serif 4', serif", true).map(|face| face.file), Some("SourceSerif4-Italic.ttf"));
        assert_eq!(registry_face("'dbt Serif Medium'", true).map(|face| face.file), Some("SourceSerif4-MediumItalic.ttf"));
        assert_eq!(registry_face("Georgia, serif", true), None);
        assert_eq!(registry_face("'dbt Sans Tabular Bold'", true), None);
    }
}
