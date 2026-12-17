"""The geo sources a board's maps draw, as the engine's `RunFacts.geo` takes them."""

from __future__ import annotations

import json
from collections.abc import Collection, Mapping

from pydantic import JsonValue

from dbt_charts import _engine
from dbt_charts.core.diagnostics.chart_data import ChartDataError
from dbt_charts.core.diagnostics.codes import ERR_GEO_SOURCE_UNAVAILABLE
from dbt_charts.core.models.config import ConfigNode
from dbt_charts.core.render.geo.loader import load_geometry_text


def geo_wire(
    sources: Mapping[str, str], failed: Collection[str], registry: ConfigNode
) -> tuple[str, dict[str, ChartDataError]]:
    """The geo sources the charts of `sources` (chart id to the source it names) draw, as
    `_engine.RunFacts`' `geo` text: each one's descriptor and document under the name the
    chart writes, looked up in `registry`. A chart in `failed` already has its error and loads nothing. A source that
    cannot be loaded is left out and fails each chart that names it with
    ERR-GEO-SOURCE-UNAVAILABLE."""
    registry_json = json.dumps(registry.to_plain_dict())
    loaded: dict[str, JsonValue] = {}
    unavailable: dict[str, ChartDataError] = {}
    failures: dict[str, ChartDataError] = {}
    for chart_id, source in sources.items():
        if chart_id in failed:
            continue
        if source not in loaded and source not in unavailable:
            try:
                descriptor: dict[str, JsonValue] = json.loads(
                    _engine.resolve_geo_source(registry_json, source)
                )
            except ValueError as reason:
                unavailable[source] = ChartDataError.from_code(
                    ERR_GEO_SOURCE_UNAVAILABLE, source=source, reason=str(reason)
                )
                failures[chart_id] = unavailable[source]
                continue
            try:
                document = load_geometry_text(str(descriptor["url"]))
            except ChartDataError as error:
                unavailable[source] = error
            else:
                loaded[source] = {**descriptor, "document": document}
        if source in unavailable:
            failures[chart_id] = unavailable[source]
    return json.dumps(loaded), failures
