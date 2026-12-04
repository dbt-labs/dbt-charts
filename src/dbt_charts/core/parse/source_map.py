"""YAML source map: dotted authoring path -> SourceRange.

Built once per compile from PyYAML's composed node tree (``yaml.compose()``),
which carries a ``start_mark``/``end_mark`` per node — the first real
(non-regex) source of positions in this codebase, and the first producer of
columns (every range before this shipped with ``columns=None`` because
nothing could fill one).

Compile owns the authored buffer, so the map builder lives here. The
stamping pass (``stamp_diagnostics``) is deliberately separate and takes an
already-built map as a plain argument — it does no parsing and cannot raise.
Render-side diagnostics are located by the engine (``CompiledBoard.locate``).
"""

from __future__ import annotations

from typing import NamedTuple

import yaml

from dbt_charts.core.authoring.paths import join_path
from dbt_charts.core.diagnostics.diagnostic import (
    ColumnSpan,
    SourceRange,
)
from dbt_charts.core.utils import YAML_LOADER


class LiteralBlock(NamedTuple):
    """One literal (``|``) block scalar, as it sits in the board file.

    ``indent`` is the column count YAML strips from each content line — what
    ``stamp_diagnostics`` needs to offset a SQL-local column back into a
    board-file column. ``lines`` are those same content lines already
    dedented, so they can be compared character-for-character against the SQL
    a diagnostic's position was measured against.
    """

    indent: int
    lines: tuple[str, ...]


class SourceIndex(NamedTuple):
    """Everything compile reads out of one board's composed node tree.

    ``source_map`` is the dotted-path -> SourceRange map; ``literal_blocks``
    holds the literal (``|``) block scalars; ``container_paths`` names the
    paths whose node is a mapping or sequence. All three are walks over the
    same tree, so they are built together from one ``yaml.compose()``: parsing
    a board is expensive enough that nothing here may parse it twice.
    """

    source_map: dict[str, SourceRange]
    literal_blocks: dict[str, LiteralBlock]
    container_paths: frozenset[str]


def build_source_index(yaml_content: str, file: str) -> SourceIndex:
    """Compose ``yaml_content`` once and build all three source products from it.

    Returns an empty index when ``yaml_content`` is empty or does not parse —
    positions for invalid YAML cannot exist. Diagnostics simply get
    ``range=None`` downstream, exactly like any other unresolvable path; this
    is not a fallback, it is the same "no position known" outcome by another
    door.
    """
    if not yaml_content:
        return SourceIndex({}, {}, frozenset())
    try:
        root = yaml.compose(yaml_content, Loader=YAML_LOADER)
    except yaml.YAMLError:
        return SourceIndex({}, {}, frozenset())
    if root is None:
        return SourceIndex({}, {}, frozenset())
    return build_source_index_from_node(root, yaml_content, file)


def build_source_index_from_node(
    root: yaml.Node, yaml_content: str, file: str
) -> SourceIndex:
    """The three source products off a tree a caller has already composed.

    ``yaml_content`` is the text ``root`` was composed from — the marks index
    into its lines.
    """
    lines = yaml_content.splitlines()
    source_map: dict[str, SourceRange] = {}
    _walk_node(root, [], file, lines, source_map)
    literal_blocks: dict[str, LiteralBlock] = {}
    _walk_literal_blocks(root, [], lines, literal_blocks)
    container_paths: set[str] = set()
    _walk_containers(root, [], container_paths)
    return SourceIndex(source_map, literal_blocks, frozenset(container_paths))


def _walk_node(
    node: yaml.Node,
    path_parts: list[str],
    file: str,
    lines: list[str],
    out: dict[str, SourceRange],
) -> None:
    if isinstance(node, yaml.MappingNode):
        for key_node, value_node in node.value:
            if not isinstance(key_node, yaml.ScalarNode):
                continue
            child_path = [*path_parts, str(key_node.value)]
            out[join_path(child_path)] = _node_range(
                file, lines, key_node.start_mark, value_node.end_mark
            )
            _walk_node(value_node, child_path, file, lines, out)
    elif isinstance(node, yaml.SequenceNode):
        for idx, item_node in enumerate(node.value):
            child_path = [*path_parts, str(idx)]
            out[join_path(child_path)] = _node_range(
                file, lines, item_node.start_mark, item_node.end_mark
            )
            _walk_node(item_node, child_path, file, lines, out)


def _block_body(lines: list[str], start_idx: int, indent: int) -> list[str]:
    """The block scalar's content lines from ``start_idx``, dedented.

    Bounded by YAML's own rule rather than the node's end mark: the scalar
    owns every line indented at least ``indent``, plus blank lines, and ends
    at the first line that dedents past it. PyYAML's ``end_mark`` sits on the
    *next* token's line, so slicing to it drags a fragment of the following
    key in ("source: db" arriving as "urce: db").
    """
    body: list[str] = []
    for line in lines[start_idx:]:
        if line.strip() and len(line) - len(line.lstrip()) < indent:
            break
        body.append(line[indent:])
    return body


def _walk_literal_blocks(
    node: yaml.Node,
    path_parts: list[str],
    lines: list[str],
    out: dict[str, LiteralBlock],
) -> None:
    """Collect one entry per literal (``|``) block-scalar node.

    A path lands here iff its node is a literal block scalar; folded (``>``)
    and plain/quoted scalars are never added — see ``_narrow_to_sql_token``'s
    docstring for why folding in particular can't be translated safely.
    """
    if isinstance(node, yaml.MappingNode):
        for key_node, value_node in node.value:
            if not isinstance(key_node, yaml.ScalarNode):
                continue
            child_path = [*path_parts, str(key_node.value)]
            if isinstance(value_node, yaml.ScalarNode) and value_node.style == "|":
                # The indicator ("sql: |") is on the key's own line, so the
                # scalar's first content line is always the very next one.
                content_line_idx = value_node.start_mark.line + 1
                if content_line_idx < len(lines):
                    first = lines[content_line_idx]
                    indent = len(first) - len(first.lstrip())
                    out[join_path(child_path)] = LiteralBlock(
                        indent=indent,
                        lines=tuple(_block_body(lines, content_line_idx, indent)),
                    )
            _walk_literal_blocks(value_node, child_path, lines, out)
    elif isinstance(node, yaml.SequenceNode):
        for idx, item_node in enumerate(node.value):
            _walk_literal_blocks(item_node, [*path_parts, str(idx)], lines, out)


def _walk_containers(node: yaml.Node, path_parts: list[str], out: set[str]) -> None:
    """Collect dotted paths whose node is a mapping or sequence, not a scalar.

    A container's range covers its whole body, so a diagnostic about the
    container itself wants the key line naming it rather than every line
    inside. Node kind is the only signal that separates that case from a block
    scalar, whose multi-line, column-less range is *also* what the source map
    produces and whose whole-block mark is correct (a SQL error should
    underline the SQL).
    """
    if isinstance(node, yaml.MappingNode):
        if path_parts:
            out.add(join_path(path_parts))
        for key_node, value_node in node.value:
            if not isinstance(key_node, yaml.ScalarNode):
                continue
            _walk_containers(value_node, [*path_parts, str(key_node.value)], out)
    elif isinstance(node, yaml.SequenceNode):
        if path_parts:
            out.add(join_path(path_parts))
        for idx, item_node in enumerate(node.value):
            _walk_containers(item_node, [*path_parts, str(idx)], out)


def _last_content_line(lines: list[str], start: yaml.Mark, end: yaml.Mark) -> int:
    """0-based index of the last line the value actually occupies.

    PyYAML's ``end_mark`` is exclusive — for a block value it lands on the
    *next* token, or past EOF. Consumers treat the end line as inclusive, so
    it has to be walked back to real content: the mark ends the value on its
    own line only when something precedes it there, otherwise the value
    stopped at the last non-blank line above.
    """
    if end.line < len(lines) and lines[end.line][: end.column].strip():
        return end.line
    idx = end.line - 1
    while idx > start.line and _is_gap(lines[idx], start.column):
        idx -= 1
    return max(idx, start.line)


def _is_gap(line: str, key_column: int) -> bool:
    """Whether a line trails the value rather than belonging to it.

    Blank lines always do. Comments only when they sit at or left of the key's
    own column: a comment above the next key is indented like that key and
    documents *it*, so absorbing it squiggles someone else's annotation. A
    ``#`` line inside a block scalar is indented past the key and is the
    scalar's own content — the end mark lands beyond it, so this walk does see
    it, and trimming it would cut the range short.
    """
    stripped = line.strip()
    if not stripped:
        return True
    return stripped.startswith("#") and (len(line) - len(line.lstrip())) <= key_column


def _node_range(
    file: str, lines: list[str], start: yaml.Mark, end: yaml.Mark
) -> SourceRange:
    """1-based SourceRange from a pair of 0-based PyYAML marks.

    Columns are populated only when start and end share a line — a value
    spanning multiple lines (a nested mapping, a block scalar) covers whole
    lines instead.
    """
    start_line = start.line + 1
    end_line = _last_content_line(lines, start, end) + 1
    # Gate on the RAW marks, not the adjusted end line. When the walk-back
    # collapses a multi-line value down onto its start line, `end.column`
    # belongs to a different physical line — pairing it with `start.column`
    # would describe a span the marks never covered, and could invert
    # (end_col < start_col), which both consumers pass through unguarded.
    columns = (
        ColumnSpan(start_col=start.column + 1, end_col=end.column + 1)
        if start.line == end.line
        else None
    )
    return SourceRange(
        file=file, start_line=start_line, end_line=end_line, columns=columns
    )
