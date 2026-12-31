"""Tests for cascading variable dependencies.

Tests the feature where variables can depend on other variables through
their options queries, enabling cascading dropdowns (e.g., Country → State → City).
"""

import html
import json
import re
from collections.abc import Callable
from pathlib import Path

import duckdb
import pytest

from dbt_charts.agent_api import ProjectSession
from dbt_charts.agent_api.query import query_board
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.board import BoardRenderResult
from dbt_charts.core.project import InMemoryBoard
from dbt_charts.core.render_format import RenderFormat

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


_STATIC_PRODUCT = """
title: Fixed list
variables:
  product:
    input: select
    options:
      static: [Hammer, Ball]
queries:
  picked:
    source: db
    sql: SELECT category, product FROM items WHERE {{ filter('product', product) }}
charts:
  c:
    query: picked
    type: table
rows:
  - c
"""

_ONE_COLUMN = """
title: One column
variables:
  v:
    input: select
    options:
      query: v_options
queries:
  v_options:
    source: db
    sql: SELECT v FROM t
  picked:
    source: db
    sql: SELECT v FROM t WHERE {{ filter('v', v) }}
charts:
  c:
    query: picked
    type: table
rows:
  - c
"""


def _render(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    board: str,
    seed: str,
    variables: dict[str, str],
    strict_variables: bool = False,
    format: RenderFormat = "json",
    controls: bool = False,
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
            strict_variables=strict_variables,
            format=format,
            controls=controls,
        )


@pytest.mark.parametrize(
    ("board", "seed", "variables", "rows"),
    [
        pytest.param(
            _COUNTRY_STATE,
            _PLACES,
            {"country": "Mexico", "state": "Ontario"},
            [],
            id="options-refreshed-without-it",
        ),
        pytest.param(
            _CROSS_FILTER,
            _ITEMS,
            {"category": "Tools", "product": "Ball"},
            [],
            id="two-dropdowns-exclude-each-other",
        ),
        pytest.param(
            _CROSS_FILTER.replace("ORDER BY product", "ORDER BY product LIMIT 1"),
            _ITEMS,
            {"product": "Saw"},
            [{"category": "Tools", "product": "Saw"}],
            id="past-the-options-querys-own-limit",
        ),
        pytest.param(
            _STATIC_PRODUCT,
            _ITEMS,
            {"product": "Saw"},
            [{"category": "Tools", "product": "Saw"}],
            id="off-a-fixed-list",
        ),
    ],
)
def test_a_live_host_filters_by_a_value_outside_its_options(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    board: str,
    seed: str,
    variables: dict[str, str],
    rows: list[dict[str, str]],
) -> None:
    result = _render(tmp_path, local_project, board, seed, variables)
    assert result.status == "ok", result
    assert isinstance(result.data, dict)
    held = {n: v["value"] for n, v in result.data["variables"].items()}
    assert {name: held[name] for name in variables} == variables
    assert result.data["items"][0]["data"] == rows


@pytest.mark.parametrize("strict_variables", [False, True], ids=["live", "strict"])
def test_a_value_missing_from_a_cut_options_list_still_filters(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    monkeypatch: pytest.MonkeyPatch,
    strict_variables: bool,
) -> None:
    monkeypatch.setenv("DCT_MAX_ROWS_CEILING", "1")
    result = _render(
        tmp_path,
        local_project,
        _CROSS_FILTER,
        _ITEMS,
        {"product": "Saw"},
        strict_variables,
    )
    assert result.status == "ok", result
    assert isinstance(result.data, dict)
    assert result.data["variables"]["product"]["value"] == "Saw"
    assert result.data["items"][0]["data"] == [{"category": "Tools", "product": "Saw"}]


@pytest.mark.parametrize(
    ("ceiling", "noted"), [("", True), ("1", False)], ids=["whole-list", "cut-list"]
)
def test_a_live_page_notes_a_value_that_is_not_in_its_list(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    monkeypatch: pytest.MonkeyPatch,
    ceiling: str,
    noted: bool,
) -> None:
    if ceiling:
        monkeypatch.setenv("DCT_MAX_ROWS_CEILING", ceiling)
    result = _render(
        tmp_path,
        local_project,
        _COUNTRY_STATE,
        _PLACES,
        {"country": "Mexico", "state": "Ontario"},
        format="svg",
        controls=True,
    )
    assert isinstance(result.data, str)
    note = "Ontario (not in list)"
    # The control, and the filters the empty table names.
    assert (f">{note}</text>" in result.data) is noted
    assert (f"State: {note}" in result.data) is noted


@pytest.mark.parametrize(
    "sql_type",
    ["BOOLEAN", "INTEGER", "DOUBLE", "DECIMAL(9,2)", "DATE", "TIMESTAMP", "VARCHAR"],
)
def test_an_option_the_page_offers_is_never_noted_as_missing(
    tmp_path: Path, local_project: Callable[..., FilesystemProject], sql_type: str
) -> None:
    value = {
        "BOOLEAN": "true",
        "DATE": "2026-01-02",
        "TIMESTAMP": "2026-01-02 03:04:05",
    }
    seed = (
        f"CREATE TABLE t AS SELECT CAST('{value.get(sql_type, '7')}' AS {sql_type}) v"
    )

    def svg(at: str, variables: dict[str, str]) -> str:
        (tmp_path / at).mkdir()
        rendered = _render(
            tmp_path / at,
            local_project,
            _ONE_COLUMN,
            seed,
            variables,
            format="svg",
            controls=True,
        )
        assert isinstance(rendered.data, str), rendered
        return rendered.data

    published = re.search(r'data-dbt-options="([^"]*)"', svg("unset", {}))
    assert published is not None
    (option,) = json.loads(html.unescape(published.group(1)))
    # A chart's link writes a boolean as JavaScript does.
    spellings = [option, "true"] if sql_type == "BOOLEAN" else [option]
    for at, held in enumerate(spellings):
        assert "not in list" not in svg(f"picked{at}", {"v": held})
