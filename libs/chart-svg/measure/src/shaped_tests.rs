//! Expected advances are HarfBuzz's, the browser's shaper, at a font scale of
//! 4096 × upem so no rounding to the scale hides a difference; vertical metrics are the faces' own (fontTools: OS/2 typo metrics when
//! USE_TYPO_METRICS is set, else hhea). Wrap and truncate run in Source Code
//! Pro, whose every glyph, the ellipsis included, advances 0.6 em: 6 px at 10 px.

use super::*;

fn book() -> FontBook {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../dbt-charts/src/dbt_charts/core/render/fonts");
    FontBook::load_dir(&dir).expect("served faces")
}

fn font(family: &str, size: f64, weight: f32) -> Font<'_> {
    Font {
        family,
        size,
        weight: Some(weight),
        italic: false,
        features: &[],
    }
}

const INTER: &str = "'Inter Variable', Inter, system-ui, sans-serif";
const MONO: &str = "'Source Code Pro', monospace";

fn close(got: f64, want: f64) {
    near(got, want, 1e-9);
}

/// rustybuzz rounds a variable face's kerning deltas to whole font units where
/// HarfBuzz keeps their fractions: half a unit per kerned pair, under 0.01 px
/// for these runs.
fn kerned(got: f64, want: f64) {
    near(got, want, 0.01);
}

fn near(got: f64, want: f64, tolerance: f64) {
    assert!((got - want).abs() <= tolerance, "got {got}, want {want}");
}

#[test]
fn a_run_advances_at_its_painted_weight() {
    let b = book();
    close(
        b.run("dbt Charts", &font(INTER, 11.0, 400.0))
            .unwrap()
            .advance,
        54.48974609375,
    );
    kerned(
        b.run("dbt Charts", &font(INTER, 11.0, 700.0))
            .unwrap()
            .advance,
        56.67267084121704,
    );
}

#[test]
fn a_run_is_kerned() {
    let b = book();
    close(
        b.run(
            "50,000",
            &font("'Inter Variable', Inter, sans-serif", 11.0, 400.0),
        )
        .unwrap()
        .advance,
        37.05517578125,
    );
    close(
        b.run("AVATAR", &font(INTER, 20.0, 400.0)).unwrap().advance,
        74.84375,
    );
}

#[test]
fn a_run_measures_in_its_own_face_not_inter() {
    let b = book();
    close(
        b.run("Revenue", &font(MONO, 12.0, 400.0)).unwrap().advance,
        50.4,
    );
    let serif = Font {
        family: "'Source Serif 4', Georgia, serif",
        size: 12.0,
        weight: Some(600.0),
        italic: true,
        features: &[],
    };
    kerned(b.run("Revenue", &serif).unwrap().advance, 43.3136044921875);
    close(
        b.run("Revenue", &font(INTER, 12.0, 400.0)).unwrap().advance,
        48.99609375,
    );
}

#[test]
fn ascent_and_descent_come_from_the_face() {
    let b = book();
    let inter = b.run("Hg", &font(INTER, 10.0, 400.0)).unwrap();
    close(inter.ascent, 1984.0 / 2048.0 * 10.0);
    close(inter.descent, 494.0 / 2048.0 * 10.0);
    let mono = b.run("", &font(MONO, 10.0, 400.0)).unwrap();
    assert_eq!(mono.advance, 0.0);
    close(mono.ascent, 9.84);
    close(mono.descent, 2.73);
}

#[test]
fn a_character_the_primary_lacks_is_set_in_the_next_face_that_maps_it() {
    let b = book();
    let run = b
        .run(
            "a\u{1F600}a",
            &font("'Inter Variable', 'Noto Emoji', sans-serif", 10.0, 400.0),
        )
        .unwrap();
    close(run.advance, 5.615234375 + 12.6953125 + 5.615234375);
    // Noto Emoji's ascent (1900/2048) is below Inter's; its descent (500/2048) is deeper.
    close(run.ascent, 1984.0 / 2048.0 * 10.0);
    close(run.descent, 500.0 / 2048.0 * 10.0);
}

#[test]
fn a_family_with_no_italic_face_paints_its_upright() {
    let b = book();
    let upright = font("'Source Code Pro'", 11.0, 400.0);
    let slanted = Font {
        italic: true,
        ..upright
    };
    assert_eq!(
        b.run("1,234", &upright).unwrap(),
        b.run("1,234", &slanted).unwrap()
    );
}

#[test]
fn an_unserved_family_measures_in_the_next_served_face_else_in_inter() {
    let b = book();
    let courier = b.run(
        "Revenue",
        &font("'Courier New', 'Source Code Pro', monospace", 12.0, 400.0),
    );
    close(courier.unwrap().advance, 50.4);
    // No served face in the stack: Inter, as Python measures it.
    let bare = b.run("Revenue", &font("Courier New", 12.0, 400.0));
    close(bare.unwrap().advance, 48.99609375);
}

/// `fit_lines` in the shaped measurer: the engine title's fit.
fn fit(b: &FontBook, text: &str, f: &Font, width: f64, max_lines: Option<usize>) -> crate::fit::FittedText {
    crate::fit::fit_lines(text, width, &|t| b.run(t, f).map(|run| run.advance), max_lines).unwrap()
}

#[test]
fn the_shaped_measurer_fills_lines_greedily_by_word() {
    let b = book();
    let f = font(MONO, 10.0, 400.0);
    let fitted = fit(&b, "alpha  beta\ngamma", &f, 96.0, None);
    assert_eq!((fitted.lines, fitted.cut), (vec!["alpha beta gamma".to_string()], false));
    assert_eq!(fit(&b, "alpha  beta\ngamma", &f, 60.0, None).lines, ["alpha beta", "gamma"]);
    assert_eq!(fit(&b, "alpha  beta\ngamma", &f, 59.0, None).lines, ["alpha", "beta", "gamma"]);
}

#[test]
fn the_shaped_measurer_breaks_a_long_word_at_a_seam_then_at_a_character() {
    let b = book();
    let f = font(MONO, 10.0, 400.0);
    assert_eq!(fit(&b, "path/to/some_file", &f, 48.0, None).lines, ["path/to/", "some_", "file"]);
    assert_eq!(fit(&b, "abcdefghij", &f, 24.0, None).lines, ["abcd", "efgh", "ij"]);
}

#[test]
fn the_shaped_measurer_cuts_past_the_limit_with_an_ellipsis() {
    let b = book();
    let f = font(MONO, 10.0, 400.0);
    let fitted = fit(&b, "alpha beta gamma delta", &f, 60.0, Some(2));
    assert_eq!((fitted.lines, fitted.cut, fitted.natural_lines), (vec!["alpha beta".to_string(), "gamma del…".to_string()], true, 3));
    assert_eq!(fit(&b, "Revenue by region", &f, 54.0, Some(1)).lines, ["Revenue…"]);
    assert_eq!(fit(&b, "Revenue", &f, 3.0, Some(1)).lines, ["\u{2026}"]);
    assert_eq!(fit(&b, "ab/cdefgh", &f, 30.0, Some(1)).lines, ["ab/c…"]);
}

#[test]
fn the_served_faces_are_the_font_face_rules() {
    let css =
        include_str!("../../../../src/dbt_charts/core/render/fonts/_font_face.css");
    let mut rules: Vec<(String, bool, String)> = css
        .split("@font-face")
        .skip(1)
        .map(|rule| {
            let value = |key: &str| {
                rule.lines()
                    .find_map(|l| l.trim().strip_prefix(key))
                    .map(|v| v.trim_end_matches(';').trim().to_string())
            };
            let family = value("font-family:")
                .expect("family")
                .trim_matches('\'')
                .to_string();
            let italic = value("font-style:").as_deref() == Some("italic");
            let src = value("src:").expect("src");
            let file = src
                .split("/static/fonts/")
                .nth(1)
                .and_then(|f| f.split(".woff2").next());
            (family, italic, file.expect("woff2 file").to_string())
        })
        .collect();
    let mut table: Vec<(String, bool, String)> = PAINTED_FACES
        .iter()
        .map(|(family, italic, file)| {
            (
                family.to_string(),
                *italic,
                file.trim_end_matches(".ttf").to_string(),
            )
        })
        .collect();
    rules.sort();
    table.sort();
    assert_eq!(table, rules);
}

#[test]
fn a_verdict_resolves_the_face_as_the_python_measurer_sums_in() {
    // `FontBook::face_for` (`lib.rs`) reads only the stack's first entry and matches it against
    // the shipped stems (exact, then a prefix with "regular" or "variable", then any prefix, then
    // containment), else the body face: an unserved first entry measures in Inter whatever
    // follows it, and a stem prefix reaches the served family.
    let book = book();
    let advance = |family: &str| {
        book.raw_advance("Wednesday 18", &font(family, 10.0, 400.0))
            .unwrap()
    };
    let inter = advance("Inter Variable");
    let serif = advance("Source Serif 4");
    assert_ne!(inter, serif);
    assert_eq!(advance("Georgia, 'Source Serif 4'"), inter);
    assert_eq!(advance("sans-serif, 'Source Serif 4'"), inter);
    assert_eq!(advance("Inter"), inter);
    assert_eq!(advance("'Source Serif 4', Georgia, serif"), serif);
    assert_eq!(advance("Source Serif"), serif);
    // The ranks: a stem prefix followed by "regular" or "variable" beats any other prefix, and a
    // generic keyword is no family while a fragment of a stem is (containment).
    assert_eq!(
        advance("INTER VARIABLE"),
        advance("InterVariable")
    );
    assert_eq!(advance("Source Serif 4"), advance("SourceSerif4Variable"));
    assert_eq!(advance("serif4"), advance("SourceSerif4-Italic"));
    assert_eq!(advance("serif"), inter);
    assert_eq!(advance("system-ui"), inter);
}

#[test]
fn a_weighted_verdict_on_a_face_without_a_weight_axis_fails_as_python_does() {
    // A static face (Source Code Pro) has no `fvar`; the unweighted sum the parity pass takes reads it as is.
    let book = book();
    let medium = font("'Source Code Pro'", 10.0, 400.0);
    assert_eq!(
        book.weighted_advance("Wednesday 18", &medium),
        Err("text: \"'Source Code Pro'\" has no wght axis to instance at 400".to_string())
    );
    assert!(book.raw_advance("Wednesday 18", &medium).unwrap() > 0.0);
    let inter = font("Inter", 10.0, 600.0);
    assert!(book.weighted_advance("Wednesday 18", &inter).is_ok());
}

#[test]
fn a_weight_naming_no_axis_value_measures_at_the_default_instance_as_python_does() {
    let book = book();
    let inter = font("Inter", 14.0, 600.0);
    let default = book.weighted_advance("Wednesday 18", &font("Inter", 14.0, 400.0)).unwrap();
    assert_eq!(book.painted_advance("Wednesday 18", "Inter", 14.0, None, &[]), Ok(default));
    assert_eq!(book.painted_advance("Wednesday 18", "Inter", 14.0, Some(600.0), &[]), book.weighted_advance("Wednesday 18", &inter));
    assert_ne!(book.painted_advance("Wednesday 18", "Inter", 14.0, Some(600.0), &[]), Ok(default));
    let medium = font("'Source Code Pro'", 10.0, 400.0);
    assert!(book.painted_advance("Wednesday 18", medium.family, 10.0, None, &[]).unwrap() > 0.0);
}

#[test]
fn a_shipped_face_beyond_the_painted_ones_resolves_to_the_same_bytes_each_time() {
    let book = book();
    let medium = font("'Source Code Pro'", 10.0, 400.0);
    let first = book.stack_file(medium.family).bytes();
    let second = book.stack_file(medium.family).bytes();
    assert!(std::ptr::eq(first, second));
}

fn fonts_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../dbt-charts/src/dbt_charts/core/render/fonts")
}

fn font_files() -> Vec<(String, Vec<u8>)> {
    std::fs::read_dir(fonts_dir())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "ttf"))
        .map(|path| (path.file_name().unwrap().to_str().unwrap().to_string(), std::fs::read(&path).unwrap()))
        .collect()
}

/// A book handed its files' bytes does no I/O and measures as the book read from the directory does.
#[test]
fn a_book_built_from_bytes_measures_as_the_directory_book_does() {
    let from_bytes = FontBook::from_files(font_files()).unwrap();
    let text = "Revenue by region, 2024";
    for family in [INTER, MONO] {
        let want = book().run(text, &font(family, 11.0, 400.0)).unwrap();
        let got = from_bytes.run(text, &font(family, 11.0, 400.0)).unwrap();
        assert_eq!(got, want, "{family}");
    }
}

/// A painted face the host did not hand over is an error naming it, never a book that falls back.
#[test]
fn a_book_missing_a_painted_face_is_an_error_naming_it() {
    let files: Vec<_> = font_files().into_iter().filter(|(name, _)| name != "SourceCodePro-Regular.ttf").collect();
    let err = FontBook::from_files(files).err().unwrap();
    assert!(err.contains("SourceCodePro-Regular.ttf"), "{err}");
}

/// A painted face that is not a font is an error too.
#[test]
fn a_book_with_a_painted_face_that_does_not_parse_is_an_error() {
    let files: Vec<_> = font_files()
        .into_iter()
        .map(|(name, bytes)| if name == "NotoEmoji-Regular.ttf" { (name, vec![0u8; 8]) } else { (name, bytes) })
        .collect();
    let err = FontBook::from_files(files).err().unwrap();
    assert!(err.contains("NotoEmoji-Regular.ttf"), "{err}");
}

#[test]
fn a_face_named_by_the_weighted_law_is_served_by_one_file() {
    use crate::weighted::font_file;
    for (family, italic, file) in [
        ("Inter Variable", false, "InterVariable.ttf"),
        ("Inter Variable", true, "InterVariable-Italic.ttf"),
        ("Inter, sans-serif", true, "InterVariable.ttf"),
        ("Source Serif 4", false, "SourceSerif4Variable.ttf"),
        ("Source Serif 4", true, "SourceSerif4-Italic.ttf"),
        ("Georgia", false, "InterVariable.ttf"),
    ] {
        assert_eq!(painted_file(font_file(family, italic)).unwrap(), file, "{family} {italic}");
    }
    assert!(painted_file("Comic Sans").is_err());
}

#[test]
fn a_face_is_instanced_once_per_weight_not_once_per_run() {
    let book = book();
    for _ in 0..3 {
        book.run("Revenue", &font(INTER, 12.0, 400.0)).unwrap();
    }
    assert_eq!(book.instances.lock().unwrap().len(), 1);
    book.run("Revenue", &font(INTER, 12.0, 700.0)).unwrap();
    assert_eq!(book.instances.lock().unwrap().len(), 2);
}

#[test]
fn a_measured_face_is_parsed_once_per_weight_not_once_per_sum() {
    let book = book();
    let first = book.weighted_advance("Jan 2024", &font(INTER, 12.0, 700.0)).unwrap();
    for _ in 0..3 {
        assert_eq!(book.weighted_advance("Jan 2024", &font(INTER, 12.0, 700.0)).unwrap(), first);
    }
    assert_eq!(book.sum_faces.lock().unwrap().len(), 1);
    book.weighted_advance("Jan 2024", &font(INTER, 12.0, 400.0)).unwrap();
    assert_eq!(book.sum_faces.lock().unwrap().len(), 2);
}

#[test]
fn a_run_is_shaped_once_per_text_and_font() {
    let book = book();
    let first = book.run("Jan 2024", &font(INTER, 12.0, 400.0)).unwrap();
    for _ in 0..3 {
        assert_eq!(book.run("Jan 2024", &font(INTER, 12.0, 400.0)).unwrap(), first);
    }
    assert_eq!(book.runs.lock().unwrap().len(), 1);
    book.run("Jan 2024", &font(INTER, 13.0, 400.0)).unwrap();
    book.run("Feb 2024", &font(INTER, 12.0, 400.0)).unwrap();
    assert_eq!(book.runs.lock().unwrap().len(), 3);
}

#[test]
fn the_run_memo_is_bounded() {
    let book = book();
    for n in 0..=RUN_MEMO_CAP {
        book.run(&n.to_string(), &font(INTER, 12.0, 400.0)).unwrap();
    }
    assert!(book.runs.lock().unwrap().len() <= RUN_MEMO_CAP);
}

#[test]
fn a_memoized_run_equals_shaping_it_afresh_for_every_field_of_font() {
    let book = book();
    for family in [INTER, "'Source Serif 4', serif", "no such family"] {
        for size in [0.0, -0.0, 11.5, 12.0] {
            for weight in [None, Some(300.0), Some(400.0), Some(700.0)] {
                for italic in [false, true] {
                    let font = Font { family, size, weight, italic, features: &[] };
                    for text in ["", "Jan 2024", "fi office", "日本語 αβγ", "😀 e\u{301}"] {
                        let bits = |run: Run| (run.advance.to_bits(), run.ascent.to_bits(), run.descent.to_bits());
                        let fresh = bits(book.shape(text, &font).unwrap());
                        assert_eq!(bits(book.run(text, &font).unwrap()), fresh, "{font:?} {text:?}");
                        assert_eq!(bits(book.run(text, &font).unwrap()), fresh, "{font:?} {text:?} (hit)");
                    }
                }
            }
        }
    }
}

#[test]
fn shape_plans_are_keyed_by_the_features_the_face_has_not_the_authored_list() {
    let book = book();
    let tags = |list: &[&str]| list.iter().map(|t| t.to_string()).collect::<Vec<_>>();
    for list in [&["tnum"][..], &["tnum", "tnum"], &["tnum", "zzzz"], &["zzzz", "tnum"], &["zzzz"], &["abcd"], &[]] {
        let features = tags(list);
        book.run("1,234", &Font { features: &features, ..font(INTER, 11.0, 400.0) }).unwrap();
    }
    assert_eq!(book.plan_count(), 2, "one plan with tnum, one without");
}

#[test]
fn a_sum_is_memoized_once_per_input_and_bounded() {
    let book = book();
    for _ in 0..3 {
        book.raw_advance("Jan 2024", &font(INTER, 12.0, 400.0)).unwrap();
    }
    assert_eq!(book.sums.lock().unwrap().len(), 1);
    book.weighted_advance("Jan 2024", &font(INTER, 12.0, 400.0)).unwrap();
    book.raw_advance("Jan 2024", &font(INTER, 13.0, 400.0)).unwrap();
    assert_eq!(book.sums.lock().unwrap().len(), 3);
    for n in 0..=RUN_MEMO_CAP {
        book.raw_advance(&n.to_string(), &font(INTER, 12.0, 400.0)).unwrap();
    }
    assert!(book.sums.lock().unwrap().len() <= RUN_MEMO_CAP);
}

#[test]
fn a_memoized_sum_equals_summing_it_afresh_for_every_input() {
    let book = book();
    for family in [INTER, "'Source Serif 4', serif", "no such family"] {
        for size in [0.0, -0.0, 11.5, 12.0] {
            for weight in [None, Some(300.0), Some(400.0), Some(700.0)] {
                for instanced in [false, true] {
                    for text in ["", "Jan 2024", "fi office", "日本語 αβγ", "😀 e\u{301}"] {
                        let bits = |sum: Result<f64, String>| sum.map(f64::to_bits);
                        let fresh = bits(book.sum_afresh(text, family, size, instanced, weight, &[]));
                        let at = format!("{family} {size} {weight:?} {instanced} {text:?}");
                        assert_eq!(bits(book.raw_sum(text, family, size, instanced, weight, &[])), fresh, "{at}");
                        assert_eq!(bits(book.raw_sum(text, family, size, instanced, weight, &[])), fresh, "{at} (hit)");
                    }
                }
            }
        }
    }
}
