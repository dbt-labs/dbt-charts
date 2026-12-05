//! `display-text case|capitalize-dump`: the probes `chart_svg_dev/case_probe.py` and
//! `tests/test_titlecase_first_char.py` diff against Python.

/// `display-text case <case-value> <text>` — prints `case::apply_case`'s
/// result, for `chart_svg_dev/case_probe.py` (run as a pytest via
/// `tests/test_case_probe.py`) to diff against real
/// `dbt_charts.core.text.case.apply_case`.
fn run_case(args: &[String]) {
    if args.len() < 2 {
        eprintln!("usage: display-text case case-value text");
        std::process::exit(2);
    }
    match display_text::case::apply_case(&args[1], &args[0]) {
        Ok(result) => println!("{result}"),
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    }
}

/// `display-text capitalize-dump` — prints the compiled `titlecase_
/// first_char` exception table as `{"<codepoint>": "<mapped>", ...}`, for
/// `chart_svg_dev/gen_titlecase_first_char.py`'s own probe to diff against
/// a fresh `str.capitalize()` computation — exercises the wired table, not
/// just the generated source file's text.
fn run_capitalize_dump() {
    let entries: Vec<_> = display_text::titlecase_first_char::TITLECASE_FIRST_CHAR_EXCEPTIONS
        .iter()
        .map(|&(cp, s)| (cp.to_string(), s))
        .collect();
    print!("{}", serde_json::json!(entries.into_iter().collect::<std::collections::BTreeMap<_, _>>()));
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("capitalize-dump") => run_capitalize_dump(),
        Some("case") => run_case(&args[2..]),
        _ => {
            eprintln!("usage: display-text case <case-value> <text>");
            eprintln!("       display-text capitalize-dump");
            std::process::exit(2);
        }
    }
}
