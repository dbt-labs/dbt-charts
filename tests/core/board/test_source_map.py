"""Tests for the YAML source map: dotted-path -> SourceRange, built once per
compile from the composed PyYAML node tree (not the old regex line-finder).
"""

from __future__ import annotations

import yaml

from dbt_charts.core.diagnostics.diagnostic import Diagnostic, SourceRange
from dbt_charts.core.parse.source_map import (
    LiteralBlock,
    build_source_index,
    build_source_index_from_node,
)


class TestSourceMap:
    def test_the_node_form_is_what_the_string_form_builds(self) -> None:
        """A caller that already composed the board (the design target) hands
        the node over instead of paying a second scan, and gets the same index."""
        yaml_content = "\n".join(
            [
                "title: t",
                "queries:",
                "  q: |",
                "    select 1",
                "charts:",
                "  c1: {type: line, query: q}",
                "rows:",
                "  - c1",
            ]
        )
        node = yaml.compose(yaml_content, Loader=yaml.SafeLoader)
        assert node is not None
        assert build_source_index_from_node(
            node, yaml_content, "f.yaml"
        ) == build_source_index(yaml_content, "f.yaml")

    def test_top_level_scalar_key_resolves_to_its_line_and_columns(self) -> None:
        from dbt_charts.core.parse.source_map import build_source_index

        yaml_content = "title: My Dashboard\n"
        source_map = build_source_index(yaml_content, "f.yaml").source_map

        assert "title" in source_map
        r = source_map["title"]
        assert r.file == "f.yaml"
        assert r.start_line == 1
        assert r.end_line == 1
        assert r.columns is not None
        assert r.columns.start_col == 1

    def test_nested_mapping_key_resolves_by_dotted_path(self) -> None:
        from dbt_charts.core.parse.source_map import build_source_index

        yaml_content = "\n".join(
            [
                "title: t",
                "charts:",
                "  c1:",
                "    type: line",
                "    query: q1",
            ]
        )
        source_map = build_source_index(yaml_content, "f.yaml").source_map

        assert "charts.c1.type" in source_map
        assert source_map["charts.c1.type"].start_line == 4
        assert "charts.c1.query" in source_map
        assert source_map["charts.c1.query"].start_line == 5

    def test_sequence_items_resolve_by_numeric_index(self) -> None:
        from dbt_charts.core.parse.source_map import build_source_index

        yaml_content = "\n".join(
            [
                "grid:",
                "  items:",
                "    - col: 1",
                "      row: 1",
                "    - col: 2",
                "      row: 1",
            ]
        )
        source_map = build_source_index(yaml_content, "f.yaml").source_map

        assert "grid.items.0.col" in source_map
        assert source_map["grid.items.0.col"].start_line == 3
        assert "grid.items.1.col" in source_map
        assert source_map["grid.items.1.col"].start_line == 5

    def test_empty_content_returns_empty_map(self) -> None:
        from dbt_charts.core.parse.source_map import build_source_index

        assert build_source_index("", "f.yaml").source_map == {}

    def test_unparseable_yaml_returns_empty_map_not_a_crash(self) -> None:
        """A source map for invalid YAML cannot exist — this is the same
        'honestly no position known' outcome as an unresolvable path, not a
        fabricated fallback."""
        from dbt_charts.core.parse.source_map import build_source_index

        assert build_source_index("charts: [unterminated", "f.yaml").source_map == {}

    def test_multiline_value_gets_no_column_span(self) -> None:
        from dbt_charts.core.parse.source_map import build_source_index

        yaml_content = "\n".join(
            [
                "charts:",
                "  c1:",
                "    type: line",
                "    query: q1",
            ]
        )
        source_map = build_source_index(yaml_content, "f.yaml").source_map

        # "charts.c1" spans multiple lines (key on line 2, value ends line 4)
        r = source_map["charts.c1"]
        assert r.start_line == 2
        assert r.end_line == 4
        assert r.columns is None

    def test_a_blocks_range_stops_before_the_next_sibling(self) -> None:
        """PyYAML's ``end_mark`` points at the *next* token, so taking it
        verbatim ran every multi-line range one line long — a whole-block
        squiggle bled into the following key. Both consumers treat
        ``end_line`` as inclusive (``lint.ts`` takes ``doc.line(end_line).to``;
        the LSP takes that line's length), so the overlap was visible.
        """
        from dbt_charts.core.parse.source_map import build_source_index

        yaml_content = "\n".join(
            [
                "charts:",
                "  c1:",
                "    type: line",
                "  c2:",
                "    type: bar",
                "rows:",
                "  - c1",
            ]
        )
        source_map = build_source_index(yaml_content, "f.yaml").source_map

        assert source_map["charts.c1"].end_line == 3
        assert source_map["charts.c2"].end_line == 5
        assert source_map["charts"].end_line == 5
        assert source_map["charts.c1"].end_line < source_map["charts.c2"].start_line

    def test_a_blocks_range_ignores_trailing_blank_lines(self) -> None:
        from dbt_charts.core.parse.source_map import build_source_index

        yaml_content = "\n".join(
            [
                "charts:",
                "  c1:",
                "    type: line",
                "",
                "",
                "rows:",
                "  - c1",
            ]
        )
        source_map = build_source_index(yaml_content, "f.yaml").source_map

        assert source_map["charts.c1"].end_line == 3

    def test_a_comment_documenting_the_next_key_is_not_absorbed(self) -> None:
        """A comment above a key documents *that* key. Walking back over blank
        lines only would stop on it and squiggle someone else's annotation as
        part of the block above — and a leading comment is far more common in
        real board YAML than two blank lines."""
        from dbt_charts.core.parse.source_map import build_source_index

        yaml_content = "\n".join(
            [
                "charts:",
                "  c1:",
                "    type: line",
                "  # c2 shows the other family",
                "  c2:",
                "    type: bar",
            ]
        )
        source_map = build_source_index(yaml_content, "f.yaml").source_map

        assert source_map["charts.c1"].end_line == 3

    def test_a_comment_inside_a_block_scalar_is_kept(self) -> None:
        """`#` inside a block scalar is that scalar's own content, not a YAML
        comment — trimming it would cut the range short."""
        from dbt_charts.core.parse.source_map import build_source_index

        yaml_content = "\n".join(
            [
                "queries:",
                "  q1:",
                "    sql: |",
                "      SELECT 1",
                "      # trailing content, not a comment",
                "charts: {}",
            ]
        )
        source_map = build_source_index(yaml_content, "f.yaml").source_map

        assert source_map["queries.q1.sql"].end_line == 5

    def test_a_collapsed_range_emits_no_columns(self) -> None:
        """An empty block scalar's marks straddle two lines, so the walk-back
        collapses `end_line` back onto `start_line` — but `end.column` still
        belongs to the line the mark landed on. Deriving the span from the
        adjusted lines emits `start_col=3, end_col=1`: inverted, and both
        consumers pass it through unguarded (`lint.ts` hands CodeMirror
        `from > to`; `_lsp_range` emits a backwards Range). Columns come from
        the raw marks instead, so a collapsed range simply has none.
        """
        from dbt_charts.core.parse.source_map import build_source_index

        yaml_content = "queries:\n  q1: |\n\ncharts: {}\n"
        source_map = build_source_index(yaml_content, "f.yaml").source_map

        r = source_map["queries.q1"]
        assert r.start_line == 2
        assert r.end_line == 2
        assert r.columns is None

    def test_block_scalar_range_covers_only_its_body(self) -> None:
        from dbt_charts.core.parse.source_map import build_source_index

        yaml_content = "\n".join(
            [
                "queries:",
                "  q1:",
                "    sql: |",
                "      SELECT 1",
                "      FROM t",
                "charts:",
                "  c1:",
                "    type: line",
            ]
        )
        source_map = build_source_index(yaml_content, "f.yaml").source_map

        r = source_map["queries.q1.sql"]
        assert r.start_line == 3
        assert r.end_line == 5


class TestLiteralBlocks:
    """Dotted-path -> LiteralBlock, for literal (`|`) block scalars only —
    the translation input `stamp_diagnostics` needs to narrow a whole-block
    range down to one SQL token."""

    def test_literal_block_scalar_indent_and_lines_are_captured(self) -> None:
        from dbt_charts.core.parse.source_map import build_source_index

        yaml_content = "\n".join(
            [
                "queries:",
                "  q1:",
                "    sql: |",
                "      SELECT 1",
                "      FROM t",
            ]
        )
        blocks = build_source_index(yaml_content, "f.yaml").literal_blocks
        assert blocks["queries.q1.sql"].indent == 6
        # Dedented, so they can be compared against the SQL a diagnostic's
        # position was measured against.
        assert blocks["queries.q1.sql"].lines == ("SELECT 1", "FROM t")

    def test_block_body_stops_at_the_next_key(self) -> None:
        """PyYAML's end_mark sits on the following token's line, so slicing to
        it drags a dedented fragment of the next key in ("source: db" ->
        "urce: db"). The body must end where the block does."""
        from dbt_charts.core.parse.source_map import build_source_index

        yaml_content = "\n".join(
            [
                "queries:",
                "  q1:",
                "    sql: |",
                "      SELECT 1",
                "      FROM t",
                "    source: db",
                "charts:",
                "  c1:",
                "    type: table",
            ]
        )
        blocks = build_source_index(yaml_content, "f.yaml").literal_blocks
        assert blocks["queries.q1.sql"].lines == ("SELECT 1", "FROM t")

    def test_folded_block_scalar_is_absent(self) -> None:
        """`>` re-flows lines — a sqlglot line/col can't map back to one
        physical source line without reimplementing YAML folding, so this is
        never in the map (stamp_diagnostics keeps the whole-block range)."""
        from dbt_charts.core.parse.source_map import build_source_index

        yaml_content = "\n".join(
            [
                "queries:",
                "  q1:",
                "    sql: >",
                "      SELECT 1",
                "      FROM t",
            ]
        )
        blocks = build_source_index(yaml_content, "f.yaml").literal_blocks
        assert "queries.q1.sql" not in blocks

    def test_plain_scalar_is_absent(self) -> None:
        from dbt_charts.core.parse.source_map import build_source_index

        yaml_content = "queries:\n  q1:\n    sql: SELECT 1\n"
        blocks = build_source_index(yaml_content, "f.yaml").literal_blocks
        assert "queries.q1.sql" not in blocks

    def test_empty_content_returns_empty_map(self) -> None:
        from dbt_charts.core.parse.source_map import build_source_index

        assert build_source_index("", "f.yaml").literal_blocks == {}

    def test_unparseable_yaml_returns_empty_map_not_a_crash(self) -> None:
        from dbt_charts.core.parse.source_map import build_source_index

        assert (
            build_source_index("charts: [unterminated", "f.yaml").literal_blocks == {}
        )


class TestStampDiagnosticsNarrowsSqlPosition:
    """The coordinate translation: a diagnostic carrying sqlglot's SQL-local
    position — as UnparseableSqlError's Diagnostic does — gets its
    just-stamped whole-block range narrowed to the offending token, using the
    block's own start_line (the `sql:` key's line — content always starts on
    the very next line, since YAML requires the `|`/`>` indicator on the
    key's own line) plus the literal block's indent.

    The narrowing is gated on `sql_line_text` matching the authored line
    character-for-character: the parser sees the *resolved* SQL, which is not
    always the authored text.
    """

    _SOURCE_MAP = {
        "queries.q1.sql": SourceRange(file="f.yaml", start_line=3, end_line=5),
    }
    _BLOCKS = {
        "queries.q1.sql": LiteralBlock(indent=6, lines=("SELECT 1", "FROM bogus tbl"))
    }

    def _diagnostic(self, **fields: object) -> Diagnostic:
        from dbt_charts.core.diagnostics.codes_execute import ERR_UNPARSEABLE_SQL

        return Diagnostic.from_code(
            ERR_UNPARSEABLE_SQL,
            message="bad sql",
            path="charts.c1",
            query="q1",
            fields=fields or None,
        )


class TestContainerPaths:
    """Which dotted paths address a mapping/sequence node rather than a scalar.

    A container's range spans its whole body, so a diagnostic about the
    container itself should mark the key line naming it, not condemn every
    line inside. Distinguishing the two cases needs the node kind: a block
    scalar's range is also multi-line with no columns, and *its* whole-block
    range is the correct mark.
    """

    def test_mapping_and_sequence_paths_are_containers(self) -> None:
        from dbt_charts.core.parse.source_map import build_source_index

        yaml_content = "\n".join(
            [
                "title: t",
                "charts:",
                "  c1:",
                "    type: line",
                "rows:",
                "  - c1",
            ]
        )
        containers = build_source_index(yaml_content, "f.yaml").container_paths

        assert "charts" in containers
        assert "charts.c1" in containers
        assert "rows" in containers

    def test_scalar_paths_are_not_containers(self) -> None:
        from dbt_charts.core.parse.source_map import build_source_index

        yaml_content = "\n".join(
            [
                "title: t",
                "queries:",
                "  q1:",
                "    sql: |",
                "      SELECT 1",
                "      FROM t",
            ]
        )
        containers = build_source_index(yaml_content, "f.yaml").container_paths

        assert "title" not in containers
        assert "queries.q1.sql" not in containers
        assert "queries.q1" in containers

    def test_empty_and_unparseable_content_yield_no_containers(self) -> None:
        from dbt_charts.core.parse.source_map import build_source_index

        assert build_source_index("", "f.yaml").container_paths == frozenset()
        assert (
            build_source_index("charts: [unterminated", "f.yaml").container_paths
            == frozenset()
        )


class TestStampDiagnosticsCollapsesContainerRanges:
    """A diagnostic about a container marks its key line, not its whole body.

    Regression: every render warning resolved to `charts.<id>`, whose range
    spans the chart's entire body, so a warning about one field underlined
    30 lines — including the lines that were fine.
    """

    _YAML = "\n".join(
        [
            "charts:",
            "  c1:",
            "    type: line",
            "    x: month",
            "    y: revenue",
            "queries:",
            "  q1:",
            "    sql: |",
            "      SELECT 1",
            "      FROM t",
        ]
    )

    def _map_and_containers(self) -> tuple[dict[str, SourceRange], frozenset[str]]:
        from dbt_charts.core.parse.source_map import build_source_index

        index = build_source_index(self._YAML, "f.yaml")
        return index.source_map, index.container_paths
