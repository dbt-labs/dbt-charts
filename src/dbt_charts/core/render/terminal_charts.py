"""Terminal chart rendering using Plotext and Rich.

Stage: RENDER
Purpose: Draw one chart item of the engine's board document as terminal text.

A chart is read from its document item alone: the type and words the engine's `text` document
carries, the channels it bound, and the rows the chart reads.
"""

from __future__ import annotations

import contextlib
import logging
from dataclasses import dataclass
from typing import Any

from dbt_charts import _engine
from dbt_charts.core.render.utils import slug_to_text
from dbt_charts.core.text.board_text import NULL_DISPLAY

logger = logging.getLogger(__name__)

Json = dict[str, Any]  # type-state: explicit_any — a parsed JSON document, read by key

#: The families plotext draws; every other family is listed as a table.
_PLOTTED = frozenset({"bar", "histogram", "line", "area", "scatter", "spark_bar"})


@dataclass(frozen=True)
class _Channels:
    """A chart's channels as the engine bound them (`x`, `y`, `color` as spelled)."""

    chart_id: str
    x: Any  # type-state: explicit_any — a spelled channel
    y: Any  # type-state: explicit_any — a spelled channel
    color: Any  # type-state: explicit_any — a spelled channel


def _sort_key(row: tuple[Any, float]) -> str:
    """Sort key for (x_val, y_val) tuples — None x sorts first."""
    return str(row[0]) if row[0] is not None else ""


def _color_field(
    color: Any,  # type-state: explicit_any — a spelled channel
) -> str | None:
    """The column a color channel groups by, or None for a literal color."""
    if color is None:
        return None
    if isinstance(color, str):
        return color
    if "value" in color:
        return None
    if "scale" in color:
        raise ValueError(
            "Terminal renderer does not support 'gradient' color channels. "
            "Use a bare field name; set a literal color on the chart's mark, e.g. `style.marks.bar.color`."
        )
    return color["column"]


def _y_field(channels: _Channels) -> str | None:
    """A single y field: the terminal draws one series."""
    y = channels.y
    if isinstance(y, list):
        if len(y) > 1:
            logger.warning(
                "Terminal chart rendering only supports one y series; using '%s' and dropping %d additional series for chart '%s'.",
                y[0],
                len(y) - 1,
                channels.chart_id,
            )
        return y[0] if y else None
    return y


def render_chart_terminal(
    item: Json,
    number_locale: str,
    width: int | None = None,
    height: int | None = None,
) -> str:
    """Render a chart item of the board document to terminal output.

    Args:
        item: A `type: chart` item that carries no error.
        number_locale: The board's number locale wire JSON, which table cells print in.
        width: Optional terminal width in characters
        height: Optional terminal height in characters

    Returns:
        Terminal-formatted chart string
    """
    words = item["text"]
    display_title = words.get(
        "title", ""
    )  # type-state: silent_fallback — a chart with no title prints none
    data = item.get(
        "data", []
    )  # type-state: silent_fallback — a chart with no query reads no rows
    chart_type = words["chart_type"]
    if chart_type == "kpi":
        return render_kpi_terminal(words["kpi"]["value"], display_title)
    # A family plotext cannot draw is listed as the table of its rows.
    if chart_type not in _PLOTTED:
        return render_table_terminal(data, display_title, number_locale, width=width)

    # The channels the engine bound; a family it binds none for (a spark bar) is read as authored.
    named = (
        words["channels"] if "channels" in words else item["chart"]
    )  # type-state: silent_fallback — only the cartesian families are bound
    channels = _Channels(
        item["id"],
        named.get("x"),
        named.get("y"),
        named.get("color"),
    )
    if chart_type == "spark_bar":
        # A spark bar's x is the magnitude and its y the label.
        channels = _Channels(channels.chart_id, channels.y, channels.x, channels.color)

    import plotext as plt  # pyright: ignore[reportMissingTypeStubs]

    # Configure Plotext
    plt.clear_data()
    plt.clear_figure()

    # Set dimensions (Plotext uses width, height)
    # Use more conservative width to avoid overflow issues
    # Plotext can have issues with very wide terminals, so cap at reasonable size
    max_chart_width = min(
        width - 8 if width else 72, 120
    )  # Account for borders and cap width
    chart_height = height - 6 if height else 15  # Account for title and borders

    if width and height:
        plt.plotsize(max_chart_width, chart_height)
    elif width:
        plt.plotsize(max_chart_width, 15)  # Default height if only width specified
    elif height:
        plt.plotsize(72, chart_height)  # Default width if only height specified
    else:
        plt.plotsize(72, 15)  # Default size

    # Disable theme to avoid background color issues
    plt.theme("clear")

    # Set title
    if display_title:
        plt.title(display_title)

    # Render based on chart type
    if chart_type == "histogram":
        return _render_histogram_terminal(channels, data, plt, display_title)
    if chart_type == "line":
        return _render_line_chart_terminal(channels, data, plt, display_title)
    if chart_type == "scatter":
        return _render_scatter_chart_terminal(channels, data, plt, display_title)
    if chart_type == "area":
        return _render_area_chart_terminal(channels, data, plt, display_title)
    return _render_bar_chart_terminal(channels, data, plt, display_title)


def render_table_terminal(
    data: list[Json],
    display_title: str,
    number_locale: str,
    width: int | None = None,
) -> str:
    """Render rows as a Rich table.

    Args:
        data: Table data
        display_title: Final title text to render.
        number_locale: The board's number locale wire JSON, which cells print in.
        width: Optional terminal width

    Returns:
        Terminal-formatted table string
    """
    from rich import box as rich_box
    from rich.console import Console
    from rich.table import Table

    console = Console(width=width, force_terminal=True, legacy_windows=False)
    table = Table(
        show_header=True, box=None if width and width < 80 else rich_box.SIMPLE
    )

    if not data:
        return _empty_table_output(display_title)

    # Get columns
    columns = list(data[0].keys())

    # Add columns
    for col in columns:
        # Format column name
        display_name = slug_to_text(col)
        table.add_column(display_name, overflow="ellipsis", no_wrap=True)

    # Add rows
    for row in data:
        values = []
        for col in columns:
            value = row.get(col, "")
            # Format value
            if value is None:
                display_value = NULL_DISPLAY
            elif isinstance(value, (int, float)):
                if isinstance(value, float) and value.is_integer():
                    display_value = str(int(value))
                else:
                    display_value = _engine.format_number(
                        number_locale,
                        ",.2f" if isinstance(value, float) else ",d",
                        value,
                    )
            else:
                display_value = str(value)
            values.append(display_value)
        table.add_row(*values)

    # Render to string
    with console.capture() as capture:
        console.print(table)
    output = capture.get()

    # Add title if present
    if display_title:
        return f"{display_title}\n{output}"
    return output


def render_kpi_terminal(headline: str, display_title: str) -> str:
    """Render a KPI as `title: headline`, the headline as the engine's card draws it."""
    from rich.console import Console
    from rich.text import Text

    console = Console(force_terminal=True, legacy_windows=False)
    text = Text()
    if display_title:
        text.append(display_title, style="bold")
        text.append(": ", style="bold")
    text.append(headline, style="bold cyan")

    with console.capture() as capture:
        console.print(text)
    return capture.get()


def _render_bar_chart_terminal(
    channels: _Channels,
    data: list[dict[str, Any]],
    plt: Any,
    display_title: str,
) -> str:
    """Render a bar chart using Plotext."""
    x_field = channels.x
    y_field = _y_field(channels)

    # Only a spark bar arrives here short of a channel (every other family is
    # bound by position or refused first); its engine finds the label and the
    # magnitude it does not name, and so does this preview.
    if not x_field or not y_field:
        if data and len(data) > 0:
            keys = list(data[0].keys())
            for key in keys:
                try:
                    float(data[0].get(key, 0))
                    if y_field is None:
                        y_field = key
                    elif x_field is None:
                        x_field = key
                except (ValueError, TypeError):
                    if x_field is None:
                        x_field = key
            if not x_field or not y_field:
                return _fallback_chart_render(display_title, data)
        else:
            return _fallback_chart_render(display_title, data)

    # Extract data with error handling for non-numeric values
    x_data = []
    y_data = []
    for row in data:
        if x_field in row:
            x_data.append(str(row.get(x_field, "")))
            try:
                y_val = float(row.get(y_field, 0))
                y_data.append(y_val)
            except (ValueError, TypeError):
                # Non-numeric y value - skip this row
                x_data.pop()  # Remove the x value we just added

    if not y_data:
        return _fallback_chart_render(display_title, data)

    color_field = _color_field(channels.color)
    if color_field and data and color_field in data[0]:
        # Group by color - renders as simple bars (grouped rendering not yet implemented)
        plt.bar(y_data)
    else:
        plt.bar(y_data)

    # Set labels
    if x_data and len(x_data) == len(y_data):
        # Limit x-axis labels to avoid overflow (from config)
        from dbt_charts.core.config import get_terminal_config

        max_labels = get_terminal_config().max_labels
        if len(x_data) > max_labels:
            step = len(x_data) // max_labels
            tick_positions = list(range(0, len(x_data), step))
            tick_labels = [x_data[i] for i in tick_positions]
            plt.xticks(tick_positions, tick_labels)
        else:
            plt.xticks(list(range(len(x_data))), x_data)

    # Build chart and clean up output
    chart_output = plt.build()
    # Remove trailing whitespace and normalize line endings
    lines = chart_output.split("\n")
    cleaned_lines = [line.rstrip() for line in lines]
    return "\n".join(cleaned_lines)


def _render_histogram_terminal(
    channels: _Channels,
    data: list[dict[str, Any]],  # type-state: explicit_any — raw query row dicts
    plt: Any,  # type-state: explicit_any — plotext has no stubs
    display_title: str,
) -> str:
    """Render a histogram of the x column using Plotext's binning."""
    x_field = channels.x
    if not x_field:
        return _fallback_chart_render(display_title, data)

    values = []
    for row in data:
        with contextlib.suppress(ValueError, TypeError):  # skip non-numeric cells
            values.append(float(row[x_field]))

    if not values:
        return _fallback_chart_render(display_title, data)

    plt.hist(values)
    return "\n".join(line.rstrip() for line in plt.build().split("\n"))


def _render_line_chart_terminal(
    channels: _Channels,
    data: list[dict[str, Any]],
    plt: Any,
    display_title: str,
) -> str:
    """Render a line chart using Plotext."""
    x_field = channels.x
    y_field = _y_field(channels)

    if not x_field or not y_field:
        return _fallback_chart_render(display_title, data)

    # Extract and sort data with error handling
    rows = []
    for row in data:
        try:
            x_val = row.get(x_field)
            y_val = float(row.get(y_field, 0))
            rows.append((x_val, y_val))
        except (ValueError, TypeError):
            # Skip rows with non-numeric y values
            pass

    if not rows:
        return _fallback_chart_render(display_title, data)

    rows.sort(key=_sort_key)

    x_data = [str(row[0]) if row[0] is not None else "" for row in rows]
    y_data = [row[1] for row in rows]

    color_field = _color_field(channels.color)
    if color_field and color_field in data[0]:
        # Group by color
        color_groups: dict[str, list[tuple[Any, ...]]] = {}
        for row in data:
            color_val = str(row.get(color_field, ""))
            x_val = row.get(x_field)
            y_val = float(row.get(y_field, 0))
            if color_val not in color_groups:
                color_groups[color_val] = []
            color_groups[color_val].append((x_val, y_val))

        # Render multiple lines
        for color_val, points in color_groups.items():
            points.sort(key=_sort_key)
            y_vals = [p[1] for p in points]
            plt.plot(y_vals, label=color_val)
    else:
        plt.plot(y_data)

    # Set labels
    if x_data:
        # Limit x-axis labels to avoid overflow - plotext can struggle with many labels
        from dbt_charts.core.config import get_terminal_config

        max_labels = get_terminal_config().max_labels
        if len(x_data) > max_labels:
            # Show every Nth label
            step = len(x_data) // max_labels
            tick_positions = list(range(0, len(x_data), step))
            tick_labels = [x_data[i] for i in tick_positions]
            plt.xticks(tick_positions, tick_labels)
        else:
            plt.xticks(list(range(len(x_data))), x_data)

    # Build chart and clean up output
    chart_output = plt.build()
    # Remove any problematic control characters but keep ANSI color codes
    # Strip trailing whitespace and normalize line endings
    lines = chart_output.split("\n")
    cleaned_lines = [line.rstrip() for line in lines]
    return "\n".join(cleaned_lines)


def _render_scatter_chart_terminal(
    channels: _Channels,
    data: list[dict[str, Any]],
    plt: Any,
    display_title: str,
) -> str:
    """Render a scatter plot using Plotext."""
    x_field = channels.x
    y_field = _y_field(channels)

    if not x_field or not y_field:
        return _fallback_chart_render(display_title, data)

    # Extract data - try to convert to numeric, fall back to bar chart if not possible
    x_data = []
    y_data = []
    for row in data:
        if x_field in row and y_field in row:
            try:
                x_val = float(row.get(x_field, 0))
                y_val = float(row.get(y_field, 0))
                x_data.append(x_val)
                y_data.append(y_val)
            except (ValueError, TypeError):
                # Non-numeric x values - fall back to bar chart
                return _render_bar_chart_terminal(channels, data, plt, display_title)

    if not x_data or not y_data:
        return _fallback_chart_render(display_title, data)

    plt.scatter(x_data, y_data)
    # Build chart and clean up output
    chart_output = plt.build()
    lines = chart_output.split("\n")
    cleaned_lines = [line.rstrip() for line in lines]
    return "\n".join(cleaned_lines)


def _render_area_chart_terminal(
    channels: _Channels,
    data: list[dict[str, Any]],
    plt: Any,
    display_title: str,
) -> str:
    """Render an area chart using Plotext (as filled line)."""
    x_field = channels.x
    y_field = _y_field(channels)

    if not x_field or not y_field:
        return _fallback_chart_render(display_title, data)

    # Extract and sort data with error handling
    rows = []
    for row in data:
        try:
            x_val = row.get(x_field)
            y_val = float(row.get(y_field, 0))
            rows.append((x_val, y_val))
        except (ValueError, TypeError):
            # Skip rows with non-numeric y values
            pass

    if not rows:
        return _fallback_chart_render(display_title, data)

    rows.sort(key=_sort_key)

    x_data = [str(row[0]) if row[0] is not None else "" for row in rows]
    y_data = [row[1] for row in rows]

    # Plotext doesn't have area charts, use filled line
    plt.plot(y_data, fillx=True)
    if x_data:
        plt.xticks(list(range(len(x_data))), x_data)

    return str(plt.build())


def _fallback_chart_render(display_title: str, data: list[dict[str, Any]]) -> str:
    """Placeholder for a chart with no plottable values."""
    title = display_title or "Chart"
    if data:
        return f"{title}\n[No numeric values to plot]"
    return f"{title}\n[No results]"


def _empty_table_output(display_title: str) -> str:
    """Output for empty table."""
    title = display_title or "Table"
    return f"{title}\n[No results]"
