//! The run a test builds: `run_result` is the one place a test constructs a [`RunResult`], so a field
//! added to it touches this file and no test. A test that exercises another field sets it on the result.

use board_model::ids::QueryId;
use column_types::Dataset;
use indexmap::IndexMap;

use crate::run::{RenderEnv, RunResult};

/// The instant the recorded twins render at.
pub const RENDERED_AT: &str = "2026-11-06T12:00:00Z";

/// A run of `datasets` and nothing else: no variables, chart errors, empty filters or geo sources, and no link
/// context, rendered at [`RENDERED_AT`].
pub fn run_result(datasets: IndexMap<QueryId, Dataset>) -> RunResult {
    RunResult {
        focused_item: None,
        datasets,
        derived_descriptions: IndexMap::new(),
        truncations: IndexMap::new(),
        default_datasets: IndexMap::new(),
        linked_legends: IndexMap::new(),
        variables: IndexMap::new(),
        overridden: Default::default(),
        dropped: Default::default(),
        presets: Default::default(),
        chart_errors: IndexMap::new(),
        empty_filters: IndexMap::new(),
        automatic_links: IndexMap::new(),
        x_date_ranges: IndexMap::new(),
        fk_column_links: IndexMap::new(),
        geo: IndexMap::new(),
        images: Default::default(),
        image_failures: Default::default(),
        query_errors: Default::default(),
        listings: Default::default(),
        builtins: Default::default(),
        preset_windows: Default::default(),
        env: RenderEnv { link_context: None, interactive_controls: false, page_runtime: false, template_output_bytes: 10_000_000, template_consumed: 0, template_spent: Default::default(), template_ledger: Default::default(), data_as_of: None, is_placeholder: false, rendered_at: RENDERED_AT.parse().expect("RENDERED_AT is an RFC 3339 instant") },
    }
}
