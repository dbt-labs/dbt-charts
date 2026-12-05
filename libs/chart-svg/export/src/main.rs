//! `chart-export png|pdf`: export a board SVG.

use export::rasterize;

/// Read a `--flag value` pair out of a raw arg slice (`png`'s `--scale`, `--fonts-dir`).
fn flag_value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

/// The SVG's bytes: stdin when `svg_arg == "-"`, else the file's.
fn read_svg_input(svg_arg: &str) -> Vec<u8> {
    if svg_arg == "-" {
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut std::io::stdin(), &mut buf).expect("read svg from stdin");
        buf
    } else {
        std::fs::read(svg_arg).expect("read svg file")
    }
}

/// Write `bytes` to `out_arg`: stdout when `out_arg == "-"`, else the file.
fn write_output(out_arg: &str, bytes: &[u8]) {
    if out_arg == "-" {
        std::io::Write::write_all(&mut std::io::stdout(), bytes).expect("write to stdout");
    } else {
        std::fs::write(out_arg, bytes).expect("write output file");
    }
}

/// `chart-export png <svg.svg|-> <out.png|-> [--scale N] --fonts-dir DIR` and
/// `chart-export pdf <svg.svg|-> <out.pdf|-> --fonts-dir DIR`: the library's
/// `rasterize` exports. `--fonts-dir` is `get_fonts_dir()` in production.
fn run_export(format: &str, args: &[String]) {
    if args.len() < 2 {
        eprintln!("usage: chart-export {format} <svg.svg|-> <out|-> [--scale N] --fonts-dir DIR");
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some(format @ ("png" | "pdf")) => run_export(format, &args[2..]),
        _ => {
            eprintln!("usage: chart-export png <svg|-> <out|-> [--scale N] --fonts-dir DIR");
            eprintln!("       chart-export pdf <svg|-> <out|-> --fonts-dir DIR");
            std::process::exit(2);
        }
    }
}
