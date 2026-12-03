"""Pydantic models for render-time warnings.

Diagnostic (the wire shape for a single warning) lives in
``dbt_charts.core.diagnostics.diagnostic`` — below render — so compile-time
authoring warnings can construct it without depending on render.

WarningContext carries everything detectors need:
  - chart_results: chart id → list of row dicts (query output).
  - layer_results: chart id → layer query name → list of row dicts, for
    typed overlay layers that carry their own `query:`. Sparse — only
    charts with a layer query distinct from the base chart's appear.
  - table_overflows: chart id → the table's slot overflow captured at render.
  - authored_chart_heights: chart id → the nearest ancestor's literal
    authored layout height, in px.
  - chart_truncations: chart id → TruncationInfo record for a query result
    truncated by execution.max_rows/max_result_bytes. Sparse — only charts
    whose query was actually truncated this render appear.

table_overflows is likewise SPARSE: only tables that overflowed their slot
appear, and only on SVG-family renders (non-SVG formats never rasterize a
table, so it is empty for them).

table_page_squeezes is likewise SPARSE: only tables whose layout slot fit
fewer rows than their resolved page size appear, and only on SVG-family
renders. A table paginating because its data is genuinely longer than its
page is absent — the slot and the page agreed.

authored_chart_heights is likewise SPARSE: a chart with no authored height
anywhere in its ancestor chain is OMITTED, not present as 0 or None. The
value is a snapshot of the chart's real, assigned px slot height, taken by
build_resolved_board (via layout_sizing._snapshot_authored_slot_heights)
immediately after the sizing pass assigns it but before cols-alignment can
re-expand it — for a `cols:`-wrapped chart, that alignment step re-expands
the resolved height to the chart's natural/unconstrained size afterward to
keep siblings visually aligned, discarding the authored cap. Because the
value is read off the sizing pass's own output (not re-derived), it already
reflects a `rows:` wrapper splitting its height across children and a
percentage-authored height resolved against real available space.
"""

from __future__ import annotations

from collections.abc import Iterator

from pydantic import BaseModel, ConfigDict

from dbt_charts.core.diagnostics import ERR_INTERNAL, Diagnostic, RelatedLocation
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.registry import WarningCode
from dbt_charts.core.execute.cache_backend import TruncationInfo
from dbt_charts.core.render.chart.bind_diagnostics import BoundDiagnostic
from dbt_charts.core.render.chart.geometry_warnings import (
    EngineParams,
    GeometryWarnings,
)
from dbt_charts.core.render.chart.table_overflow import (
    TableOverflow,
)
from dbt_charts.core.render.chart.table_page_squeeze import TablePageSqueeze
from dbt_charts.core.render.engine_relay import RelayedWarning
from dbt_charts.core.render.warnings.chart_facts import ChartFacts
from dbt_charts.core.utils import Rows


class WarningContext(BaseModel):
    model_config = ConfigDict(extra="forbid")

    # chart id → what a data detector reads of the chart, from the compiled model and the
    # engine's cascade (`chart_facts.py`).
    charts: dict[str, ChartFacts] = {}
    # chart id → why the engine has no facts for it (it draws its error card, or the board's styles could
    # not be laid out); such a chart is in no detector's input, and is named here rather than dropped.
    charts_failed: dict[str, str] = {}
    # chart id → list of row dicts from the executed query
    chart_results: dict[str, Rows]
    # chart id → layer query name → rows, for typed overlay layers whose own
    # `query:` differs from the base chart's. Sparse — a chart with no such
    # layer is absent, and a layer sharing the base query is served by
    # chart_results (its rows are the same result set).
    layer_results: dict[str, dict[str, Rows]] = {}
    # The finished diagnostics the engine's bind raised about the board, as it raised them (see
    # chart/bind_diagnostics.py): `relay_bound` turns each into its detector's Diagnostic.
    # None is a context built without them: a relay raises there, since an empty list means the engine raised none.
    bound_diagnostics: list[BoundDiagnostic] | None = None
    # chart id → warning code → the params of each warning the engine raised
    # about the chart's laid-out geometry (sparse — see chart/geometry_warnings.py). None as above.
    geometry_warnings: GeometryWarnings | None = None
    # chart id → the table's slot overflow at render time (tables only; sparse —
    # captured from the real SVG render, so empty for non-SVG formats).
    table_overflows: dict[str, TableOverflow] = {}
    # chart id → authored-left-aligned numeric columns whose rendered values
    # are not all the same width (tables only; sparse — see
    # render/chart/table_align.py's module docstring for the two-outcome split
    # with table_align_no_visible_effects).
    table_numeric_align_lefts: dict[str, list[str]] = {}
    # chart id → authored-left-aligned numeric columns with no slack beyond
    # their content demand, where left and decimal alignment paint identically
    # (tables only; sparse).
    table_align_no_visible_effects: dict[str, list[str]] = {}
    # chart id → the page the table's slot cut down at render time (tables
    # only; sparse — only a table whose slot fit fewer rows than its page holds
    # appears, and only on SVG-family renders).
    table_page_squeezes: dict[str, TablePageSqueeze] = {}
    # chart id → nearest ancestor's literal authored layout height, in px
    # (sparse — see module docstring).
    authored_chart_heights: dict[str, float] = {}
    # chart id → the query-result truncation record (execution.max_rows /
    # max_result_bytes) for that chart's query, from the render ledger.
    # Sparse — only charts whose query was actually truncated appear.
    chart_truncations: dict[str, TruncationInfo] = {}
    # Flat: every warning the engine raised for a code no other detector words.
    engine_relayed: list[RelayedWarning] = []


def _unsupplied(code: WarningCode, field: str) -> DbtChartsError:
    return DbtChartsError.from_code(
        ERR_INTERNAL,
        message=f"{code.code} is the engine's, and this WarningContext was built without `{field}`: an empty context would read as the engine raising nothing",
    )


def engine_warnings(
    ctx: WarningContext, code: WarningCode
) -> Iterator[tuple[str, EngineParams]]:
    """Every ``(chart_id, params)`` the engine raised for ``code`` in this render.

    Raises:
        DbtChartsError: ERR-INTERNAL when the context was built without ``geometry_warnings``.
    """
    if ctx.geometry_warnings is None:
        raise _unsupplied(code, "geometry_warnings")
    for chart_id, by_code in ctx.geometry_warnings.items():
        if code.code in by_code:
            for params in by_code[code.code]:
                yield chart_id, params


def relay_geometry(ctx: WarningContext, code: WarningCode) -> list[Diagnostic]:
    """Every diagnostic the engine raised for ``code`` while laying a chart out, anchored where its params say (`path`, and `field` where
    the engine names one), worded from them."""
    relayed: list[Diagnostic] = []
    for chart_id, params in engine_warnings(ctx, code):
        if "path" not in params:
            raise DbtChartsError.from_code(
                ERR_INTERNAL,
                message=f"the engine raised {code.code} for chart {chart_id!r} with no path",
            )
        relayed.append(
            Diagnostic.from_code(
                code,
                chart=chart_id,
                path=params["path"],
                field=params.get("field"),
                related=(
                    (
                        RelatedLocation(
                            path=params["related_path"],
                            message=params["related_message"],
                        ),
                    )
                    if "related_path" in params
                    else ()
                ),
                message=code.message_template.format(**params),
                fix=code.fix_template.format(**params),
            )
        )
    return relayed


def relay_bound(ctx: WarningContext, code: WarningCode) -> list[Diagnostic]:
    """Every diagnostic the engine raised for ``code``, worded from its params.

    Raises:
        DbtChartsError: ERR-INTERNAL when the context was built without ``bound_diagnostics``.
    """
    if ctx.bound_diagnostics is None:
        raise _unsupplied(code, "bound_diagnostics")
    return [
        Diagnostic.from_code(
            code,
            chart=found.chart,
            field=found.field,
            path=found.path,
            related=tuple(
                RelatedLocation(path=related.path, message=related.message)
                for related in found.related
            ),
            message=code.message_template.format(**found.params),
            fix=code.fix_template.format(**found.params),
        )
        for found in ctx.bound_diagnostics
        if found.code == code.code
    ]
