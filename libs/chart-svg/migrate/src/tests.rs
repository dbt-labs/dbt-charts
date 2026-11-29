//! Engine features no ported module uses yet (`rewrite`, `conflicts_with`,
//! `expansion`, `chart_type`) on synthetic moves against real frozen grammars.

use std::sync::Arc;

use serde_json::json;

use crate::apply::{apply_conditional_move, apply_move, Applied, MigrationError};
use crate::catalog::grammar;
use crate::decl::{path, ConditionalMove, Grammars, Mapped, Move, Rewritten};

fn doc(text: &str) -> yaml::Node {
    yaml::parse_node(text).expect("parses")
}

fn grammars(source: &'static str, target: &'static str) -> Grammars {
    Grammars {
        source,
        target,
        source_schema: grammar(source).expect("source"),
        target_schema: grammar(target).expect("target"),
    }
}

fn html_policy_move() -> Move {
    let g = grammars("0.4.0", "0.5.0");
    g.suffix_rename_moves(&[(&["html_policy"], &["allow_html"])], None, None)
        .into_iter()
        .next()
        .expect("allow_html is declared in both grammars")
}

#[test]
fn rewrite_rebuilds_the_value_and_notes_a_change() {
    let mut m = html_policy_move();
    m.rewrite = Some(Arc::new(|v| match v {
        serde_json::Value::Bool(true) => Rewritten::Value(json!("trusted-raw")),
        _ => Rewritten::Drop,
    }));
    m.rewrite_note = Some("html widened");
    let mut yes = doc("title: T\ntext: hi\nallow_html: true\n");
    let mut out = Applied::default();
    apply_move(&mut yes, &m, &json!(null), &mut out).expect("applies");
    assert_eq!(yes.to_json()["html_policy"], json!("trusted-raw"));
    assert_eq!(out.notices, ["html widened"]);
}

#[test]
fn a_rewrite_keeps_a_timestamp_it_hands_back_unchanged() {
    let mut m = html_policy_move();
    m.rewrite = Some(Arc::new(|v| {
        let mut out = v.clone();
        out["n"] = json!(2);
        Rewritten::Value(out)
    }));
    let mut node = doc("title: T\ntext: hi\nallow_html:\n  at: 2020-01-02\n  n: 1\n");
    apply_move(&mut node, &m, &json!(null), &mut Applied::default()).expect("applies");
    let at = crate::doc::at(&node, &["html_policy".to_string(), "at".to_string()]).expect("kept");
    assert!(matches!(&at.kind, yaml::Kind::Scalar(yaml::Value::Timestamp(t)) if t == "2020-01-02"));
    assert_eq!(node.to_json()["html_policy"]["n"], json!(2));
}

#[test]
fn rewrite_drop_strikes_the_source_and_leaves_nothing() {
    let mut m = html_policy_move();
    m.rewrite = Some(Arc::new(|_| Rewritten::Drop));
    let mut no = doc("title: T\ntext: hi\nallow_html: false\n");
    apply_move(&mut no, &m, &json!(null), &mut Applied::default()).expect("applies");
    assert_eq!(no.to_json(), json!({"title": "T", "text": "hi"}));
}

#[test]
fn conflicts_with_refuses_a_competing_spelling() {
    let mut m = html_policy_move();
    m.conflicts_with = vec![path(&["title"])];
    let mut d = doc("title: T\ntext: hi\nallow_html: true\n");
    let err = apply_move(&mut d, &m, &json!(null), &mut Applied::default()).expect_err("conflict");
    assert!(matches!(err, MigrationError::Conflict(m) if m.contains("'title' is also set")));
}

#[test]
fn chart_type_gates_a_move_to_its_family() {
    let g = grammars("0.4.0", "0.5.0");
    let mut moves = g.suffix_rename_moves(&[(&["max_number"], &["number"])], None, Some("kpi"));
    assert!(!moves.is_empty());
    let m = moves.remove(0);
    let board = "style:\n  text:\n    column:\n      number: 2\ntext: hi\n";
    let mut d = doc(board);
    apply_move(&mut d, &m, &json!(null), &mut Applied::default()).expect("applies");
    // A board outside any chart holds no `kpi` type, so the gated move leaves it alone.
    assert_eq!(d.to_json(), doc(board).to_json());
    let mut outside = m.clone();
    outside.chart_type = Some(String::new());
    apply_move(&mut d, &outside, &json!(null), &mut Applied::default()).expect("applies");
    assert_eq!(
        d.to_json()["style"]["text"]["column"],
        json!({"max_number": 2})
    );
}

#[test]
fn expansion_turns_a_scalar_into_the_mapping_its_leaves_declare() {
    let g = grammars("0.9.0", "0.10.0");
    let mut moves = g.suffix_rename_moves(
        &[(&["legend", "position"], &["legend", "position"])],
        None,
        None,
    );
    let mut m = moves.remove(0);
    m.expansion = Some(Arc::new(
        [(
            "top-left".to_string(),
            vec![
                ("edge", Mapped::Str("top".into())),
                ("overlay", Mapped::Bool(true)),
            ],
        )]
        .into_iter()
        .collect(),
    ));
    let board = chart_with_legend_position();
    let mut d = doc(&board);
    apply_move(&mut d, &m, &json!(null), &mut Applied::default()).expect("applies");
    let legend = &d.to_json()["charts"]["c"]["style"]["legend"]["position"];
    assert_eq!(legend, &json!({"edge": "top", "overlay": true}));
}

fn chart_with_legend_position() -> String {
    "queries:\n  q:\n    sql: select 1\ncharts:\n  c:\n    type: bar\n    query: q\n    x: m\n    y: v\n    style:\n      legend:\n        position: top-left\n".to_string()
}

mod reader {
    use crate::catalog::current_grammar;
    use crate::validate::{first_rejection, is_valid};

    fn current() -> &'static crate::schema::Schema {
        current_grammar().expect("current grammar")
    }

    #[test]
    fn if_then_picks_a_chart_family_by_its_type() {
        let g = current();
        let board = |ty: &str| {
            super::doc(&format!(
                "queries:\n  q:\n    sql: select 1\ncharts:\n  c:\n    type: {ty}\n    query: q\n    value: v\n"
            ))
        };
        assert!(is_valid(g.root(), g.root(), &board("kpi")));
        assert!(!is_valid(g.root(), g.root(), &board("bar")));
    }

    #[test]
    fn additional_properties_false_names_the_unexpected_keys() {
        let g = current();
        let d = super::doc("title: T\ntext: hi\nbogus: 1\nalso_bogus: 2\n");
        assert_eq!(
            first_rejection(g.root(), &d).as_deref(),
            Some("Additional properties are not allowed ('also_bogus', 'bogus' were unexpected)")
        );
    }

    #[test]
    fn a_bare_dollar_matches_before_a_trailing_newline_as_pythons_does() {
        let ok = |pattern: &str, text: &str| {
            let schema = serde_json::json!({ "pattern": pattern });
            let d = super::doc(&format!(
                "k: {}\n",
                serde_json::to_string(text).expect("json")
            ));
            is_valid(&schema, &schema, crate::doc::child(&d, "k").expect("k"))
        };
        assert!(ok("^red$", "red\n") && !ok("^red$", "red\n\n"));
        assert!(!ok("^(?!auto$)[a-z\n]*$", "auto\n") && ok("^(?:[^#]|$)", "\n"));
        assert!(ok("^a\\$$", "a$") && ok("^[$]$", "$") && !ok("^[$]$", "$\n\n"));
    }

    #[test]
    fn a_pattern_with_lookahead_is_read() {
        let schema = serde_json::json!({"pattern": "^(?!auto$)[a-z]*$"});
        let ok = |t: &str| {
            let d = super::doc(&format!("k: {t}\n"));
            is_valid(&schema, &schema, crate::doc::child(&d, "k").expect("k"))
        };
        assert!(ok("blue") && !ok("auto"));
    }
}

fn kpi_tone_move() -> ConditionalMove {
    ConditionalMove {
        source: "0.4.0",
        target: "0.5.0",
        chart_type: "kpi",
        old_tail: path(&["style", "tone"]),
        new_tail: path(&["support", "tone"]),
        sibling_tail: path(&["support"]),
        drop_warning: "dropped {chart!r}".into(),
    }
}

const KPI: &str = "charts:\n  k:\n    type: kpi\n    query: q\n    value: v\n";

#[test]
fn a_conditional_move_lands_in_its_existing_sibling() {
    let mut d = doc(&format!(
        "{KPI}    support:\n      value: w\n    style:\n      tone: good\n"
    ));
    let mut out = Applied::default();
    apply_conditional_move(&mut d, &kpi_tone_move(), &mut out).expect("applies");
    let kpi = &d.to_json()["charts"]["k"];
    assert_eq!(kpi["support"], json!({"value": "w", "tone": "good"}));
    assert!(
        kpi.get("style").is_none(),
        "the emptied style block goes with it"
    );
    assert!(out.notices.is_empty());
}

#[test]
fn a_conditional_move_onto_an_authored_destination_conflicts() {
    let mut d = doc(&format!(
        "{KPI}    support:\n      tone: bad\n    style:\n      tone: good\n"
    ));
    let err = apply_conditional_move(&mut d, &kpi_tone_move(), &mut Applied::default())
        .expect_err("conflict");
    assert!(matches!(err, MigrationError::Conflict(m) if m.contains("in chart 'k'")));
}

mod catalog {
    use crate::catalog::{entries, grammar};
    use crate::registry::Registry;

    #[test]
    fn every_released_version_is_embedded_and_every_module_contributes() {
        for e in entries() {
            let g = grammar(&e.version).unwrap_or_else(|| panic!("{} not embedded", e.version));
            assert!(
                g.root().get("properties").is_some(),
                "{} did not parse",
                e.version
            );
        }
        let reg = Registry::get();
        for (v, _) in crate::MODULES {
            let n = |s: &str| reg.moves_from(s).len() + reg.deletions_from(s).len();
            let source = entries()
                .iter()
                .find(|e| e.version == *v)
                .and_then(|e| e.predecessor.clone());
            assert!(
                n(source.as_deref().unwrap_or("")) > 0,
                "module {v} registered nothing"
            );
        }
    }

    #[test]
    fn every_pattern_in_the_frozen_files_compiles() {
        fn walk(v: &serde_json::Value, bad: &mut Vec<String>) {
            match v {
                serde_json::Value::Object(m) => {
                    if let Some(p) = m.get("pattern").and_then(|p| p.as_str()) {
                        if !crate::validate::pattern_compiles(p) {
                            bad.push(p.to_string());
                        }
                    }
                    m.values().for_each(|x| walk(x, bad));
                }
                serde_json::Value::Array(a) => a.iter().for_each(|x| walk(x, bad)),
                _ => {}
            }
        }
        let mut bad = Vec::new();
        for e in entries() {
            walk(grammar(&e.version).expect("embedded").root(), &mut bad);
        }
        assert!(bad.is_empty(), "{bad:?}");
    }
}

mod write_leaf {
    use crate::doc::write_leaf;
    use serde_json::json;

    fn written(text: &str, at: &[&str], value: Option<serde_json::Value>) -> serde_json::Value {
        let mut node = yaml::parse_node(text).expect("parses");
        let at: Vec<String> = at.iter().map(|s| s.to_string()).collect();
        write_leaf(&mut node, &at, value.as_ref());
        node.to_json()
    }

    #[test]
    fn a_write_creates_the_mappings_it_passes_through_inside_a_list() {
        assert_eq!(
            written(
                "rows:\n  - a: 1\n",
                &["rows", "0", "legend", "edge"],
                Some(json!("auto"))
            ),
            json!({"rows": [{"a": 1, "legend": {"edge": "auto"}}]})
        );
    }

    #[test]
    fn a_strike_takes_the_mappings_it_empties_but_keeps_the_list_item() {
        assert_eq!(
            written(
                "rows:\n  - a:\n      b: 1\n",
                &["rows", "0", "a", "b"],
                None
            ),
            json!({"rows": [{}]})
        );
        assert_eq!(
            written(
                "tabs:\n  items:\n    - t: 1\n    - a:\n        b: 1\n        c: 2\n",
                &["tabs", "items", "1", "a", "b"],
                None
            ),
            json!({"tabs": {"items": [{"t": 1}, {"a": {"c": 2}}]}})
        );
    }
}

/// FNV-1a over the declarations of each source version, in registry order, so a change to what a
/// module declares (or to the order its moves come out in) shows as that version's hash moving.
fn declaration_hashes() -> std::collections::BTreeMap<&'static str, u64> {
    use std::collections::BTreeMap;
    let all = crate::registry::Registry::build().all;
    let mut lines: BTreeMap<&'static str, String> = BTreeMap::new();
    // A map prints in hash order, so each is sorted by its printed entries.
    fn sorted<K: std::fmt::Debug, V: std::fmt::Debug>(map: &std::collections::HashMap<K, V>) -> Vec<String> {
        let mut out: Vec<String> = map.iter().map(|(k, v)| format!("{k:?}={v:?}")).collect();
        out.sort();
        out
    }
    for m in &all.moves {
        let mut notes: Vec<_> = m.drop_notes.iter().collect();
        notes.sort();
        lines.entry(m.source).or_default().push_str(&format!(
            "move {} {} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {} {} {} {:?} {:?}\n",
            m.source,
            m.target,
            m.old_path,
            m.new_path,
            m.value_map.as_deref().map(sorted),
            m.expansion.as_deref().map(sorted),
            notes,
            m.sub_board_prefixes,
            m.rewrite_note,
            m.chart_type,
            m.rewrite.is_some(),
            m.rewrite_in_document.is_some(),
            m.merge,
            m.conflicts_with,
            m.drop_notes.len(),
        ));
    }
    for d in &all.deletions {
        lines.entry(d.source).or_default().push_str(&format!("deletion {d:?}\n"));
    }
    for c in &all.conditional_moves {
        lines.entry(c.source).or_default().push_str(&format!("conditional {c:?}\n"));
    }
    for k in &all.map_key_deletions {
        lines.entry(k.source).or_default().push_str(&format!("map_key {k:?}\n"));
    }
    lines
        .into_iter()
        .map(|(version, text)| {
            let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
            (version, hash)
        })
        .collect()
}

/// `data_domain_moves` walks the target schema's generated table where main walks the source schema:
/// both give the same places a scale target holds `domain` across 0.12.0 to 0.13.0.
#[test]
fn the_domain_moves_agree_with_a_walk_of_the_source_schema() {
    let g = grammars("0.12.0", "0.13.0");
    let tail = path(&["domain"]);
    let by_source: std::collections::BTreeSet<_> = crate::fields::Fields::new(g.source_schema)
        .paths(&std::collections::BTreeSet::from([tail.clone()]))
        .into_iter()
        .filter(|p| p.ends_with(&tail) && g.target_schema.path_exists(p, false))
        .filter(|p| {
            let hinge = [&crate::v0_12_0::holder(p, 1)[..], &path(&["hinge"])[..]].concat();
            g.source_schema.path_exists(&hinge, false)
        })
        .collect();
    let by_target: std::collections::BTreeSet<_> = crate::v0_13_0::data_domain_moves(&g)
        .into_iter()
        .map(|m| m.old_path)
        .collect();
    assert!(!by_source.is_empty());
    assert_eq!(by_target, by_source);
}

/// A hash of what each version module declares, in registry order. A version a module adds later
/// needs no entry; a hash that moves here is a change to a migration.
const PINNED_DECLARATIONS: &[(&str, u64)] = &[
    ("0.10.0", 0xcb21420bd4e99073),
    ("0.11.0", 0x2453c58ec17301cd),
    ("0.12.0", 0x30292ffa42c30c8b),
    ("0.13.0", 0x50bacf67a86e91e4),
    ("0.3.1", 0xe3ae423a1a6ade86),
    ("0.4.0", 0xb7bfd03800533be7),
    ("0.5.0", 0xd6d11f5277d9b68d),
    ("0.6.0", 0xe88b30d037d2e982),
    ("0.7.0", 0xaa7b63a1eddab902),
    ("0.9.0", 0x6c392c09fa403af9),
];

#[test]
fn each_version_module_declares_its_pinned_moves() {
    let built = declaration_hashes();
    for (version, pinned) in PINNED_DECLARATIONS {
        assert_eq!(built.get(version), Some(pinned), "declarations of {version}");
    }
}

/// The field-tree answers compiled into `tables_generated.rs` are what the grammars give now.
/// Regenerate with `UPDATE_GENERATED=1 cargo test -p migrate generated_tables`.
#[test]
fn generated_tables_match_the_grammars() {
    let recorded = crate::tables::testing::record(|| {
        crate::registry::Registry::build();
    });
    let rendered = crate::tables::testing::render(&recorded);
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/src/tables_generated.rs");
    if std::env::var("UPDATE_GENERATED").is_ok() {
        std::fs::write(file, &rendered).expect("tables_generated.rs is writable");
    }
    let committed = std::fs::read_to_string(file).expect("tables_generated.rs reads");
    assert!(
        committed == rendered,
        "tables_generated.rs is stale: UPDATE_GENERATED=1 cargo test -p migrate generated_tables"
    );
}

/// A lookup the committed tables have no answer for fails as a release build does, naming the
/// regeneration command; only the generator's own recording computes it.
#[test]
#[should_panic(expected = "tables_generated.rs has no answer for 0.4.0>0.5.0")]
fn a_suffix_rename_with_no_generated_answer_fails_with_the_regeneration_hint() {
    grammars("0.4.0", "0.5.0").suffix_rename_moves(&[(&["no_such_tail"], &["other_tail"])], None, None);
}

#[test]
#[should_panic(expected = "tables_generated.rs has no answer for 0.4.0>0.5.0")]
fn a_token_respell_with_no_generated_answer_fails_with_the_regeneration_hint() {
    grammars("0.4.0", "0.5.0").token_respell_moves(&std::sync::Arc::new(crate::decl::ValueMap::new()), &["no_such_scalar"], &["no_such_list"], &[]);
}

#[test]
#[should_panic(expected = "tables_generated.rs has no answer for 0.5.0 ")]
fn a_paths_ending_with_no_generated_answer_fails_with_the_regeneration_hint() {
    grammars("0.4.0", "0.5.0").paths_ending(&std::collections::BTreeSet::from([vec!["no_such_tail".to_string()]]));
}

#[test]
#[should_panic(expected = "tables_generated.rs has no answer for 0.3.1")]
fn nesting_prefixes_with_no_generated_answer_fails_with_the_regeneration_hint() {
    let _ = grammars("0.4.0", "0.3.1").nesting_prefixes();
}
