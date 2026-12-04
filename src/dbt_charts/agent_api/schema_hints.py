"""Stateless view of compile-time schema constants for authoring agents."""

from __future__ import annotations

from pydantic import BaseModel, ConfigDict

from dbt_charts.core.board_grammar import board_grammar
from dbt_charts.core.config import user_facing_theme_names


class ChartTypeDisplay(BaseModel):
    model_config = ConfigDict(frozen=True)

    label: str
    icon: str


class SchemaHints(BaseModel):
    model_config = ConfigDict(frozen=True)

    chart_types: list[str]
    input_types: list[str]
    theme_names: list[str]
    chart_type_display: dict[str, ChartTypeDisplay]


_CHART_TYPE_DISPLAY: dict[str, ChartTypeDisplay] = {
    "line": ChartTypeDisplay(label="Line", icon="📈"),
    "bar": ChartTypeDisplay(label="Bar", icon="📊"),
    "area": ChartTypeDisplay(label="Area", icon="📉"),
    "geoshape": ChartTypeDisplay(label="Geoshape", icon="🗺️"),
    "table": ChartTypeDisplay(label="Table", icon="📋"),
    "kpi": ChartTypeDisplay(label="KPI", icon="#️⃣"),
    "callout": ChartTypeDisplay(label="Callout", icon="🚨"),
    "scatter": ChartTypeDisplay(label="Scatter", icon="⬡"),
    "heatmap": ChartTypeDisplay(label="Heatmap", icon="🟧"),
    "pie": ChartTypeDisplay(label="Pie", icon="🥧"),
    "donut": ChartTypeDisplay(label="Donut", icon="🍩"),
    "histogram": ChartTypeDisplay(label="Histogram", icon="📊"),
    "funnel": ChartTypeDisplay(label="Funnel", icon="⏬"),
    "map": ChartTypeDisplay(label="Map", icon="🗺️"),
    "point_map": ChartTypeDisplay(label="Point Map", icon="📍"),
    "bubble_map": ChartTypeDisplay(label="Bubble Map", icon="🫧"),
    "spark_bar": ChartTypeDisplay(label="Spark Bar", icon="📊"),
    "custom": ChartTypeDisplay(label="Custom", icon="🧩"),
}

# The donut is a pie under another tag, so UI dropdowns leave it out.
_INTERNAL_CHART_TYPES = frozenset({"donut"})


def schema_hints() -> SchemaHints:
    """Return compile-time schema constants for dbt charts authoring agents.

    Takes no arguments and reads no process state. Two consecutive calls
    return equal results.
    """
    grammar = board_grammar()
    public_tags = [t for t in grammar["chart_types"] if t not in _INTERNAL_CHART_TYPES]
    return SchemaHints(
        chart_types=public_tags,
        input_types=grammar["variable_input_types"],
        theme_names=user_facing_theme_names(),
        chart_type_display={tag: _CHART_TYPE_DISPLAY[tag] for tag in public_tags},
    )
