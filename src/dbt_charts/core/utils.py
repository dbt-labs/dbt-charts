"""Cross-cutting utilities shared across compile, execute, and render modules."""

from __future__ import annotations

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
# libs/markdown-svg can size (mdsvg._parse_image_dimensions: PNG/JPEG/GIF/WebP/
# BMP) plus SVG.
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


class NestingTooDeepError(yaml.MarkedYAMLError):
    """Board text nested past ``MAX_YAML_NESTING`` — refused before composing."""


class BoardLoader(yaml.CSafeLoader):
    """CSafeLoader that refuses to compose text nested past ``MAX_YAML_NESTING``."""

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
        depth = 0
        events = CParser(stream)
        try:
            while events.check_event():
                event = events.get_event()
                if isinstance(event, yaml.SequenceStartEvent | yaml.MappingStartEvent):
                    depth += 1
                    if depth > MAX_YAML_NESTING:
                        raise NestingTooDeepError(
                            problem=f"nesting deeper than {MAX_YAML_NESTING} levels",
                            problem_mark=event.start_mark,  # pyright: ignore[reportArgumentType] — stub types problem_mark as yaml.error.Mark, but libyaml's own C loader raises MarkedYAMLError with C marks
                        )
                elif isinstance(event, yaml.SequenceEndEvent | yaml.MappingEndEvent):
                    depth -= 1
        finally:
            events.dispose()
        super().__init__(stream)


YAML_LOADER = BoardLoader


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

    This is the emit-boundary converter: typed Vega-Lite contract models
    (Config, Transform, etc.) are serialized to plain dicts here, just
    before they enter the final Vega-Lite spec dict for JSON emission.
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

    The plain-dict counterpart to ``merge_patches`` — for
    config sections and Vega-Lite config dicts, which have no BaseModel shape
    to dispatch on. Rebuilds only the branches touched by the overlay; overlay
    leaves are deep-copied so later mutation cannot bleed back into reusable
    defaults.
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
