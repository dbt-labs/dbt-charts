from unittest.mock import MagicMock

import pytest

from dbt_charts.core.diagnostics.codes import (
    ERR_MUTATING_SQL,
    ERR_UNPARSEABLE_SQL,
)
from dbt_charts.core.diagnostics.registry import ErrorCode
from dbt_charts.core.execute.compose import ResolvedQuery
from dbt_charts.core.execute.dbt_utils import DbtRefResolver
from dbt_charts.core.execute.query_result import (
    QueryResult,
    ResolvedRelation,
)
from dbt_charts.core.execute.sql_literals import INLINE_PLACEHOLDERS
from dbt_charts.core.query.normalized import SqlQuery
from dbt_charts.core.sources.models import CsvSourceConfig, DuckDBSourceConfig

from ..._compose import compose_query_fields


def _refs() -> MagicMock:
    refs = MagicMock(spec=DbtRefResolver)
    refs.resolve.side_effect = lambda sql, target_path, *args: (
        sql.replace("{{ ref('orders') }}", "main.orders"),
        [],
    )
    return refs


def _compose(query: SqlQuery, refs: MagicMock, **overrides: object) -> ResolvedQuery:
    kwargs: dict[str, object] = {
        "variables": {},
        "params": None,
        "source_config": DuckDBSourceConfig(type="duckdb"),
        "dialect_name": "postgres",
        "render_dialect": INLINE_PLACEHOLDERS,
        "refs": refs,
        "semantic": None,
    }
    resolved = compose_query_fields(query, **{**kwargs, **overrides})
    assert not isinstance(resolved, QueryResult), resolved.error
    return resolved


def test_dbt_refs_resolve_once() -> None:
    refs = _refs()
    resolved = _compose(SqlQuery(sql="SELECT * FROM {{ ref('orders') }}"), refs)

    assert resolved.sql == "SELECT * FROM main.orders"
    assert refs.resolve.call_count == 1


def test_variables_stay_bindings() -> None:
    resolved = _compose(
        SqlQuery(sql="SELECT * FROM t WHERE region = '{{ region }}'"),
        _refs(),
        variables={"region": "North"},
    )

    assert resolved.params == ("North",)
    assert "North" not in resolved.sql
    assert resolved.inline("postgres") == "SELECT * FROM t WHERE region = 'North'"


def test_setup_sql_binds_variables_as_escaped_literals() -> None:
    resolved = _compose(
        SqlQuery(
            sql="SELECT * FROM tmp_v",
            setup_sql="CREATE TEMP TABLE tmp_v AS SELECT '{{ g }}' AS g",
        ),
        _refs(),
        variables={"g": "x' AS g UNION ALL SELECT 'injected"},
        dialect_name="duckdb",
    )

    assert resolved.setup_sql == (
        "CREATE TEMP TABLE tmp_v AS SELECT 'x'' AS g UNION ALL SELECT ''injected' AS g",
    )


def test_limit_rides_along() -> None:
    resolved = _compose(SqlQuery(sql="SELECT 1", limit=5), _refs())

    assert resolved.limit.limit == 5


def test_relations_include_the_querys_own_refs_when_composing_board_queries() -> None:
    refs = MagicMock(spec=DbtRefResolver)
    own = ResolvedRelation(ref_name="orders", schema="main")
    inlined = ResolvedRelation(ref_name="customers", schema="main")
    refs.resolve.side_effect = [
        ("SELECT * FROM main.orders, {{ queries.base }}", [own]),
        ("SELECT * FROM main.orders, main.customers", [inlined]),
    ]
    queries = {"base": SqlQuery(sql="SELECT * FROM {{ ref('customers') }}")}

    resolved = _compose(
        SqlQuery(sql="SELECT * FROM {{ ref('orders') }}, {{ queries.base }}"),
        refs,
        queries=queries,
    )

    assert resolved.resolved_relations == (own, inlined)


def test_select_only_guard_refuses_mutating_sql() -> None:
    result = compose_query_fields(
        SqlQuery(sql="DROP TABLE t"),
        variables={},
        params=None,
        source_config=DuckDBSourceConfig(type="duckdb"),
        dialect_name="postgres",
        render_dialect=INLINE_PLACEHOLDERS,
        refs=_refs(),
        semantic=None,
    )

    assert isinstance(result, QueryResult)
    assert result.error is not None
    assert result.error.code is ERR_MUTATING_SQL


_RENDERS_TO_HIDDEN_DROP = (
    "SELECT 1 /* {{ '{# {{' }} */{{ '; DROP TABLE t;' }}/* {{ '#}' }} */"
)


@pytest.mark.parametrize(
    "query",
    [
        SqlQuery(sql=_RENDERS_TO_HIDDEN_DROP),
        SqlQuery(
            sql="SELECT 1",
            setup_sql=_RENDERS_TO_HIDDEN_DROP.replace(
                "SELECT 1", "CREATE TEMP TABLE x AS SELECT 1"
            ),
        ),
    ],
    ids=["sql", "setup_sql"],
)
def test_guard_refuses_a_statement_rendered_between_jinja_comment_markers(
    query: SqlQuery,
) -> None:
    result = compose_query_fields(
        query,
        variables={},
        params=None,
        source_config=DuckDBSourceConfig(type="duckdb"),
        dialect_name="duckdb",
        render_dialect=INLINE_PLACEHOLDERS,
        refs=_refs(),
        semantic=None,
    )

    assert isinstance(result, QueryResult)
    assert result.error is not None
    assert result.error.code is ERR_MUTATING_SQL


@pytest.mark.parametrize(
    ("sql", "code"),
    [
        ("SELECT 1 {{ '{' }}# ; DROP TABLE t; #}", ERR_UNPARSEABLE_SQL),
        ("SELECT 1 /*{{ '!' }} ; DROP TABLE t */", ERR_MUTATING_SQL),
    ],
    ids=["jinja_comment", "executable_comment"],
)
def test_guard_refuses_rendered_text_only_the_parser_reads_as_a_comment(
    sql: str, code: ErrorCode
) -> None:
    result = compose_query_fields(
        SqlQuery(sql=sql),
        variables={},
        params=None,
        source_config=DuckDBSourceConfig(type="duckdb"),
        dialect_name="mysql",
        render_dialect=INLINE_PLACEHOLDERS,
        refs=_refs(),
        semantic=None,
    )

    assert isinstance(result, QueryResult)
    assert result.error is not None
    assert result.error.code is code


def test_pre_rendered_params_pass_through() -> None:
    resolved = _compose(SqlQuery(sql="SELECT :p1"), _refs(), params=["x"])

    assert resolved.params == ("x",)


def test_setup_sql_guard_refuses_mutating_setup() -> None:
    result = compose_query_fields(
        SqlQuery(sql="SELECT 1", setup_sql="DROP TABLE t"),
        variables={},
        params=None,
        source_config=DuckDBSourceConfig(type="duckdb"),
        dialect_name="postgres",
        render_dialect=INLINE_PLACEHOLDERS,
        refs=_refs(),
        semantic=None,
    )

    assert isinstance(result, QueryResult)
    assert result.error is not None
    assert result.error.code is ERR_MUTATING_SQL


def test_dbt_refs_are_refused_on_file_sources() -> None:
    refs = _refs()
    result = compose_query_fields(
        SqlQuery(sql="SELECT * FROM {{ ref('orders') }}", source="marts"),
        variables={},
        params=None,
        source_config=CsvSourceConfig(type="csv", files={"orders": "orders.csv"}),
        dialect_name="duckdb",
        render_dialect=INLINE_PLACEHOLDERS,
        refs=refs,
        semantic=None,
    )

    assert isinstance(result, QueryResult)
    assert "not available on file sources" in str(result.error)
    refs.resolve.assert_not_called()
