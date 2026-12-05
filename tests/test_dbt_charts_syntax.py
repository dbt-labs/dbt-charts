"""Drift guard: every board-grammar enum value is mentioned in DBT_CHARTS_SYNTAX.md.

The canonical YAML syntax reference lives in ``dbt_charts/DBT_CHARTS_SYNTAX.md``
and is currently hand-curated. Until codegen takes over (see the
core-spec-reference initiative), this test fires whenever a chart type or
variable input type is added to the engine's board grammar without a matching
mention in the doc.
"""

from __future__ import annotations

import importlib.resources
import re
from typing import Any, cast

import pytest

from dbt_charts.core.board_grammar import board_grammar, board_json_schema

_SYNTAX_TEXT = (
    importlib.resources.files("dbt_charts") / "DBT_CHARTS_SYNTAX.md"
).read_text(encoding="utf-8")


def _query_type_properties() -> dict[str, set[str]]:
    defs = cast(dict[str, Any], cast(dict[str, Any], board_json_schema())["$defs"])
    refs = [arm["$ref"].rsplit("/", 1)[1] for arm in defs["Query"]["anyOf"]]
    return {name: set(defs[name]["properties"]) for name in refs}


def test_common_query_fields_are_fields_of_every_query_type() -> None:
    section = _SYNTAX_TEXT.split("Common fields (all query types):", 1)[1]
    table = section.split("\n\n", 2)[1]
    documented = set(re.findall(r"^\| `(\w+)` \|", table, flags=re.MULTILINE))

    assert documented
    for query_type, fields in _query_type_properties().items():
        assert documented <= fields, (
            "DBT_CHARTS_SYNTAX.md lists these as common to all query types, but "
            f"{query_type} rejects them: {sorted(documented - fields)}"
        )


@pytest.mark.parametrize("value", sorted(board_grammar()["chart_types"]))
def test_chart_type_documented_in_syntax(value: str) -> None:
    """Every authorable chart type must appear verbatim in DBT_CHARTS_SYNTAX.md."""
    assert value in _SYNTAX_TEXT, (
        f"Authorable chart type {value!r} is not documented in dbt_charts/DBT_CHARTS_SYNTAX.md. "
        "Add a mention in the ## Charts section (or mark it internal explicitly)."
    )


def test_sources_registry_has_its_own_topic() -> None:
    """The Sources section must exist: the `sources:` registry is the first thing
    a non-dbt project writes, and `## Queries` only names it in passing."""
    assert "\n## Sources\n" in _SYNTAX_TEXT
    section = _SYNTAX_TEXT.split("\n## Sources\n", 1)[1].split("\n## ", 1)[0]
    for source_type in ("duckdb", "postgres", "bigquery", "dbt_profile", "csv"):
        assert f"type: {source_type}" in section, f"no `type: {source_type}` example"


def test_styling_section_exists() -> None:
    """Themes, fonts and the cascade have one topic, which also states what
    style cannot build."""
    body = _SYNTAX_TEXT.split("\n## Styling\n", 1)[1].split("\n## ", 1)[0]
    for needle in ("theme:", "extends:", "style.fonts", "meta.yml", "no light/dark"):
        assert needle in body, needle


def test_format_object_form_is_documented_in_syntax() -> None:
    """A format slot accepts a `{spec, prefix, suffix, notation}` object, not just a
    string or a named alias.
    """
    section = _SYNTAX_TEXT.split("\n## Charts\n", 1)[1].split("\n## ", 1)[0]
    assert "prefix" in section and "suffix" in section and "notation" in section
    assert "style.formats" in section


@pytest.mark.parametrize("value", sorted(board_grammar()["variable_input_types"]))
def test_variable_input_type_documented_in_syntax(value: str) -> None:
    """Every VariableInputType literal must appear in DBT_CHARTS_SYNTAX.md."""
    assert value in _SYNTAX_TEXT, (
        f"VariableInputType {value!r} is not documented in dbt_charts/DBT_CHARTS_SYNTAX.md. "
        "Add it to the ## Variables section."
    )


# ---------------------------------------------------------------------------
# Named-field guards
# ---------------------------------------------------------------------------
#
# The 2026-08-10 syntax-doc audit found whole features with zero mentions; every
# named authored feature below must be mentioned.

# Interim explicit list (until `exposure: basic` tags exist to derive it):
# authored features the 2026-08-10 audit found entirely undocumented. `foreach`
# was retired from the authored surface in schema 0.4.0 and `allow_html` was
# renamed to `html_policy` in 0.5.0 — their successors are what the doc must
# carry.
_AUDIT_REQUIRED_MENTIONS = [
    "multiples",  # small-multiples partition (chart field)
    "cache",  # board/query cache policy overlay
    "extends",  # board inheritance chain (theme: is sugar for it)
    "html_policy",  # board HTML rendering policy (successor of allow_html)
    "links",  # board-level table auto-linking
    "variant",  # kpi layout variant
    "basemap",  # point_map/bubble_map background layer
    "warnings_ignore",  # per-chart render-warning suppression
    "type: schema",  # dbt source schema query type (was mislabeled internal-only)
]


@pytest.mark.parametrize("mention", _AUDIT_REQUIRED_MENTIONS)
def test_audited_feature_documented_in_syntax(mention: str) -> None:
    """Every feature the audit named must be mentioned in DBT_CHARTS_SYNTAX.md."""
    assert mention in _SYNTAX_TEXT, (
        f"Authored feature {mention!r} is not documented in "
        "dbt_charts/DBT_CHARTS_SYNTAX.md. The 2026-08-10 audit flagged it as "
        "missing; document it in the matching H2 section (or mark the field "
        "internal in the models and drop it from this list)."
    )


_DIAG_CODE_RE = re.compile(r"\b(?:WARN|ERR)-[A-Z0-9]+(?:-[A-Z0-9]+)*")


def _cited_diagnostic_codes() -> list[str]:
    return sorted(set(_DIAG_CODE_RE.findall(_SYNTAX_TEXT)))


@pytest.mark.parametrize("code", _cited_diagnostic_codes())
def test_cited_diagnostic_code_is_registered(code: str) -> None:
    """Every WARN-*/ERR-* code cited in the doc must exist in the registry.

    An agent copying a doc example with an unregistered code ships a board
    that fails to compile (`validate_suppression_codes` hard-rejects unknown
    codes in `warnings_ignore`/`ignore`).
    """
    from dbt_charts.core.diagnostics import REGISTRY

    assert code in REGISTRY.codes(), (
        f"DBT_CHARTS_SYNTAX.md cites diagnostic code {code!r}, which is not in "
        "the registry. Use a registered code (listed on the docs site's Error "
        "and Warning Reference pages) — agents copy doc examples verbatim."
    )


def _predefined_number_formats() -> list[tuple[str, str | None]]:
    from dbt_charts.core.text.predefined_formats import (
        PREDEFINED_SPECS,
        PredefinedNumberFormat,
    )

    return [
        (m.value, PREDEFINED_SPECS[m.value].d3 if m.value in PREDEFINED_SPECS else None)
        for m in PredefinedNumberFormat
    ]


@pytest.mark.parametrize(("alias", "spec"), _predefined_number_formats())
def test_number_format_alias_documented_with_its_spec(
    alias: str, spec: str | None
) -> None:
    """Every predefined number-format alias (and its engine-owned d3 spec)
    must appear in the doc's alias catalog — markdown tables are invisible to
    the corpus compile test, so this is their drift guard."""
    assert f"`{alias}`" in _SYNTAX_TEXT, (
        f"Number-format alias {alias!r} is missing from the alias catalog in "
        "dbt_charts/DBT_CHARTS_SYNTAX.md."
    )
    if spec is not None:
        assert f"`{spec}`" in _SYNTAX_TEXT, (
            f"Alias {alias!r}'s engine-owned spec {spec!r} is not in the doc — "
            "the catalog's spec column has drifted from PREDEFINED_SPECS."
        )


# Probe inputs mirroring the catalog's "Renders like" examples. The engine's
# default (analytic-register) rendering for each must appear verbatim in that
# alias's table row — the column is machine-checkable, so check it.
_ALIAS_RENDER_PROBES: dict[str, float | int] = {
    "integer": 12345.6,
    "number": 12400,
    "number_full": 12345.678,
    "currency": 12400,
    "currency_whole": 12345.6,
    "currency_full": 12345.678,
    "percent": 0.42,
    "percent_whole": 0.42,
    "percent_delta": 0.018,
    "percent_number": 148.23,
    "percent_number_delta": 1.8,
    "percentage_points_delta": 1.8,
    "delta": 1234,
    "year": 2026,
    "id": 1204331,
    "duration": 5025,
    "bytes": 1534000,
    "latitude": 37.7749,
    "longitude": -122.41942,
    "rating": 4.5,
}


@pytest.mark.parametrize(("alias", "probe"), sorted(_ALIAS_RENDER_PROBES.items()))
def test_number_format_alias_example_matches_engine(
    alias: str, probe: float | int
) -> None:
    """The catalog row's rendered example must be the engine's actual output
    for the stated input (default register). Guards the failure mode where a
    hand-written example teaches a rendering the engine never produces."""
    from dbt_charts.core.format_value import format_value

    rendered = format_value(probe, alias)
    rows = [
        line for line in _SYNTAX_TEXT.splitlines() if line.startswith(f"| `{alias}` |")
    ]
    assert rows, f"no alias-catalog row found for {alias!r}"
    # A name can head another table's row too (`latitude`, the map field).
    assert any(f"`{rendered}`" in row for row in rows), (
        f"Alias {alias!r}: the engine renders {probe!r} as {rendered!r} on the "
        f"default path, but no doc row shows it: {rows!r}"
    )
