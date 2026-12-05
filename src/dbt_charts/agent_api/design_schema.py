"""The board grammar's fields as the Design surface reads them, off the engine's annotated JSON Schema.

One reader over `board_design_schema()`: each model's fields in the engine's order, each with its
union arms, closed values, facets, bounds and default, so the Design verb offers a control for
what the grammar declares and builds no model of its own.
"""

from __future__ import annotations

import functools
from collections.abc import Mapping
from dataclasses import dataclass
from typing import Literal, cast

from jsonschema.exceptions import best_match
from jsonschema.validators import Draft202012Validator
from referencing import Registry, Resource
from referencing.jsonschema import DRAFT202012

from dbt_charts.core.board_grammar import (
    JsonObject,
    JsonValue,
    board_design_schema,
    board_grammar,
)

ROOT_MODEL = "Board"
NESTED_BOARD_MODEL = "NestedBoard"
VARIABLE_MODEL = "Variable"

_SCALARS = {"string": "str", "integer": "int", "number": "float", "boolean": "bool"}
_BOUNDS = {
    "minimum": "ge",
    "exclusiveMinimum": "gt",
    "maximum": "le",
    "exclusiveMaximum": "lt",
}

EnumValue = str | int | bool


@dataclass(frozen=True)
class Field:
    """One key of a model, as the grammar types it."""

    name: str
    description: str
    required: bool
    #: The union's arms minus `null`: `str`, `int`, `float`, `bool`, `list[str]`, `dict`, a model's
    #: name, `one of: a, b` for a closed set. A model's own shorthand arm (`font: Inter`) is not one.
    arms: tuple[str, ...]
    #: The values every closed arm names, in the order the grammar states them.
    enum_values: tuple[EnumValue, ...] | None
    #: Every model the field names, at any depth of list or map.
    models: tuple[str, ...]
    #: `list` when the whole field is a list; `dict` when it is a map.
    container: Literal["list", "dict"] | None
    #: What the value means where its type cannot say: `color`, `channel`, `format`, ...
    facets: tuple[str, ...]
    #: The string arm's `pattern`, or a list of strings' item `pattern`, when it states one.
    str_pattern: str | None
    #: What the field is to the board as a whole (`extends` for the keys that name what a board inherits).
    role: str | None
    #: `ge`, `gt`, `le`, `lt`.
    bounds: Mapping[str, float]
    #: The default as a human reads it (`"auto"`, `true`, `{}`), or None where there is none.
    default_repr: str | None


def _ref(schema: JsonObject) -> str | None:
    ref = schema.get("$ref")
    return ref.rsplit("/", 1)[-1] if isinstance(ref, str) else None


def _union(schema: JsonObject) -> list[JsonObject]:
    """The arms of `schema`, nested `anyOf`s flattened and `null` dropped."""
    arms = schema.get("anyOf")
    if isinstance(arms, list):
        return [a for arm in arms for a in _union(cast(JsonObject, arm))]
    return [] if schema.get("type") == "null" else [schema]


def _arm_name(arm: JsonObject) -> str:
    if (model := _ref(arm)) is not None:
        return model
    kind = arm.get("type")
    if isinstance(kind, str) and kind in _SCALARS:
        return _SCALARS[kind]
    if "enum" in arm:
        return "one of: " + ", ".join(
            str(v) for v in cast(list[JsonValue], arm["enum"])
        )
    if kind == "array":
        if "prefixItems" in arm:
            return "tuple"
        items = arm.get("items")
        if not isinstance(items, dict):
            return "list[Any]"
        return f"list[{' | '.join(_arm_name(a) for a in _union(items))}]"
    if kind == "object":
        values = arm.get("additionalProperties")
        if not isinstance(values, dict):
            return "dict[str, Any]"
        return f"dict[str, {' | '.join(_arm_name(a) for a in _union(values))}]"
    return "Any"


def _walk(schema: JsonValue, found: list[JsonObject]) -> None:
    """Every schema object under `schema`, none followed through a `$ref`."""
    if isinstance(schema, dict):
        found.append(schema)
        for value in schema.values():
            _walk(value, found)
    elif isinstance(schema, list):
        for value in schema:
            _walk(value, found)


def _default_repr(default: JsonValue | None) -> str | None:
    if isinstance(default, bool):
        return str(default).lower()
    if isinstance(default, str):
        return f'"{default}"'
    if isinstance(default, (int, float)):
        return str(default)
    return None


def _field(name: str, schema: JsonObject, required: bool) -> Field:
    all_arms = _union(schema)
    arms = [
        a
        for a in all_arms
        if not (a.get("x-dbt-shorthand") and a.get("type") in ("string", "number"))
    ]
    nodes: list[JsonObject] = []
    _walk(schema, nodes)
    enums: list[EnumValue] = []
    for arm in arms:
        for value in cast(list[EnumValue], arm.get("enum", [])):
            if value not in enums:
                enums.append(value)
    models = tuple(dict.fromkeys(m for n in nodes if (m := _ref(n)) is not None))
    kinds = {t for a in arms if isinstance(t := a.get("type"), str)}
    strings = [a for a in arms if a.get("type") == "string"] + [
        items
        for a in arms
        if a.get("type") == "array"
        and isinstance(items := a.get("items"), dict)
        and items.get("type") == "string"
    ]
    pattern = schema.get("pattern") or next(
        (a["pattern"] for a in strings if "pattern" in a), None
    )
    return Field(
        name=name,
        description=str(schema.get("description", "")),
        required=required,
        arms=tuple(_arm_name(a) for a in arms),
        enum_values=tuple(enums) if enums else None,
        models=models,
        container="list"
        if kinds == {"array"}
        else "dict"
        if kinds == {"object"}
        else None,
        facets=tuple(
            sorted({str(f) for n in nodes if (f := n.get("x-dbt-facet")) is not None})
        ),
        str_pattern=pattern if isinstance(pattern, str) else None,
        role=cast("str | None", schema.get("x-dbt-role")),
        bounds={
            ours: float(cast(float, schema[theirs]))
            for theirs, ours in _BOUNDS.items()
            if theirs in schema
        },
        default_repr=_default_repr(schema.get("default")),
    )


@functools.cache
def _definitions() -> JsonObject:
    return cast(JsonObject, board_design_schema()["$defs"])


def _model_schema(model: str) -> JsonObject:
    if model == ROOT_MODEL:
        return board_design_schema()
    return cast(JsonObject, _definitions()[model])


@functools.cache
def model_fields(model: str) -> tuple[Field, ...]:
    """`model`'s fields in the order the grammar declares them; none for a model that has none."""
    schema = _model_schema(model)
    properties = schema.get("properties")
    if not isinstance(properties, dict):
        return ()
    required = set(cast(list[str], schema.get("required", [])))
    return tuple(
        _field(name, cast(JsonObject, prop), name in required)
        for name, prop in properties.items()
    )


def keys_that_extend(model: str) -> tuple[str, ...]:
    """The keys of `model` that name what a board inherits: `extends`, and `theme` as its shorthand."""
    return tuple(
        f.name
        for f in model_fields(model)
        if f.role in ("extends", "extends_shorthand")
    )


def model_names() -> tuple[str, ...]:
    """Every model the grammar names, the root first."""
    return (ROOT_MODEL, *_definitions())


def is_model(name: str) -> bool:
    return name == ROOT_MODEL or name in _definitions()


def chart_model(chart_type: str) -> str:
    """The model `type: <chart_type>` selects. Raises for a tag the grammar does not name."""
    return board_grammar()["chart_models"][chart_type]


@functools.cache
def board_keys() -> frozenset[str]:
    """Every key a root or nested board takes."""
    return frozenset(f.name for f in model_fields(ROOT_MODEL)) | frozenset(
        f.name for f in model_fields(NESTED_BOARD_MODEL)
    )


_BOARD_URI = "urn:dbt-charts:board"


@functools.cache
def _validator(model: str) -> Draft202012Validator:
    registry = Registry().with_resource(
        _BOARD_URI,
        Resource.from_contents(
            board_design_schema(), default_specification=DRAFT202012
        ),
    )
    reference = _BOARD_URI if model == ROOT_MODEL else f"{_BOARD_URI}#/$defs/{model}"
    return Draft202012Validator({"$ref": reference}, registry=registry)


def accepts(model: str, document: JsonObject) -> bool:
    """Whether `document` is valid for `model`, as the engine's schema states it."""
    return _validator(model).is_valid(document)


@functools.cache
def empty_is_valid(model: str) -> bool:
    """Whether the model validates with nothing set, so an editor can bring it into existence one key at a time."""
    return accepts(model, {})


def refusal(model: str, document: JsonObject) -> str | None:
    """Why `document` is not valid for `model`, as the nearest rule it breaks says it, or None."""
    error = best_match(_validator(model).iter_errors(document))
    if error is None:
        return None
    where = ".".join(str(segment) for segment in error.absolute_path)
    return f"{where}: {error.message}" if where else error.message
