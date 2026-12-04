"""YAML syntax parsing: raw text to a mapping or node tree, with line-context errors."""

from __future__ import annotations

import re
from typing import Any

import yaml

from dbt_charts.core.errors import ParseError
from dbt_charts.core.utils import BoardLoader, UniqueKeyLoader

# This module only sees raw content, so the file is unknown here; the compiler
# rebuilds the error with the real name, as it does for an empty document.
UNNAMED_YAML_SOURCE = "the given YAML content"

# The breaks libyaml counts a line on; a mark's ``line`` indexes this split.
_YAML_BREAK_RE = re.compile(r"\r\n|[\n\r\x85\u2028\u2029]")


def load_yaml_mapping(
    content: str,
) -> dict[str, Any]:  # type-state: explicit_any — raw YAML mapping
    """Parse a YAML string into a top-level mapping.

    Raises ``ParseError`` (with line context) on syntax errors, empty
    documents, or a non-mapping top-level value.
    """
    return mapping_from_node(compose_yaml(content), content)


def compose_yaml(content: str) -> yaml.Node:
    """Scan ``content`` once into its node tree.

    The one scan a board pays. The mapping (``mapping_from_node``) and the
    source map (``build_source_index_from_node``) are both walks over the tree
    this returns, so a caller that needs both composes here and hands the node
    to each rather than scanning the text twice.

    Raises ``ParseError`` (with line context) on a syntax error, or on an
    empty document — there is no tree to hand back.
    """
    # The loader is driven directly: this is the mapping's own scan, not a
    # second `yaml.compose` of the same text beside the source map's.
    try:
        node = UniqueKeyLoader(content).get_single_node()
    except yaml.YAMLError as e:
        raise yaml_syntax_error(e, content, source=UNNAMED_YAML_SOURCE) from e
    if node is None:
        raise _empty_document_error()
    return node


def mapping_from_node(
    node: yaml.Node, content: str
) -> dict[str, Any]:  # type-state: explicit_any — raw YAML mapping
    """Construct the top-level mapping from a composed node tree.

    Construction is where ``UniqueKeyLoader`` refuses a duplicate key, so the
    check holds for a tree composed elsewhere exactly as it does for
    ``load_yaml_mapping``'s own. ``content`` only enriches the error with its
    line context.
    """
    # `deep=True` builds every nested node before returning, which is where
    # `construct_mapping`'s duplicate-key check runs for each of them. It
    # also flattens merge keys into the tree in place, so a caller that
    # walks the node for positions does so before this.
    try:
        parsed_data = UniqueKeyLoader("").construct_object(node, deep=True)
    except yaml.YAMLError as e:
        raise yaml_syntax_error(e, content, source=UNNAMED_YAML_SOURCE) from e

    if parsed_data is None:
        raise _empty_document_error()
    if not isinstance(parsed_data, dict):
        raise ParseError(f"YAML must be a mapping, got {type(parsed_data).__name__}")

    return parsed_data


def yaml_syntax_error(
    e: yaml.YAMLError, content: str, *, source: str, note: str = ""
) -> ParseError:
    """The ``ERR-YAML-SYNTAX`` error for a PyYAML failure in ``content``.

    ``source`` names the file in the message and ``note`` adds a closing
    sentence after the quoted line. The position is read from
    ``problem_mark`` (the actual error position, e.g. where an unterminated flow
    sequence was found to be missing its close). It is only present on
    ``yaml.error.MarkedYAMLError``, not the plain ``yaml.YAMLError`` base, so
    this is a genuine type-narrowing check on a third-party exception.
    """
    from dbt_charts.core.diagnostics.codes_compile import ERR_YAML_SYNTAX

    if not (isinstance(e, yaml.error.MarkedYAMLError) and e.problem_mark is not None):
        return ParseError.from_code(
            ERR_YAML_SYNTAX, source=source, where="", problem=str(e), quoted_line=""
        )
    line = e.problem_mark.line + 1
    column = e.problem_mark.column + 1
    lines = _YAML_BREAK_RE.split(content)
    offending = lines[line - 1].strip() if line <= len(lines) else ""
    return ParseError.from_code(
        ERR_YAML_SYNTAX,
        source=source,
        where=f" at line {line}, column {column}",
        problem=": ".join(part for part in (e.context, e.problem) if part),
        quoted_line=(f"\n    {offending}" if offending else "")
        + (f"\n{note}" if note else ""),
        line=line,
        column=column,
    )


def load_yaml_text(
    content: str,
    *,
    source: str,
    loader: type[BoardLoader] = UniqueKeyLoader,
) -> Any:  # type-state: explicit_any — raw parsed YAML of any shape
    """Parse a non-board authored file (meta, ``extends:`` fragment, import).

    Raises ``ParseError`` (``ERR-YAML-SYNTAX``) naming ``source``. The position
    stays in the message only: the diagnostic is stamped against the board being
    compiled, and a line number in another file would underline the wrong line.
    """
    try:
        return yaml.load(content, Loader=loader)  # noqa: S506 — repo loaders only
    except yaml.YAMLError as e:
        err = yaml_syntax_error(e, content, source=source)
        err.line = err.column = None
        raise err from e


def _empty_document_error() -> ParseError:
    """The one ``ParseError`` raised for a comment-only/blank/null document.

    Stamped with its own registered code, not left to default to ERR-INTERNAL
    (``core/errors.py``'s fallback for an unmigrated raise site) — this one
    *is* migrated, it just can't name the file yet: ``compiler.py``'s
    ``_parse_error_to_diagnostics`` rebuilds the message with the file name
    once it knows one (``load_yaml_mapping`` only ever sees raw content, never a
    board's identity).
    """
    from dbt_charts.core.diagnostics.codes_compile import ERR_EMPTY_YAML_DOCUMENT

    err = ParseError("Empty YAML document")
    err.code = ERR_EMPTY_YAML_DOCUMENT
    return err
