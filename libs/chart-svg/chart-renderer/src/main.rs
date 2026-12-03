//! chart-renderer CLI — spike binary.
//!
//!   chart-renderer payload.json out.svg [--bench N] [--bench-parse N]
//!
//! The payload envelope (see lib.rs) names the chart family via
//! `resolved.chart_type`; rendering dispatches to the family module.

use std::time::Instant;

use chart_renderer::families::table::width::{measure_natural_width, MeasurePayload};
use chart_renderer::{board, rasterize, render_fitted, render_measured, Payload};
use measure::FontBook;

/// Resolve a payload-relative `fonts_dir` against the directory holding
/// `payload_path`, so a committed fixture's `fonts_dir` stays
/// machine-portable — `None` when the payload carries no `fonts_dir` at
/// all. Shared by `load_fonts` (measurement) and `--embed-fonts` (raw
/// `.woff2` bytes, item d), which both need the SAME resolved directory.
fn resolve_fonts_dir(fonts_dir: &Option<String>, payload_path: &str) -> Option<std::path::PathBuf> {
    let d = fonts_dir.as_ref()?;
    let base = std::path::Path::new(payload_path)
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    Some(if std::path::Path::new(d).is_absolute() {
        std::path::PathBuf::from(d)
    } else {
        base.join(d)
    })
}

/// `FontBook::empty()` when `fonts_dir` is absent.
fn load_fonts(fonts_dir: &Option<String>, payload_path: &str) -> FontBook {
    match resolve_fonts_dir(fonts_dir, payload_path) {
        Some(resolved) => match FontBook::load_dir(&resolved.to_string_lossy()) {
            Ok(fb) => fb,
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(1);
            }
        },
        None => FontBook::empty(),
    }
}

/// `chart-renderer board <payload|-> <out|-> [--report path] [--embed-fonts]`
/// — item (a) of the R1 engine contract. `-` for the payload arg reads it from stdin; `-`
/// for the out arg writes the SVG to stdout (never mixed with the status
/// line the file-path form still prints, so a stdout consumer sees only
/// SVG bytes). The render report — the per-chart status list (item b:
/// `rendered`/`refused` per chart id) plus the board-level box list this
/// binary always wrote as `<out>.boxes.json` before this PR — goes to
/// `--report <path>` when given, else to stderr as one JSON line when
/// `out` is `-` (stdout is spoken for), else to `<out>.boxes.json` as
/// before: the file-path form's on-disk contract is unchanged, only its
/// content gained the `chart_statuses` key (`board_sweep.py`, the one
/// production consumer of that file, reads `items`/`container` only).
///
/// A board-level failure (bad payload, a board law this composer does not
/// model — tabs, an unrecognized layout, etc.) still exits non-zero with
/// `render error: <message>` on stderr; a single chart's own refusal no
/// longer reaches this level at all (`board::render_chart_item` catches it
/// and paints an error card, item b).
fn run_board(args: &[String]) {
    if args.len() < 2 {
        eprintln!("usage: chart-renderer board <payload.json|-> <out.svg|-> [--report path] [--embed-fonts]");
        std::process::exit(2);
    }
    let payload_arg = args[0].as_str();
    let out_arg = args[1].as_str();
    let report_path = flag_value(args, "--report");

    let raw = if payload_arg == "-" {
        let mut buf = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf)
            .expect("read board payload from stdin");
        buf
    } else {
        std::fs::read_to_string(payload_arg).expect("read board payload")
    };
    // A malformed/drifted payload (a producer out of step with `sizing::
    // ChartDefaultsDoc` — R3-H1: `engine_payload.py` once omitted
    // `histogram`) must surface as a NAMED refusal, the same `render
    // error:` shape every other board-level law violation uses — never a
    // raw Rust panic, which the cutover plan's error mapping cannot read
    // as anything but ERR_INTERNAL.
    let payload: board::BoardPayload = serde_json::from_str(&raw).unwrap_or_else(|e| {
        eprintln!("render error: board payload does not match the engine contract: {e}");
        std::process::exit(1);
    });
    // Stdin carries no filesystem location to resolve a relative fonts_dir
    // against — resolve it against the working directory instead, same as
    // an omitted fonts_dir already falls through to via `Path::new(".")`.
    let fonts_base = if payload_arg == "-" { "." } else { payload_arg };
    let fonts = load_fonts(&payload.fonts_dir, fonts_base);

    // Computed once here (board::render_board computes its own copy
    // internally — see size_board's doc) purely so board_sweep.py can diff
    // Rust's own boxes against production's SIZED board without reading
    // them back out of the composed SVG.
    let (boxes, container, _fresh_render) =
        board::size_board(&payload, &fonts).unwrap_or_else(|e| {
            eprintln!("render error: {e}");
            std::process::exit(1);
        });
    let items =
        board::size_board_items_json(&payload, &fonts, &boxes).unwrap_or_else(|e| {
            eprintln!("render error: {e}");
            std::process::exit(1);
        });

    // The derived row title shift of every drawn layout item beside the one the
    // payload carries, so a harness can prove the derivation against production's.
    let title_shifts: Vec<serde_json::Value> = board::derive_title_shifts(&payload, &fonts, &items)
        .unwrap_or_else(|e| {
            eprintln!("render error: {e}");
            std::process::exit(1);
        })
        .iter()
        .map(|s| {
            serde_json::json!({
                "path": s.pointer(),
                "supplied": {"title_dy": s.supplied.title_dy, "body_dy": s.supplied.body_dy},
                "derived": {"title_dy": s.derived.title_dy, "body_dy": s.derived.body_dy},
            })
        })
        .collect();

    let (svg, painted_markup) = board::render_board(&payload, &fonts).unwrap_or_else(|e| {
        eprintln!("render error: {e}");
        std::process::exit(1);
    });
    // Item (d): --embed-fonts REPLACES the composed SVG's own URL-mode
    // @font-face roster with a standalone one carrying only the families
    // this board actually painted with, as base64 data: URIs — no external
    // font references left in the output (HIGH 3). Face SELECTION scans
    // `painted_markup` (content only), never `svg` (which still carries the
    // URL roster itself, a false-positive source — R2 review round). The
    // italics markdown emphasis consumed while painting were recorded on the
    // payload by `render_board` and join the declared ones.
    let svg = if args.iter().any(|a| a == "--embed-fonts") {
        let embed_fonts_dir = resolve_fonts_dir(&payload.fonts_dir, fonts_base);
        chart_renderer::embed_fonts::embed_used_fonts(
            svg,
            &payload.font_registry,
            &payload.font_face_css,
            &painted_markup,
            &payload.painted_italics,
            embed_fonts_dir
                .as_deref()
                .map(|p| p.to_string_lossy().into_owned())
                .as_deref(),
        )
        .unwrap_or_else(|e| {
            eprintln!("render error: {e}");
            std::process::exit(1);
        })
    } else {
        svg
    };

    let report = serde_json::json!({
        "items": items,
        "container": {
            "width": container.width,
            "height": container.height,
            "content_width": container.content_width,
            "content_height": container.content_height,
        },
        "chart_statuses": payload.report.borrow().clone(),
        "title_shifts": title_shifts,
    });
    let report_str = serde_json::to_string(&report).unwrap();

    if out_arg == "-" {
        use std::io::Write;
        // render_board's return has no trailing newline; production's own
        // render_board_svg doesn't add one either, so stdout must not.
        std::io::stdout()
            .write_all(svg.as_bytes())
            .expect("write svg to stdout");
    } else {
        std::fs::write(out_arg, &svg).expect("write svg");
    }

    match report_path {
        Some(path) => std::fs::write(path, &report_str).expect("write report"),
        None if out_arg == "-" => eprintln!("{report_str}"),
        None => {
            let boxes_path = std::path::Path::new(out_arg).with_extension("boxes.json");
            std::fs::write(&boxes_path, &report_str).expect("write report sidecar");
        }
    }

    if out_arg != "-" {
        println!("wrote {out_arg} ({} bytes)", svg.len());
    }
}

/// `chart-renderer case <case-value> <text>` — prints `case::apply_case`'s
/// result, for `chart_svg_dev/case_probe.py` (run as a pytest via
/// `tests/test_case_probe.py`) to diff against real
/// `dbt_charts.core.text.case.apply_case`.
fn run_case(args: &[String]) {
    if args.len() < 2 {
        eprintln!("usage: chart-renderer case case-value text");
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

/// Read a `--flag value` pair out of a raw arg slice — the same shape
/// `run_board`'s own `--report` lookup and `main`'s `--bench`/`--bench-parse`
/// use, pulled out once now that `png`/`pdf` need a second flag
/// (`--fonts-dir`) beside `png`'s own `--scale`.
fn flag_value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

/// `svg.data` (stdin when `svg_arg == "-"`, else the file's bytes) — the
/// same `-`-means-stdin convention `run_board` established for item (a).
fn read_svg_input(svg_arg: &str) -> Vec<u8> {
    if svg_arg == "-" {
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut std::io::stdin(), &mut buf).expect("read svg from stdin");
        buf
    } else {
        std::fs::read(svg_arg).expect("read svg file")
    }
}

/// Write `bytes` to `out_arg` (stdout when `out_arg == "-"`, else the file)
/// — the same `-`-means-stdout convention `run_board` established.
fn write_output(out_arg: &str, bytes: &[u8]) {
    if out_arg == "-" {
        std::io::Write::write_all(&mut std::io::stdout(), bytes).expect("write to stdout");
    } else {
        std::fs::write(out_arg, bytes).expect("write output file");
    }
}

/// `chart-renderer png <svg.svg|-> <out.png|-> [--scale N] --fonts-dir DIR` and
/// `chart-renderer pdf <svg.svg|-> <out.pdf|-> --fonts-dir DIR`: the library's
/// `rasterize` exports. `--fonts-dir` is `get_fonts_dir()` in production.
fn run_export(format: &str, args: &[String]) {
    if args.len() < 2 {
        eprintln!("usage: chart-renderer {format} <svg.svg|-> <out|-> [--scale N] --fonts-dir DIR");
        std::process::exit(2);
    }
    let scale: f32 = flag_value(args, "--scale")
        .map(|v| {
            v.parse().unwrap_or_else(|_| {
                eprintln!("error: --scale must be a number, got {v:?}");
                std::process::exit(2);
            })
        })
        .unwrap_or(1.0);
    let Some(fonts_dir) = flag_value(args, "--fonts-dir") else {
        eprintln!("error: {format} refuses to render with no --fonts-dir");
        std::process::exit(1);
    };
    let svg = String::from_utf8(read_svg_input(&args[0])).unwrap_or_else(|e| {
        eprintln!("render error: svg input is not valid utf-8: {e}");
        std::process::exit(1);
    });
    let fonts_dir = std::path::Path::new(fonts_dir);
    let bytes = match format {
        "png" => rasterize::svg_to_png(&svg, scale, fonts_dir),
        _ => rasterize::svg_to_pdf(&svg, fonts_dir),
    }
    .unwrap_or_else(|e| {
        eprintln!("render error: {e}");
        std::process::exit(1);
    });
    write_output(&args[1], &bytes);
}

/// `chart-renderer capitalize-dump` — prints the compiled `titlecase_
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

/// `chart-renderer table-width <payload|->` — the width production's
/// `measure_table_natural_width` gives one table, as `{"natural_width": N}`
/// (`null` with nothing to hug). The payload is the table's resolved chart and
/// its rows (`MeasurePayload`); a table the engine does not draw refuses with
/// `render error: <message>` and a non-zero exit, like every other command.
fn run_table_width(args: &[String]) {
    if args.is_empty() {
        eprintln!("usage: chart-renderer table-width <payload.json|->");
        std::process::exit(2);
    }
    let raw = if args[0] == "-" {
        let mut buf = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf)
            .expect("read table-width payload from stdin");
        buf
    } else {
        std::fs::read_to_string(&args[0]).expect("read table-width payload")
    };
    let payload: MeasurePayload = serde_json::from_str(&raw).unwrap_or_else(|e| {
        eprintln!("render error: table-width payload does not match the engine contract: {e}");
        std::process::exit(1);
    });
    let fonts_base = if args[0] == "-" { "." } else { args[0].as_str() };
    let fonts = load_fonts(&payload.fonts_dir, fonts_base);
    let natural = measure_natural_width(&payload, &fonts).unwrap_or_else(|e| {
        eprintln!("render error: {e}");
        std::process::exit(1);
    });
    println!("{}", serde_json::json!({ "natural_width": natural }));
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 2 && args[1] == "table-width" {
        run_table_width(&args[2..]);
        return;
    }
    if args.len() >= 2 && args[1] == "board" {
        run_board(&args[2..]);
        return;
    }
    if args.len() >= 2 && args[1] == "capitalize-dump" {
        run_capitalize_dump();
        return;
    }
    if args.len() >= 2 && args[1] == "case" {
        run_case(&args[2..]);
        return;
    }
    if args.len() >= 2 && args[1] == "png" {
        run_export("png", &args[2..]);
        return;
    }
    if args.len() >= 2 && args[1] == "pdf" {
        run_export("pdf", &args[2..]);
        return;
    }
    if args.len() < 3 {
        eprintln!(
            "usage: chart-renderer payload.json out.svg [--bench N] [--bench-parse N] \
             [--dump-layout <path|->] [--diagnostics <path>]"
        );
        eprintln!(
            "       chart-renderer board <payload|-> <out|-> [--report path] [--embed-fonts]"
        );
        eprintln!("       chart-renderer png <svg|-> <out|-> [--scale N] [--fonts-dir DIR]");
        eprintln!("       chart-renderer pdf <svg|-> <out|-> [--fonts-dir DIR]");
        eprintln!("       chart-renderer measure font-path size text");
        eprintln!("       chart-renderer table-width <payload|->");
        std::process::exit(2);
    }
    let raw = std::fs::read_to_string(&args[1]).expect("read payload");
    let payload: Payload = serde_json::from_str(&raw).expect("parse payload");
    let fonts = load_fonts(&payload.fonts_dir, &args[1]);
    let diagnostics_path = flag_value(&args, "--diagnostics");
    let write_diagnostics = |doc: serde_json::Value| {
        if let Some(path) = diagnostics_path {
            std::fs::write(path, doc.to_string()).expect("write diagnostics");
        }
    };
    let output = render_measured(&payload, &fonts).unwrap_or_else(|e| {
        write_diagnostics(serde_json::json!({ "error": e }));
        eprintln!("render error: {e}");
        std::process::exit(1);
    });
    write_diagnostics(serde_json::json!({ "warnings": output.warnings, "natural_height": output.natural_height }));
    let svg = output.svg;
    std::fs::write(&args[2], format!("{svg}\n")).expect("write svg");
    let dump_layout = flag_value(&args, "--dump-layout");
    // A dump to stdout keeps stdout pure JSON; the human line moves aside.
    if dump_layout == Some("-") {
        eprintln!("wrote {} ({} bytes)", args[2], svg.len());
    } else {
        println!("wrote {} ({} bytes)", args[2], svg.len());
    }
    if let Some(path) = dump_layout {
        let layout = chart_renderer::render_layout(&payload, &fonts).unwrap_or_else(|e| {
            eprintln!("layout dump error: {e}");
            std::process::exit(1);
        });
        let json = serde_json::to_string_pretty(&layout).expect("layout serializes");
        write_output(path, format!("{json}\n").as_bytes());
    }

    let flag_n =
        |name: &str| -> Option<usize> { flag_value(&args, name).and_then(|v| v.parse().ok()) };

    if let Some(n) = flag_n("--bench") {
        let _ = render_fitted(&payload, &fonts);
        let mut times = Vec::with_capacity(n);
        for _ in 0..n {
            let t0 = Instant::now();
            let out = render_fitted(&payload, &fonts).unwrap();
            times.push(t0.elapsed().as_secs_f64() * 1000.0);
            std::hint::black_box(out);
        }
        report("render only", &mut times);
    }
    if let Some(n) = flag_n("--bench-parse") {
        let mut times = Vec::with_capacity(n);
        for _ in 0..n {
            let t0 = Instant::now();
            let parsed: Payload = serde_json::from_str(&raw).unwrap();
            let out = render_fitted(&parsed, &fonts).unwrap();
            times.push(t0.elapsed().as_secs_f64() * 1000.0);
            std::hint::black_box(out);
        }
        report("parse + render", &mut times);
    }
}

fn report(label: &str, times: &mut [f64]) {
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = times.len();
    let mean: f64 = times.iter().sum::<f64>() / n as f64;
    println!(
        "{label} x{n}: median {:.4}ms  mean {mean:.4}ms  min {:.4}ms",
        times[n / 2],
        times[0]
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_value_finds_the_argument_right_after_the_flag_name() {
        let args: Vec<String> = ["board", "in.json", "out.svg", "--report", "r.json"]
            .map(String::from)
            .to_vec();
        assert_eq!(flag_value(&args, "--report"), Some("r.json"));
        assert_eq!(flag_value(&args, "--scale"), None);
    }

    #[test]
    fn flag_value_at_the_end_with_no_value_is_none() {
        let args: Vec<String> = ["board", "in.json", "out.svg", "--report"]
            .map(String::from)
            .to_vec();
        assert_eq!(flag_value(&args, "--report"), None);
    }
}
