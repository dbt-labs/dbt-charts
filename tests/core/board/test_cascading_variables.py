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
