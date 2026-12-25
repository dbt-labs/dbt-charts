//! Writes the cases `wasm/tests/parity.mjs` replays through the WASM build: for a few `tests/it/board_inputs/` boards, the wire inputs of
//! `compile`, `plan` and `renderBoard` (built as a host builds them from the case: the board's files, its plan's variables, the case's query
//! results) and what the native engine answers to them over the same wire code.
//!
//! Run from the repo root: `cargo run --manifest-path libs/chart-svg/Cargo.toml -p engine --example wasm_parity -- <out dir>`
//! (`just chart_svg_dev wasm-parity`).

use std::path::Path;

use engine::compile_context::CompileContext;
use engine::run_input::{PageOptions, RunInput};
use serde_json::{json, Value};

/// Boards a bar, a bar on a dated band axis (its labels read the render's clock), an area, a line, a KPI, a pie and a table each draw.
const CASES: &[&str] = &[
    "area_axis_x_padding@clarity",
    "bar_bind_color_gradient@clarity",
    "bar_band_top_dated@clarity",
    "line-bind-color-layers-direct@clarity",
    "kpi_align_right@clarity",
    "pie_beside_pie@clarity",
    "table_above_text_columns_only@clarity",
];

/// The clock the board cases were recorded under.
const RENDERED_AT: &str = "2026-01-15T12:00:00Z";

fn main() {
    let out = std::env::args().nth(1).expect("the directory to write the cases to");
    std::fs::create_dir_all(&out).expect("the output directory");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let book = measure::shaped::FontBook::load_dir(&manifest.join("../../../dbt-charts/src/dbt_charts/core/render/fonts")).expect("served faces");
    for name in CASES {
        let file = manifest.join("tests/it/board_inputs").join(format!("{}.json", name.replace('@', "%40")));
        let case: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{name}: {e}"))).unwrap();
        let case = &case["value"];
        assert!(case["chart_errors"].as_array().unwrap().is_empty(), "{name}: an injected execute error is not a wire input");

        let mut files = serde_json::Map::new();
        files.insert("board.yml".into(), case["yaml"].clone());
        files.extend(case.get("files").and_then(Value::as_object).cloned().unwrap_or_default());
        // What a compile reads beyond the board: the project's cascade and config, absent in a bare project.
        let files = json!({"files": files, "absent": ["meta.yml", "meta.yaml", "dbt_charts.yml"], "lists": {}, "exists": {}});
        let context = json!({
            "boards_root": ".", "today": "2026-11-06", "default_theme": case["theme"], "sources": {}, "cache_root": {"enabled": true, "ttl": null, "prefetch": false},
            "source_caches": {}, "zones": {}, "sql": [], "named": false, "markdown_metadata_table": false
        });

        let recorded: normalize::RecordedFiles = serde_json::from_value(files.clone()).unwrap();
        let path = project::ProjectPath::try_from("board.yml").unwrap();
        let compiled = serde_json::from_value::<CompileContext>(context.clone()).unwrap().compile(&recorded, &path).unwrap().unwrap_or_else(|e| panic!("{name}: {:?}", e.error));
        let now = RENDERED_AT.parse::<jiff::Timestamp>().unwrap().as_second();
        let board = engine::host::board_of(&compiled).unwrap();
        let plan = engine::plan_on(&compiled, &board, &Default::default(), &Default::default(), now, engine::PlanOptions { active_tab_only: true, ..Default::default() }).unwrap();
        let planned: Value = serde_json::from_str(&plan).unwrap();

        let datasets: serde_json::Map<String, Value> = case["datasets"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(query, dataset)| {
                let key = planned["queries"].as_object().unwrap().keys().find(|key| key.rsplit('#').next() == Some(query)).unwrap_or_else(|| panic!("{name}: the plan has no query {query}"));
                (key.clone(), dataset.clone())
            })
            .collect();
        let run = json!({
            "datasets": datasets, "truncations": {}, "chart_errors": {}, "link_facts": {}, "x_date_ranges": {},
            "variables": {"values": planned["variables"]["render"], "presets": planned["variables"]["presets"], "overridden": [], "dropped": []},
            "clock": {"rendered_at": RENDERED_AT},
            "host": {"page_runtime": false, "interactive_controls": false, "template_output_bytes": 10_000_000, "template_output_consumed": 0},
            "images": {}, "image_failures": {}, "builtins": {}, "derived_formats": {}, "derived_descriptions": {}, "geo": {}, "default_view": {"kind": "same_as_run"}, "linked_legends": {}
        });
        let options = json!({"background": "own", "grid": false, "margins": false, "spacing": false});

        let facts = serde_json::from_value::<RunInput>(run.clone()).unwrap().into_facts().unwrap();
        let page = serde_json::from_value::<PageOptions>(options.clone()).unwrap().into_page(&compiled, None).unwrap();
        let (rendered, report) = engine::wire_render::render_wire(&compiled, facts, &page, &book).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(!rendered.svg.is_empty());

        let case = json!({
            "name": name, "board_path": "board.yml", "files": files, "context": context.to_string(),
            "plan_given": "{}", "plan_builtins": "{}", "now_epoch": now,
            "run": run.to_string(), "options": options.to_string(),
            "expected": {"plan": plan, "routing_key": engine::routing_key::routing_key(&compiled, &plan).unwrap(), "svg": rendered.svg, "report": report},
        });
        std::fs::write(Path::new(&out).join(format!("{}.json", name.replace('@', "-"))), case.to_string()).unwrap();
    }
}
