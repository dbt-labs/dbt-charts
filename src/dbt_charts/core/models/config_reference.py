"""The `dbt_charts.yml` keys no board reaches, as a Markdown reference.

The board grammar's reference (`board_grammar.board_reference`) cannot see
these: the engine has no model of `dbt_charts.yml`. They are the Pydantic
models `execution:` and every `sources:` entry validate against, rendered in
the same shape: one section per model, a table of its fields.
"""

from __future__ import annotations

import functools
import json
import re
from typing import get_args

from pydantic import BaseModel

from dbt_charts.core.board_grammar import board_reference
from dbt_charts.core.models.config import ExecutionConfig
from dbt_charts.core.schema_catalog import JsonObject, JsonValue
from dbt_charts.core.sources.models import SourceConfig

# A closed set longer than this folds into a `<details>` list.
_COLLAPSE_AT = 20

_SCALARS = {
    "string": "str",
    "integer": "int",
    "number": "float",
    "boolean": "bool",
    "null": "null",
}


@functools.cache
def project_config_reference() -> str:
    """The reference of `execution:` and the `sources:` connector configs.

    A model the board reference already documents (a source's `cache:` is the
    board's `CachePatch`) is linked, not repeated, so the two documents join
    without a duplicate anchor.
    """
    board_models = set(re.findall(r"^## (\w+)$", board_reference(), re.MULTILINE))
    execution = _definitions([ExecutionConfig], board_models)
    sources = _definitions(list(get_args(SourceConfig)), board_models)
    # `dbt_charts.yml` is deep-merged over the shipped defaults, so what an
    # author writes under `execution:` is a patch: nothing in it is required.
    sections = [_section(name, node, set()) for name, node in execution.items()]
    sections += [
        _section(name, node, _required(node)) for name, node in sources.items()
    ]
    return "\n\n".join(
        [
            "# dbt Charts Project Config Reference\n\n"
            "Settings authored in `dbt_charts.yml` at the project root: "
            "`execution:` and each entry of `sources:`. The file's other sections "
            "(`server:`, `cache:`, ...) are not generated here yet. Fields are "
            "optional unless they appear under a **Required** label.",
            *sections,
        ]
    )


def _definitions(roots: list[type[BaseModel]], skip: set[str]) -> dict[str, JsonObject]:
    """Each root's JSON Schema definition, then every model they nest."""
    found: dict[str, JsonObject] = {}
    nested: dict[str, JsonObject] = {}
    for root in roots:
        schema = root.model_json_schema()
        defs = schema.pop("$defs", {})
        found[root.__name__] = schema
        nested.update({k: _dict(v) for k, v in _dict(defs).items()})
    found.update({n: d for n, d in nested.items() if n not in skip})
    return found


def _section(name: str, node: JsonObject, required: set[str]) -> str:
    doc = _text(node, "description").split("\n\n")[0]
    rows = [
        (key, prop, key in required) for key, prop in _dict(node["properties"]).items()
    ]
    out = f'<a id="{name.lower()}"></a>\n## {name}\n'
    if doc:
        out += f"{_escape(doc)}\n"
    needed = [r for r in rows if r[2]]
    optional = [r for r in rows if not r[2]]
    if needed and optional:
        return (
            f"{out}\n**Required**\n\n{_table(needed)}\n\n"
            f"**Optional**\n\n{_table(optional)}"
        )
    if needed:
        return f"{out}\n**Required**\n\n{_table(needed)}"
    return f"{out}\n{_table(optional)}"


def _table(rows: list[tuple[str, JsonValue, bool]]) -> str:
    lines = ["| Field | Type | Description |", "|-------|------|-------------|"]
    for key, prop, _ in rows:
        prop = _dict(prop)
        lines.append(
            f"| `{key}` | {_cell(prop)} | {_escape(_text(prop, 'description'))} |"
        )
    return "\n".join(lines)


def _required(node: JsonObject) -> set[str]:
    return {_str(k) for k in _list(node["required"])} if "required" in node else set()


def _cell(node: JsonObject) -> str:
    arms = _arms(node)
    kept = [arm for arm in arms if arm != "null"]
    return " \\| ".join(dict.fromkeys(kept if kept else arms))


def _arms(node: JsonObject) -> list[str]:
    """A type as the arms a document may write, linked to their sections."""
    if "anyOf" in node:
        return [arm for sub in _list(node["anyOf"]) for arm in _arms(_dict(sub))]
    if "$ref" in node:
        name = _text(node, "$ref").rsplit("/", 1)[-1]
        return [f"[{name}](#{name.lower()})"]
    if "const" in node:
        return [_enum([node["const"]])]
    if "enum" in node:
        return [_enum(_list(node["enum"]))]
    kind = node.get("type")
    if kind == "array":
        return [f"list[{_cell(_dict(node['items']))}]"]
    if kind == "object":
        values = node.get("additionalProperties")
        return [f"dict[str, {_cell(_dict(values))}]" if values else "dict[str, any]"]
    if isinstance(kind, str) and kind in _SCALARS:
        return [_SCALARS[kind]]
    raise ValueError(f"project config reference: unsupported JSON Schema {node}")


def _enum(values: list[JsonValue]) -> str:
    members = [json.dumps(v).replace("|", "\\|") for v in values]
    if len(members) == 1:
        return f"const: {members[0]}"
    if len(members) > _COLLAPSE_AT:
        return (
            f"<details><summary>one of {len(members)} values</summary>"
            f"{', '.join(members)}</details>"
        )
    return f"enum: {', '.join(members)}"


def _escape(doc: str) -> str:
    """A doc as one table cell: HTML and pipes escaped, line breaks folded."""
    escaped = doc.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")
    return " ".join(escaped.replace("|", "\\|").split())


def _text(node: JsonObject, key: str) -> str:
    return _str(node[key]) if key in node else ""


def _str(value: JsonValue) -> str:
    if not isinstance(value, str):
        raise ValueError(f"project config reference: expected text: {value!r}")
    return value


def _dict(value: JsonValue) -> JsonObject:
    if not isinstance(value, dict):
        raise ValueError(f"project config reference: expected an object: {value!r}")
    return value


def _list(value: JsonValue) -> list[JsonValue]:
    if not isinstance(value, list):
        raise ValueError(f"project config reference: expected a list: {value!r}")
    return value
