"""A cache key hashes a source's identity and never a secret it carries."""

import pytest

from dbt_charts.core.engine.compile import engine_compile
from dbt_charts.core.execute.env import ExecEnv
from dbt_charts.core.execute.plan import cache_key, make_context
from dbt_charts.core.execute.planned import Planned
from dbt_charts.core.execute.query_plan import QueryPlan
from dbt_charts.core.sources.models import (
    DatabricksSourceConfig,
    PostgresSourceConfig,
    RedshiftSourceConfig,
    SnowflakeSourceConfig,
)

from ..._plans import plan_of, sql_entry
from ..._scripted_env import ScriptedBackend, scripted_env

HTTP_PATH = "/sql/1.0/warehouses/abc123"


def plan_with(declaration: dict[str, object]) -> QueryPlan:
    return plan_of(
        {"q": sql_entry("SELECT 1 AS n", source="wh")}, project={"wh": declaration}
    )


def key_of(declaration: dict[str, object]) -> tuple[str, str, str]:
    env = scripted_env(ScriptedBackend())
    return keyed_by(env, plan_with(declaration))


def keyed_by(env: ExecEnv, plan: QueryPlan) -> tuple[str, str, str]:
    # The plan is hand-built, so the engine compiles an empty board beside it.
    planned = Planned(
        engine_compile(None, content="title: hand built\n", project=env.project),
        plan,
    )
    return cache_key(make_context(planned, env), "q", lambda: None)


def declared(config: object, **secrets: str) -> dict[str, object]:
    dumped = config.model_dump(exclude_none=True)  # type: ignore[attr-defined] — a source config model
    return {**dumped, **secrets}


CONFIGS = [
    (
        PostgresSourceConfig(
            type="postgres", host="h", user="u", password="p", database="d"
        ),
        {"password": "hunter2-postgres"},
    ),
    (
        RedshiftSourceConfig(
            type="redshift", host="h", user="u", password="p", database="d"
        ),
        {"password": "hunter2-redshift"},
    ),
    (
        SnowflakeSourceConfig(
            type="snowflake",
            account="a",
            user="u",
            private_key="k",
            database="d",
            warehouse="w",
        ),
        {"private_key": "-----BEGIN PRIVATE KEY-----zzz"},
    ),
]


@pytest.mark.parametrize(("config", "secrets"), CONFIGS)
def test_a_secret_neither_appears_in_nor_changes_a_key(
    config: object, secrets: dict[str, str]
) -> None:
    key = key_of(declared(config, **secrets))

    assert not any(value in part for part in key for value in secrets.values())
    rotated = {name: f"{value}-rotated" for name, value in secrets.items()}
    assert key_of(declared(config, **rotated)) == key


def test_a_bearer_token_is_fingerprinted_not_stored_in_a_key() -> None:
    config = DatabricksSourceConfig(
        type="databricks", host="h", http_path=HTTP_PATH, token="t", catalog="main"
    )
    key = key_of(declared(config, token="dapi-secret-token"))

    assert not any("dapi-secret-token" in part for part in key)
    assert key != key_of(declared(config, token="dapi-other-token"))
    assert key == key_of(declared(config, token="dapi-secret-token"))


def test_an_identity_field_still_changes_a_key() -> None:
    config = PostgresSourceConfig(
        type="postgres", host="h", user="u", password="p", database="d"
    )

    assert key_of(declared(config)) != key_of(declared(config, host="other-host"))


def test_values_queries_differing_only_by_a_date_literal_key_apart() -> None:
    """A quoted and an unquoted date spell the same `spec` JSON; only the plan's
    declared schema tells them apart, so it is part of the key."""
    env = scripted_env(ScriptedBackend())

    def key(kind: str) -> tuple[str, str, str]:
        plan = plan_with({})
        plan["queries"]["q"] = {  # type: ignore[typeddict-item] — wire JSON built untyped by the test
            "type": "values",
            "source": None,
            "cache": {"enabled": True, "ttl": None, "prefetch": False},
            "formats": {},
            "depends_on": [],
            "spec": {"columns": ["d"], "values": [["2026-04-10"]]},
            "schema": {"d": {"kind": kind, "element": None, "fields": None}},
        }
        return keyed_by(env, plan)

    assert key("date") != key("string")
