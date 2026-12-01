//! A scope's style as production resolves it (`normalize`'s `theme_style` and nested-scope step): a theme's style with a board's
//! own style layer over it. Over a built-in theme the layer is applied over the theme resolved once; a theme that is not built
//! in has no resolved base to apply over, so its layer resolves the folded whole from scratch.
//!
//! `cascade.rs` keeps the from-scratch fold of a fixture theme as an internal micro-benchmark.

use board_model::board::theme::{built_in_theme, resolve_over_theme};
use board_model::board::BoardBody;
use criterion::{black_box, criterion_group, criterion_main, Criterion};
use model_core::{parse_patch, Leaf, Tri};

type StylePatch = <board_model::style::style::Style as Leaf>::Patch;

/// The style layer a board's YAML writes under `style:`.
fn layer(style: &str) -> StylePatch {
    let text = format!(
        "style:\n{}",
        style
            .lines()
            .map(|l| format!("  {l}\n"))
            .collect::<String>()
    );
    let parsed = parse_patch::<BoardBody>(&yaml::parse_node(&text).unwrap(), None);
    assert!(
        parsed.errors.is_empty(),
        "{:?}",
        parsed.errors.first().map(|e| e.path())
    );
    match parsed.twin.style {
        Tri::Value(style) => *style,
        _ => panic!("no style"),
    }
}

fn theme_style(name: &str) -> StylePatch {
    match &built_in_theme(name).unwrap().style {
        Tri::Value(style) => (**style).clone(),
        _ => panic!("no style"),
    }
}

fn bench(c: &mut Criterion) {
    let clarity = theme_style("clarity");
    let one_leaf = layer("accent: '#ff0000'");
    let nested = layer(
        "background: '#101010'\nfont:\n  color: '#fafafa'\ncharts:\n  table:\n    paginator:\n      font:\n        size: 19\n  bar:\n    marks:\n      bar:\n        color: dbt-grays.3\n",
    );
    let nested_plain = layer(
        "background: '#101010'\nfont:\n  color: '#fafafa'\ncharts:\n  bar:\n    marks:\n      bar:\n        color: dbt-grays.3\n",
    );
    let empty = StylePatch::default();
    let full_theme = theme_style("vivid");
    let mut g = c.benchmark_group("scope");
    for (name, own) in [
        ("no style", &empty),
        ("one leaf", &one_leaf),
        ("nested board without fonts", &nested_plain),
        ("nested board", &nested),
        ("full theme", &full_theme),
    ] {
        g.bench_function(format!("{name}/built-in"), |b| {
            b.iter(|| black_box(resolve_over_theme("clarity", &clarity, own.clone())).is_ok())
        });
    }
    // A theme the cascade has no resolved base for: the same layers over the same style, resolved from scratch.
    g.bench_function("one leaf/custom theme", |b| {
        b.iter(|| {
            black_box(resolve_over_theme(
                "a custom theme",
                &clarity,
                one_leaf.clone(),
            ))
            .is_ok()
        })
    });
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
