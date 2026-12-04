"""Comment-preserving edits to authored board YAML.

Round-tripping a board through a YAML dump destroys its comments and layout on
every edit. The engine edits the text instead: it finds (or creates) the line
holding a path's leaf and rewrites only that line, leaving every other line
byte-identical.
"""

from __future__ import annotations

from dbt_charts import _engine
from dbt_charts.core.authoring.paths import split_path

# A list of strings or numbers is a leaf: it is written as one flow line
# (`y: ["revenue", "cost"]`). A mapping value would have to be laid out over
# lines the setter never rewrites.
ScalarLeaf = str | int | float | bool | list[str] | list[int | float]


def set_board_values(yaml_text: str, updates: dict[str, ScalarLeaf | None]) -> str:
    """Set or delete scalar leaves in board YAML, preserving everything else.

    Only the leading top-level mapping region of the text is edited: the first
    line that is no key, blank, comment or ``---`` ends it, and everything after
    (a Cloud markdown board's prose body) passes through byte-identical.

    Args:
        yaml_text: Board YAML with LF line endings; CRLF is refused rather than
            mixed with the LF-only lines the setter writes.
        updates: Dotted path to value. A path addresses a top-level key
            (``"title"``), a nested leaf (``"style.frame.margin"``) or a leaf
            inside a sequence item, where a numeric segment indexes the sequence
            (``"rows.0.cols.1.title"``). ``None`` deletes a scalar leaf (a no-op
            when absent; a key holding a mapping is refused) and takes every
            ancestor it leaves holding no keys with it. Missing parents are
            created as block mappings, two spaces in.

    Returns:
        The edited text. Replacing a leaf rewrites its whole line, so an inline
        comment on that exact line is dropped; comments elsewhere survive.

    Raises:
        ValueError: The path touches a flow-style mapping, an anchor or alias, a
            duplicate key, a non-mapping value in the middle of it, a nested
            mapping on a set or delete, a sequence index out of range, or a
            delete that would empty a sequence item (removing it renumbers every
            item after it); a multi-line string in a list value; CRLF input; or
            front matter that no longer parses after the edit.
    """
    return _engine.set_board_values(
        yaml_text, [(split_path(path), value) for path, value in updates.items()]
    )
