//! A standalone render's fonts: the board's served `@font-face` block swapped for one carrying the bytes of the
//! faces the board paints (`font_selection.py::board_font_face_css(embed=True)`). A face joins when its family is
//! named in the painted markup (the board less the served block), its alias when a painted stack leads with it, and
//! an italic row also needs its family to have gone italic: declared beside the family (`italic_families_in`) or painted by mdsvg's emphasis
//! (`painted_italic_families_in`). The bytes are the host's: the engine reads no files.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use diagnostic::{diag, Diagnostic};
use measure::italic::{declared_family, declares_italic, italic_families_in, leading_families};
use regex::Regex;

use crate::font_faces::SERVED;
use crate::stylesheet::{face_css, font_face_css};

static CLASS_RULE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.([\w-]+)\s*\{([^{}]*)\}").expect("a fixed pattern"));

/// `painted_italic_families_in`: families whose italic mdsvg painted, read from the markup. An italic `<tspan>` wears the
/// `md-<hash>-text` class of the `<text>` it sits in, whose rule names the family, unless its own style names one.
fn painted_italic_families_in(svg: &str) -> Result<HashSet<String>, Diagnostic> {
    let document = roxmltree::Document::parse(svg).map_err(|e| diag::err_internal(format!("the board's svg does not parse: {e}")))?;
    let rules = document.descendants().filter(|n| n.has_tag_name("style")).filter_map(|n| n.text()).collect::<Vec<_>>().join("\n");
    let class_family: HashMap<String, Option<String>> = CLASS_RULE
        .captures_iter(&rules)
        .filter(|c| c[1].starts_with("md-") && c[2].contains("font-family"))
        .map(|c| (c[1].to_string(), declared_family(&c[2])))
        .collect();
    let mut found = HashSet::new();
    fn walk(node: roxmltree::Node, inherited: Option<String>, class_family: &HashMap<String, Option<String>>, found: &mut HashSet<String>) {
        if node.attribute("data-chart-type") == Some("callout") {
            return;
        }
        let mut family = inherited;
        for name in node.attribute("class").unwrap_or_default().split_whitespace() {
            let text_class = name.strip_suffix("-heading").map_or_else(|| name.to_string(), |stem| format!("{stem}-text"));
            if let Some(declared) = class_family.get(&text_class) {
                family = declared.clone();
            }
        }
        let style = node.attribute("style").unwrap_or_default();
        family = declared_family(style).or(family);
        if declares_italic(style) {
            found.extend(family.clone());
        }
        for child in node.children().filter(roxmltree::Node::is_element) {
            walk(child, family.clone(), class_family, found);
        }
    }
    walk(document.root_element(), None, &class_family, &mut found);
    Ok(found)
}

/// `svg` with the served `@font-face` block (`emoji_monochrome` as the board's `emoji_mode` decides it) swapped for the
/// faces it paints, their bytes inline from `files` (served file name to bytes).
pub fn embed_fonts(svg: &str, emoji_monochrome: bool, files: &BTreeMap<String, Vec<u8>>) -> Result<String, Diagnostic> {
    let served = font_face_css(emoji_monochrome);
    if !svg.contains(&served) {
        return Err(diag::err_internal("the engine's stylesheet lost its @font-face block"));
    }
    let painted = svg.replace(&served, "");
    let mut italic = painted_italic_families_in(svg)?;
    italic.extend(italic_families_in(&painted));
    let leading = leading_families(&painted);
    let mut embedded = String::new();
    for face in SERVED.iter().filter(|face| !face.italic || italic.contains(face.family)) {
        // An alias paints only where a stack leads with it: `Inter` after `'Inter Variable'` is never reached.
        let names = std::iter::once(face.family)
            .filter(|family| painted.contains(family))
            .chain(face.aliases.iter().copied().filter(|alias| leading.iter().any(|name| name.eq_ignore_ascii_case(alias))));
        for family in names {
            let bytes = files.get(face.web_file).ok_or_else(|| diag::err_internal(format!("no font bytes for {}", face.web_file)))?;
            embedded.push_str(&face_css(face, family, &format!("url('data:font/woff2;base64,{}')", BASE64.encode(bytes))));
        }
    }
    Ok(svg.replace(&served, &embedded))
}
