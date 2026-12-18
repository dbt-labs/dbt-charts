"""The spelling rule for grammar values (`docs/contributing/grammar-value-spelling.md`).

Keys and grammar keywords are snake_case. A hyphenated lowercase value is allowed
only when it names a catalog asset or is borrowed from an upstream vocabulary;
both categories are listed here, so adding one is a visible, reviewed edit.
"""

from __future__ import annotations

import re
from collections.abc import Iterator

from pydantic import TypeAdapter

from dbt_charts.core.board_grammar import board_json_schema
from dbt_charts.core.models.config import Config
from dbt_charts.core.sources.models import SourceConfig

JsonSchema = dict[str, object]

HYPHENATED_LOWERCASE = re.compile(
    r"^[a-z0-9]+(?:[.][a-z0-9]+)*(?:-[a-z0-9]+(?:[.][a-z0-9]+)*)+$"
)

# Rule 2: names a person picks from a catalog. They land in file names, CSS and URLs.
CATALOG_SLUGS = frozenset(
    {
        # Color palettes (sequential, diverging, categorical families, scaffolds)
        "dbt-creams",
        "dbt-grays",
        "editorial-10",
        "hero-6",
        "ink-12",
        "vivid-10",
        # Code themes
        "github-dark",
        "gruvbox-dark",
        "gruvbox-light",
        "night-owl",
        "nord-darker",
        "one-dark",
        "paraiso-dark",
        "paraiso-light",
        "solarized-dark",
        "solarized-light",
        "stata-dark",
        "stata-light",
        # Line and pattern palettes
        "line-one-ink",
        "pattern-dots",
        "pattern-hatch",
        "pattern-hatch-dots",
        "pattern-mixed-12",
        "pattern-mixed-8",
        "pattern-one-ink",
        "pattern-regular-8",
        # Pattern motifs (`layout/assets/pattern_motifs.json`, named by `category_patterns` pins)
        "bendday-hex",
        "bluenoise-dots",
        "dash-field",
        "dots-brick",
        "hatch-0",
        "hatch-135",
        "hatch-45",
        "hatch-90",
        "pebbles-fine",
        "worms-fine",
    }
)
CATALOG_PREFIXES = ("dbt-seq-", "dbt-div-", "category-6-tonal-")

# Rule 3: spelled by an upstream vocabulary we borrow verbatim.
UPSTREAM = frozenset(
    {
        # Vega / d3 curve interpolation and symbol shapes
        "step-after",
        "step-before",
        "step-center",
        "triangle-down",
        "triangle-left",
        "triangle-right",
        "triangle-up",
        # Vega text baselines
        "line-bottom",
        "line-top",
        # CSS text-decoration
        "line-through",
        # libpq's `sslmode`
        "verify-ca",
        "verify-full",
        # dbt-bigquery's `method:`
        "oauth-secrets",
        "service-account",
        "service-account-json",
        "external-oauth-wif",
    }
)


def _config_schemas() -> list[JsonSchema]:
    return [Config.model_json_schema(), TypeAdapter(SourceConfig).json_schema()]


def _is_allowed(value: str) -> bool:
    return (
        value in CATALOG_SLUGS
        or value in UPSTREAM
        or value.startswith(CATALOG_PREFIXES)
        or any(value.startswith(f"{slug}.") for slug in CATALOG_SLUGS)
    )


def _strings(node: object, *, path: str = "") -> Iterator[tuple[str, str]]:
    """Every `enum` and `const` string in a JSON Schema, with where it sits."""
    if isinstance(node, dict):
        for key, child in node.items():
            if key == "enum" and isinstance(child, list):
                yield from ((path, v) for v in child if isinstance(v, str))
            elif key == "const" and isinstance(child, str):
                yield path, child
            else:
                yield from _strings(child, path=f"{path}/{key}")
    elif isinstance(node, list):
        for index, child in enumerate(node):
            yield from _strings(child, path=f"{path}/{index}")


def _property_names(node: object) -> Iterator[str]:
    if isinstance(node, dict):
        properties = node.get("properties")
        if isinstance(properties, dict):
            yield from (k for k in properties if isinstance(k, str))
        for child in node.values():
            yield from _property_names(child)
    elif isinstance(node, list):
        for child in node:
            yield from _property_names(child)


def _violations(schema: JsonSchema) -> list[str]:
    return sorted(
        f"{value!r} at {path}"
        for path, value in _strings(schema)
        if HYPHENATED_LOWERCASE.match(value) and not _is_allowed(value)
    )


def test_board_grammar_values_follow_the_spelling_rule() -> None:
    assert _violations(board_json_schema()) == [], (
        "A grammar keyword is snake_case. A catalog slug or an upstream name is "
        "listed in this file with its category; see "
        "docs/contributing/grammar-value-spelling.md"
    )


def test_config_values_follow_the_spelling_rule() -> None:
    assert [v for s in _config_schemas() for v in _violations(s)] == []


def test_board_keys_are_snake_case() -> None:
    assert sorted({k for k in _property_names(board_json_schema()) if "-" in k}) == []


def test_every_allowlisted_value_still_exists() -> None:
    present = {
        v
        for schema in [board_json_schema(), *_config_schemas()]
        for _, v in _strings(schema)
    }
    stale = sorted(
        v
        for v in CATALOG_SLUGS | UPSTREAM
        if v not in present and not any(p.startswith(f"{v}.") for p in present)
    )
    assert stale == [], "Remove an allowlist entry the grammar no longer holds"
