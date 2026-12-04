"""Parity tests: derived schema maps must match central model sources.

Each test verifies that a constant/map is correctly derived from its
authoritative Pydantic model, so adding a new type to the model
automatically keeps the derived value in sync.
"""

from __future__ import annotations

from typing import get_args, get_type_hints

import pytest

# ---------------------------------------------------------------------------
# Source registry parity
# ---------------------------------------------------------------------------


def _source_type_str(cls: type) -> str:
    """Extract the Literal type string from a SourceConfig subclass."""
    annotation = get_type_hints(cls)["type"]
    return get_args(annotation)[0]


def test_valid_source_types_covers_all_union_members():
    """VALID_SOURCE_TYPES must contain every type string from SourceConfig union."""
    from dbt_charts.core.sources.models import VALID_SOURCE_TYPES, SourceConfig

    derived = frozenset(_source_type_str(m) for m in get_args(SourceConfig))
    assert derived == VALID_SOURCE_TYPES, (
        f"VALID_SOURCE_TYPES diverges from SourceConfig union.\n"
        f"  Extra in VALID_SOURCE_TYPES: {VALID_SOURCE_TYPES - derived}\n"
        f"  Missing from VALID_SOURCE_TYPES: {derived - VALID_SOURCE_TYPES}"
    )


def test_every_database_source_type_has_a_dbt_adapter():
    """A database source type that is authorable must be executable: validation
    must not pass a type that execution rejects as unsupported."""
    from dbt_charts.core.execute.backends.dbt_adapter_factory import (
        SUPPORTED_ADAPTER_TYPES,
    )
    from dbt_charts.core.execute.drivers import DRIVER_SOURCE_TYPES
    from dbt_charts.core.sources.models import _SOURCE_TYPE_MAP

    database_types = (
        {
            type_name
            for type_name, model in _SOURCE_TYPE_MAP.items()
            if model.source_category == "database"
        }
        - {"sqlite"}
    ) - DRIVER_SOURCE_TYPES  # sqlite: SqliteAdapter is native
    assert database_types <= SUPPORTED_ADAPTER_TYPES, (
        f"authorable but no _ADAPTER_TYPE_MAP entry: "
        f"{sorted(database_types - SUPPORTED_ADAPTER_TYPES)}"
    )


def test_parse_source_config_accepts_all_union_member_types():
    """parse_source_config must return the right class for each SourceConfig type string."""
    from dbt_charts.core.sources.models import SourceConfig, parse_source_config

    # Minimal valid dict for each source type
    _MINIMAL = {
        "postgres": {
            "host": "h",
            "port": 5432,
            "dbname": "db",
            "user": "u",
            "password": "p",
        },
        "snowflake": {
            "account": "acct",
            "user": "u",
            "password": "p",
            "database": "db",
            "warehouse": "wh",
            "schema": "sc",
        },
        "bigquery": {"project": "proj", "dataset": "ds"},
        "redshift": {
            "host": "h",
            "port": 5439,
            "dbname": "db",
            "user": "u",
            "password": "p",
        },
        "trino": {
            "host": "h",
            "port": 8080,
            "database": "cat",
            "user": "u",
            "schema": "sc",
        },
        "databricks": {
            "host": "h.cloud.databricks.com",
            "http_path": "/sql/1.0/warehouses/abc",
            "token": "tok",
            "catalog": "main",
        },
        "duckdb": {"path": "db.duckdb"},
        "sqlite": {"path": "db.sqlite"},
        "csv": {"files": {"data": "x.csv"}},
        "parquet": {"files": {"data": "x.parquet"}},
        "json": {"files": {"data": "x.json"}},
        "dbt_profile": {"profile": "my_profile"},
    }
    # One type, one variant per auth method: the variant is chosen by `method`.
    _LAKECOMPUTE_MINIMAL = {
        "LakeComputeTokenSource": {"method": "token", "token": "t"},
        "LakeComputeApiKeySource": {"method": "api_key", "api_key": "k"},
        "LakeComputeOktaSource": {"method": "okta_browser"},
        "LakeComputeFivetranSource": {"method": "fivetran", "fivetran_credential": "p"},
    }

    for cls in get_args(SourceConfig):
        type_str = _source_type_str(cls)
        if type_str == "lakecompute":
            data = {"type": type_str, **_LAKECOMPUTE_MINIMAL[cls.__name__]}
        else:
            assert type_str in _MINIMAL, (
                f"No minimal data template for {type_str!r} — update this test"
            )
            data = {"type": type_str, **_MINIMAL[type_str]}
        result = parse_source_config(data)
        assert type(result).__name__ == cls.__name__, (
            f"parse_source_config({type_str!r}) returned {type(result).__name__}, expected {cls.__name__}"
        )


def test_parse_source_config_rejects_unknown_type():
    from dbt_charts.core.sources.models import parse_source_config

    with pytest.raises(ValueError, match="Unknown source type"):
        parse_source_config({"type": "nonexistent_warehouse_xyz"})


# ---------------------------------------------------------------------------
# Query type parity
# ---------------------------------------------------------------------------


# ---------------------------------------------------------------------------
# AI tool schema parity
# ---------------------------------------------------------------------------


def test_execute_query_args_rejects_missing_sql():
    """ExecuteQueryArgs.model_validate raises when sql is absent.

    _handle_query must validate through this model rather than using
    args.get('sql', '') which silently accepts a missing sql field.
    """
    from pydantic import ValidationError

    from dbt_charts.agent_api.query import ExecuteQueryArgs

    with pytest.raises(ValidationError):
        ExecuteQueryArgs.model_validate({})
