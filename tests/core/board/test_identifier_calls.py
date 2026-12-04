"""Query-SQL dependency analysis reads a called `identifier` as the helper; the compile
verdicts on `identifier()` calls are the engine's (`normalize/tests/it/identifier_calls.rs`)."""

from dbt_charts.core.template.jinja import (
    extract_sql_variable_dependencies,
    extract_variable_dependencies,
)


def test_dependencies_drop_a_called_identifier_only_for_query_sql() -> None:
    call = "{{ identifier(pick) }}"
    assert extract_sql_variable_dependencies(call, None) == {"pick"}
    assert extract_sql_variable_dependencies(call + "{{ identifier }}", None) == {
        "pick",
        "identifier",
    }
    assert extract_sql_variable_dependencies("SELECT 1", call) == {"identifier", "pick"}
    assert extract_variable_dependencies(call) == {"identifier", "pick"}
