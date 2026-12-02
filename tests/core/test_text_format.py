from types import SimpleNamespace

import pytest

from dbt_charts.core.compile.models.primitives import BoardLinks

from .._results import rows_result

"""Tests for text render output format."""

import re
from datetime import date, datetime
from unittest.mock import MagicMock

from dbt_charts.core.compile.compiler import CompileResult
from dbt_charts.core.execute.query_results import QueryResults

from .._lookup import render_via
from .._run import Run
from .._scripted_env import ScriptedBackend, scripted_env
from ._document_boards import authored_chart, board_from_yaml, board_of
from ._svg_render import PINNED_RENDER_TIME


def _make_executor(data: list[dict]) -> MagicMock:
    """Create a mock executor that returns the given data for any chart.

    ``cache_hit_ats`` must be a real (empty) list, not the default MagicMock
    attribute: render() now draws the board for every format (not just svg),
    and the svg footer/timestamp code iterates this attribute directly.

    ``execute_query`` must also return real data, not the default MagicMock
    attribute: render_warnings comes from that same draw pass (it always
    runs, even for a data-bearing format — see renderer.py), and a stubbed
    ``execute_chart`` alone leaves the draw pass reading a MagicMock as if it
    were a zero-row query result, firing a spurious
    WARN-QUERY-RETURNED-ZERO-ROWS into every test's text output.
    """
    executor = MagicMock(spec=QueryResults, board=SimpleNamespace(links=BoardLinks()))
    executor.render_with_range_filters.return_value = None
    executor.execute_query.return_value = data
    executor.execute_query.return_value = data
    executor.execute_query_result.return_value = rows_result(data)
    executor.execute_query_result.return_value = rows_result(data)
    executor.cache_hit_ats = []
    executor.rendered_at = PINNED_RENDER_TIME
    return executor


def _make_compiled_executor(compile_result: CompileResult, data: list[dict]) -> Run:
    """Build a real Executor for a ``compile()`` result, returning ``data``
    for every query.

    A real ``Executor`` (not a bare ``MagicMock``) is needed here, not
    ``_make_executor`` above: this helper backs tests that assert on a
    board's *authored* style (chart-local and board-level), which only
    exists once ``compile()`` has produced a real ``Board`` to resolve
    against -- a hand-built ``Board`` + mocked ``execute_chart`` never
    exercises the axis cascade's board/chart-local layers.
    """

    mock_registry = scripted_env(ScriptedBackend(data))
    return Run(
        compile_result.board,
        env=mock_registry,
    )


_make_board = board_of


@pytest.fixture
def make_chart():
    return authored_chart


class TestTextFormat:
    def test_board_title_as_heading(self, make_chart):
        """Board title renders as markdown H1."""
        data = [{"month": "Jan", "revenue": 100}, {"month": "Feb", "revenue": 200}]
        chart = make_chart("bar", x="month", y="revenue", title="Revenue")
        board = _make_board([chart], title="Revenue Dashboard")
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert isinstance(result, str)
        assert "# Revenue Dashboard" in result

    def test_chart_type_in_heading(self, make_chart):
        """Chart title renders as H2 with chart type."""
        data = [{"month": "Jan", "revenue": 100}]
        chart = make_chart("bar", x="month", y="revenue", title="Sales Chart")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "## Sales Chart (bar)" in result

    def test_field_mappings(self, make_chart):
        """Field mappings (x, y) are shown."""
        data = [{"month": "Jan", "revenue": 100}]
        chart = make_chart("bar", x="month", y="revenue")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "x: month" in result
        assert "y: revenue" in result

    def test_wide_y_names_authored_measures_not_synthetic_field(self) -> None:
        """A wide ``y: [a, b]`` line lists the authored measures, never the
        synthetic fold column an agent cannot map back to anything.
        """
        from dbt_charts.core.compile import compile as compile_board

        board_yaml = """\
title: Probe
charts:
  c:
    query: q
    type: line
    x: month
    y:
      - created
      - completed
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
rows:
  - c
"""
        result = compile_board(board_yaml)
        assert result.success and result.board is not None, result.errors
        data = [
            {"month": "Jan", "created": 5, "completed": 3},
            {"month": "Feb", "created": 8, "completed": 6},
        ]
        executor = _make_compiled_executor(result, data)

        output = render_via(executor, result.board, format="text").output

        assert "y: created, completed" in output
        assert "__dbt_charts_wide_value__" not in output

    def test_row_count(self, make_chart):
        """Data summary includes row count."""
        data = [{"x": i, "y": i * 10} for i in range(5)]
        chart = make_chart("line", x="x", y="y")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "5 rows" in result

    def test_numeric_range(self, make_chart):
        """Numeric columns show min-max range, formatted by the y-axis's own
        (theme-default "number") format, like a KPI or table cell would.
        """
        data = [
            {"month": "Jan", "revenue": 100},
            {"month": "Feb", "revenue": 500},
            {"month": "Mar", "revenue": 1200},
        ]
        chart = make_chart("line", x="month", y="revenue")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "revenue: 100–1.2K" in result

    def test_numeric_x_shows_range(self, make_chart):
        """A numeric x column shows its min-max range, like y does."""
        data = [{"x": 5, "y": 1}, {"x": 50, "y": 2}, {"x": 25, "y": 3}]
        chart = make_chart("scatter", x="x", y="y")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "x: 5–50" in result

    def test_categorical_few_values(self, make_chart):
        """String columns with <=5 values show the values."""
        data = [
            {"region": "East", "sales": 100},
            {"region": "West", "sales": 200},
            {"region": "North", "sales": 150},
        ]
        chart = make_chart("bar", x="region", y="sales")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "East" in result
        assert "West" in result
        assert "North" in result

    def test_categorical_many_values(self, make_chart):
        """String columns with >5 values show distinct count only."""
        data = [{"city": f"City{i}", "pop": i * 1000} for i in range(8)]
        chart = make_chart("bar", x="city", y="pop")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "8 distinct" in result

    def test_kpi_chart(self, make_chart):
        """KPI charts show only the formatted value — no raw-value parenthetical.

        The exact compaction notation is a theme default and not pinned here
        (dbt-charts/AGENTS.md's "don't pin theme/default values in tests");
        this only asserts the raw cell no longer appears alongside it.
        """
        data = [{"revenue": 4200000}]
        chart = make_chart("kpi", value="revenue", x=None, y=None)
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "kpi" in result.lower()
        assert "4200000" not in result

    def test_titleless_childless_container_heading_dropped(self, make_chart):
        """An empty, titleless layout container contributes no heading at all."""
        outer = board_from_yaml("title: Outer Dashboard\nrows:\n  - rows: []\n")
        executor = _make_executor([{"x": 1}])

        result = render_via(executor, outer, format="text").output

        assert result == "# Outer Dashboard"

    def test_titleless_container_with_only_container_children_heading_dropped(
        self, make_chart
    ):
        """A titleless row whose only children are containers (not direct
        chart/KPI/table items) drops its own heading, but its content
        children still render at their own depth."""
        outer = board_from_yaml(
            "title: Outer Dashboard\nsource: test\ncharts:\n  test_bar:\n    type: bar\n"
            "    query: {sql: SELECT 1}\n    x: month\n    y: revenue\n"
            "rows:\n  - cols:\n      - rows:\n          - test_bar\n"
        )
        executor = _make_executor([{"month": "Jan", "revenue": 100}])

        result = render_via(executor, outer, format="text").output

        assert "\n## test_bar (bar)\n" in result

    def test_nested_board(self, make_chart):
        """Nested boards use deeper heading levels."""
        outer_board = board_from_yaml(
            "title: Outer Dashboard\nsource: test\ncharts:\n  test_bar:\n    type: bar\n"
            "    query: {sql: SELECT 1}\n    x: x\n    y: y\n"
            "rows:\n  - title: Inner Section\n    rows:\n      - test_bar\n"
        )
        executor = _make_executor([{"x": 1, "y": 2}])

        result = render_via(executor, outer_board, format="text").output

        assert "# Outer Dashboard" in result
        assert "## Inner Section" in result

    def test_multiple_charts(self, make_chart):
        """Multiple charts in a board all appear."""
        data = [{"x": 1, "y": 2}]
        chart1 = make_chart("bar", id="chart1", title="Chart One", x="x", y="y")
        chart2 = make_chart("line", id="chart2", title="Chart Two", x="x", y="y")
        board = _make_board([chart1, chart2])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "Chart One" in result
        assert "Chart Two" in result
        assert "(bar)" in result
        assert "(line)" in result

    def test_max_rows_per_query_summary_shows_truncation(self, make_chart):
        """The data summary states the truncation instead of a bare row count."""
        data = [{"month": f"m{i}", "revenue": i} for i in range(7)]
        board = _make_board([make_chart("bar", x="month", y="revenue")])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text", max_rows_per_query=2).output

        assert "first 1 and last 1 of 7 rows" in result

    def test_kpi_formatted_value_shows_currency(self, make_chart):
        """A currency-formatted KPI shows only the value as it will be drawn."""
        data = [{"revenue": 210.0}]
        chart = make_chart(
            "kpi",
            value="revenue",
            x=None,
            y=None,
            style={"value": {"format": "currency_whole"}},
        )
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "$210" in result
        assert "210.0" not in result

    def test_kpi_support_line_shows_formatted_value_and_label(self, make_chart):
        """The support block shows its formatted value alongside its label."""
        data = [{"revenue": 210.0, "delta": 0.05}]
        chart = make_chart(
            "kpi",
            value="revenue",
            x=None,
            y=None,
            support={"value": "delta", "label": "vs last month"},
            style={"support": {"format": "percent"}},
        )
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "5.0%" in result
        assert "vs last month" in result

    def test_kpi_support_follows_the_query_format(self, make_chart):
        """A query's `formats:` reaches the support value, not only the headline."""
        data = [{"revenue": 210.0, "delta": 0.05}]
        chart = make_chart(
            "kpi",
            value="revenue",
            x=None,
            y=None,
            query={"sql": "SELECT 1", "formats": {"delta": "percent"}},
            support={"value": "delta", "label": "vs last month"},
        )
        result = render_via(
            _make_executor(data), _make_board([chart]), format="text"
        ).output

        assert "5.0% vs last month" in result

    def test_kpi_no_format_unchanged(self, make_chart):
        """A small, unformatted KPI value keeps the plain comma-grouped digits.

        Below the KPI engine's SI-compaction threshold (1000), an unauthored
        format resolves to no format at all, so there is nothing to show
        alongside the raw value.
        """
        data = [{"revenue": 420}]
        chart = make_chart("kpi", value="revenue", x=None, y=None)
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "420" in result
        assert "(" not in result.split("value:")[1].splitlines()[0]

    def test_cartesian_numeric_range_uses_axis_format(self, make_chart):
        """A bar chart's numeric range is formatted with its axis number_format."""
        data = [
            {"month": "Jan", "revenue": 80},
            {"month": "Feb", "revenue": 120},
        ]
        chart = make_chart(
            "bar",
            x="month",
            y="revenue",
            style={"axis_y": {"labels": {"format": "currency_whole"}}},
        )
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "$80" in result
        assert "$120" in result

    def test_cartesian_numeric_range_uses_theme_default_format(self, make_chart):
        """No format authored anywhere still formats the range with the
        theme's own axis_quantitative default (a predefined name, "number"),
        the same as a KPI or table cell would.
        """
        data = [
            {"month": "Jan", "revenue": 80_000},
            {"month": "Feb", "revenue": 120_000},
        ]
        chart = make_chart("bar", x="month", y="revenue")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "revenue: 80K–120K" in result

    def test_cartesian_numeric_range_line_chart_matches_bar_chart(self, make_chart):
        """The range formatter has no axis-ladder awareness, so a line
        chart's range matches a bar chart's for the same data and format.
        """
        data = [
            {"month": "Jan", "revenue": 80},
            {"month": "Feb", "revenue": 120},
        ]
        chart = make_chart(
            "line",
            x="month",
            y="revenue",
            style={"axis_y": {"labels": {"format": "currency"}}},
        )
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "revenue: $80–$120" in result

    def test_cartesian_numeric_range_sub_1_number_paints_digits(self, make_chart):
        """A bare sub-1 "number" range reads like a KPI or table cell:
        ``format_value(0.2, "number")`` is "0.20", never SI milli.
        """
        data = [
            {"month": "Jan", "revenue": 0.2},
            {"month": "Feb", "revenue": 0.8},
        ]
        chart = make_chart("bar", x="month", y="revenue")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "revenue: 0.2–0.8" in result

    def test_cartesian_numeric_range_negative_currency_sign_before_symbol(
        self, make_chart
    ):
        """A range crossing zero on a currency axis composes the sign before
        the symbol: "−$40", not "$−40".
        """
        data = [
            {"month": "Jan", "revenue": -40},
            {"month": "Feb", "revenue": 20},
        ]
        chart = make_chart(
            "bar",
            x="month",
            y="revenue",
            style={"axis_y": {"labels": {"format": "currency"}}},
        )
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "revenue: −$40–$20" in result
        assert "$−40" not in result

    def test_table_columns_show_resolved_labels_and_formats(self, make_chart):
        """Table columns line lists each column's resolved label and format.

        `columns:` is left unauthored (that authors a pivot's column
        dimension) so the flat table shows every query column, in query
        order, with the ``style.columns`` display override merged in.
        """
        data = [
            {"account": "Acme", "industry": "Tech", "revenue": 100000.0},
        ]
        chart = make_chart(
            "table",
            style={
                "columns": {"revenue": {"format": "currency_whole", "label": "Revenue"}}
            },
        )
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "columns: account, industry, Revenue (currency_whole)" in result

    def test_table_no_column_style_lists_plain_columns(self, make_chart):
        """A table with no style.columns still lists its columns, unadorned."""
        data = [{"account": "Acme", "revenue": 100000.0}]
        chart = make_chart("table")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "columns: account, revenue" in result

    def test_table_columns_over_cap_collapse_to_more_tail(self, make_chart):
        """A wide table's columns line caps at 20 names, then a "+N more" tail."""
        data = [{f"col{i}": i for i in range(25)}]
        chart = make_chart("table")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "+5 more" in result
        assert "col19" in result
        assert "col20" not in result

    def test_overlay_layer_y_field_appears_in_field_mappings(self, make_chart):
        """A layered chart's overlay `layers[].y` is listed alongside the base y."""
        data = [
            {"month": "Jan", "created": 10, "solved": 4},
            {"month": "Feb", "created": 20, "solved": 8},
        ]
        chart = make_chart(
            "bar",
            x="month",
            y="created",
            layers=[{"type": "line", "y": "solved"}],
        )
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "y: created" in result
        assert "y: solved" in result

    def test_overlay_layer_y_field_range_appears_in_data_summary(self, make_chart):
        """The overlay layer's y column gets its own min-max range, distinct
        from the base y column's range."""
        data = [
            {"month": "Jan", "created": 10, "solved": 4},
            {"month": "Feb", "created": 20, "solved": 8},
        ]
        chart = make_chart(
            "bar",
            x="month",
            y="created",
            layers=[{"type": "line", "y": "solved"}],
        )
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "created: 10–20" in result
        assert "solved: 4–8" in result

    def test_table_shows_row_preview(self, make_chart):
        """A table chart shows its first few rows as a compact markdown table."""
        data = [
            {"account": "Acme", "total": 100000.0},
            {"account": "Globex", "total": 250000.0},
        ]
        chart = make_chart("table")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "Acme" in result
        assert "100K" in result
        assert "Globex" in result

    def test_text_render_prints_table_cells_as_painted(self, make_chart):
        """Row-preview cells go through the column's format, so a missing or
        wrong format is visible in the text render."""
        data = [
            {"region": "EMEA", "revenue": 1200000.5, "ordered_on": date(2026, 1, 1)},
            {"region": "APAC", "revenue": 3400.0, "ordered_on": date(2026, 2, 1)},
        ]
        chart = make_chart(
            "table",
            style={
                "columns": {
                    "revenue": {"format": "$,.0f"},
                    "ordered_on": {"format": "%b %Y"},
                }
            },
        )
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "$1,200,001" in result
        assert "$3,400" in result
        assert "Jan 2026" in result
        assert "1200000.5" not in result
        assert "2026-01-01" not in result

    def test_table_row_preview_caps_and_notes_truncation(self, make_chart):
        """A table wider than the preview cap shows a truncation note, not silence."""
        data = [{"account": f"Acct{i}", "revenue": i} for i in range(10)]
        chart = make_chart("table")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "Acct0" in result
        assert "Acct8" not in result
        assert "- last row (10 of 10): | Acct9 | 9 |" in result
        assert "showing" in result.lower()

    def test_unpaginated_table_has_no_pagination_line(self, make_chart):
        data = [{"account": f"Acct{i}", "revenue": i} for i in range(4)]
        chart = make_chart("table")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "a page" not in result

    def test_table_hidden_column_omitted_from_summary(self, make_chart):
        """A style.columns visible: false column never reaches the text summary."""
        data = [{"account": "Acme", "internal_id": "abc123", "revenue": 100000.0}]
        chart = make_chart(
            "table", style={"columns": {"internal_id": {"visible": False}}}
        )
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "columns: account, revenue" in result
        assert "internal_id" not in result


class TestTextFormatFormattingCorrectness:
    """Regression coverage for text-render formatting correctness and error isolation."""

    def test_compact_formats_are_analytic_on_a_kpi(self, make_chart):
        """The KPI slot defaults to the narrative register ("140m"); `compact`
        and `currency_compact` carry the analytic one into every slot."""
        kpi = make_chart(
            "kpi",
            id="plain",
            value="amount",
            x=None,
            y=None,
            style={"value": {"format": "compact"}},
        )
        money = make_chart(
            "kpi",
            id="money",
            value="amount",
            x=None,
            y=None,
            style={"value": {"format": "currency_compact"}},
        )
        board = _make_board([kpi, money])
        executor = _make_executor([{"amount": 140_093_000}])

        result = render_via(executor, board, format="text").output

        assert "- value: 140M" in result
        assert "- value: $140M" in result
        assert "140m" not in result

    def test_kpi_sub_unit_currency_not_multiplied(self, make_chart):
        """A sub-$1 KPI must not take the SI spec meant for $500m-scale values."""
        data = [{"amount": 0.45}]
        chart = make_chart(
            "kpi",
            value="amount",
            x=None,
            y=None,
            style={"value": {"format": "currency"}},
        )
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "$0.45" in result
        assert "$450m" not in result

    def test_cartesian_numeric_range_sub_unit_not_multiplied(self, make_chart):
        """A sub-$1 axis range must not take the SI spec ($500m instead of $0.50)."""
        data = [
            {"month": "Jan", "revenue": 0.5},
            {"month": "Feb", "revenue": 0.9},
        ]
        chart = make_chart(
            "bar",
            x="month",
            y="revenue",
            style={"axis_y": {"labels": {"format": "currency"}}},
        )
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "$0.50" in result
        assert "$0.90" in result
        assert "$500m" not in result
        assert "$900m" not in result

    def test_board_owned_format_alias_applies_to_kpi(self, make_chart):
        """A board's own style.formats alias resolves in text, not just SVG."""
        data = [{"revenue": 4200}]
        chart = make_chart(
            "kpi", value="revenue", x=None, y=None, style={"value": {"format": "myfmt"}}
        )
        board = _make_board([chart], style={"formats": {"myfmt": "$,.0f"}})
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "$4,200" in result
        assert "[chart error:" not in result

    def test_cartesian_numeric_range_uses_axis_y_labels_format(self, make_chart):
        """style.axis_y.labels.format drives the text range format."""
        data = [
            {"month": "Jan", "revenue": 80},
            {"month": "Feb", "revenue": 120},
        ]
        chart = make_chart(
            "bar",
            x="month",
            y="revenue",
            style={"axis_y": {"labels": {"format": "currency_whole"}}},
        )
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "$80" in result
        assert "$120" in result

    def test_board_level_axis_quantitative_format_reaches_text_range(self) -> None:
        """A board-level style.charts.axis_quantitative.labels.format applies
        even when the chart itself authors no chart-local style at all.
        """
        from dbt_charts.core.compile import compile as compile_board

        board_yaml = """\
title: Probe
style:
  charts:
    axis_quantitative:
      labels:
        format: currency_whole
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
rows:
  - c
"""
        result = compile_board(board_yaml)
        assert result.success and result.board is not None, result.errors

        data = [
            {"month": "Jan", "revenue": 80},
            {"month": "Feb", "revenue": 120},
        ]
        executor = _make_compiled_executor(result, data)

        output = render_via(executor, result.board, format="text").output

        assert "revenue: $80–$120" in output

    def test_cartesian_numeric_range_uses_axis_y_format_config_prefix(self) -> None:
        """An affixed FormatConfig on axis_y.labels.format (not just a plain
        d3/predefined string) still reaches the text render's y-range display.
        """
        from dbt_charts.core.compile import compile as compile_board

        board_yaml = """\
title: Probe
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
    style:
      axis_y:
        labels:
          format:
            spec: ",.0f"
            prefix: "€"
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
rows:
  - c
"""
        result = compile_board(board_yaml)
        assert result.success and result.board is not None, result.errors

        data = [
            {"month": "Jan", "revenue": -41500},
            {"month": "Feb", "revenue": 168000},
        ]
        executor = _make_compiled_executor(result, data)

        output = render_via(executor, result.board, format="text").output

        assert "revenue: −€41,500–€168,000" in output

    def test_cartesian_numeric_range_uses_style_formats_alias_format_config(
        self,
    ) -> None:
        """A ``style.formats`` alias whose value is itself a ``FormatConfig``
        (``number_format.
        """
        from dbt_charts.core.compile import compile as compile_board

        board_yaml = """\
title: Probe
style:
  formats:
    eur:
      spec: ",.0f"
      prefix: "€"
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
    style:
      axis_y:
        labels:
          format: eur
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
rows:
  - c
"""
        result = compile_board(board_yaml)
        assert result.success and result.board is not None, result.errors

        data = [
            {"month": "Jan", "revenue": 80},
            {"month": "Feb", "revenue": 120},
        ]
        executor = _make_compiled_executor(result, data)

        output = render_via(executor, result.board, format="text").output

        assert "revenue: €80–€120" in output

    def test_cartesian_numeric_range_uses_inline_number_format_object(self) -> None:
        """The inline ``style.number_format`` object form (a ``FormatConfig``
        authored directly, neither via ``axis_y.labels.format`` nor a
        ``style.formats`` alias) still carries its affix to the text
        render's y-range display.

        axis_cascade.py's chart-format-fallback layer (Layer 9) used to
        collapse ``format_authored_raw`` to the bare resolved spec string,
        losing the affix this specific shape has nowhere else to ride on --
        the other two forms above (a direct axis_y.labels.format, and an
        alias) were each already pinned by a test; this inline-object form
        was the one gap.
        """
        from dbt_charts.core.compile import compile as compile_board

        board_yaml = """\
title: Probe
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
    style:
      number_format:
        spec: ",.0f"
        prefix: "EUR "
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
rows:
  - c
"""
        result = compile_board(board_yaml)
        assert result.success and result.board is not None, result.errors

        data = [
            {"month": "Jan", "revenue": 80},
            {"month": "Feb", "revenue": 120},
        ]
        executor = _make_compiled_executor(result, data)

        output = render_via(executor, result.board, format="text").output

        assert "revenue: EUR 80–EUR 120" in output

    def test_kpi_temporal_value_matches_svg_date_format(self, make_chart):
        """A temporal KPI value renders through the same date_short path as
        SVG, not its raw str() form.
        """
        data = [{"as_of": datetime(2024, 1, 15)}]
        chart = make_chart("kpi", value="as_of", x=None, y=None)
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "15 Jan 2024" in result
        assert "2024-01-15 00:00:00" not in result

    def test_kpi_percent_range_error_isolates_only_that_chart(self, make_chart):
        """A mis-scaled percent format degrades its own chart in text, not the render."""
        data = [{"revenue": 100, "ratio": 27.6}]
        good = make_chart("kpi", id="good", value="revenue", x=None, y=None)
        bad = make_chart(
            "kpi",
            id="bad",
            value="ratio",
            x=None,
            y=None,
            style={"value": {"format": "percent"}},
        )
        board = _make_board([good, bad])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "## good (kpi)" in result
        assert "value: 100" in result
        assert "ERR-PERCENT-RANGE" in result
        assert "[chart error:" in result

    def test_cartesian_percent_range_error_isolates_only_that_chart(self, make_chart):
        """A mis-scaled percent axis format degrades that chart, not the render."""
        data = [
            {"month": "Jan", "ratio": 27.6},
            {"month": "Feb", "ratio": 31.2},
        ]
        chart = make_chart(
            "bar",
            x="month",
            y="ratio",
            style={"axis_y": {"labels": {"format": "percent"}}},
        )
        board = _make_board([chart])
        executor = _make_executor(data)

        rendered = render_via(executor, board, format="text")

        assert "ERR-PERCENT-RANGE" in rendered.output
        assert "[chart error:" in rendered.output
        assert [e.code for e in rendered.chart_errors] == ["ERR-PERCENT-RANGE"]

    def test_an_error_the_text_names_for_an_unknown_chart_fails_the_render(
        self, make_chart, monkeypatch
    ):
        """A text error with no chart to carry it is never dropped: the render fails."""
        from dbt_charts.core.render import engine_router

        monkeypatch.setattr(engine_router, "failure_diagnostic", lambda *_: None)
        chart = make_chart(
            "bar",
            x="month",
            y="ratio",
            style={"axis_y": {"labels": {"format": "percent"}}},
        )
        rendered = render_via(
            _make_executor([{"month": "Jan", "ratio": 27.6}]),
            _make_board([chart]),
            format="text",
        )

        assert rendered.board_error is not None
        assert rendered.board_error.code == "ERR-INTERNAL"

    def test_kpi_headline_glyph_appears_in_text(self, make_chart):
        """An authored headline glyph shows in text, matching the KPI card's draw order."""
        data = [{"revenue": 210.0}]
        chart = make_chart("kpi", value="revenue", x=None, y=None, glyph="▲")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "▲ 210" in result

    def test_kpi_support_missing_column_raises_chart_error(self, make_chart):
        """A support column absent from the query result errors that chart,
        the way the render layer does for the same authoring mistake --
        not a silently dropped value.
        """
        data = [{"revenue": 210.0}]
        chart = make_chart(
            "kpi",
            value="revenue",
            x=None,
            y=None,
            support={"value": "delta", "label": "vs last month"},
        )
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "[chart error:" in result
        assert "vs last month" not in result

    def test_kpi_zero_rows_reads_as_no_results(self, make_chart):
        """A KPI with no data reads as the card draws it: a dash and "No results"."""
        data: list[dict] = []
        chart = make_chart("kpi", value="revenue", x=None, y=None)
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "- value: \u2014" in result
        assert "- support: No results" in result


class TestTextFormatWarnings:
    """Render-time warnings surface inline under a `## Warnings` heading."""

    def test_render_warning_appears_in_text_output(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setenv("DCT_MAX_ROWS_CEILING", "2")

        from dbt_charts.core.compile import compile as compile_board

        from .._run import Run, render_run

        board_yaml = """\
title: Probe
charts:
  c:
    query: q
    type: table
    columns:
      - x
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
rows:
  - c
"""
        result = compile_board(board_yaml)
        assert result.success and result.board is not None, result.errors

        mock_registry = scripted_env(ScriptedBackend([{"x": 1}, {"x": 2}, {"x": 3}]))
        executor = Run(
            result.board,
            env=mock_registry,
        )

        render_result = render_run(result.board, executor, format="text")

        assert "## Warnings" in render_result.output
        assert "WARN-QUERY-RESULT-TRUNCATED" in render_result.output

    def test_no_warnings_section_when_clean(self, make_chart) -> None:
        data = [{"month": "Jan", "count": 100}]
        chart = make_chart("bar", x="month", y="count")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "## Warnings" not in result


class TestTextDataFormat:
    """``format="text-data"`` appends grouped-by-query row tables to the text
    summary — the exact rows, not just the compact per-chart summary above."""

    def test_text_data_appends_query_rows(self, make_chart):
        data = [{"month": "Jan", "revenue": 100}, {"month": "Feb", "revenue": 200}]
        chart = make_chart("bar", x="month", y="revenue")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text-data").output

        assert "## Data" in result
        assert "Jan" in result
        assert "100" in result
        assert "Feb" in result
        assert "200" in result

    def test_plain_text_format_omits_data_section(self, make_chart):
        data = [{"month": "Jan", "revenue": 100}]
        chart = make_chart("bar", x="month", y="revenue")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text").output

        assert "## Data" not in result

    def test_text_data_groups_shared_query_once(self, make_chart):
        """Two charts sharing a query name get the rows dumped exactly once."""
        data = [{"month": "Jan", "revenue": 100}]
        chart1 = make_chart("bar", id="c1", x="month", y="revenue", query="q")
        chart2 = make_chart("line", id="c2", x="month", y="revenue", query="q")
        board = _make_board([chart1, chart2], queries={"q": {"sql": "SELECT 1"}})
        executor = _make_executor(data)

        result = render_via(executor, board, format="text-data").output

        assert result.count("### q") == 1

    def test_text_data_caps_rows_with_explicit_note(self, make_chart):
        """Row dumps are capped by max_rows_per_query, the same cap every
        other row-embedding format uses (head+tail, never silent) — the cap
        an agent dispatch site actually renders with."""
        data = [{"month": f"m{i}", "revenue": i} for i in range(60)]
        chart = make_chart("bar", x="month", y="revenue")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(
            executor, board, format="text-data", max_rows_per_query=50
        ).output

        assert "showing first 25 and last 25 of 60 rows" in result
        # The gap row lands exactly between the last head row (m24, head=25)
        # and the first tail row (m35, of the last 25 of 60) -- never
        # mid-chunk, never missing.
        last_head_to_first_tail = result.split("| m24 |", 1)[1].split("| m35 |", 1)[0]
        assert "| ... |" in last_head_to_first_tail
        assert "| m25 |" not in last_head_to_first_tail

    def test_text_data_uncapped_by_default(self, make_chart):
        """No max_rows_per_query means no truncation note and no gap marker —
        matching every other row-embedding format's default."""
        data = [{"month": f"m{i}", "revenue": i} for i in range(60)]
        chart = make_chart("bar", x="month", y="revenue")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text-data").output

        assert "showing" not in result.split("## Data", 1)[1]
        assert "m59" in result

    def test_text_data_keeps_null_and_newline_cells_in_their_row(self, make_chart):
        data = [{"month": "Jan", "revenue": None}, {"month": "a\nb", "revenue": 1}]
        chart = make_chart("bar", x="month", y="revenue")
        executor = _make_executor(data)

        result = render_via(executor, _make_board([chart]), format="text-data").output
        data_section = result.split("## Data", 1)[1]

        assert "| Jan | null |" in data_section
        assert "| a\\nb | 1 |" in data_section

    def test_text_data_renders_a_ragged_row_with_a_null_cell(self, make_chart):
        data = [{"month": "Jan", "revenue": 1}, {"month": "Feb"}]
        chart = make_chart("bar", x="month", y="revenue")
        executor = _make_executor(data)

        result = render_via(executor, _make_board([chart]), format="text-data").output

        assert "| Feb | null |" in result.split("## Data", 1)[1]

    def test_text_data_trims_float_noise_past_double_precision(self, make_chart):
        """Raw-precision noise (13356.399999999998, from float arithmetic)
        is trimmed, but real digits are not rounded away."""
        data = [{"month": "Jan", "revenue": 13356.399999999998}]
        chart = make_chart("bar", x="month", y="revenue")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text-data").output
        data_section = result.split("## Data", 1)[1]

        assert "13356.399999999998" not in data_section
        assert "13356.4" in data_section

    def test_text_data_keeps_exact_cents_on_a_large_value(self, make_chart):
        """Exact values are the point of the Data section — large values
        must not lose precision (a 6-sig-fig round would turn 1234567.89
        into 1234570.0), whether they carry cents, more digits than that,
        or are a whole number stored as a float."""
        data = [
            {"month": "Jan", "revenue": 1234567.89},
            {"month": "Feb", "revenue": 13356789.99},
            {"month": "Mar", "revenue": 1234567.0},
        ]
        chart = make_chart("bar", x="month", y="revenue")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text-data").output
        data_section = result.split("## Data", 1)[1]

        assert "1234567.89" in data_section
        assert "13356789.99" in data_section
        assert "1234567.0" in data_section

    def test_text_data_rounds_to_significant_digits_not_decimal_places(
        self, make_chart
    ):
        """A small value must round to significant digits, not decimal
        places — round(value, 4) would zero out 0.00004."""
        data = [{"month": "Jan", "conversion_rate": 0.00004}]
        chart = make_chart("bar", x="month", y="conversion_rate")
        board = _make_board([chart])
        executor = _make_executor(data)

        result = render_via(executor, board, format="text-data").output
        data_section = result.split("## Data", 1)[1]

        assert "0.0 " not in data_section
        assert "4e-05" in data_section


def _render_yaml_text(
    board_yaml: str, data: list[dict], output_format: str = "text", **kwargs
) -> str:
    from dbt_charts.core.compile import compile as compile_board

    result = compile_board(board_yaml)
    assert result.success and result.board is not None, result.errors
    executor = _make_compiled_executor(result, data)
    return render_via(executor, result.board, format=output_format, **kwargs).output


_ONE_QUERY = """\
queries:
  q:
    sql: SELECT 1
    source: s
"""


def _data_summary_for_bar(data: list[dict], y_kind: str = "number") -> str:
    from dbt_charts.core.render.text_format import _data_summary

    return _data_summary(
        {"x": "x", "y": "y"}, data, {}, None, (), {"x": "number", "y": y_kind}
    )


class TestTextSummaryFidelity:
    def test_wide_chart_summarizes_each_measure(self) -> None:
        from dbt_charts.core.render.text_format import _data_summary

        chart = {"x": "month", "y": ["a", "b"]}
        data = [
            {"month": "2024-01", "a": 1, "b": 10},
            {"month": "2024-02", "a": 3, "b": 20},
        ]
        kinds = {"month": "text", "a": "number", "b": "number"}
        summary = _data_summary(chart, data, {}, None, (), kinds)
        assert "a: 1–3" in summary
        assert "b: 10–20" in summary

    def test_heatmap_list_y_names_and_summarizes_each_measure(self) -> None:
        output = _render_yaml_text(
            f"""\
title: T
{_ONE_QUERY}
charts:
  grid:
    query: q
    type: heatmap
    x: month
    y: [a, b]
rows:
  - grid
""",
            [
                {"month": "2024-01", "a": 1, "b": 10},
                {"month": "2024-02", "a": 3, "b": 20},
            ],
        )

        assert "y: a, b" in output
        assert "a: 1–3" in output
        assert "b: 10–20" in output
        assert "['a', 'b']" not in output

    def test_kpi_heading_uses_authored_label(self) -> None:
        output = _render_yaml_text(
            f"""\
title: T
{_ONE_QUERY}
charts:
  hit_rate_kpi:
    query: q
    type: kpi
    value: v
    label: Hit rate
rows:
  - hit_rate_kpi
""",
            [{"v": 5}],
        )

        assert "Hit rate (kpi)" in output
        assert "hit_rate_kpi" not in output

    def test_percent_y_range_matches_the_axis_tick_precision(self) -> None:
        output = _render_yaml_text(
            f"""\
title: T
{_ONE_QUERY}
charts:
  share:
    query: q
    type: line
    x: month
    y: share
    style:
      axis_y:
        labels:
          format: percent
rows:
  - share
""",
            [
                {"month": "2024-01-01", "share": 0.537},
                {"month": "2024-02-01", "share": 0.812},
            ],
        )

        assert "share: 54%–81%" in output
        assert "53.7%" not in output

    def test_decimal_measure_shows_y_range(self) -> None:
        from decimal import Decimal

        output = _render_yaml_text(
            f"""\
title: T
style:
  charts:
    axis_quantitative:
      labels:
        format: currency_whole
{_ONE_QUERY}
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
rows:
  - c
""",
            [
                {"month": "Jan", "revenue": Decimal("80.00")},
                {"month": "Feb", "revenue": Decimal("120.00")},
            ],
        )

        assert "revenue: $80–$120" in output

    def test_decimal_measure_without_axis_format_shows_plain_range(self) -> None:
        from decimal import Decimal

        data = [{"x": 1, "y": Decimal("2.50")}, {"x": 2, "y": Decimal("7.25")}]

        assert "y: 2.50–7.25" in _data_summary_for_bar(data)

    def test_bool_measure_has_no_range(self) -> None:
        data = [{"x": 1, "y": True}, {"x": 2, "y": False}]

        assert "y:" not in _data_summary_for_bar(data, "other")

    def test_board_text_and_text_blocks_are_in_the_summary(self) -> None:
        output = _render_yaml_text(
            f"""\
title: Report
text: |
  Intro paragraph.
{_ONE_QUERY}
charts:
  c:
    query: q
    type: bar
    x: x
    y: y
rows:
  - c
  - text: |
      Definition of a hit.
""",
            [{"x": 1, "y": 2}],
        )

        assert "Intro paragraph." in output
        assert "Definition of a hit." in output

    def test_markdown_only_board_returns_its_text(self) -> None:
        output = _render_yaml_text(
            """\
title: Strategy
text: |
  The conclusion is to ship work.
""",
            [],
        )

        assert output.startswith("# Strategy")
        assert "The conclusion is to ship work." in output

    def test_long_text_is_cut_with_an_explicit_note(self) -> None:
        from dbt_charts.core.render.text_format import TEXT_EXCERPT_CHARS

        body = "word " * TEXT_EXCERPT_CHARS
        output = _render_yaml_text(f"title: Report\ntext: |\n  {body}\n", [])

        assert body[: TEXT_EXCERPT_CHARS - 1] in output
        assert body not in output
        assert (
            f"[text cut: showing the first {TEXT_EXCERPT_CHARS} of "
            f"{len(body.strip())} characters]"
        ) in output

    @pytest.mark.parametrize("output_format", ["text", "text-data"])
    def test_callout_message_prints_under_its_heading(self, output_format: str) -> None:
        output = _render_yaml_text(
            """\
title: Report
charts:
  insight:
    type: callout
    title: Tuesdays lead
    message: |
      Tuesday books the most revenue.

      Mondays trail by a third.
rows:
  - insight
""",
            [],
            output_format,
        )

        assert (
            "## Tuesdays lead (callout)\n"
            "\n"
            "Tuesday books the most revenue.\n"
            "\n"
            "Mondays trail by a third."
        ) in output

    def test_long_callout_message_is_cut_with_an_explicit_note(self) -> None:
        from dbt_charts.core.render.text_format import TEXT_EXCERPT_CHARS

        body = "word " * TEXT_EXCERPT_CHARS
        output = _render_yaml_text(
            f"""\
title: Report
charts:
  insight:
    type: callout
    message: |
      {body}
rows:
  - insight
""",
            [],
        )
        # The drawn card overflows too, and its warning quotes the authored text.
        summary = output.split("\n## Warnings", 1)[0]

        assert body[: TEXT_EXCERPT_CHARS - 1] in summary
        assert body not in summary
        assert (
            f"[text cut: showing the first {TEXT_EXCERPT_CHARS} of "
            f"{len(body.strip())} characters]"
        ) in summary

    def test_table_states_one_consistent_total(self) -> None:
        data = [{"account": f"Acct{i}", "n": i} for i in range(60)]
        output = _render_yaml_text(
            f"""\
title: T
{_ONE_QUERY}
charts:
  t:
    query: q
    type: table
    style:
      pagination:
        enabled: true
        mode: pages
        page_rows: 20
rows:
  - t
""",
            data,
            max_rows_per_query=10,
        )

        assert "60 rows, 20 a page, 3 pages" in output
        assert "showing first 3 of 60 rows" in output
        assert "of 10 rows" not in output

    def test_small_table_states_its_row_count_once(self) -> None:
        data = [{"account": f"Acct{i}", "n": i} for i in range(6)]
        output = _render_yaml_text(
            f"""\
title: T
{_ONE_QUERY}
charts:
  t:
    query: q
    type: table
rows:
  - t
""",
            data,
        )

        assert output.count("6 rows") == 1

    def test_untitled_containers_have_no_synthetic_heading(self) -> None:
        output = _render_yaml_text(
            f"""\
title: Board
{_ONE_QUERY}
charts:
  a:
    query: q
    type: bar
    x: x
    y: y
  b:
    query: q
    type: bar
    x: x
    y: y
rows:
  - cols:
      - a
      - b
""",
            [{"x": 1, "y": 2}],
        )

        assert "_row" not in output
        assert "_col" not in output

    def test_authored_container_title_is_kept(self) -> None:
        output = _render_yaml_text(
            f"""\
title: Board
{_ONE_QUERY}
charts:
  a:
    query: q
    type: bar
    x: x
    y: y
rows:
  - title: Revenue drivers
    rows:
      - a
""",
            [{"x": 1, "y": 2}],
        )

        assert "## Revenue drivers" in output


def test_kpi_with_no_rows_reads_as_no_results(make_chart):
    chart = make_chart("kpi", value="revenue", x=None, y=None)

    result = render_via(_make_executor([]), _make_board([chart]), format="text").output

    assert "- value: \u2014" in result
    assert "- support: No results" in result


def test_kpi_with_no_rows_names_the_filters_in_its_text():
    from dbt_charts.core.compile import compile as compile_board

    result = compile_board(
        """\
variables:
  region:
    input: select
    options:
      static:
        - EMEA
        - APAC
    default: EMEA
queries:
  q:
    sql: SELECT 1 WHERE region = '{{ region }}'
    source: s
charts:
  card:
    query: q
    type: kpi
    value: revenue
rows:
  - card
"""
    )
    assert result.board is not None, result.errors
    from dbt_charts.core.render import render

    run = _make_compiled_executor(result, [])
    output = render(
        result.board,
        run.under({"region": "APAC"}),
        run.ledger,
        format="text",
        variables={"region": "APAC"},
    ).output

    assert "- support: No results \u00b7 Region: APAC" in output


class TestSqueezedTablePageSize:
    def test_the_pagination_line_states_the_rows_the_slot_drew_not_page_rows(
        self,
    ) -> None:
        import re

        data = [{"account": f"Acct{i}", "total": i} for i in range(60)]
        output = _render_yaml_text(
            f"""\
title: T
{_ONE_QUERY}
charts:
  t:
    query: q
    type: table
    style:
      pagination:
        mode: pages
        page_rows: 20
rows:
  - height: 300px
    rows:
      - t
""",
            data,
        )

        drawn = re.search(r"fits (\d+) of the 20 rows", output)
        assert drawn, output
        assert f"60 rows, {drawn[1]} a page" in output


def test_a_query_a_code_fence_spells_is_text_not_a_reference() -> None:
    output = _render_yaml_text(
        """\
text: |
  Build it from a base query:

  ```sql
  SELECT * FROM {{ queries.absent }}
  ```
queries:
  q:
    sql: SELECT 1 AS n
    source: s
charts:
  c:
    query: q
    type: table
rows:
  - c
""",
        [{"n": 1}],
    )

    assert "FROM {{ queries.absent }}" in output


def test_text_data_prints_a_timestamp_and_a_decimal_as_the_host_writes_them() -> None:
    from datetime import datetime
    from decimal import Decimal

    output = _render_yaml_text(
        """\
queries:
  q:
    sql: SELECT 1
    source: s
charts:
  c:
    query: q
    type: bar
    x: at
    y: amount
rows:
  - c
""",
        [{"at": datetime(2026, 1, 2), "amount": Decimal("19584.000000")}],
        "text-data",
    )

    assert "| 2026-01-02 00:00:00 | 19584.000000 |" in output


def _chart_text(body: str, data: list[dict]) -> str:
    return _render_yaml_text(
        f"{_ONE_QUERY}charts:\n  c:\n    query: q\n{body}rows:\n  - c\n", data
    )


def _drawn(output: str) -> str:
    (line,) = [ln for ln in output.splitlines() if ln.startswith("- drawn: ")]
    return line


class TestDrawnLine:
    """Each chart's ``drawn:`` line states what its picture shows, as the
    engine read it off the painted chart: an agent without the picture checks
    an edit against it."""

    def test_a_bar_states_its_title_axes_by_side_and_named_mark_color(self) -> None:
        line = _drawn(
            _chart_text(
                "    type: bar\n    title: Crates by rocket\n    subtitle: Since 2020\n"
                "    x: kind\n    y: n\n    style:\n      orientation: horizontal\n"
                '      marks:\n        bar:\n          color: "#E8782A"\n',
                [{"kind": "A", "n": 10}, {"kind": "B", "n": 20}],
            )
        )
        assert line.startswith(
            '- drawn: title "Crates by rocket" | subtitle "Since 2020" | axis titles hidden '
            "| marks: bar #e8782a (orange) | horizontal bars | bottom axis ticks "
        ), line
        assert '| left axis: 1 "B", 2 "A" | data labels off' in line

    def test_a_gantt_names_its_date_axis_by_the_side_it_sits_on(self) -> None:
        line = _drawn(
            _chart_text(
                "    type: bar\n    x: task\n    y: finish_date\n    y_start: start_date\n"
                "    y_label: Date\n    style:\n      orientation: horizontal\n",
                [
                    {
                        "task": "Scope",
                        "start_date": "2026-01-05",
                        "finish_date": "2026-01-23",
                    },
                    {
                        "task": "Build",
                        "start_date": "2026-02-09",
                        "finish_date": "2026-04-10",
                    },
                ],
            )
        )
        assert '| bottom axis title "Date" |' in line, line

    def test_a_waterfall_legend_states_its_entries_in_order_with_color_names(
        self,
    ) -> None:
        line = _drawn(
            _chart_text(
                "    type: bar\n    x: step\n    y: end_value\n    y_start: start_value\n"
                "    color: direction\n    style:\n      overlap: full\n",
                [
                    {"step": s, "start_value": a, "end_value": b, "direction": d}
                    for s, a, b, d in [
                        ("Q1", 0.0, 120.0, "Total"),
                        ("New", 120.0, 148.0, "Increase"),
                        ("Churn", 148.0, 139.0, "Decrease"),
                    ]
                ],
            )
        )
        assert re.search(
            r"\| legend \(\w+, no title\): 1 Total #\w{6} \([a-z ]+\), "
            r"2 Increase #\w{6} \([a-z ]+\), 3 Decrease #\w{6} \([a-z ]+\) \|",
            line,
        ), line

    def test_a_color_scale_states_its_edge_title_and_ends(self) -> None:
        line = _drawn(
            _chart_text(
                "    type: heatmap\n    x: a\n    y: b\n    color: crates\n"
                "    field_labels:\n      crates: Crates\n    style:\n      key:\n"
                "        legend:\n          position:\n            edge: bottom\n",
                [
                    {"a": a, "b": b, "crates": i * 10}
                    for i, (a, b) in enumerate([(a, b) for a in "XY" for b in "PQ"])
                ],
            )
        )
        assert '| color scale (bottom, title "Crates"): "0" … "30" |' in line, line

    def test_a_thinned_axis_states_how_many_values_it_labels(self) -> None:
        line = _drawn(
            _chart_text(
                "    type: bar\n    x: hour\n    y: n\n    style:\n      orientation: vertical\n",
                [{"hour": h, "n": h + 1} for h in range(24)],
            )
        )
        assert re.search(r'bottom axis ticks "0" … "\d+" \(\d+ of 24 shown\)', line), (
            line
        )

    def test_a_control_character_in_a_value_draws_and_reads_as_its_picture(
        self,
    ) -> None:
        body = "    type: bar\n    x: kind\n    y: n\n"
        data = [{"kind": "A\x1fB", "n": 1}, {"kind": "C", "n": 2}]
        svg = _render_yaml_text(
            f"{_ONE_QUERY}charts:\n  c:\n    query: q\n{body}rows:\n  - c\n",
            data,
            output_format="svg",
        )
        assert svg.startswith("<svg"), svg[:200]
        assert '"A\u241fB"' in _drawn(_chart_text(body, data))

    def test_layered_marks_state_their_z_order(self) -> None:
        line = _drawn(
            _chart_text(
                "    type: area\n    x: month\n    y: n\n    style:\n      marks:\n"
                '        area:\n          color: "#166534"\n    layers:\n'
                "      - type: line\n        y: m\n        style:\n          marks:\n"
                '            line:\n              stroke:\n                color: "#14532d"\n',
                [{"month": f"2026-0{i}-01", "n": i, "m": i + 1} for i in range(1, 5)],
            )
        )
        # The area paints first (with its own outline and points), the layer's line over it.
        assert re.search(
            r"marks: area #166534 \(dark green\)(, (line|point) #166534 \(dark green\))*"
            r", line #14532d \(dark green\)(, point #14532d \(dark green\))? on top",
            line,
        ), line

    def test_annotations_and_data_label_places_are_stated(self) -> None:
        line = _drawn(
            _chart_text(
                "    type: scatter\n    x: cpi\n    y: conversions\n    annotations:\n"
                "      - type: rule\n        x: 5\n        text: Target CPI\n"
                "      - type: rule\n        y: 25\n",
                [{"cpi": 2, "conversions": 30}, {"cpi": 8, "conversions": 10}],
            )
        )
        assert '| rule x=5 "Target CPI" | rule y=25 |' in line, line
        labels = _drawn(
            _chart_text(
                "    type: bar\n    x: kind\n    y: n\n    style:\n      orientation: horizontal\n"
                "      marks:\n        bar:\n          labels:\n            visible: true\n",
                [{"kind": k, "n": n} for k, n in (("A", 5), ("B", 2000), ("C", 1990))],
            )
        )
        assert re.search(
            r"\| data labels on \(\d+ (inside bar|past bar end)", labels
        ), labels

    def test_a_table_states_marker_rows_authored_align_sparks_and_its_last_row(
        self,
    ) -> None:
        output = _chart_text(
            "    type: table\n    style:\n      columns:\n        family:\n"
            "          align: left\n          conditional:\n            - eq: TOTAL\n"
            "              font:\n                weight: bold\n        crates:\n"
            "          align: right\n        trend:\n          spark:\n            type: bar\n",
            [
                {"family": f, "crates": n, "trend": n}
                for f, n in [
                    ("Falcon", 3),
                    ("Dragon", 4),
                    ("Starship", 5),
                    ("TOTAL", 12),
                ]
            ],
        )
        line = _drawn(output)
        assert "| align: Family left, Crates numbers right |" in line, line
        assert '| row 4 "TOTAL" Family bold' in line, line
        assert "Trend: bar spark #" in line, line
        assert "| Falcon | 3 | ▇ (bar) |" in output, output
        assert "- last row (4 of 4): | TOTAL | 12 | ▇ (bar) |" in output, output

    def test_an_empty_chart_states_its_placeholder_and_no_axes(self) -> None:
        from dbt_charts.core.column_types import ColumnType
        from dbt_charts.core.compile import compile as compile_board
        from dbt_charts.core.render import render

        from .._scripted_env import typed_rows

        result = compile_board(
            f"{_ONE_QUERY}charts:\n  c:\n    query: q\n    type: bar\n    title: Landings\n"
            "    x: outcome\n    y: n\n    x_label: Landing outcome\nrows:\n  - c\n"
        )
        assert result.success and result.board is not None, result.errors
        empty = typed_rows(
            [], {"outcome": ColumnType(kind="string"), "n": ColumnType(kind="integer")}
        )
        backend = ScriptedBackend(side_effect=lambda _source, _query: empty)
        executor = Run(result.board, env=scripted_env(backend))
        rendered = render(result.board, executor.ctx, executor.ledger, format="text")
        assert isinstance(rendered.output, str)
        assert (
            _drawn(rendered.output)
            == '- drawn: title "Landings" | no data ("No results")'
        )

    def test_a_chart_rendered_alone_states_its_cell_on_the_board(self) -> None:
        output = _render_yaml_text(
            f"""\
{_ONE_QUERY}
chart_focus: k
charts:
  k:
    query: q
    type: kpi
    value: n
  other:
    query: q
    type: kpi
    value: n
rows:
  - cols:
      - width: "50%"
        rows:
          - k
      - text: |
          ## Why this matters
          Because.
""",
            [{"n": 3}],
        )
        assert '- layout: 50% of row, left of text "Why this matters"' in output, output


_GENRE_BOARD = (
    _ONE_QUERY
    + """\
__FOCUS__charts:
  trend:
    query: q
    type: line
    x: month
    y: streams
    color: genre
  stack:
    query: q
    type: area
    x: month
    y: streams
    color: genre
  drawn:
    query: q
    type: custom
    svg: |
      {% for g in ["Hip-hop", "Pop", "Rock"] %}
        {% for r in rows if r.genre == g and r.month == 2 %}
          <text x="{{ width - 40 }}" y="{{ height - (r.lower + r.upper) }}" fill="{{ color_for(g, 'genre') }}">{{ g }}</text>
        {% endfor %}
      {% endfor %}
rows:
  - cols:
      - trend
      - stack
  - drawn
"""
)


def _genre_rows(top: str) -> list[dict]:
    """Two months of streams; in month 2 `top` holds the upper band, the other
    of Hip-hop and Pop the one below it. Rock streams the most overall."""
    under = "Pop" if top == "Hip-hop" else "Hip-hop"
    return [
        {"month": 1, "genre": "Hip-hop", "streams": 20, "lower": 40, "upper": 60},
        {"month": 1, "genre": "Pop", "streams": 20, "lower": 20, "upper": 40},
        {"month": 1, "genre": "Rock", "streams": 90, "lower": 0, "upper": 20},
        {"month": 2, "genre": top, "streams": 20, "lower": 40, "upper": 60},
        {"month": 2, "genre": under, "streams": 20, "lower": 20, "upper": 40},
        {"month": 2, "genre": "Rock", "streams": 90, "lower": 0, "upper": 20},
    ]


def _custom_drawn(top: str, focus: str = "") -> tuple[str, str]:
    output = _render_yaml_text(
        _GENRE_BOARD.replace("__FOCUS__", focus), _genre_rows(top)
    )
    entry = output.split("(custom)\n", 1)[1]
    (line,) = [ln for ln in entry.splitlines() if ln.startswith("- drawn: ")]
    return line, output


class TestCustomChartDrawn:
    """A custom chart's ``drawn:`` line states the colors its template asked
    ``color_for`` for and its labels as they land, ranked; the engine warns
    when ``color_for`` paints a category otherwise than the board's charts."""

    def test_the_edge_labels_rank_as_they_land(self) -> None:
        hip_hop_on_top, _ = _custom_drawn("Hip-hop")
        pop_on_top, _ = _custom_drawn("Pop")
        assert "| right edge, top to bottom: 1 Hip-hop #" in hip_hop_on_top
        assert ", 2 Pop #" in hip_hop_on_top
        assert "| right edge, top to bottom: 1 Pop #" in pop_on_top
        assert ", 2 Hip-hop #" in pop_on_top

    def test_color_for_states_each_value_it_painted_by_column(self) -> None:
        line, _ = _custom_drawn("Hip-hop")
        assert line.startswith("- drawn: color_for genre: Hip-hop #"), line
        assert ", Pop #" in line and ", Rock #" in line

    def test_color_for_against_the_board_scale_warns(self) -> None:
        _, output = _custom_drawn("Hip-hop")
        (warning,) = [
            ln for ln in output.splitlines() if "WARN-CUSTOM-COLOR-MISMATCH" in ln
        ]
        assert "`Rock`" in warning, warning

    def test_the_custom_chart_rendered_alone_still_warns(self) -> None:
        _, output = _custom_drawn("Hip-hop", focus="chart_focus: drawn\n")
        assert "(line)" not in output and "(area)" not in output
        warnings = [
            ln for ln in output.splitlines() if "WARN-CUSTOM-COLOR-MISMATCH" in ln
        ]
        assert len(warnings) == 1 and "`Rock`" in warnings[0], output
