//! `font_selection.py`'s scope-scanning of painted markup for the families whose italic it declares, the one copy the
//! legacy renderer's `--embed-fonts` and the engine's standalone embed both read.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::weighted::registry_family;

const DECLARES_ITALIC: &str = r#"font-style\s*[:=]\s*["']?\s*italic"#;

static ITALIC_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("<[^<>]*{DECLARES_ITALIC}[^<>]*>")).expect("a fixed pattern"));
static ITALIC_CLASS_RULE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"\.([\w-]+)[^{{}}]*\{{[^{{}}]*{DECLARES_ITALIC}[^{{}}]*\}}")).expect("a fixed pattern"));
static CLASS_ATTR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"class="([^"]*)""#).expect("a fixed pattern"));
static STYLE_BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<style[^>]*>(.*?)</style>").expect("a fixed pattern"));
static DECLARES_FAMILY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"font-family\s*[:=]\s*("[^"]*"|'[^']*'|(?:&#?\w+;|[^;}])+)"#).expect("a fixed pattern"));
static STYLE_ITALIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(DECLARES_ITALIC).expect("a fixed pattern"));

/// `html.unescape` over a font-family stack an escaping renderer wrote.
pub fn unescape_attr(text: &str) -> String {
    text.replace("&#x27;", "'")
        .replace("&apos;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#10;", "\n")
        .replace("&#13;", "\r")
        .replace("&#9;", "\t")
        .replace("&amp;", "&")
}

/// The first entry of every font stack the markup declares, as written: the family a browser tries first.
pub fn leading_families(painted: &str) -> HashSet<String> {
    DECLARES_FAMILY
        .captures_iter(painted)
        .filter_map(|c| {
            let stack = unescape_attr(c.get(1)?.as_str());
            let stack = stack.trim().trim_matches(|q| q == '"' || q == '\'');
            let head = stack.split(',').next()?.trim().trim_matches(|q| q == '"' || q == '\'');
            Some(head.to_string())
        })
        .collect()
}

/// `_declared_family`: the registry family named in a scope already known to declare italic.
pub fn declared_family(scope: &str) -> Option<String> {
    let family = DECLARES_FAMILY.captures(scope)?;
    Some(registry_family(&unescape_attr(family.get(1)?.as_str())).to_string())
}

/// `italic_families_in`: families whose italic is declared next to them, scope by scope: a start tag carrying both,
/// or a CSS class rule that declares italic and is worn by some `class` in the markup.
pub fn italic_families_in(painted: &str) -> HashSet<String> {
    let mut families = HashSet::new();
    if !painted.contains("italic") {
        return families;
    }
    families.extend(ITALIC_TAG.find_iter(painted).filter_map(|tag| declared_family(tag.as_str())));
    let stylesheets = STYLE_BLOCK.captures_iter(painted).map(|c| c[1].to_string()).collect::<Vec<_>>().join("\n");
    let rules: Vec<_> = ITALIC_CLASS_RULE.captures_iter(&stylesheets).collect();
    if !rules.is_empty() {
        let worn: HashSet<&str> = CLASS_ATTR.captures_iter(painted).flat_map(|c| c.get(1).map_or("", |m| m.as_str()).split_whitespace()).collect();
        families.extend(rules.iter().filter(|rule| worn.contains(&rule[1])).filter_map(|rule| declared_family(&rule[0])));
    }
    families
}

/// Whether `style` declares italic (`_STYLE_ITALIC`).
pub fn declares_italic(style: &str) -> bool {
    STYLE_ITALIC.is_match(style)
}
