"""Cross-cutting utilities shared across compile, execute, and render modules."""

from __future__ import annotations

import reprlib
from collections.abc import Hashable, Mapping
from copy import deepcopy
from datetime import date, datetime
from decimal import Decimal
from typing import Any

import yaml
import yaml.constructor
from pydantic import BaseModel

# Image suffix → MIME type: the images a project can commit and reference from
# board markdown, embedded as ``data:`` URIs at render. Parity with the formats
# the engine can size (``_engine.image_size``: PNG/JPEG/GIF/WebP/BMP) plus SVG.
IMAGE_SUFFIXES: dict[str, str] = {
    ".png": "image/png",
    ".jpg": "image/jpeg",
    ".jpeg": "image/jpeg",
    ".gif": "image/gif",
    ".svg": "image/svg+xml",
    ".webp": "image/webp",
    ".bmp": "image/bmp",
}

# Query result rows, as every core layer passes them around.
Rows = list[dict[str, Any]]

# One raw query-result cell value (str/int/float/date/None), or a fold over
# such values (sum, min) — dynamic by construction, not a laundered type:
# the concrete type depends on the board's own query.
CellValue = Any  # type-state: explicit_any — raw query result cell value


_MERGE_TAG = "tag:yaml.org,2002:merge"


# Every parse of board text goes through this one loader — libyaml's C
# scanner, never PyYAML's pure-Python one: the two scanners do not accept
# the same language (a tab as separation whitespace, for one), so a board
# must never be parsed by both. Never wrap this in try/except ImportError.
if not yaml.__with_libyaml__:
    raise ImportError(
        "dbt-charts requires PyYAML built with libyaml (yaml.CSafeLoader); "
        "install a PyYAML wheel or build it against libyaml"
    )


# The deepest authored board in the repo nests 12 levels; the compile path's
# own Python recursion gives out near 330. libyaml's node composer recurses
# in C with no guard at all, so ~25k levels (50 KB of brackets, or of "- ")
# segfault the interpreter instead of raising — the Python scanner raised a
# catchable RecursionError. Nothing above this loader can catch that, so the
# ceiling is enforced here, over libyaml's own event stream, which is
# iterative and safe at any depth.
MAX_YAML_NESTING = 100
# An alias costs a few bytes and stands for everything it names, so ten levels of
# ten is billions of values to whatever walks, copies or prints the document.
MAX_YAML_ALIASED_NODES = 100_000
# The same for text: one long scalar repeated stays under the value bound and is
# still hundreds of megabytes to whatever serializes the document.
MAX_YAML_ALIASED_CHARS = 10_000_000

# For echoing an authored value into an error: ``repr`` builds the whole string
# before anyone can cut it.
_SHORT_REPR = reprlib.Repr()
_SHORT_REPR.maxlevel = 2
_SHORT_REPR.maxstring = _SHORT_REPR.maxother = 200
short_repr = _SHORT_REPR.repr


class LoaderBoundError(yaml.MarkedYAMLError):
    """Text that ``BoardLoader`` refuses to compose, for what it would cost."""


class NestingTooDeepError(LoaderBoundError):
    """Board text nested past ``MAX_YAML_NESTING`` — refused before composing."""


def _check_bounds(
    events: Any,  # type-state: explicit_any — libyaml's CParser ships no stub
) -> None:
    # One [anchor, nodes, levels, chars] per collection still open.
    open_nodes: list[list[Any]] = []  # type-state: explicit_any — mixed record
    anchored: dict[str, tuple[int, int, int]] = {}
    aliased_nodes = aliased_chars = 0
    while events.check_event():
        event = events.get_event()
        if isinstance(event, yaml.SequenceStartEvent | yaml.MappingStartEvent):
            open_nodes.append([event.anchor, 1, 1, 0])
            if len(open_nodes) > MAX_YAML_NESTING:
                raise _too_deep(event)
            continue
        if isinstance(event, yaml.SequenceEndEvent | yaml.MappingEndEvent):
            anchor, nodes, levels, chars = open_nodes.pop()
        elif isinstance(event, yaml.ScalarEvent):
            anchor, nodes, levels, chars = event.anchor, 1, 0, len(event.value)
        elif isinstance(event, yaml.AliasEvent):
            if any(event.anchor == still_open for still_open, *_ in open_nodes):
                raise _refused(event, "an alias inside what it names")
            if event.anchor not in anchored:
                continue  # the composer reports an unknown alias
            nodes, levels, chars = anchored[event.anchor]
            anchor = None
            aliased_nodes += nodes
            aliased_chars += chars
            if aliased_nodes > MAX_YAML_ALIASED_NODES:
                raise _refused(
                    event, f"aliases repeat over {MAX_YAML_ALIASED_NODES} values"
                )
            if aliased_chars > MAX_YAML_ALIASED_CHARS:
                raise _refused(
                    event, f"aliases repeat over {MAX_YAML_ALIASED_CHARS} characters"
                )
            if len(open_nodes) + levels > MAX_YAML_NESTING:
                raise _too_deep(event)
        else:
            continue
        if anchor is not None:
            anchored[anchor] = (nodes, levels, chars)
        if open_nodes:
            parent = open_nodes[-1]
            parent[1] += nodes
            parent[2] = max(parent[2], levels + 1)
            parent[3] += chars


def _refused(event: yaml.Event, problem: str) -> LoaderBoundError:
    return LoaderBoundError(None, None, problem, event.start_mark)  # pyright: ignore[reportArgumentType] — as in _too_deep


def _too_deep(event: yaml.Event) -> NestingTooDeepError:
    return NestingTooDeepError(
        problem=f"nesting deeper than {MAX_YAML_NESTING} levels",
        problem_mark=event.start_mark,  # pyright: ignore[reportArgumentType] — stub types problem_mark as yaml.error.Mark, but libyaml's own C loader raises MarkedYAMLError with C marks
    )


class BoardLoader(yaml.CSafeLoader):
    """CSafeLoader that refuses, before composing, text nested past
    ``MAX_YAML_NESTING`` or aliased past ``MAX_YAML_ALIASED_NODES`` values or
    ``MAX_YAML_ALIASED_CHARS`` characters, with every alias counted as the whole
    of what it names."""

    def __init__(
        self,
        stream: object,  # type-state: object_annotation — narrowed to str below
    ) -> None:
        # Imported here, not at module top: an import sorter would hoist it
        # above the libyaml guard, and on a build without libyaml it is this
        # import that fails — the guard's install hint has to come first.
        from yaml._yaml import CParser

        # Text only: the depth pass below would drain a file-like stream and
        # leave the composer an empty document.
        if not isinstance(stream, str):
            raise TypeError("BoardLoader parses text, not a stream")
        events = CParser(stream)
        try:
            _check_bounds(events)
        finally:
            events.dispose()
        super().__init__(stream)

    def construct_object(
        self, node: yaml.Node, deep: bool = False
    ) -> Any:  # type-state: explicit_any — any YAML value
        # PyYAML's own readers of !!bool, !!int and !!timestamp let these out.
        try:
            return super().construct_object(node, deep=deep)
        except (
            KeyError,
            IndexError,
            AttributeError,
            ValueError,
            OverflowError,
            TypeError,
        ) as exc:
            raise yaml.constructor.ConstructorError(
                None,
                None,
                f"invalid value for {node.tag}",
                node.start_mark,
            ) from exc


YAML_LOADER = BoardLoader


def check_yaml_bounds(text: str) -> None:
    """Raise ``LoaderBoundError`` for text ``BoardLoader`` refuses for its cost,
    for a reader that is not this loader. Any other fault is that reader's to
    report."""
    try:
        BoardLoader(text).dispose()
    except LoaderBoundError:
        raise
    except yaml.YAMLError:
        return


class UniqueKeyLoader(BoardLoader):
    """BoardLoader that raises ConstructorError on duplicate mapping keys.

    Scan runs on the raw node list before flatten_mapping so merge-key overrides
    (<<: *anchor + explicit key) are not flagged as duplicates.
    """

    def construct_mapping(
        self, node: yaml.MappingNode, deep: bool = False
    ) -> dict[Any, Any]:
        seen: set[Hashable] = set()
        for key_node, _ in node.value:
            if key_node.tag == _MERGE_TAG:
                continue
            key = self.construct_object(key_node, deep=deep)
            try:
                if key in seen:
                    raise yaml.constructor.ConstructorError(
                        None,
                        None,
                        f"duplicate key: {key!r}",
                        key_node.start_mark,
                    )
                seen.add(key)
            except TypeError:
                # Non-hashable key (e.g. a sequence) — can't be a duplicate, skip.
                pass
        return super().construct_mapping(node, deep=deep)


def to_plain_dict(obj: object) -> Any:
    """Recursively convert Pydantic models and nested objects to plain Python containers.

    Pydantic models are dumped by alias with unset fields excluded, so the result
    holds only what was authored.
    """
    if isinstance(obj, BaseModel):
        return obj.model_dump(by_alias=True, exclude_unset=True)
    if isinstance(obj, dict):
        return {k: to_plain_dict(v) for k, v in obj.items()}
    if isinstance(obj, list):
        return [to_plain_dict(v) for v in obj]
    return obj


def normalize_data_for_json(data: Rows) -> Rows:
    """Normalize data types for JSON serialization.

    Converts dates, datetimes, Decimals, and other non-JSON-serializable types
    to JSON-compatible formats.
    """
    normalized: Rows = []
    for row in data:
        normalized_row: dict[str, Any] = {}
        for key, value in row.items():
            if value is None:
                normalized_row[key] = None
            elif isinstance(value, (int, float, str, bool)):
                normalized_row[key] = value
            elif isinstance(value, Decimal):
                normalized_row[key] = float(value)
            elif isinstance(value, (date, datetime)):
                normalized_row[key] = value.isoformat()
            else:
                normalized_row[key] = str(value)
        normalized.append(normalized_row)
    return normalized


def deep_merge_dict(
    base: Mapping[str, Any],  # type-state: explicit_any — untyped YAML
    overlay: Mapping[str, Any],  # type-state: explicit_any — untyped YAML
) -> dict[str, Any]:  # type-state: explicit_any — untyped YAML
    """Recursively merge *overlay* onto *base*, returning a new dict.

    The plain-dict counterpart to ``merge_patches`` — for config sections, which
    have no BaseModel shape to dispatch on. Rebuilds only the branches touched by
    the overlay; overlay leaves are deep-copied so later mutation cannot bleed back
    into reusable defaults.
    """
    result = dict(base)
    for key, value in overlay.items():
        if (
            key in result
            and isinstance(result[key], Mapping)
            and isinstance(value, Mapping)
        ):
            result[key] = deep_merge_dict(result[key], value)
        else:
            result[key] = deepcopy(value)
    return result
