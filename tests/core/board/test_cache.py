"""Tests for the cache policy models, duration parsing, and cascade resolution.

Covers the cache policy models module: the strict short-duration parser,
the authored CachePatch overlay, the resolved CachePolicy, and
resolve_cache_policy's field-level layered merge.
"""

from datetime import timedelta
from typing import Annotated, get_args, get_origin

import pytest
from pydantic import BaseModel, BeforeValidator, TypeAdapter, ValidationError

from dbt_charts.core.models.cache import (
    CachePatch,
    CachePolicy,
    desugar_cache,
    parse_duration,
    resolve_cache_policy,
)

# ── parse_duration ───────────────────────────────────────────────────────────


@pytest.mark.parametrize(
    ("text", "expected"),
    [
        ("90s", timedelta(seconds=90)),
        ("15m", timedelta(minutes=15)),
        ("1h", timedelta(hours=1)),
        ("24h", timedelta(hours=24)),
        ("2d", timedelta(days=2)),
        ("1w", timedelta(weeks=1)),
        ("1h30m", timedelta(hours=1, minutes=30)),
        ("1d 12h", timedelta(days=1, hours=12)),
        ("1H30M", timedelta(hours=1, minutes=30)),  # case-insensitive
        (" 1h ", timedelta(hours=1)),  # surrounding whitespace
    ],
)
def test_parse_duration_valid(text: str, expected: timedelta) -> None:
    assert parse_duration(text) == expected


@pytest.mark.parametrize(
    "text",
    [
        "",
        "   ",
        "hour",
        "1",  # bare number, no unit
        "h",  # unit, no number
        "1 fortnight",
        "1mo",  # months are not a unit
        "1y",  # years are not a unit
        "-1h",
        "1.5h",  # no fractional segments
        "1h1h",  # duplicated unit must be rejected, not summed
        "5m5m",
        "PT1H",  # no ISO 8601
        "0s",  # non-positive: write cache: false or cache: forever instead
        "0h0m",
    ],
)
def test_parse_duration_invalid(text: str) -> None:
    with pytest.raises(ValueError, match="[Ii]nvalid duration"):
        parse_duration(text)


# ── patch models ─────────────────────────────────────────────────────────────


# ── scalar authoring surface ─────────────────────────────────────────────────


def test_enabled_is_absent_from_the_authorable_schema() -> None:
    """`enabled` is not authorable, so it must not reach the board JSON Schema the
    IDE, YAML reference and agent prompt are generated from — the scalars are the
    whole authoring surface."""
    from dbt_charts.core.board_grammar import board_json_schema

    properties = board_json_schema()["$defs"]["CachePatch"]["properties"]
    assert list(properties) == ["ttl", "prefetch"]


# ── CachePolicy ──────────────────────────────────────────────────────────────


def test_policy_ttl_timedelta_parses_duration() -> None:
    policy = CachePolicy.model_validate({"enabled": True, "ttl": "15m"})
    assert policy.ttl_timedelta == timedelta(minutes=15)


def test_policy_no_ttl_means_never_expires() -> None:
    policy = CachePolicy.model_validate({"enabled": True})
    assert policy.ttl is None
    assert policy.ttl_timedelta is None


def test_ttl_timedelta_parses_duration_only_once() -> None:
    """ttl_timedelta is on the executor's per-lookup hot path — cache it.

    Repeated `.ttl_timedelta` reads on the same policy instance must not
    re-run parse_duration; the strict regex parse pays only on first access.
    """
    from dbt_charts.core.models import cache as cache_mod

    policy = CachePolicy.model_validate({"enabled": True, "ttl": "15m"})

    calls = 0
    real_parse_duration = cache_mod.parse_duration

    def _counting_parse_duration(text: str) -> timedelta:
        nonlocal calls
        calls += 1
        return real_parse_duration(text)

    cache_mod.parse_duration = _counting_parse_duration
    try:
        first = policy.ttl_timedelta
        second = policy.ttl_timedelta
        third = policy.ttl_timedelta
    finally:
        cache_mod.parse_duration = real_parse_duration

    assert first == second == third == timedelta(minutes=15)
    assert calls == 1, f"parse_duration called {calls} times, expected exactly 1"


# ── resolve_cache_policy ─────────────────────────────────────────────────────


def test_unresolved_enabled_raises() -> None:
    """A cascade of layers that authored nothing must fail loudly, never
    default silently — the root is required to resolve `enabled`."""
    with pytest.raises(ValueError, match="enabled"):
        resolve_cache_policy(CachePatch(), None)


# ── shipped config root ──────────────────────────────────────────────────────


def test_default_config_supplies_cache_root() -> None:
    """The shipped default config IS the cascade root — same patch shape as
    every other scope, plus path. Structure-only: the ttl value is a tunable
    default, so it is parsed, not pinned."""
    from dbt_charts.core.config import get_config

    root = get_config().cache
    assert isinstance(root, CachePatch)  # project block doubles as a layer
    policy = resolve_cache_policy(root)
    assert policy.enabled is True  # UX-default identity (feature flag)
    assert policy.ttl is not None
    assert policy.ttl_timedelta is not None


@pytest.mark.parametrize("authored", [False, "4h", "forever"])
def test_project_scope_accepts_the_same_scalars(authored: bool | str) -> None:
    """The project root is authored exactly like every other scope — `path` is
    reachable through the block form, never required to spell a bare ttl."""
    from dbt_charts.core.models.config import ProjectCacheInput

    root = TypeAdapter(ProjectCacheInput).validate_python(authored)
    assert root.path is None
    assert root.enabled is (authored is not False)


def test_project_scope_rejects_bare_true() -> None:
    """The one scalar the root cannot honor: it promises nothing about
    duration, and there is no scope above to take one from, so accepting it
    would silently mean cache-forever."""
    from dbt_charts.core.models.config import ProjectCacheInput

    with pytest.raises(ValidationError, match="forever"):
        TypeAdapter(ProjectCacheInput).validate_python(True)


def _all_models() -> set[type[BaseModel]]:
    seen: set[type[BaseModel]] = set()
    stack: list[type[BaseModel]] = [BaseModel]
    while stack:
        for sub in stack.pop().__subclasses__():
            if sub not in seen:
                seen.add(sub)
                stack.append(sub)
    return seen


def test_every_cache_patch_field_is_annotated_with_cache_input() -> None:
    """A bare `CachePatch` field would accept `{enabled: true}` and reject
    `cache: 1h`: the authoring rules live on the annotation, not the class."""
    import dbt_charts.core.models.config  # noqa: F401  # registers Config
    import dbt_charts.core.sources.models  # noqa: F401

    checked = 0
    for model in _all_models():
        field = model.model_fields.get("cache")
        if field is None:
            continue
        # `CacheInput | None` keeps its Annotated arm inside the union.
        arms = [field.annotation, *get_args(field.annotation)]
        if not any(
            issubclass(
                get_args(arm)[0] if get_origin(arm) is Annotated else arm, CachePatch
            )
            for arm in arms
            if isinstance(arm, type) or get_origin(arm) is Annotated
        ):
            continue
        checked += 1
        metadata = [
            *field.metadata,
            *(
                m
                for arm in arms
                if get_origin(arm) is Annotated
                for m in get_args(arm)[1:]
            ),
        ]
        assert any(
            isinstance(m, BeforeValidator) and m.func is desugar_cache for m in metadata
        ), f"{model.__module__}.{model.__name__}.cache is not CacheInput"
    assert checked >= 4
