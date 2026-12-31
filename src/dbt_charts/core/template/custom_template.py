"""Header, channels, and options for ``type: custom`` chart templates.

A custom chart is drawn by a project template (``templates/<name>.svg.j2``) or
an inline ``svg:`` source. The template may open with a Jinja comment holding
YAML — ``description``, ``channels``, and ``options`` — which declares the
channel columns (``x``, ``y``, ``color``, ...) and the options the chart's own
fields are validated against.

The engine renders the template (``libs/chart-svg/engine/src/custom_card.rs``
owns the render context); this module reads the header and checks
the syntax in that same engine, so a template the engine cannot parse fails at
compile.
"""

from __future__ import annotations

import re
from typing import Literal

import yaml
from pydantic import (
    BaseModel,
    ConfigDict,
    Field,
    JsonValue,
    ValidationError,
    model_validator,
)

from dbt_charts import _engine
from dbt_charts.core.colors import is_color_token, is_sanitizable_color
from dbt_charts.core.utils import YAML_LOADER, short_repr

OptionType = Literal[
    "column", "columns", "string", "number", "integer", "boolean", "color"
]
ChannelName = Literal["x", "y", "color", "size", "shape", "theta", "value"]
# What a declared option holds: one value per `OptionType`.
OptionValue = str | int | float | bool | list[str] | None

_HEADER = re.compile(r"\A\s*\{#---\r?\n(.*?)\r?\n---#\}", re.DOTALL)

TEMPLATES_DIR = "templates"
TEMPLATE_FILE_SUFFIX = ".svg.j2"


class CustomTemplateError(Exception):
    """The template or its fields are unusable; ``str(exc)`` is the reason."""


class CustomChannelSpec(BaseModel):
    """One channel a template declares in its header."""

    model_config = ConfigDict(extra="forbid", frozen=True)

    description: str = Field(default="", description="What the channel encodes.")
    multiple: bool = Field(default=False, description="True when a list is allowed.")
    required: bool = Field(description="True when the header declares no `default`.")

    @model_validator(mode="before")
    @classmethod
    def _derive_required(cls, data: JsonValue) -> JsonValue:
        if data is None:
            data = {}
        if not isinstance(data, dict):
            raise ValueError("a channel must be a mapping")
        if "required" in data:
            raise ValueError("`required` is not a key; omit `default` to require it")
        if data.get("default") is not None:
            raise ValueError("a channel's only `default` is null (optional)")
        return {k: v for k, v in data.items() if k != "default"} | {
            "required": "default" not in data
        }


class CustomOptionSpec(BaseModel):
    """One option a template declares in its header."""

    model_config = ConfigDict(extra="forbid", frozen=True)

    type: OptionType = Field(description="Value type the option accepts.")
    description: str = Field(default="", description="What the option controls.")
    required: bool = Field(description="True when the header declares no `default`.")
    default: OptionValue = Field(default=None, description="Value used when omitted.")

    @model_validator(mode="before")
    @classmethod
    def _derive_required(cls, data: JsonValue) -> JsonValue:
        if not isinstance(data, dict):
            raise ValueError("an option must be a mapping with a `type:`")
        if "required" in data:
            raise ValueError("`required` is not a key; omit `default` to require it")
        return {**data, "required": "default" not in data}


class CustomTemplateHeader(BaseModel):
    """The parsed ``{#--- ... ---#}`` header; empty when the template has none."""

    model_config = ConfigDict(extra="forbid", frozen=True)

    description: str = Field(default="", description="What the template draws.")
    channels: dict[ChannelName, CustomChannelSpec] = Field(
        default_factory=dict, description="Declared channels by name."
    )
    options: dict[str, CustomOptionSpec] = Field(
        default_factory=dict, description="Declared options by name."
    )


def parse_template(source: str) -> CustomTemplateHeader:
    """Parse the header and check the syntax in the engine; raise ``CustomTemplateError``."""
    match = _HEADER.match(source)
    if match is None and source.lstrip().startswith("{#---"):
        raise CustomTemplateError(
            "template header must open with `{#---` on its own line and "
            "close with `---#}` on its own line"
        )
    try:
        _engine.check_template(source)
    except ValueError as exc:
        raise CustomTemplateError(str(exc)) from exc
    if match is None:
        return CustomTemplateHeader()
    try:
        raw = yaml.load(match.group(1), Loader=YAML_LOADER)  # noqa: S506 — BoardLoader, a safe loader
        header = CustomTemplateHeader.model_validate(raw if raw is not None else {})
    except yaml.YAMLError as exc:
        raise CustomTemplateError(f"invalid template header: {exc}") from exc
    except ValidationError as exc:
        # Pydantic's own text echoes the input it refused.
        reasons = "; ".join(
            f"{'.'.join(short_repr(part) for part in error['loc'])}: {error['msg']}"
            for error in exc.errors(include_url=False, include_input=False)
        )
        raise CustomTemplateError(f"invalid template header: {reasons}") from exc
    for name, spec in header.options.items():
        if not spec.required and spec.default is not None:
            _check_value(f"option {name!r}", spec.type, spec.default, where="default")
    return header


def _check_value(
    label: str, kind: OptionType, value: OptionValue, *, where: str
) -> None:
    is_number = isinstance(value, (int, float)) and not isinstance(value, bool)
    ok = {
        "column": isinstance(value, str) and value != "",
        "columns": isinstance(value, list)
        and bool(value)
        and all(c != "" for c in value),
        "string": isinstance(value, str),
        "number": is_number,
        "integer": isinstance(value, int) and not isinstance(value, bool),
        "boolean": isinstance(value, bool),
        "color": isinstance(value, str)
        and (is_color_token(value) or is_sanitizable_color(value)),
    }[kind]
    if not ok:
        raise CustomTemplateError(
            f"{label} expects {kind}; {where} {short_repr(value)} is not"
        )
