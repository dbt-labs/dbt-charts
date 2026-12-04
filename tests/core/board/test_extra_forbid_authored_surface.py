"""An authored key a model does not have is refused at its own path, never accepted and ignored.

Each case is one authored position the surface closes: a typo on a layout item, a key a query
kind lacks, a retired authoring surface (LookML, MetricFlow, HTTP, the Vega-Lite fields), a
shape the grammar replaced, or a chart type it does not have.
"""

from __future__ import annotations

import pytest

from ._compile_board import compile_board

_VALUES = "queries:\n  q:\n    type: values\n    rows: [{a: 1, b: 2}]\n"
_SQL = "source: db\nqueries:\n  q:\n    sql: select 1 as a, 2 as b\n"


def _query(extra: str) -> str:
    return f"title: t\nsource: db\nqueries:\n  q:\n    sql: select 1 as a\n{extra}charts:\n  c: {{type: kpi, query: q, value: a}}\nrows: [c]\n"


def _values_query(extra: str) -> str:
    return f"title: t\nqueries:\n  q:\n    type: values\n    rows: [{{a: 1}}]\n{extra}charts:\n  c: {{type: kpi, query: q, value: a}}\nrows: [c]\n"


def _chart(chart: str) -> str:
    return f"title: t\n{_VALUES}charts:\n  c:\n{chart}rows: [c]\n"


def _table_style(style: str) -> str:
    return _chart(f"    type: table\n    query: q\n    style:\n{style}")


_EXTRA_FIELD = [
    pytest.param(
        _query("    bogus_key: x\n"), "queries.q.bogus_key", id="sql query unknown key"
    ),
    pytest.param(
        _query("    profile: true\n"), "queries.q.profile", id="sql query profile"
    ),
    pytest.param(
        _query("    filters: [{a: 1}]\n"), "queries.q.filters", id="sql query filters"
    ),
    pytest.param(_query("    limit: 5\n"), "queries.q.limit", id="sql query limit"),
    pytest.param(
        _values_query("    bogus_key: x\n"),
        "queries.q.bogus_key",
        id="values query unknown key",
    ),
    pytest.param(
        _values_query("    limit: 5\n"), "queries.q.limit", id="values query limit"
    ),
    pytest.param(
        "title: t\nsource: db\nqueries:\n  q:\n    explore: documents\ncharts:\n  c: {type: kpi, query: q, value: a}\nrows: [c]\n",
        "queries.q.explore",
        id="lookml explore",
    ),
    pytest.param(
        "title: t\nsource: db\nqueries:\n  q:\n    merge: [{query: a, columns: [x]}]\ncharts:\n  c: {type: kpi, query: q, value: a}\nrows: [c]\n",
        "queries.q.merge",
        id="lookml merge",
    ),
    pytest.param(
        "title: t\nsource: db\nqueries:\n  q:\n    metrics: [revenue]\ncharts:\n  c: {type: kpi, query: q, value: a}\nrows: [c]\n",
        "queries.q.metrics",
        id="metricflow metrics",
    ),
    pytest.param(
        _chart("    type: bar\n    query: q\n    x: a\n    y: b\n    href: /detail\n"),
        "charts.c.href",
        id="href is not link",
    ),
    pytest.param(
        _chart("    type: kpi\n    query: q\n    value: a\n    href: /detail\n"),
        "charts.c.href",
        id="href on a kpi",
    ),
    pytest.param(
        _chart(
            "    type: bar\n    query: q\n    x: a\n    y: b\n    interactions:\n      click: {action: set_variable}\n"
        ),
        "charts.c.interactions",
        id="interactions field",
    ),
    pytest.param(
        _chart(
            "    type: bar\n    query: q\n    x: a\n    y: b\n    style:\n      dashes: [[4, 4]]\n"
        ),
        "charts.c.style.dashes",
        id="per-chart dashes",
    ),
    pytest.param(
        _table_style("      columns:\n        a:\n          column: arr\n"),
        "charts.c.style.columns.a.column",
        id="column entry column key",
    ),
    pytest.param(
        _table_style("      columns:\n        a:\n          field: arr\n"),
        "charts.c.style.columns.a.field",
        id="column entry field key",
    ),
    pytest.param(
        _chart(
            "    type: kpi\n    query: q\n    value: a\n    style:\n      key:\n        type: legend\n"
        ),
        "charts.c.style.key",
        id="legend on a kpi",
    ),
    pytest.param(
        _table_style("      key:\n        type: legend\n"),
        "charts.c.style.key",
        id="legend on a table",
    ),
    pytest.param(
        "title: t\nstyle:\n  charts:\n    kpi:\n      aspect_ratio: 1.5\ntext: hi\n",
        "style.charts.kpi.aspect_ratio",
        id="theme kpi sizing",
    ),
    pytest.param(
        "title: t\nstyle:\n  charts:\n    table:\n      min_height: 100\ntext: hi\n",
        "style.charts.table.min_height",
        id="theme table sizing",
    ),
    pytest.param(
        "title: t\nstyle:\n  charts:\n    kpi:\n      legend:\n        position:\n          edge: bottom\ntext: hi\n",
        "style.charts.kpi.legend",
        id="theme kpi legend",
    ),
    pytest.param(
        _chart(
            "    type: bar\n    query: q\n    x: a\n    y: b\n    style:\n      axis_y:\n        grid:\n          zero_color: '#f00'\n"
        ),
        "charts.c.style.axis_y.grid.zero_color",
        id="flat zero_color",
    ),
    pytest.param(
        _chart(
            "    type: bar\n    query: q\n    x: a\n    y: b\n    style:\n      axis_y:\n        grid:\n          zero_width: 2\n"
        ),
        "charts.c.style.axis_y.grid.zero_width",
        id="flat zero_width",
    ),
    pytest.param(
        _table_style("      rule_color: '#0b0'\n"),
        "charts.c.style.rule_color",
        id="flat table rule_color",
    ),
    pytest.param(
        _table_style("      row:\n        stripe_color: '#eee'\n"),
        "charts.c.style.row.stripe_color",
        id="flat row stripe_color",
    ),
    pytest.param(
        _chart(
            "    type: bar\n    query: q\n    x: a\n    y: b\n    style:\n      scale:\n        max_band_size: 40\n"
        ),
        "charts.c.style.scale",
        id="scale band size",
    ),
    pytest.param(
        _chart("    type: kpi\n    query: q\n    value: a\n    tone: positive\n"),
        "charts.c.tone",
        id="tone at the kpi root",
    ),
    pytest.param(
        _chart("    type: kpi\n    query: q\n    value: a\n    format: ',.0f'\n"),
        "charts.c.format",
        id="format at the kpi root",
    ),
    pytest.param(
        _chart("    type: kpi\n    query: q\n    value: a\n    formatter: ',.0f'\n"),
        "charts.c.formatter",
        id="formatter at the kpi root",
    ),
    pytest.param(
        _chart(
            "    type: pie\n    query: q\n    theta: b\n    color: a\n    style:\n      dashes: [[4, 4]]\n"
        ),
        "charts.c.style.dashes",
        id="per-chart dashes on a pie",
    ),
    pytest.param(
        _chart(
            "    type: line\n    query: q\n    x: a\n    y: b\n    style:\n      dashes: [[4, 4]]\n"
        ),
        "charts.c.style.dashes",
        id="per-chart dashes on a line",
    ),
    pytest.param(
        _chart(
            "    type: area\n    query: q\n    x: a\n    y: b\n    style:\n      dashes: [[4, 4]]\n"
        ),
        "charts.c.style.dashes",
        id="per-chart dashes on an area",
    ),
]


def test_a_layout_item_with_a_typoed_key_is_refused_at_the_item_naming_its_keys() -> (
    None
):
    result = compile_board(
        "title: t\n"
        + _VALUES
        + "charts:\n  c: {type: kpi, query: q, value: a}\nrows:\n  - chrt: c\n"
    )

    (error,) = result.errors
    assert (error.code, error.path) == ("ERR-VALIDATION-FIELD", "rows.0")
    assert "this item has no `type:` (keys present: chrt)" in error.message


@pytest.mark.parametrize(("board", "path"), _EXTRA_FIELD)
def test_an_unknown_key_is_refused_at_its_path(board: str, path: str) -> None:
    result = compile_board(board)

    extra = [e for e in result.errors if e.code == "ERR-EXTRA-FIELD"]
    assert [e.path for e in extra] == [path], [(e.code, e.path) for e in result.errors]


@pytest.mark.parametrize(
    "family",
    [
        "bar",
        "line",
        "area",
        "scatter",
        "heatmap",
        "histogram",
        "pie",
        "geoshape",
        "point_map",
        "kpi",
        "table",
    ],
)
def test_a_family_tooltip_slot_is_struck_with_a_migration_notice(family: str) -> None:
    result = compile_board(
        f"title: t\nstyle:\n  charts:\n    {family}:\n      tooltip:\n        font:\n          size: 11\ntext: hi\n"
    )

    assert result.success, result.errors
    assert [w.code for w in result.warnings] == ["WARN-SCHEMA-MIGRATED"]


@pytest.mark.parametrize(
    ("board", "path"),
    [
        pytest.param(
            _chart("    type: kpi\n    query: q\n    value: 42\n"),
            "charts.c.value",
            id="kpi value literal",
        ),
        pytest.param(
            _chart(
                "    type: kpi\n    query: q\n    value: a\n    support:\n      value: 5\n"
            ),
            "charts.c.support.value",
            id="kpi support literal",
        ),
        pytest.param(
            _table_style(
                "      columns:\n        - field: a\n          format: '$,.0f'\n"
            ),
            "charts.c.style.columns",
            id="columns as a list",
        ),
    ],
)
def test_a_value_of_the_wrong_shape_is_refused_at_its_path(
    board: str, path: str
) -> None:
    result = compile_board(board)

    assert [(e.code, e.path) for e in result.errors] == [("ERR-VALIDATION-FIELD", path)]


@pytest.mark.parametrize(
    ("query", "path"),
    [
        pytest.param(
            "type: metricflow\n    metrics: [revenue]\n",
            "queries.q.type",
            id="metricflow",
        ),
        pytest.param(
            "type: lookml\n    explore: documents\n", "queries.q.type", id="lookml"
        ),
    ],
)
def test_a_retired_query_kind_is_not_a_query_type(query: str, path: str) -> None:
    result = compile_board(
        f"title: t\nsource: db\nqueries:\n  q:\n    {query}rows: []\n"
    )

    first = result.errors[0]
    assert (first.code, first.path) == ("ERR-VALIDATION-FIELD", path)
    assert "'sql', 'values' or 'schema'" in first.message


@pytest.mark.parametrize(
    "query",
    [
        "type: http\n    url: https://x.test\n",
        "url: https://api.example.com/data\n",
    ],
    ids=["typed", "untyped"],
)
def test_an_http_query_says_the_kind_was_removed(query: str) -> None:
    result = compile_board(
        f"title: t\nsource: db\nqueries:\n  q:\n    {query}rows: []\n"
    )

    first = result.errors[0]
    assert (first.code, first.path) == ("ERR-HTTP-QUERY-REMOVED", "queries.q")


@pytest.mark.parametrize(
    "chart_type",
    ["point", "choropleth", "text", "circle", "boxplot", "My-Chart"],
)
def test_a_chart_type_the_grammar_lacks_lists_the_ones_it_has(chart_type: str) -> None:
    result = compile_board(
        _chart(f"    type: {chart_type}\n    query: q\n    x: a\n    y: b\n")
    )

    (error,) = result.errors
    assert (error.code, error.path) == ("ERR-VALIDATION-FIELD", "charts.c.type")
    assert f"(got: '{chart_type}')" in error.message
    assert "'scatter', 'bar'" in error.message


def test_a_shape_the_grammar_has_a_recipe_for_says_so_instead_of_listing_types() -> (
    None
):
    result = compile_board(
        _chart("    type: gauge\n    query: q\n    x: a\n    y: b\n")
    )

    (error,) = result.errors
    assert (error.code, error.path) == ("ERR-VALIDATION-FIELD", "charts.c.type")
    assert "Unknown chart type 'gauge'" in error.message
    assert "no built-in type for that shape" in error.message


def test_a_name_keyed_columns_mapping_is_the_accepted_shape() -> None:
    assert compile_board(
        _table_style("      columns:\n        a:\n          format: '$,.0f'\n")
    ).success


@pytest.mark.parametrize(
    "chart",
    [
        pytest.param("    glyph: '\u25b2'\n", id="glyph at the chart root"),
        pytest.param(
            "    style:\n      value:\n        format: ',.0f'\n",
            id="style.value.format",
        ),
        pytest.param(
            "    style:\n      support:\n        tone: positive\n",
            id="style.support.tone",
        ),
    ],
)
def test_the_kpi_shapes_the_refusals_point_to_compile(chart: str) -> None:
    assert compile_board(
        _chart(f"    type: kpi\n    query: q\n    value: a\n{chart}")
    ).success


def test_a_retired_column_defaults_label_is_dropped_with_a_note_saying_where_to_set_it() -> (
    None
):
    result = compile_board(
        _table_style("      column_defaults:\n        label: My Column\n")
    )

    assert result.success, result.errors
    (note,) = [w for w in result.warnings if "column_defaults.label" in w.message]
    assert note.code == "WARN-SCHEMA-MIGRATED"
    assert "Set label on each column under style.columns" in note.message


def test_dashes_are_authored_on_the_board_wide_charts_style_only() -> None:
    board = (
        f"title: t\n{_VALUES}style:\n  charts:\n    dashes: [[4, 4]]\n"
        "charts:\n  c:\n    type: line\n    query: q\n    x: a\n    y: b\nrows: [c]\n"
    )

    assert compile_board(board).success


def _divider(divider: str) -> str:
    return _table_style(f"      row:\n        divider:\n{divider}")


@pytest.mark.parametrize("dasharray", ["''", "dashed", "'6 -3'", "'6;3'"])
def test_a_divider_dasharray_that_is_not_positive_numbers_is_refused(
    dasharray: str,
) -> None:
    result = compile_board(_divider(f"          dasharray: {dasharray}\n"))

    (error,) = result.errors
    assert (error.code, error.path) == (
        "ERR-VALIDATION-FIELD",
        "charts.c.style.row.divider.dasharray",
    )
    assert "dasharray must be positive numbers such as '6 3'" in error.message


def test_a_divider_width_must_be_greater_than_zero() -> None:
    (error,) = compile_board(_divider("          width: 0\n")).errors

    assert error.path == "charts.c.style.row.divider.width"
    assert "greater than 0" in error.message


def test_a_comma_dasharray_is_accepted() -> None:
    assert compile_board(_divider("          dasharray: '6, 3'\n")).success
