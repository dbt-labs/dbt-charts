//! Where each key of a document sits in its text.

use std::collections::HashMap;

use dbt_yaml::StringNode;
use diagnostic::Diagnostic;

use crate::node::Seg;

/// Where each keyed path sits: its (0-based line, 0-based character column).
pub type KeyPositions = HashMap<Vec<Seg>, (usize, usize)>;

/// The (0-based line, 0-based character column) of every mapping key with a
/// scalar spelling, by document path. The raw tree is walked, merge keys and
/// aliases unresolved, so a path names what the text spells.
pub fn key_lines(text: &str) -> Result<KeyPositions, Vec<Diagnostic>> {
    let tree = StringNode::from_str(text)
        .map_err(|e| vec![crate::load_error(text, &e)])?;
    let mut out = HashMap::new();
    walk(text, &tree, &mut Vec::new(), &mut out);
    Ok(out)
}

fn position(text: &str, index: usize) -> (usize, usize) {
    let head = text.get(..index).unwrap_or("");
    let line = head.matches('\n').count();
    let column = head.rsplit('\n').next().map_or(0, |l| l.chars().count());
    (line, column)
}

fn walk(
    text: &str,
    node: &StringNode,
    prefix: &mut Vec<Seg>,
    out: &mut KeyPositions,
) {
    match node {
        StringNode::Mapping(pairs, _) => {
            for (key, value) in pairs {
                let (StringNode::Scalar(name, span) | StringNode::QuotedScalar(name, span)) = key
                else {
                    continue;
                };
                prefix.push(Seg::Key(name.clone()));
                out.insert(prefix.clone(), position(text, span.start.index));
                walk(text, value, prefix, out);
                prefix.pop();
            }
        }
        StringNode::Sequence(items, _) => {
            for (i, item) in items.iter().enumerate() {
                prefix.push(Seg::Index(i));
                walk(text, item, prefix, out);
                prefix.pop();
            }
        }
        _ => {}
    }
}

/// Each node spelled as an anchor or an alias, by document path (list
/// positions as digit strings, a merge key's entries in its own mapping): the
/// 1-based line of the key holding it, shallowest only, in document order.
pub fn anchored_lines(text: &str) -> Result<Vec<(Vec<String>, usize)>, Vec<Diagnostic>> {
    let tree = StringNode::from_str(text).map_err(|e| vec![crate::load_error(text, &e)])?;
    let mut out = Vec::new();
    anchored(text, &tree, &mut Vec::new(), 0, &mut out);
    Ok(out)
}

fn anchored(
    text: &str,
    node: &StringNode,
    prefix: &mut Vec<String>,
    line: usize,
    out: &mut Vec<(Vec<String>, usize)>,
) {
    let start = match node {
        StringNode::Scalar(_, s)
        | StringNode::QuotedScalar(_, s)
        | StringNode::Sequence(_, s)
        | StringNode::Mapping(_, s) => s.start.index,
    };
    if text.get(start..).is_some_and(|rest| rest.starts_with(['&', '*'])) {
        out.push((prefix.clone(), line + 1));
        return;
    }
    match node {
        StringNode::Mapping(pairs, _) => {
            for (key, value) in pairs {
                let (StringNode::Scalar(name, span) | StringNode::QuotedScalar(name, span)) = key
                else {
                    continue;
                };
                let merge = name == "<<";
                if !merge {
                    prefix.push(name.clone());
                }
                anchored(text, value, prefix, position(text, span.start.index).0, out);
                if !merge {
                    prefix.pop();
                }
            }
        }
        StringNode::Sequence(items, _) => {
            for (i, item) in items.iter().enumerate() {
                let start = match item {
                    StringNode::Scalar(_, s)
                    | StringNode::QuotedScalar(_, s)
                    | StringNode::Sequence(_, s)
                    | StringNode::Mapping(_, s) => s.start.index,
                };
                prefix.push(i.to_string());
                anchored(text, item, prefix, position(text, start).0, out);
                prefix.pop();
            }
        }
        _ => {}
    }
}
