"""Tests for cascading variable dependencies.

Tests the feature where variables can depend on other variables through
their options queries, enabling cascading dropdowns (e.g., Country → State → City).
"""

import re
from collections.abc import Callable
from pathlib import Path

import duckdb

from dbt_charts.agent_api import ProjectSession
from dbt_charts.agent_api.query import query_board
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.board import BoardRenderResult
from dbt_charts.core.project import InMemoryBoard

from .conftest import compile_with_board_sources

_CYCLE = """
title: Circular Dependency Test

sources:
  db:
    type: duckdb
    path: ":memory:"

variables:
  var_a:
    input: select
    options:
      query: query_a
      column: value

  var_b:
    input: select
    options:
      query: query_b
      column: value

queries:
  query_a:
    sql: SELECT value FROM t WHERE {{ filter('x', var_b) }}
    source: db

  query_b:
    sql: SELECT value FROM t WHERE {{ filter('x', var_a) }}
    source: db

charts:
  chart1:
    title: Test
    type: bar
    query:
      sql: SELECT 1 as x, 2 as y
      source: db
    x: x
    y: y

rows:
  - chart1
"""


class TestCascadingVariableDependencies:
    """Test variable dependency detection and circular dependency checking."""

    def test_simple_variable_dependency(self):
        """Test that variable dependencies are detected from options query SQL."""
        yaml_content = """
title: Cascading Test

sources:
  db:
    type: duckdb
    path: ":memory:"

variables:
  country:
    input: select
    options:
      query: country_options
      column: country

  state:
    input: select
    options:
      query: state_options
      column: state

queries:
  country_options:
    sql: SELECT DISTINCT country FROM locations
    source: db

  state_options:
    sql: |
      SELECT DISTINCT state FROM locations
      WHERE {{ filter('country', country) }}
    source: db

charts:
  map:
    title: Locations
    type: bar
    query:
      sql: SELECT * FROM locations WHERE {{ filter('country', country) }} AND {{ filter('state', state) }}
      source: db
    x: city
    y: population

rows:
  - map
"""
        result = compile_with_board_sources(yaml_content)
        assert result.success, f"Compilation failed: {result.errors}"
        board = result.board

        # Check that state variable depends on country
        state_var = board.variables.get("state")
        assert state_var is not None
        assert "country" in state_var.variable_dependencies

        # Check that country variable has no dependencies
        country_var = board.variables.get("country")
        assert country_var is not None
        assert len(country_var.variable_dependencies) == 0

    def test_multi_level_cascade(self):
        """Test three-level cascading: country → state → city."""
        yaml_content = """
title: Multi-Level Cascade

sources:
  db:
    type: duckdb
    path: ":memory:"

variables:
  country:
    input: select
    options:
      query: country_options
      column: country

  state:
    input: select
    options:
      query: state_options
      column: state

  city:
    input: select
    options:
      query: city_options
      column: city

queries:
  country_options:
    sql: SELECT DISTINCT country FROM locations
    source: db

  state_options:
    sql: |
      SELECT DISTINCT state FROM locations
      WHERE {{ filter('country', country) }}
    source: db

  city_options:
    sql: |
      SELECT DISTINCT city FROM locations
      WHERE {{ filter('country', country) }}
        AND {{ filter('state', state) }}
    source: db

charts:
  chart1:
    title: Test
    type: bar
    query:
      sql: SELECT 1 as x, 2 as y
      source: db
    x: x
    y: y

rows:
  - chart1
"""
        result = compile_with_board_sources(yaml_content)
        assert result.success, f"Compilation failed: {result.errors}"
        board = result.board

        # country has no deps
        assert len(board.variables["country"].variable_dependencies) == 0

        # state depends on country
        assert board.variables["state"].variable_dependencies == {"country"}

        # city depends on both country and state
        assert board.variables["city"].variable_dependencies == {"country", "state"}

    def test_variables_reading_each_other_compile(self):
        result = compile_with_board_sources(_CYCLE)
        assert result.success, result.errors
        assert result.board is not None
        assert result.board.variables["var_a"].variable_dependencies == {"var_b"}
        assert result.board.variables["var_b"].variable_dependencies == {"var_a"}

    def test_chart_transitive_dependencies(self):
        """Test that chart dependencies include transitive variable dependencies."""
        yaml_content = """
title: Transitive Deps Test

sources:
  db:
    type: duckdb
    path: ":memory:"

variables:
  country:
    input: select
    options:
      query: country_options
      column: country

  state:
    input: select
    options:
      query: state_options
      column: state

queries:
  country_options:
    sql: SELECT DISTINCT country FROM locations
    source: db

  state_options:
    sql: |
      SELECT DISTINCT state FROM locations
      WHERE {{ filter('country', country) }}
    source: db

charts:
  state_chart:
    title: By State
    type: bar
    query:
      sql: |
        SELECT state, COUNT(*) as count FROM locations
        WHERE {{ filter('state', state) }}
        GROUP BY state
      source: db
    x: state
    y: count

rows:
  - state_chart
"""
        result = compile_with_board_sources(yaml_content)
        assert result.success, f"Compilation failed: {result.errors}"
        board = result.board

        # Chart directly uses 'state' variable
        # But 'state' depends on 'country', so chart should depend on both
        state_chart = board.charts["state_chart"]
        assert "state" in state_chart.variable_dependencies
        assert "country" in state_chart.variable_dependencies

    def test_no_self_dependency(self):
        """Test that a variable cannot depend on itself."""
        yaml_content = """
title: Self Dependency Test

sources:
  db:
    type: duckdb
    path: ":memory:"

variables:
  category:
    input: select
    options:
      query: category_options
      column: category

queries:
  category_options:
    sql: |
      SELECT DISTINCT category FROM products
      WHERE {{ filter('category', category) }}
    source: db

charts:
  chart1:
    title: Test
    type: bar
    query:
      sql: SELECT 1 as x, 2 as y
      source: db
    x: x
    y: y

rows:
  - chart1
"""
        result = compile_with_board_sources(yaml_content)
        assert result.success, f"Compilation failed: {result.errors}"
        board = result.board

        # Variable should not depend on itself
        category_var = board.variables["category"]
        assert "category" not in category_var.variable_dependencies

    def test_inline_sql_option_query_promoted_to_named_query(self):
        """Test that inline SQL in options.query is promoted to a synthetic named query."""
        yaml_content = """
title: Inline SQL Options Test
source: db

sources:
  db:
    type: duckdb
    path: ":memory:"

variables:
  category:
    input: select
    options:
      query: |
        SELECT DISTINCT product_category as value
        FROM products
        WHERE product_category IS NOT NULL
        ORDER BY 1

queries:
  main_data:
    sql: SELECT * FROM products WHERE {{ filter('product_category', category) }}
    source: db

charts:
  chart1:
    title: Test
    type: bar
    query: main_data
    x: product_category
    y: revenue

rows:
  - chart1
"""
        result = compile_with_board_sources(yaml_content)
        assert result.success, f"Compilation failed: {result.errors}"
        board = result.board

        # The inline SQL should have been promoted to a synthetic named query
        var = board.variables["category"]
        assert var.options.query == "_var_options_category"

        # The synthetic query must exist in board.queries and contain the original SQL
        assert "_var_options_category" in board.queries
        assert "SELECT DISTINCT" in board.queries["_var_options_category"].sql.upper()

    def test_inline_sql_option_query_with_variable_dependencies(self):
        """Test inline SQL in options.query that references other variables."""
        yaml_content = """
title: Inline SQL Deps Test
source: db

sources:
  db:
    type: duckdb
    path: ":memory:"

variables:
  country:
    input: select
    options:
      query: country_opts

  state:
    input: select
    options:
      query: |
        SELECT DISTINCT state as value FROM locations
        WHERE {{ filter('country', country) }}

queries:
  country_opts:
    sql: SELECT DISTINCT country FROM locations
    source: db

charts:
  chart1:
    title: Test
    type: bar
    query:
      sql: SELECT 1 as x, 2 as y
      source: db
    x: x
    y: y

rows:
  - chart1
"""
        result = compile_with_board_sources(yaml_content)
        assert result.success, f"Compilation failed: {result.errors}"
        board = result.board

        # state's inline SQL references country, so it should depend on country
        state_var = board.variables["state"]
        assert "country" in state_var.variable_dependencies

        # The inline SQL should have been promoted
        assert state_var.options.query == "_var_options_state"

    def test_named_query_reference_not_promoted(self):
        """Test that a normal query name reference is not treated as inline SQL."""
        yaml_content = """
title: Named Query Ref Test

sources:
  db:
    type: duckdb
    path: ":memory:"

variables:
  category:
    input: select
    options:
      query: category_options

queries:
  category_options:
    sql: SELECT DISTINCT category FROM products
    source: db

charts:
  chart1:
    title: Test
    type: bar
    query:
      sql: SELECT 1 as x, 2 as y
      source: db
    x: x
    y: y

rows:
  - chart1
"""
        result = compile_with_board_sources(yaml_content)
        assert result.success, f"Compilation failed: {result.errors}"
        board = result.board

        # The query name should remain unchanged (not promoted)
        var = board.variables["category"]
        assert var.options.query == "category_options"

    def test_variable_without_query_options(self):
        """Test that variables with static options have no dependencies."""
        yaml_content = """
title: Static Options Test

sources:
  db:
    type: duckdb
    path: ":memory:"

variables:
  category:
    input: select
    options:
      static: [Electronics, Clothing, Food]

charts:
  chart1:
    title: Test
    type: bar
    query:
      sql: SELECT 1 as x, 2 as y
      source: db
    x: x
    y: y

rows:
  - chart1
"""
        result = compile_with_board_sources(yaml_content)
        assert result.success, f"Compilation failed: {result.errors}"
        board = result.board

        # Variable with static options should have no dependencies
        category_var = board.variables["category"]
        assert len(category_var.variable_dependencies) == 0


_CROSS_FILTER = """
title: Cross filter
variables:
  category:
    input: select
    options:
      query: category_options
  product:
    input: select
    options:
      query: product_options
queries:
  category_options:
    source: db
    sql: |
      SELECT DISTINCT category FROM items
      WHERE {{ filter('product', product) }} ORDER BY category
  product_options:
    source: db
    sql: |
      SELECT DISTINCT product FROM items
      WHERE {{ filter('category', category) }} ORDER BY product
  picked:
    source: db
    sql: |
      SELECT * FROM items
      WHERE {{ filter('category', category) }} AND {{ filter('product', product) }}
charts:
  c:
    query: picked
    type: table
rows:
  - c
"""

_ITEMS = (
    "CREATE TABLE items AS SELECT * FROM (VALUES "
    "('Tools', 'Hammer'), ('Tools', 'Saw'), ('Toys', 'Ball')"
    ") AS t(category, product)"
)


def test_dropdowns_filter_each_others_options(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    duckdb.connect(str(tmp_path / "items.duckdb")).execute(_ITEMS).close()
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  db:\n    type: duckdb\n    path: items.duckdb\n"
    )
    (tmp_path / "charts").mkdir()
    (tmp_path / "charts" / "b.yml").write_text(_CROSS_FILTER)
    project = local_project(tmp_path)
    picked = {"category": "", "product": "Ball"}
    with ProjectSession.from_project(project) as session:
        result = session.render_board(
            board=InMemoryBoard(_CROSS_FILTER, path=project.path("charts/b.yml")),
            variables=picked,
        )
        assert result.status == "ok", result

        def options(query: str, variables: dict[str, str]) -> list[str]:
            bound = query_board(
                query, Path("charts/b.yml"), project, vars=variables, env=session.env
            )
            assert bound.success, bound
            return [next(iter(row.values())) for row in bound.data]

        assert options("category_options", picked) == ["Toys"]
        assert options("product_options", {"category": "Tools"}) == ["Hammer", "Saw"]


_SHIFTING_TYPE = """
title: Shifting type
variables:
  as_number:
    options:
      static: ["yes"]
  v:
    input: select
    options:
      query: v_options
queries:
  v_options:
    source: db
    sql: |
      SELECT CAST(1 AS {% if as_number == 'yes' %}INTEGER{% else %}VARCHAR{% endif %}) AS v
  picked:
    source: db
    sql: SELECT {{ v }} AS v
charts:
  c:
    query: picked
    type: table
rows:
  - c
"""


def test_an_options_type_that_depends_on_a_variable_is_refused(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  db:\n    type: duckdb\n    path: ':memory:'\n"
    )
    (tmp_path / "charts").mkdir()
    (tmp_path / "charts" / "b.yml").write_text(_SHIFTING_TYPE)
    project = local_project(tmp_path)
    with ProjectSession.from_project(project) as session:
        result = session.render_board(
            board=InMemoryBoard(_SHIFTING_TYPE, path=project.path("charts/b.yml")),
            variables={"as_number": "yes", "v": "1"},
        )
    assert "ERR-VARIABLE-OPTIONS-TYPE-CHANGED" in str(result)


_COUNTRY_STATE = """
title: Country and state
variables:
  country:
    input: select
    required: true
    default: Canada
    options:
      static: [Canada, Mexico]
  state:
    input: select
    required: true
    default: All states
    options:
      query: state_options
queries:
  state_options:
    source: db
    sql: |
      SELECT 'All states' AS state, 0 AS o
      UNION ALL
      SELECT DISTINCT state, 1 FROM places WHERE {{ filter('country', country) }}
      ORDER BY o, state
  picked:
    source: db
    sql: |
      SELECT country, state FROM places
      WHERE {{ filter('country', country) }}
        AND {{ filter('state', state if state != 'All states' else None) }}
      ORDER BY state
charts:
  c:
    query: picked
    type: table
rows:
  - c
"""

_PLACES = (
    "CREATE TABLE places AS SELECT * FROM (VALUES "
    "('Canada', 'Ontario'), ('Canada', 'Quebec'), ('Mexico', 'Jalisco')"
    ") AS t(country, state)"
)


def _live_render(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    board: str,
    seed: str,
    variables: dict[str, str],
) -> BoardRenderResult:
    duckdb.connect(str(tmp_path / "w.duckdb")).execute(seed).close()
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  db:\n    type: duckdb\n    path: w.duckdb\n"
    )
    (tmp_path / "charts").mkdir()
    (tmp_path / "charts" / "b.yml").write_text(board)
    project = local_project(tmp_path)
    with ProjectSession.from_project(project) as session:
        return session.render_board(
            board=InMemoryBoard(board, path=project.path("charts/b.yml")),
            variables=variables,
            strict_variables=False,
        )


def test_a_live_host_drops_a_value_its_refreshed_options_no_longer_hold(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    result = _live_render(
        tmp_path,
        local_project,
        _COUNTRY_STATE,
        _PLACES,
        {"country": "Mexico", "state": "Ontario"},
    )
    assert result.status == "ok", result
    assert isinstance(result.data, dict)
    assert result.data["variables"]["state"]["value"] == "All states"
    assert result.data["items"][0]["data"] == [
        {"country": "Mexico", "state": "Jalisco"}
    ]


def test_a_later_dropdown_gives_way_to_an_earlier_one(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    result = _live_render(
        tmp_path,
        local_project,
        _CROSS_FILTER,
        _ITEMS,
        {"category": "Tools", "product": "Ball"},
    )
    assert result.status == "ok", result
    assert isinstance(result.data, dict)
    assert result.data["variables"]["category"]["value"] == "Tools"
    assert result.data["variables"]["product"]["value"] is None
    assert [row["product"] for row in result.data["items"][0]["data"]] == [
        "Hammer",
        "Saw",
    ]


def test_a_live_page_names_the_value_it_dropped(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    duckdb.connect(str(tmp_path / "w.duckdb")).execute(_PLACES).close()
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  db:\n    type: duckdb\n    path: w.duckdb\n"
    )
    (tmp_path / "charts").mkdir()
    project = local_project(tmp_path)
    board = InMemoryBoard(_COUNTRY_STATE, path=project.path("charts/b.yml"))
    with ProjectSession.from_project(project) as session:
        result = session.render_board(
            board=board,
            variables={"country": "Mexico", "state": "Ontario"},
            strict_variables=False,
            format="svg",
            controls=True,
        )
    assert isinstance(result.data, str)
    assert re.findall(r'data-dbt-dropped="([^"]*)"', result.data) == [
        "[&quot;state&quot;]"
    ]


def test_a_required_value_dropped_with_no_default_reports_it_needs_one(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    board = _COUNTRY_STATE.replace("    default: All states\n", "")
    result = _live_render(
        tmp_path,
        local_project,
        board,
        _PLACES,
        {"country": "Mexico", "state": "Ontario"},
    )
    assert result.status == "failed"
    assert result.board_error is not None
    assert "state" in result.board_error.message
