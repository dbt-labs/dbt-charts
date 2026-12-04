"""Tests for temporal value formatting in table cells.

Covers the render-time contract for Python date/datetime objects and ISO
timestamp strings arriving from DuckDB fetchall() — values that previously
fell through to str(value) and produced machine-readable output instead of
human-readable dates.

Timezone policy (documented here per acceptance criteria):
  - Python datetime.date and naive datetime.datetime: treated as calendar-local
    (no TZ conversion). Taken as-is.
  - ISO strings "YYYY-MM-DD" and "YYYY-MM-DDTHH:MM:SS": parsed in UTC
    so the display is identical under any runtime TZ.
  - timezone-aware datetime objects and ISO strings carrying a TZ offset:
    instants, converted to the board's ``regional.time_zone`` (UTC by default)
    before formatting. A date-only spec reads the board-zone date (crossing a
    day boundary where the original offset would not); a time directive reads
    the board-zone time of day.
    A genuinely date-only value (no time component at all) has no time to
    convert and is taken as its own calendar date.
"""

import datetime

from dbt_charts.core.render.render_result import RenderResult

from .._engine_render import render_chart_result

# The default format that must be present in stark.yaml as date_short.
_DATE_SHORT_FORMAT = "%-d %b %Y"


def _table_result(data: list[dict[str, object]], column_format: str) -> RenderResult:
    """A single-column table board rendered end to end, for board-level (not
    unit-level format_table_cell_value) assertions."""
    return render_chart_result(
        {"type": "table", "style": {"columns": {"value": {"format": column_format}}}},
        data,
        width=400,
    )


def _render_table_svg(data: list[dict[str, object]], column_format: str) -> str:
    output = _table_result(data, column_format).output
    assert isinstance(output, str)
    return output


class TestTemporalFormatOnNumericColumnBoardLevel:
    """format_table_cell_value's guard is bypassed by the table's own direct
    format_kpi_parts call in _compute_lane_positions (shared-scale/lane
    measurement, which scans every row, unlike measure_column_demands's
    50-row sample). This pins the board-level render path, not just the
    unit-level formatter -- and the sibling class below pins that the same
    guard does NOT misfire on a legitimate date/timestamp column."""

    def test_late_numeric_row_under_time_format_raises(self) -> None:
        # measure_column_demands only samples data[:50], so a numeric cell
        # at row 51 is exactly the window its own guard misses.
        data: list[dict[str, object]] = [{"value": None} for _ in range(50)]
        data.append({"value": 14})
        error = _table_result(data, "time_short").board_error
        assert error is not None
        assert error.code == "ERR-ENGINE-REFUSED"
        assert error.fields["message"] == (
            'unexpected trailing chars "H:%M" in d3 spec "%H:%M"'
        )


class TestTimeFormatOnLegitimateDateColumnBoardLevel:
    """The board-level guard in _compute_lane_positions must never misfire
    on a real date/timestamp column: it fires only for a value that
    survives float(raw) and isinstance(num_val, (int, float)), so None, a
    non-numeric string, and a timestamp string with a time component (which
    is_date_like alone does not recognize) all skip it and reach
    format_table_cell_value's own date-formatting path instead."""

    def test_date_column_with_null_row_renders(self) -> None:
        data: list[dict[str, object]] = [
            {"value": datetime.date(2024, 1, 15)},
            {"value": None},
        ]
        svg = _render_table_svg(data, "%Y-%m-%d")
        assert "2024-01-15" in svg

    def test_timestamp_string_column_under_date_short_renders(self) -> None:
        data: list[dict[str, object]] = [
            {"value": datetime.datetime(2024, 3, 15, 9, 30)},
            {"value": datetime.datetime(2024, 3, 16, 10, 0)},
        ]
        svg = _render_table_svg(data, "date_short")
        assert "15 Mar 2024" in svg

    def test_a_date_format_on_a_text_column_of_iso_dates_is_refused(self) -> None:
        data: list[dict[str, object]] = [{"value": "2024-01-15"}, {"value": "N/A"}]
        error = _table_result(data, "%Y-%m-%d").board_error
        assert error is not None
        assert error.code == "ERR-TABLE-FORMAT-KIND-MISMATCH"
        assert "type: date" in error.message
