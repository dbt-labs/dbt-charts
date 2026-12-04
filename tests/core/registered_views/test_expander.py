"""Tests for the registered view expansion pipeline.

Purpose: Validate that a matched registered view + query results are rendered
         into a valid AuthoredBoard, that board-SQL Jinja survives template
         rendering intact, that missing template variables fail loudly, and
         that error messages are contextual.
"""

from __future__ import annotations

import textwrap
from typing import Any

import pytest

from dbt_charts.core.registered_views.expander import (
    ExpansionError,
    TemplateLoadError,
    load_template,
    render_template,
)
from dbt_charts.core.registered_views.models import RegisteredView
from dbt_charts.core.registered_views.router import RouteMatch
from dbt_charts.core.template.query_result import QueryResult


def _make_view(
    name: str = "data_table",
    route: str = "/data/<source>/<schema>/<table>/",
    template: str = "data/table-index.yaml",
    queries: dict[str, Any] | None = None,
) -> RegisteredView:
    return RegisteredView(
        name=name,
        route=route,
        template=template,
        queries=queries,
    )


def _make_match(
    path_params: dict[str, str] | None = None,
    view: RegisteredView | None = None,
) -> RouteMatch:
    return RouteMatch(
        view=view or _make_view(),
        path_params=(
            {"source": "dw", "schema": "analytics", "table": "orders"}
            if path_params is None
            else path_params
        ),
    )


class TestLoadTemplate:
    def test_loads_existing_package_template(self) -> None:
        """load_template returns non-empty text for a template that exists."""
        text = load_template("data/table-index.yaml")
        assert text.strip() != ""

    def test_missing_template_raises_template_load_error(self) -> None:
        """load_template raises TemplateLoadError for a non-existent path."""
        with pytest.raises(TemplateLoadError, match="does_not_exist"):
            load_template("_test/does_not_exist.yaml")


class TestLoadTemplateContainment:
    """Pin the containment guard's security property across its implementation.

    load_template's containment check may be implemented however it likes
    (str(Traversable)+resolve() vs relpath-segment validation) but must keep
    rejecting every traversal/absolute/empty rel_path while still accepting
    genuine same-tree relative paths.
    """

    @pytest.mark.parametrize(
        "malicious_path",
        [
            "../../../etc/passwd",
            "/etc/passwd",
            "data/../../../etc/passwd",
            "..",
            "data/..",
            "",
            ".",
        ],
    )
    def test_malicious_paths_rejected(self, malicious_path: str) -> None:
        with pytest.raises(TemplateLoadError):
            load_template(malicious_path)

    def test_legitimate_nested_path_accepted(self) -> None:
        text = load_template("data/table-index.yaml")
        assert text.strip() != ""


class TestRenderTemplate:
    def test_path_namespace_injected(self) -> None:
        """[[ path.source ]] resolves to the path param value."""
        tmpl = "title: [[ path.source ]]"
        result = render_template(
            tmpl, path_params={"source": "snowflake"}, query_results={}
        )
        assert result == "title: snowflake"

    def test_queries_namespace_injected(self) -> None:
        """[[ queries.cols.rows | length ]] resolves from query results."""
        tmpl = "count: [[ queries.cols.rows | length ]]"
        cols = QueryResult("q", rows=[{"name": "id"}, {"name": "status"}])
        result = render_template(tmpl, path_params={}, query_results={"cols": cols})
        assert result == "count: 2"

    def test_for_loop_over_query_rows(self) -> None:
        """[% for %] iterates over query rows to build YAML structure."""
        tmpl = textwrap.dedent(
            """\
            variables:
            [% for col in queries.cols.rows %]
              [[ col.name ]]: {type: string}
            [% endfor %]
            """
        )
        cols = QueryResult("q", rows=[{"name": "id"}, {"name": "status"}])
        result = render_template(tmpl, path_params={}, query_results={"cols": cols})
        assert "id:" in result
        assert "status:" in result

    def test_board_sql_jinja_survives_unchanged(self) -> None:
        """{{ queries.revenue }} style board-SQL Jinja is not processed by the template renderer."""
        tmpl = 'sql: "SELECT {{ queries.revenue }}"'
        result = render_template(tmpl, path_params={}, query_results={})
        assert result == 'sql: "SELECT {{ queries.revenue }}"'

    def test_standard_jinja_blocks_pass_through(self) -> None:
        """{{ variable }} and {% if %} board-SQL syntax passes through intact."""
        tmpl = "sql: '{% if x %}SELECT {{ x }}{% endif %}'"
        result = render_template(tmpl, path_params={}, query_results={})
        assert result == "sql: '{% if x %}SELECT {{ x }}{% endif %}'"

    def test_missing_path_param_raises_expansion_error(self) -> None:
        """[[ path.missing ]] raises ExpansionError when the param is absent."""
        tmpl = "title: [[ path.missing ]]"
        with pytest.raises(ExpansionError, match="missing"):
            render_template(tmpl, path_params={}, query_results={})

    def test_missing_query_result_raises_expansion_error(self) -> None:
        """[[ queries.nope.rows ]] raises ExpansionError when the query is absent."""
        tmpl = "count: [[ queries.nope.rows | length ]]"
        with pytest.raises(ExpansionError, match="nope"):
            render_template(tmpl, path_params={}, query_results={})

    def test_syntax_error_raises_expansion_error(self) -> None:
        """A malformed template expression raises ExpansionError."""
        tmpl = "[[ unclosed "
        with pytest.raises(ExpansionError):
            render_template(tmpl, path_params={}, query_results={})

    def test_tojson_filter_escapes_special_chars(self) -> None:
        """tojson filter on path params produces valid, injection-safe YAML scalars.

        A path param containing quotes and colons (legal URL characters) must not
        break the YAML scalar or inject new YAML keys.
        """
        import yaml

        tmpl = "title: [[ path.source | tojson ]]"
        result = render_template(
            tmpl, path_params={"source": 'foo"bar:baz'}, query_results={}
        )
        parsed = yaml.safe_load(result)
        assert parsed["title"] == 'foo"bar:baz'
        assert list(parsed.keys()) == ["title"]  # no injected keys


def _table_index_columns(*names: str) -> dict[str, QueryResult]:
    """Minimal columns query result for table-index.yaml (requires pre-template 'columns')."""
    return {
        "columns": QueryResult(
            "q", rows=[{"name": n, "actual_type": "VARCHAR"} for n in names]
        )
    }


class TestExpandRegisteredViewDialect:
    """Regression for the /data/ 404 on BigQuery-backed projects: table-index.yaml
    must quote identifiers for the *matched source's* dialect, not always ANSI.
    """

    def _match(self) -> RouteMatch:
        return _make_match(
            path_params={
                "source": "dundersign",
                "schema": "dundersign",
                "table": "documents",
            }
        )


def test_render_template_reports_a_query_result_error_as_expansion_error() -> None:
    from dbt_charts.core.template.query_result import QueryResult

    results = {"q": QueryResult("q", [{"x": 1}, {"x": 2}])}
    with pytest.raises(ExpansionError, match="returned 2 rows"):
        render_template("[[ queries.q.one.x ]]", {}, results)
