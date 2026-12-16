"""A Jinja failure inside SQL names the offending template line.

Jinja does not know ``--`` opens a SQL comment, so brace syntax in a comment is
evaluated like any other. The failure must say which line carried it, not just
that something was undefined.
"""

from __future__ import annotations

import pytest

from dbt_charts.core.errors import JinjaError
from dbt_charts.core.template.parameterized import (
    render_parameterized_with_queries,
)

QUERIES = {"base": {"sql": "SELECT 1 AS one"}}
SQL = "SELECT one\nFROM {{ queries.base }}\n-- refs look like {{ queries.nosuch }}\n"
SYNTAX_SQL = "SELECT one\nFROM {{ queries.base }}\n-- empty braces {{ }}\n"


def _render_parameterized(sql: str, variables: dict[str, object] | None = None) -> str:
    return render_parameterized_with_queries(
        sql, variables, queries=QUERIES, identifier_options={}
    ).sql


def test_undefined_in_a_sql_comment_names_the_line_and_token() -> None:
    with pytest.raises(JinjaError) as excinfo:
        _render_parameterized(SQL)

    message = str(excinfo.value)
    assert "line 3" in message
    assert "queries.nosuch" in message


def test_syntax_error_in_a_sql_comment_names_the_line() -> None:
    with pytest.raises(JinjaError) as excinfo:
        _render_parameterized(SYNTAX_SQL)

    message = str(excinfo.value)
    assert "line 3" in message
    assert "empty braces" in message


def test_line_numbers_ignore_form_feeds_that_jinja_does_not_count() -> None:
    with pytest.raises(JinjaError) as excinfo:
        _render_parameterized("{{ z }}\x0cfoo\n{{ y }}", {"z": 1})

    assert "template line 2: {{ y }}" in str(excinfo.value)


def test_undefined_variable_lists_the_defined_ones_and_suggests_the_close_one() -> None:
    with pytest.raises(JinjaError) as excinfo:
        _render_parameterized("SELECT {{ regoin }}")

    message = str(excinfo.value)
    assert "Variables defined here:" in message
    assert "`queries`" in message


def test_undefined_variable_suggests_a_defined_name() -> None:
    with pytest.raises(JinjaError) as excinfo:
        _render_parameterized("SELECT {{ regoin }}", {"region": "EU", "limit": 5})

    message = str(excinfo.value)
    assert "`limit`, `queries`, `region`. Did you mean" in message
    assert "Did you mean 'region'?" in message


def test_defined_variable_list_is_capped() -> None:
    variables = {f"v{i:02d}": i for i in range(13)}
    with pytest.raises(JinjaError) as excinfo:
        _render_parameterized("{{ nope }}", variables)

    message = str(excinfo.value)
    assert "`v08` and 4 more." in message
    assert "`filter`" not in message


def test_sandbox_error_names_its_line_and_does_not_double_the_prefix() -> None:
    with pytest.raises(JinjaError) as excinfo:
        _render_parameterized("SELECT 1\n{{ ''.__class__ }}")

    message = str(excinfo.value)
    assert "Template error:" not in message
    assert "template line 2" in message
