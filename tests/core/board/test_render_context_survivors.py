"""Pin the exact set of names reachable in a board template render context.

A function reached from a template context is one call away from executing
arbitrary code with whatever it closes over, and the sandbox cannot judge
what a context-injected callable *does* or *returns* once invoked — it only
intercepts ``getattr``/``getitem`` traversal (see ``test_jinja_sandbox.py``,
which pins that attribute traversal off ``BoardTemplateEnvironment``
callables is already blocked). Context contents are therefore a control held
here, by enumeration, not by the sandbox. This suite fails whenever a name is
added to a board template context, or to an environment's globals, filters,
or tests, without a matching update here, per ``compile/template/AGENTS.md``.

Each context dict is built inline at its render call site and never
returned, so the only way to see it is to intercept the render call itself
— reconstructing the context independently would assert this test's own
copy, not the real one.
"""

from __future__ import annotations

from typing import Any, NamedTuple

import pytest
from jinja2.environment import Template

from dbt_charts.core.dialects import get_dialect
from dbt_charts.core.registered_views.expander import (
    _TEMPLATE_ENV,
    ExpansionError,
    render_template,
)
from dbt_charts.core.template.environment import BoardTemplateEnvironment
from dbt_charts.core.template.parameterized import (
    make_filter_date_range_helper,
    make_filter_helper,
    render_parameterized,
)
from dbt_charts.core.template.query_result import QueryResult, QueryRow

_BASELINE_ENV = BoardTemplateEnvironment()


def _rows(*cells: dict[str, Any]) -> list[QueryRow]:
    return QueryResult("columns", list(cells)).rows


def _new_or_overridden(
    mapping: dict[str, Any], baseline: dict[str, Any]
) -> dict[str, Any]:
    """Names in `mapping` that are new, or resolve to a different object
    than in `baseline`. Survives a jinja2 upgrade adding/renaming a
    default, since nothing here pins the default set by name."""
    return {
        name: value
        for name, value in mapping.items()
        if name not in baseline or baseline[name] is not value
    }


class _RenderCall(NamedTuple):
    context: dict[str, Any]
    globals: dict[str, Any]
    filters: dict[str, Any]
    tests: dict[str, Any]

    @property
    def context_keys(self) -> frozenset[str]:
        return frozenset(self.context)

    @property
    def new_or_overridden_globals(self) -> dict[str, Any]:
        return _new_or_overridden(self.globals, _BASELINE_ENV.globals)

    @property
    def new_or_overridden_filters(self) -> dict[str, Any]:
        return _new_or_overridden(self.filters, _BASELINE_ENV.filters)

    @property
    def new_or_overridden_tests(self) -> dict[str, Any]:
        return _new_or_overridden(self.tests, _BASELINE_ENV.tests)


def _capture_render_calls(monkeypatch: pytest.MonkeyPatch) -> list[_RenderCall]:
    """Intercept every ``Template.new_context`` call.

    ``Template.render`` builds its context by calling ``self.new_context``;
    ``compile_expression``'s returned ``TemplateExpression.__call__`` (the
    ``where:`` evaluation path) calls ``self._template.new_context``
    directly, never ``Template.render`` — so hooking ``render`` alone would
    have a blind spot on that path. Hooking ``new_context`` covers both with
    one seam. ``self.environment`` is read from the actual instance driving
    that render — including for ``render_parameterized``, which builds a
    fresh ``BoardTemplateEnvironment`` per call rather than reusing a
    singleton, so there is no fixed instance to inspect ahead of a render.
    The full context dict is kept (not just its keys) so a test can also
    assert *which* object occupies a name, not only that the name is
    present.
    """
    captured: list[_RenderCall] = []
    original_new_context = Template.new_context

    def _spy(
        self: Template,
        vars: dict[str, Any] | None = None,
        shared: bool = False,
        locals: Any = None,
    ) -> Any:
        captured.append(
            _RenderCall(
                dict(vars or {}),
                dict(self.environment.globals),
                dict(self.environment.filters),
                dict(self.environment.tests),
            )
        )
        return original_new_context(self, vars, shared, locals)

    monkeypatch.setattr(Template, "new_context", _spy)
    return captured


class TestRenderParameterizedContext:
    """compile/template/parameterized.py: the parameterized SQL render context."""

    def test_context_is_exactly_variables_plus_survivors(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        captured = _capture_render_calls(monkeypatch)
        render_parameterized(
            "SELECT * FROM t WHERE region = '{{ region }}'",
            variables={
                "region": "north",
                "queries": {"orders": {"sql": "SELECT 1"}},
            },
            identifier_options={},
        )
        [call] = captured
        assert call.context_keys == {
            "region",
            "queries",
            "filter",
            "filter_date_range",
            "identifier",
        }
        # render_parameterized builds a fresh BoardTemplateEnvironment per
        # call rather than reusing a singleton, so every check reads off the
        # live environment through the spy rather than a fixed instance.
        assert call.new_or_overridden_globals == {}
        assert call.new_or_overridden_filters == {}
        assert call.new_or_overridden_tests == {}

    def test_context_without_queries_variable_omits_the_queries_key(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        captured = _capture_render_calls(monkeypatch)
        render_parameterized(
            "SELECT * FROM t WHERE region = '{{ region }}'",
            variables={"region": "north"},
            identifier_options={},
        )
        [call] = captured
        assert call.context_keys == {
            "region",
            "filter",
            "filter_date_range",
            "identifier",
        }


class TestExpanderTemplateEnvContext:
    """registered_views/expander.py: the [[ ]] / [% %] registered-view renderer.

    Named explicitly as a ``BoardTemplateEnvironment`` consumer in
    ``compile/template/environment.py`` (neither of its two stated
    exemptions applies here — this site renders user-reachable path params
    and query results, it does not only parse), so it is in scope for the
    same enumeration discipline as the board-SQL paths above.
    """

    def test_environment_adds_exactly_the_two_view_helper_globals(self) -> None:
        from dbt_charts.core.registered_views.expander import (
            _column_header_styles,
            _pivot_column_profiles,
        )

        added = _new_or_overridden(_TEMPLATE_ENV.globals, _BASELINE_ENV.globals)
        assert added == {
            "pivot_column_profiles": _pivot_column_profiles,
            "column_header_styles": _column_header_styles,
        }

    def test_environment_adds_or_overrides_no_filter(self) -> None:
        assert _new_or_overridden(_TEMPLATE_ENV.filters, _BASELINE_ENV.filters) == {}

    def test_environment_adds_or_overrides_no_test(self) -> None:
        assert _new_or_overridden(_TEMPLATE_ENV.tests, _BASELINE_ENV.tests) == {}

    def test_render_context_is_exactly_path_queries_and_the_view_helpers(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        captured = _capture_render_calls(monkeypatch)
        render_template(
            "[[ path.source ]]", path_params={"source": "sf"}, query_results={}
        )
        [call] = captured
        assert call.context_keys == {
            "path",
            "queries",
            "sql_identifier",
            "plan_variables",
            "plan_key_variables",
            "month_column",
            "month_bucket",
            "profile_columns",
            "rows_are_cached",
        }


class TestSurvivorsValidateAndReturnStrings:
    """Every context-injected callable we register validates its own
    arguments and returns a plain string — never an object a template can
    keep traversing. This is the shape that makes enumeration sufficient: a
    survivor that returned a traversable object would need its own review,
    not just a name on this list. (Jinja's own defaults are exempt — see
    ``_BASELINE_ENV``'s docstring above.)
    """

    def test_real_filter_helper_returns_string_and_validates_column(self) -> None:
        helper = make_filter_helper(lambda v: "$1", get_dialect("postgres"))
        result = helper("region", "north")
        assert isinstance(result, str)
        with pytest.raises(ValueError, match="Invalid column name"):
            helper("region; DROP TABLE x", "north")

    def test_real_filter_date_range_helper_returns_string_and_validates_column(
        self,
    ) -> None:
        from datetime import date as _date

        helper = make_filter_date_range_helper(lambda v: "$1", get_dialect("postgres"))
        result = helper("created_at", [_date(2024, 1, 1), _date(2024, 1, 31)])
        assert isinstance(result, str)
        with pytest.raises(ValueError, match="Invalid column name"):
            helper(
                "created_at; DROP TABLE x",
                [_date(2024, 1, 1), _date(2024, 1, 31)],
            )

    def test_expander_view_helpers_return_plain_data_not_objects(self) -> None:
        """Not literally strings (lists/dicts of strings), but the same
        discipline: plain data a template can iterate/index, never a
        proxy or partial with methods of its own. Exercised with a real row
        so the assertion depends on the helper's own logic, not an
        empty-input identity ([] in, [] out regardless of the body)."""
        from dbt_charts.core.registered_views.expander import (
            _column_header_styles,
            _month_column,
            _pivot_column_profiles,
            _plan_key_variables,
            _plan_variables,
            _profile_columns,
        )

        variables = _plan_variables(
            _rows({"name": "region", "actual_type": "string"}), "duckdb"
        )
        assert variables == [{"name": "region", "input": "text"}]
        assert all(isinstance(v, dict) for v in variables)

        key_variables = _plan_key_variables(
            _rows({"name": "id", "actual_type": "integer"}),
            "duckdb",
        )
        assert key_variables == [{"name": "id", "input": "text", "is_key": True}]

        assert _month_column(_rows({"name": "due", "actual_type": "DATE"})) == "due"

        def bucket(column: str) -> str:
            return render_template(
                "[[ month_bucket(queries.c.one.name) ]]",
                path_params={},
                query_results={"c": QueryResult("c", [{"name": column}])},
                resolve_dialect=lambda: "duckdb",
            )

        assert bucket("due") == "CAST(DATE_TRUNC('month', \"due\") AS DATE)"
        with pytest.raises(ExpansionError):
            bucket('due"; DROP TABLE x')

        [profile] = _profile_columns(
            _rows(
                {"name": "due", "actual_type": "DATE"},
                {"name": 'x"; DROP TABLE y', "actual_type": "DATE"},
            ),
            "duckdb",
        )
        assert profile == {
            "name": "due",
            "title": "due",
            "value": 'TRY_CAST(CAST("due" AS VARCHAR) AS TIMESTAMP)',
            "type": "DATE",
            "role": "date",
            "chart": "month",
            "bookkeeping": False,
        }

        profiles = _pivot_column_profiles(_rows({"name": "region"}), [["Name", "name"]])
        assert profiles == [["Name", "region"]]
        assert all(isinstance(row, list) for row in profiles)

        styles = _column_header_styles(["region"], "src", "sch", "tbl")
        assert styles == {
            "Attribute": {"align": "right"},
            "region": {"header_link": "/inspector/src/sch/tbl/region/"},
        }

    def test_query_namespace_attribute_access_returns_a_query_proxy_with_no_extra_surface(
        self,
    ) -> None:
        """queries.X isn't a plain string itself (it stringifies to one via
        __str__), but its attribute access is mediated by the sandbox's own
        getattr interception, unlike a bare context callable — so it does
        not need the same string-return discipline the callables above do.
        Its own public surface is pinned directly (``dir()``, not just
        ``isinstance``) so a future added public attribute is deliberate.

        ``render_parameterized_with_queries`` wraps the registry in a
        ``_QueryNamespace``; ``render_parameterized`` itself passes
        ``variables["queries"]`` through verbatim, so its shape there is
        whatever the caller put there — see AGENTS.md.
        """
        from dbt_charts.core.template._helpers import (
            _QueryNamespace,
            _QueryProxy,
        )

        namespace = _QueryNamespace({"orders": {"sql": "SELECT 1"}})
        proxy = namespace.orders
        assert isinstance(proxy, _QueryProxy)
        assert str(proxy) == "(SELECT 1) AS orders"
        assert {name for name in dir(proxy) if not name.startswith("_")} == {"cache"}
