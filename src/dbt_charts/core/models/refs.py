"""Typed cross-file reference models.

Stage: COMPILE (Input)
Purpose: Replace magic string cross-file refs with validated Pydantic models.

YAML stays unchanged:
    variables:
      regn: shared.yml.variables.regn   # coerced to VariableRef at parse time

The bare-string-to-{"ref": "..."} coercion is declared where each ref class is
used as a union arm (``authored.py``'s ``VariableOrRef``/``QueryOrRef``/
``ChartOrRef``), via ``Annotated[RefCls, BeforeValidator(coerce_ref_string,
json_schema_input_type=str | RefCls)]`` — not as a ``model_validator`` here.
A model-level validator is invisible to JSON Schema; declaring the coercion on
the annotation states, via ``json_schema_input_type``, that a bare string is
accepted too. The grammar is the `ref` field's pattern, so parse and schema
share one declaration.

Also exports `normalize_query_value` — the query normalization helper attached as
the `BeforeValidator` on `authored.py`'s `QueryOrRef`. Living here breaks the
import cycle (parser.py → authored.py via this module is fine; the reverse
parser → authored would be circular).
"""

from __future__ import annotations

import re
from typing import Annotated, Any

from pydantic import BaseModel, ConfigDict, Field, StringConstraints

from dbt_charts.core.models.primitives import ErrorHint

# File-path portion: an optional leading run of literal "../" segments (to
# climb into a sibling directory), then a normal path starting with a
# letter/underscore. A bare leading "." is deliberately NOT admitted here —
# that would also let through ".hidden", "...junk", etc. Escaping above the
# project root is rejected downstream by assert_relpath, not by this grammar.
_REF_FILE_PATH = r"(?:\.\./)*[A-Za-z_][\w/\-.]*"
VAR_REF_RE = re.compile(rf"^{_REF_FILE_PATH}\.variables\.[A-Za-z_]\w*$")
QUERY_REF_RE = re.compile(rf"^{_REF_FILE_PATH}\.queries\.[A-Za-z_]\w*$")
CHART_REF_RE = re.compile(rf"^{_REF_FILE_PATH}\.charts\.[A-Za-z_]\w*$")

# Pattern-constrained ref strings: the `ref` field of each ref model, and the
# bare-string arm of VariableOrRef/ChartOrRef (authored.py).
VAR_REF_PATTERN_STR = Annotated[
    str,
    StringConstraints(pattern=VAR_REF_RE.pattern),
    ErrorHint(
        "Invalid variable reference {value!r}. Expected "
        "'<file>.variables.<name>', optionally prefixed with '../' segments; "
        "the file and the name each start with a letter or underscore."
    ),
]
QUERY_REF_PATTERN_STR = Annotated[
    str,
    StringConstraints(pattern=QUERY_REF_RE.pattern),
    ErrorHint(
        "Invalid query reference {value!r}. Expected "
        "'<file>.queries.<name>', optionally prefixed with '../' segments; "
        "the file and the name each start with a letter or underscore."
    ),
]
CHART_REF_PATTERN_STR = Annotated[
    str,
    StringConstraints(pattern=CHART_REF_RE.pattern),
    ErrorHint(
        "Invalid chart reference {value!r}. Expected "
        "'<file>.charts.<name>', optionally prefixed with '../' segments; "
        "the file and the name each start with a letter or underscore."
    ),
]


def infer_query_type_from_keys(query_dict: dict[str, Any]) -> str:
    """Infer query type from dictionary keys."""
    if "rows" in query_dict or "values" in query_dict or "columns" in query_dict:
        return "values"
    return "sql"


def is_removed_http_query(
    query_def: dict[str, Any],  # type-state: explicit_any — raw YAML mapping
) -> bool:
    """Whether a raw query mapping authors `type: http`, or a bare `url:`.

    A `url:` with no `type`, `ref` or `schema` is an http query too. Every path
    that reads a raw query mapping asks this before inferring its type.
    """
    typeless = not {"type", "ref", "schema"} & query_def.keys()
    return query_def.get("type") == "http" or (typeless and "url" in query_def)


class CrossFileRef(BaseModel):
    """A pointer to a definition in another file, not the definition itself.

    A marker rather than shared implementation — each ref keeps its own grammar
    and prose. What it publishes is the one bit they share, which an editor
    needs and cannot otherwise ask for: the object under this key is authored
    somewhere else, so there is nothing here to edit but the pointer.
    """

    model_config = ConfigDict(extra="forbid", frozen=True)


class VariableRef(CrossFileRef):
    """Cross-file variable reference. Bare string is coerced automatically."""

    ref: VAR_REF_PATTERN_STR = Field(
        description="Reference path: '<file>.variables.<name>'. May start with one or more "
        "'../' segments to reach a sibling directory. A bare string value is coerced automatically."
    )


class QueryRef(CrossFileRef):
    """Cross-file query reference. Bare string is coerced automatically."""

    ref: QUERY_REF_PATTERN_STR = Field(
        description="Reference path: '<file>.queries.<name>'. May start with one or more "
        "'../' segments to reach a sibling directory. A bare string value is coerced automatically."
    )


class ChartRef(CrossFileRef):
    """Cross-file chart reference. Bare string is coerced automatically."""

    ref: CHART_REF_PATTERN_STR = Field(
        description="Reference path: '<file>.charts.<name>'. May start with one or more "
        "'../' segments to reach a sibling directory. A bare string value is coerced automatically."
    )
