"""Tests for the highlight manifest renderer (in scripts/gen_highlight_artifacts.py) and the committed board.json artifact.

Two assertions:
1. The manifest's enum sets match the engine's board grammar.
2. The committed board.json is in sync with generator output.

A committed tmLanguage.json copy is kept in sync by a guard test outside
dbt-charts/, not covered here.
"""

from __future__ import annotations

import importlib.util
import json
import sys

from dbt_charts.core.board_grammar import board_grammar

from .._paths import DBT_CHARTS_DIR, DBT_CHARTS_PKG_DIR

_MANIFEST_PATH = DBT_CHARTS_PKG_DIR / "data" / "highlighting" / "board.json"

_spec = importlib.util.spec_from_file_location(
    "gen_highlight_artifacts",
    DBT_CHARTS_DIR / "scripts" / "gen_highlight_artifacts.py",
)
assert _spec is not None and _spec.loader is not None
_script = importlib.util.module_from_spec(_spec)
sys.modules[_spec.name] = _script  # the dataclass resolves its module by name
_spec.loader.exec_module(_script)
render_highlight_manifest = _script.render_highlight_manifest


class TestGenerateScriptPaths:
    def test_generate_script_writes_to_committed_manifest_path(self) -> None:
        """gen_highlight_artifacts.py's MANIFEST_PATH must point at the committed board.json."""
        assert _script.MANIFEST_PATH == _MANIFEST_PATH


class TestHighlightManifestMatchesGrammar:
    def test_chart_types_match_the_grammar(self) -> None:
        grammar = board_grammar()
        manifest = render_highlight_manifest(grammar)
        assert set(manifest.enum_values_by_key["type"]) == set(grammar["chart_types"])

    def test_input_types_match_the_grammar(self) -> None:
        grammar = board_grammar()
        manifest = render_highlight_manifest(grammar)
        assert set(manifest.enum_values_by_key["input"]) == set(
            grammar["variable_input_types"]
        )

    def test_top_level_keys_match_the_grammar(self) -> None:
        grammar = board_grammar()
        manifest = render_highlight_manifest(grammar)
        assert set(manifest.top_level_keys) == set(grammar["top_level_keys"])

    def test_sql_block_scalar_keys_non_empty(self) -> None:
        manifest = render_highlight_manifest(board_grammar())
        assert "sql" in manifest.sql_block_scalar_keys
        assert "query" in manifest.sql_block_scalar_keys

    def test_sql_block_scalar_parents_names_the_queries_shorthand(self) -> None:
        """Block scalars directly under top-level ``queries:`` are SQL by structure."""
        manifest = render_highlight_manifest(board_grammar())
        assert manifest.sql_block_scalar_parents == ["queries"]
        assert manifest.to_dict()["sql_block_scalar_parents"] == ["queries"]


class TestCommittedManifestInSync:
    def test_committed_highlight_manifest_in_sync(self) -> None:
        """Committed board.json must match render_highlight_manifest(board_grammar())."""
        manifest = render_highlight_manifest(board_grammar())
        committed = json.loads(_MANIFEST_PATH.read_text())
        generated = manifest.to_dict()
        assert committed == generated, (
            "dbt_charts/data/highlighting/board.json is out of sync. "
            "Run: just gen-highlight-artifacts"
        )
