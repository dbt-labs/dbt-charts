"""The channels a chart's query columns bind to by position.

A chart that names none of its positional channels reads the query's shape the
way the query was written: dimensions first, the measure last. The table below
is the whole rule. Nothing here reads a column's name or type.
"""

from __future__ import annotations

from collections.abc import Mapping, Sequence

from dbt_charts.core.diagnostics.codes_compile import (
    ERR_CHART_CHANNELS_INCOMPLETE,
    ERR_CHART_CHANNELS_UNBOUND,
)
from dbt_charts.core.errors import CompilationError

_CARTESIAN: Mapping[int, tuple[str, ...]] = {2: ("x", "y"), 3: ("x", "color", "y")}
_RADIAL: Mapping[int, tuple[str, ...]] = {1: ("theta",), 2: ("color", "theta")}

#: Per family: the channels a query's columns bind, by column count.
POSITIONAL_CHANNELS: Mapping[str, Mapping[int, tuple[str, ...]]] = {
    "bar": _CARTESIAN,
    "funnel": _CARTESIAN,
    "line": _CARTESIAN,
    "area": _CARTESIAN,
    "scatter": {2: ("x", "y"), 3: ("color", "x", "y")},
    "heatmap": {3: ("x", "y", "color")},
    "pie": _RADIAL,
    "donut": _RADIAL,
    "kpi": {1: ("value",)},
    "histogram": {1: ("x",)},
}

#: Per family: the channels that are named together; the rest are optional.
REQUIRED_CHANNELS: Mapping[str, tuple[str, ...]] = {
    "bar": ("x", "y"),
    "funnel": ("x", "y"),
    "line": ("x", "y"),
    "area": ("x", "y"),
    "scatter": ("x", "y"),
    "heatmap": ("x", "y"),
    "pie": ("theta",),
    "donut": ("theta",),
    "kpi": ("value",),
    "histogram": ("x",),
}

#: Per family: every channel that takes part, optional ones included.
CHANNELS: Mapping[str, tuple[str, ...]] = {
    "bar": ("x", "y", "color", "pattern"),
    "funnel": ("x", "y", "color", "pattern"),
    "line": ("x", "y", "color"),
    "area": ("x", "y", "color", "pattern"),
    "scatter": ("x", "y", "color", "size", "shape"),
    "heatmap": ("x", "y", "color", "pattern"),
    "pie": ("theta", "color", "pattern"),
    "donut": ("theta", "color", "pattern"),
    "kpi": ("value",),
    "histogram": ("x",),
}

_SIDED = ("sort", "support_table", "labels")
#: Per family: the fields that name a column for a side use (an order, a table
#: beside the chart, a mark label on the chart itself; a cascade's label field
#: is not read). A column selected for that use alone must not fill an optional
#: channel, so a shape with one refuses every side column but the measure.
SIDE_FIELDS: Mapping[str, tuple[str, ...]] = {
    "bar": _SIDED,
    "funnel": _SIDED,
    "line": _SIDED,
    "area": _SIDED,
    "scatter": ("sort", "labels"),
    "heatmap": ("sort",),
    "pie": (),
    "donut": (),
    "kpi": (),
    "histogram": (),
}


def unbound_columns_error(
    chart_id: str,
    chart_type: str,
    columns: Sequence[str],
    side_columns: Mapping[str, Sequence[str]],
) -> CompilationError | None:
    """Why a chart naming no channel cannot bind ``columns``; None when it can.

    ``side_columns`` is the columns it names for a side use, by field (``SIDE_FIELDS``).
    """
    if not columns:
        return None
    order = POSITIONAL_CHANNELS[chart_type].get(len(columns))
    if order is None:
        return unbound_error(chart_id, chart_type, columns)
    if len(order) > len(REQUIRED_CHANNELS[chart_type]):
        measure = columns[-1]
        sided = [
            field
            for field in SIDE_FIELDS[chart_type]
            if field in side_columns
            and any(c in columns and c != measure for c in side_columns[field])
        ]
        if sided:
            return incomplete_error(
                chart_id, chart_type, sided, REQUIRED_CHANNELS[chart_type]
            )
    return None


def _names(channels: Sequence[str], joiner: str = "and") -> str:
    quoted = [f"`{channel}`" for channel in channels]
    if len(quoted) == 1:
        return quoted[0]
    return ", ".join(quoted[:-1]) + f" {joiner} {quoted[-1]}"


def incomplete_error(
    chart_id: str, chart_type: str, named: Sequence[str], missing: Sequence[str]
) -> CompilationError:
    """The error for a chart that names part of its channel set."""
    return CompilationError.from_code(
        ERR_CHART_CHANNELS_INCOMPLETE,
        chart_id=chart_id,
        chart_type=chart_type,
        named=_names(named),
        missing=_names(missing),
        required=_names(REQUIRED_CHANNELS[chart_type]),
    )


def unbound_error(
    chart_id: str, chart_type: str, columns: Sequence[str]
) -> CompilationError:
    """The error for a chart that names no channel and cannot bind ``columns``."""
    shapes = POSITIONAL_CHANNELS[chart_type]
    channels = _names(
        list(dict.fromkeys(c for order in shapes.values() for c in order)), "or"
    )
    outcome = (
        f"Query returned {len(columns)} column{'s' if len(columns) != 1 else ''}: "
        f"{', '.join(columns)}."
        if columns
        else "Query returned no rows, so there are no columns to bind."
    )
    return CompilationError.from_code(
        ERR_CHART_CHANNELS_UNBOUND,
        chart_id=chart_id,
        chart_type=chart_type,
        channels=channels,
        shapes="; ".join(
            f"{count} column{'s bind' if count != 1 else ' binds'} {', '.join(order)}"
            for count, order in shapes.items()
        ),
        outcome=outcome,
    )
