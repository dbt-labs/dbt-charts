//! The name a heading is linked by, so `[status](#status-log)` reaches `## Status log`.
//!
//! [`slug`] is `pymdownx.slugs.slugify(case="lower")` over the words Python-Markdown's `toc` hands
//! it, the rule the tasks site builds its anchors with. A dropped character between two spaces
//! leaves two hyphens (`a — b` is `a--b`). Two known differences: it does not normalize to NFC (a
//! heading typed in decomposed form keeps its code points), and it reads a character reference as
//! written (`&amp;` is `amp`), as the parser does.
//!
//! [`HeadingIds`] makes a slug unique among those one document has already given out, as
//! Python-Markdown's `toc.unique` does: a taken or empty slug takes `_1`, then `_2`.

use std::collections::{HashMap, HashSet};

use d3rs::py_str::{is_py_space, is_py_word, normalize_whitespace};

use crate::types::{AnyBlock, ListItem, SpanType};

pub fn slug(text: &str) -> String {
    let text = normalize_whitespace(text);
    let mut out = String::new();
    let mut rest = text.as_str();
    // `</?[^>]*>`: a tag, through its closing bracket. With no bracket left to close one, no later
    // `<` opens a tag either.
    while let Some((before, tag)) = rest.split_once('<') {
        out.push_str(before);
        match tag.split_once('>') {
            Some((_, after)) => rest = after,
            None => {
                rest = tag;
                break;
            }
        }
    }
    out.push_str(rest);
    out.trim_matches(is_py_space)
        .to_lowercase()
        .chars()
        .filter(|&c| is_py_word(c) || c == '-' || c == ' ')
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

/// `name_3` as `("name", 3)`.
fn counted(id: &str) -> Option<(&str, u64)> {
    let (stem, digits) = id.rsplit_once('_')?;
    let all_digits = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    Some((stem, digits.parse().ok().filter(|_| all_digits)?))
}

/// The heading ids one document has given out.
#[derive(Debug, Clone, Default)]
pub struct HeadingIds {
    taken: HashSet<String>,
    /// Per stem, each taken count to a later count that may be free: a heading repeated a thousand
    /// times finds its next count in one step, not a thousand.
    later: HashMap<String, HashMap<u64, u64>>,
}

impl HeadingIds {
    /// The id of a heading that reads `text`, unique among those given out so far. A taken
    /// `name_3` counts on from 3; a count past `u64` is a name like any other and takes `_1`.
    pub fn claim(&mut self, text: &str) -> String {
        let mut id = slug(text);
        while id.is_empty() || !self.taken.insert(id.clone()) {
            let (stem, from) = counted(&id).and_then(|(stem, n)| Some((stem, n.checked_add(1)?))).unwrap_or((&id, 1));
            id = format!("{stem}_{}", self.free(stem, from));
        }
        // `name_03` is taken as itself and holds no count.
        if let Some((stem, n)) = counted(&id).filter(|(stem, n)| format!("{stem}_{n}") == id) {
            if let Some(next) = n.checked_add(1) {
                self.later.entry(stem.to_string()).or_default().insert(n, next);
            }
        }
        id
    }

    /// The first count of `stem` at or after `from` that no taken id holds.
    fn free(&mut self, stem: &str, from: u64) -> u64 {
        let Some(later) = self.later.get_mut(stem) else { return from };
        let mut free = from;
        while let Some(&next) = later.get(&free) {
            free = next;
        }
        let mut at = from;
        while at != free {
            at = later.insert(at, free).unwrap_or(free);
        }
        free
    }

    /// Give every heading of `blocks` its id, in document order.
    pub fn assign(&mut self, blocks: &mut [AnyBlock]) {
        for block in blocks {
            match block {
                AnyBlock::Heading(heading) => {
                    let words: String = heading.spans.iter().filter(|span| span.span_type != SpanType::Image).map(|span| span.text.as_str()).collect();
                    heading.id = Some(self.claim(&words));
                }
                AnyBlock::Blockquote(quote) => self.assign(&mut quote.blocks),
                AnyBlock::UnorderedList(list) => self.assign_items(&mut list.items),
                AnyBlock::OrderedList(list) => self.assign_items(&mut list.items),
                AnyBlock::Paragraph(_)
                | AnyBlock::CodeBlock(_)
                | AnyBlock::Table(_)
                | AnyBlock::ImageBlock(_)
                | AnyBlock::HorizontalRule(_)
                | AnyBlock::RawHtmlBlock(_) => {}
            }
        }
    }

    fn assign_items(&mut self, items: &mut [ListItem]) {
        for item in items {
            self.assign(&mut item.children);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    fn ids(source: &str) -> Vec<String> {
        fn items(items: &[ListItem], out: &mut Vec<String>) {
            items.iter().for_each(|item| collect(&item.children, out));
        }
        fn collect(blocks: &[AnyBlock], out: &mut Vec<String>) {
            for block in blocks {
                match block {
                    AnyBlock::Heading(heading) => out.extend(heading.id.clone()),
                    AnyBlock::Blockquote(quote) => collect(&quote.blocks, out),
                    AnyBlock::UnorderedList(list) => items(&list.items, out),
                    AnyBlock::OrderedList(list) => items(&list.items, out),
                    _ => {}
                }
            }
        }
        let mut blocks = parse(source);
        HeadingIds::default().assign(&mut blocks);
        let mut out = Vec::new();
        collect(&blocks, &mut out);
        out
    }

    /// Each id is the one Python-Markdown's `toc` with `pymdownx.slugs.slugify(case="lower")` gives
    /// the same heading (Markdown 3.11.4, pymdown-extensions 14.0.1), the tasks site's configuration.
    #[test]
    fn a_heading_takes_the_id_the_tasks_site_gives_it() {
        for (heading, id) in [
            ("Status log", "status-log"),
            ("D-02 — Explicit height wins", "d-02--explicit-height-wins"),
            ("**Bold** and `code` and [a link](http://x.y)", "bold-and-code-and-a-link"),
            ("What's new in v1.2?", "whats-new-in-v12"),
            ("Ünïcode Straße 日本語", "ünïcode-straße-日本語"),
            ("snake_case & kebab-case", "snake_case--kebab-case"),
            ("a \t b", "a-b"),
            ("  Trailing spaces   ", "trailing-spaces"),
            ("![alt text](a.png) pic", "pic"),
            ("Über <b>html</b> tag", "über-html-tag"),
        ] {
            assert_eq!(ids(&format!("## {heading}")), [id], "{heading}");
        }
    }

    #[test]
    fn a_repeated_or_empty_id_counts_up_in_document_order() {
        assert_eq!(ids("# Log\n\n## Log\n\n## !!!\n\n## Log\n\n## ???"), ["log", "log_1", "_1", "log_2", "_2"]);
        assert_eq!(ids("## a_1\n\n## a_1\n\n## a"), ["a_1", "a_2", "a"]);
    }

    #[test]
    fn ids_are_unique_across_the_documents_that_share_them() {
        let mut given = HeadingIds::default();
        assert_eq!([given.claim("Status log"), given.claim("Status log")], ["status-log", "status-log_1"]);
    }

    #[test]
    fn a_heading_in_a_quote_or_under_a_list_item_takes_an_id() {
        // A list item's children open at its nested list; a heading after it is the item's child.
        let source = "> ## Quoted\n\n- item\n  - sub\n\n  ## Bulleted\n\n1. item\n   - sub\n\n   ## Numbered\n\n## Quoted";
        assert_eq!(ids(source), ["quoted", "bulleted", "numbered", "quoted_1"]);
    }

    #[test]
    fn a_count_starts_from_the_number_a_taken_id_ends_in() {
        let mut given = HeadingIds::default();
        let claimed: Vec<String> = ["a", "a_5", "a_5", "a", "a_007", "a_007", "a_6"].iter().map(|text| given.claim(text)).collect();
        assert_eq!(claimed, ["a", "a_5", "a_6", "a_1", "a_007", "a_8", "a_7"]);
    }

    #[test]
    fn a_count_past_u64_does_not_overflow() {
        let mut given = HeadingIds::default();
        let last = format!("a_{}", u64::MAX);
        assert_eq!([given.claim(&last), given.claim(&last), given.claim(&format!("a_{}", u64::MAX - 1)), given.claim(&format!("a_{}", u64::MAX - 1))], [last.clone(), format!("{last}_1"), format!("a_{}", u64::MAX - 1), format!("{last}_2")]);
    }

    /// The sizes are the point: a quadratic claim or slug shows up here as a very slow test.
    #[test]
    fn many_repeats_of_one_heading_stay_unique() {
        let mut given = HeadingIds::default();
        let n = 10_000;
        let mut claimed: Vec<String> = (0..n).map(|_| given.claim("a")).collect();
        claimed.extend((1..n).map(|i| given.claim(&format!("a_{i}"))));
        assert_eq!(claimed[n - 1], format!("a_{}", n - 1));
        assert_eq!(claimed[n], format!("a_{n}"));
        assert_eq!(claimed.iter().collect::<HashSet<_>>().len(), claimed.len());
        assert_eq!(slug(&"<".repeat(200_000)), "");
    }
}
