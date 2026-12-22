//! The hints Python builds with a code's `hint_generator`, for the codes a card can reach:
//! `Did you mean 'x'?` from `difflib.get_close_matches(value, candidates, n=1, cutoff=0.5)`.
//!
//! [`close_match`] is difflib's `SequenceMatcher` as CPython has it (`find_longest_match` with
//! its junk-free extension loops, the autojunk popularity cut for a second sequence of 200 or
//! more characters, `get_matching_blocks`, `ratio`), because which near miss wins, and which of
//! two equal scores, is part of the text. Registered generators not named in [`PORTED`] yield no
//! hint; `tests/fixtures/hints.json`, written by
//! `tests/test_diagnostic_hints_fixture.py`, is Python's answer and lists every
//! registered generator. This is a port of the Python `hint_generator`s' difflib
//! `get_close_matches` for the codes in [`PORTED`].

use pyrepr::py_str_repr;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

/// The codes whose generator is ported.
pub const PORTED: [&str; 17] = [
    "ERR-DBT-REF-UNKNOWN-NODE",
    "ERR-DBT-MODEL-COLUMN-MISSING",
    "ERR-DBT-SOURCE-UNKNOWN-TABLE",
    "ERR-QUERY-FORMAT-UNKNOWN",
    "ERR-UNKNOWN-QUERY",
    "ERR-QUERY-EMBED-UNKNOWN",
    "ERR-QUERY-CACHE-REF-UNKNOWN",
    "ERR-UNRESOLVED-REFERENCE",
    "ERR-UNKNOWN-THEME",
    "ERR-UNKNOWN-CHART",
    "ERR-EXTENDS-UNRESOLVED",
    "ERR-SOURCE-NOT-FOUND",
    "ERR-FORMAT-INVALID",
    "ERR-UNKNOWN-VARIABLE-OVERRIDE",
    "ERR-UNKNOWN-LISTED-VARIABLE",
    "ERR-PALETTE-UNKNOWN",
    "ERR-INVALID-DEFAULT-THEME",
];

/// Format names that were renamed: a successor in the pool beats a fuzzy match.
const RETIRED_FORMAT_SUCCESSORS: [(&str, &str); 1] = [("number_default", "number")];

/// `RETIRED_VARIANT_SUFFIX_SUCCESSORS` (`diagnostics/hints.py`): a retired companion suffix and the variant that replaced it.
const VARIANT_SUCCESSORS: &[(&str, &str)] = &[
    ("dark", "dark"),
    ("light", "light"),
    ("ghost", "pale"),
    ("ink", "deep"),
];
/// `RETIRED_VARIANT_FAMILIES`.
const RETIRED_FAMILIES: &[&str] = &["vivid-10", "editorial-10"];

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_alias(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// `respell_retired_variant_token` (`diagnostics/hints.py`): the 0.9.0 third-segment spelling that replaced a retired companion token,
/// or `None` for anything outside that closed set of shapes.
pub fn respell_retired_variant(token: &str) -> Option<String> {
    let split = |rest: &'_ str| {
        VARIANT_SUCCESSORS.iter().find_map(|(suffix, variant)| {
            rest.strip_prefix(suffix).map(|r| (r.to_string(), *variant))
        })
    };
    if let Some((tail, v)) = token.strip_prefix("category_").and_then(split) {
        return if tail.is_empty() {
            Some(format!("category.{v}"))
        } else if let Some(slot) = tail.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
            is_digits(slot).then(|| format!("category[{slot}].{v}"))
        } else {
            let alias = tail.strip_prefix('.')?;
            is_alias(alias).then(|| format!("category.{alias}.{v}"))
        };
    }
    for family in RETIRED_FAMILIES {
        let Some((tail, v)) = token
            .strip_prefix(family)
            .and_then(|r| r.strip_prefix('-'))
            .and_then(split)
        else {
            continue;
        };
        if tail.is_empty() {
            return Some(format!("{family}.{v}"));
        }
        if let Some(slot) = tail.strip_prefix('.') {
            return is_digits(slot).then(|| format!("{family}.{slot}.{v}"));
        }
        let shorthand = tail
            .strip_prefix(':')
            .map(|t| t.strip_suffix("_r").unwrap_or(t));
        return match shorthand {
            Some(slot) if is_digits(slot) => Some(format!("{family}{tail}.{v}")),
            _ => (tail == "_r").then(|| format!("{family}_r.{v}")),
        };
    }
    None
}

/// Python's `str.strip()` whitespace: Unicode white space plus the four ASCII separators.
fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

type Index = HashMap<char, Vec<usize>>;

struct Matcher<'a> {
    a: &'a [char],
    b: &'a [char],
    b2j: &'a Index,
}

/// `set_seq2(b)`: index `b`, dropping the characters autojunk finds popular.
fn index(b: &[char]) -> Index {
    let mut b2j: Index = HashMap::new();
    for (j, c) in b.iter().enumerate() {
        b2j.entry(*c).or_default().push(j);
    }
    let n = b.len();
    if n >= 200 {
        let ntest = n / 100 + 1;
        b2j.retain(|_, idx| idx.len() <= ntest);
    }
    b2j
}

impl<'a> Matcher<'a> {
    /// `a` matched against the indexed `b`: `set_seq1(a)` over an already built `set_seq2(b)`.
    fn over(a: &'a [char], b: &'a [char], b2j: &'a Index) -> Self {
        Self { a, b, b2j }
    }

    fn at_a(&self, i: usize) -> Option<char> {
        self.a.get(i).copied()
    }

    fn at_b(&self, j: usize) -> Option<char> {
        self.b.get(j).copied()
    }

    /// The longest matching block of `a[alo..ahi]` and `b[blo..bhi]`, earliest in `a`, then in `b`.
    fn find_longest_match(
        &self,
        alo: usize,
        ahi: usize,
        blo: usize,
        bhi: usize,
    ) -> (usize, usize, usize) {
        let (mut besti, mut bestj, mut bestsize) = (alo, blo, 0);
        let mut j2len: HashMap<usize, usize> = HashMap::new();
        for i in alo..ahi {
            let mut newj2len: HashMap<usize, usize> = HashMap::new();
            if let Some(indexes) = self.at_a(i).and_then(|c| self.b2j.get(&c)) {
                for &j in indexes {
                    if j < blo {
                        continue;
                    }
                    if j >= bhi {
                        break;
                    }
                    let k = if j == 0 {
                        0
                    } else {
                        j2len.get(&(j - 1)).copied().unwrap_or(0)
                    } + 1;
                    newj2len.insert(j, k);
                    if k > bestsize {
                        besti = i + 1 - k;
                        bestj = j + 1 - k;
                        bestsize = k;
                    }
                }
            }
            j2len = newj2len;
        }
        // Extend with the non-junk elements that autojunk left out of `b2j`.
        while besti > alo
            && bestj > blo
            && self.at_a(besti - 1).is_some()
            && self.at_a(besti - 1) == self.at_b(bestj - 1)
        {
            besti -= 1;
            bestj -= 1;
            bestsize += 1;
        }
        while besti + bestsize < ahi
            && bestj + bestsize < bhi
            && self.at_a(besti + bestsize).is_some()
            && self.at_a(besti + bestsize) == self.at_b(bestj + bestsize)
        {
            bestsize += 1;
        }
        (besti, bestj, bestsize)
    }

    /// The sum of the sizes of `get_matching_blocks()`.
    fn matches(&self) -> usize {
        let mut queue = vec![(0, self.a.len(), 0, self.b.len())];
        let mut blocks: Vec<(usize, usize, usize)> = Vec::new();
        while let Some((alo, ahi, blo, bhi)) = queue.pop() {
            let (i, j, k) = self.find_longest_match(alo, ahi, blo, bhi);
            if k > 0 {
                blocks.push((i, j, k));
                if alo < i && blo < j {
                    queue.push((alo, i, blo, j));
                }
                if i + k < ahi && j + k < bhi {
                    queue.push((i + k, ahi, j + k, bhi));
                }
            }
        }
        blocks.iter().map(|b| b.2).sum()
    }

    fn ratio(&self) -> f64 {
        let length = self.a.len() + self.b.len();
        if length == 0 {
            1.0
        } else {
            2.0 * self.matches() as f64 / length as f64
        }
    }
}

/// `difflib.get_close_matches(word, candidates, n=1, cutoff=0.5)`: the best-scoring candidate,
/// the greatest string among equal scores.
fn get_close_match<'a>(word: &str, candidates: &[&'a str]) -> Option<&'a str> {
    close_match_at(word, candidates, 0.5)
}

/// The size of the multiset overlap of `a` and `sorted`, the sorted characters of the other string.
fn overlap(a: &[char], sorted: &[char]) -> usize {
    let mut a: Vec<char> = a.to_vec();
    a.sort_unstable();
    let (mut left, mut right) = (a.iter().peekable(), sorted.iter().peekable());
    let mut shared = 0;
    while let (Some(x), Some(y)) = (left.peek(), right.peek()) {
        match x.cmp(y) {
            std::cmp::Ordering::Less => {
                left.next();
            }
            std::cmp::Ordering::Greater => {
                right.next();
            }
            std::cmp::Ordering::Equal => {
                shared += 1;
                left.next();
                right.next();
            }
        }
    }
    shared
}

/// [`get_close_match`] with the caller's `cutoff`.
pub fn close_match_at<'a>(word: &str, candidates: &[&'a str], cutoff: f64) -> Option<&'a str> {
    let b: Vec<char> = word.chars().collect();
    let b2j = index(&b);
    let mut sorted = b.clone();
    sorted.sort_unstable();
    let mut best: Option<(f64, &'a str)> = None;
    for &x in candidates {
        let a: Vec<char> = x.chars().collect();
        // `get_close_matches` skips a candidate whose `real_quick_ratio` or `quick_ratio` (the length and
        // the multiset overlap, both upper bounds of the score) is under the cutoff: it cannot reach it.
        let total = a.len() + b.len();
        if total > 0 {
            let reach = |matches: usize| 2.0 * matches as f64 / total as f64;
            if reach(a.len().min(b.len())) < cutoff || reach(overlap(&a, &sorted)) < cutoff {
                continue;
            }
        }
        let score = Matcher::over(&a, &b, &b2j).ratio();
        if score >= cutoff && best.is_none_or(|(s, bx)| score > s || (score == s && x > bx)) {
            best = Some((score, x));
        }
    }
    best.map(|(_, x)| x)
}

/// `_suggest_close_match`: the candidates are stripped and blanks dropped.
pub fn close_match(value: &str, available: &[String]) -> Option<String> {
    let candidates: Vec<&str> = available
        .iter()
        .map(|c| c.trim_matches(is_space))
        .filter(|c| !c.is_empty())
        .collect();
    get_close_match(value, &candidates).map(|m| format!("Did you mean {}?", py_str_repr(m)))
}

fn text<'a>(params: &'a BTreeMap<&'static str, Value>, name: &str) -> Option<&'a str> {
    params.get(name)?.as_str()
}

fn pool(params: &BTreeMap<&'static str, Value>) -> Option<Vec<String>> {
    params
        .get("available")?
        .as_array()?
        .iter()
        .map(|v| v.as_str().map(str::to_string))
        .collect()
}

/// `suggest_close_format`: a retired name's successor when the pool holds it, else the closest
/// name in `available`.
pub fn close_format(spec: &str, available: &[String]) -> Option<String> {
    let successor = RETIRED_FORMAT_SUCCESSORS
        .iter()
        .find(|(from, _)| *from == spec)
        .map(|(_, to)| *to)
        .filter(|to| available.iter().any(|a| a == to));
    match successor {
        Some(to) => Some(format!(
            "{} was renamed to {}.",
            py_str_repr(spec),
            py_str_repr(to)
        )),
        None => close_match(spec, available),
    }
}

/// `suggest_layout_chart`: the edit for a layout name that is no chart key, the closest key first.
/// A reference outside a layout has no pool and no hint.
fn layout_chart(name: &str, available: &[String]) -> Option<String> {
    if available.is_empty() {
        return None;
    }
    let keys: Vec<String> = available.iter().map(|k| format!("`{k}`")).collect();
    let rule = format!(
        "Every name in `rows`, `cols` or `grid` is a key under `charts:` ({}).",
        keys.join(", ")
    );
    let candidates: Vec<&str> = available.iter().map(String::as_str).collect();
    Some(match get_close_match(name, &candidates) {
        Some(m) => format!("Did you mean `{m}`? Replace `{name}` with it. {rule}"),
        None => {
            format!("{rule} Replace `{name}` with one of them, or define `{name}` under `charts:`.")
        }
    })
}

/// The hint `code`'s generator makes of `params`, or `None` for no hint (also: a code whose
/// generator is not ported, or params that are not the strings the generator reads).
pub fn generate(code: &str, params: &BTreeMap<&'static str, Value>) -> Option<String> {
    let available = pool(params)?;
    match code {
        "ERR-DBT-REF-UNKNOWN-NODE" => close_match(text(params, "ref_name")?, &available),
        "ERR-UNKNOWN-QUERY" => close_match(text(params, "query_name")?, &available),
        "ERR-QUERY-EMBED-UNKNOWN" | "ERR-QUERY-CACHE-REF-UNKNOWN" => {
            close_match(text(params, "ref")?, &available)
        }
        "ERR-DBT-MODEL-COLUMN-MISSING" => close_match(text(params, "column_name")?, &available),
        "ERR-DBT-SOURCE-UNKNOWN-TABLE" => {
            let name = format!(
                "{}.{}",
                text(params, "source_name")?,
                text(params, "table_name")?
            );
            close_match(&name, &available)
        }
        "ERR-QUERY-FORMAT-UNKNOWN" => close_format(text(params, "spec")?, &available),
        "ERR-FORMAT-INVALID" => close_format(text(params, "spec")?, &available),
        "ERR-UNKNOWN-VARIABLE-OVERRIDE" | "ERR-UNKNOWN-LISTED-VARIABLE" => {
            close_match(text(params, "variable")?, &available)
        }
        "ERR-UNKNOWN-CHART" => close_match(text(params, "chart")?, &available),
        "ERR-UNKNOWN-THEME" => close_match(text(params, "theme")?, &available),
        "ERR-EXTENDS-UNRESOLVED" => close_match(text(params, "entry")?, &available),
        "ERR-SOURCE-NOT-FOUND" => close_match(text(params, "source")?, &available),
        "ERR-UNRESOLVED-REFERENCE" => layout_chart(text(params, "ref")?, &available),
        "ERR-INVALID-DEFAULT-THEME" => close_match(text(params, "theme")?, &available),
        "ERR-PALETTE-UNKNOWN" => {
            let name = text(params, "name")?;
            match respell_retired_variant(name) {
                Some(now) => Some(format!("{} was retired; use {} instead.", py_str_repr(name), py_str_repr(&now))),
                None => close_match(name, &available),
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{close_match_at, Matcher};

    /// `close_match_at` as difflib's `get_close_matches(n=1)` scores it: every candidate in full, none skipped.
    fn every_candidate_scored<'a>(word: &str, candidates: &[&'a str], cutoff: f64) -> Option<&'a str> {
        let b: Vec<char> = word.chars().collect();
        let mut best: Option<(f64, &'a str)> = None;
        for &x in candidates {
            let a: Vec<char> = x.chars().collect();
            let b2j = super::index(&b);
            let score = Matcher::over(&a, &b, &b2j).ratio();
            if score >= cutoff && best.is_none_or(|(s, bx)| score > s || (score == s && x > bx)) {
                best = Some((score, x));
            }
        }
        best.map(|(_, x)| x)
    }

    #[test]
    fn a_close_match_is_the_one_scoring_every_candidate_in_full_picks() {
        let pool = ["dbt-grays", "dbt-blues", "vivid-10", "vivid-5", "clarity", "stark", "neon", "paper", "tone", "theme", "scaffold", "ink", "", "x", "ünï", "dbt-gray"];
        let words = ["dbt-gray", "grays", "theme", "vivid", "vivd-10", "stark", "starks", "paperr", "t", "", "ünïcode", "tone.a", "dbt-blue", "zzzzzz", "ink"];
        for word in words {
            for cutoff in [0.0, 0.3, 0.5, 0.6, 0.75, 0.9, 1.0] {
                assert_eq!(close_match_at(word, &pool, cutoff), every_candidate_scored(word, &pool, cutoff), "{word:?} at {cutoff}");
                assert_eq!(close_match_at(word, &pool[..3], cutoff), every_candidate_scored(word, &pool[..3], cutoff), "{word:?} at {cutoff}");
            }
        }
    }

    use super::respell_retired_variant;

    #[test]
    fn retired_variant_shapes_respell_and_nothing_else_does() {
        for (old, new) in [
            ("category_ink[3]", Some("category[3].deep")),
            ("editorial-10-ghost:4_r", Some("editorial-10:4_r.pale")),
            ("category_light", Some("category.light")),
            ("vivid-10-ghost.3", Some("vivid-10.3.pale")),
            ("vivid-10-ink", Some("vivid-10.deep")),
            ("category_dark.blue.dark", None),
        ] {
            assert_eq!(respell_retired_variant(old).as_deref(), new, "{old}");
        }
    }
}
