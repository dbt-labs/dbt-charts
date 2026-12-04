"""The geo sources a board's maps draw, as the engine's `RunFacts.geo` takes them."""

from __future__ import annotations

import json
from collections.abc import Collection, Mapping

from pydantic import JsonValue

from dbt_charts.core.config import get_config
from dbt_charts.core.diagnostics.chart_data import ChartDataError
from dbt_charts.core.render.geo.loader import load_geometry_text

_FORMATS = ("topojson", "geojson", "json")


def geo_descriptor(source: str) -> dict[str, JsonValue]:
    """The engine's descriptor of `source` (a registry key, else a raw URL). The engine
    applies each chart's own `feature` and `key`, so this depends on the source alone."""
    info = get_config().geo_sources.get(source)
    if info is None:
        return {
            "url": source,
            "format_type": "topojson",
            "feature": "features",
            "property": None,
            "join_key": "id",
            "key_format": "",
            "key_examples": [],
            "source_name": "",
            "projection": None,
        }
    projection = info.get("projection")
    fmt = info.get("format", "topojson")  # type-state: silent_fallback — default format
    fmt = fmt if fmt in _FORMATS else "topojson"
    key = info.get("key") or "id"  # type-state: silent_fallback — default join key
    key_format = info.get("key_format") or ""  # type-state: silent_fallback — no format
    examples = info.get("key_examples", [])  # type-state: silent_fallback — none listed
    return {
        "url": str(info["url"]),
        "format_type": str(fmt),
        "feature": info.get("feature"),
        "property": info.get("property"),
        "join_key": str(key),
        "key_format": str(key_format),
        "key_examples": [str(example) for example in examples],
        "source_name": source,
        "projection": projection
        if projection is None or isinstance(projection, str)
        else projection.to_plain_dict(),
    }


def geo_wire(
    sources: Mapping[str, str], failed: Collection[str]
) -> tuple[str, dict[str, ChartDataError]]:
    """The geo sources the charts of `sources` (chart id to the source it names) draw, as
    `_engine.RunFacts`' `geo` text: each one's descriptor and document under the name the
    chart writes. A chart in `failed` already has its error and loads nothing. A source that
    cannot be loaded is left out and fails each chart that names it with
    ERR-GEO-SOURCE-UNAVAILABLE."""
    loaded: dict[str, JsonValue] = {}
    unavailable: dict[str, ChartDataError] = {}
    failures: dict[str, ChartDataError] = {}
    for chart_id, source in sources.items():
        if chart_id in failed:
            continue
        if source not in loaded and source not in unavailable:
            descriptor = geo_descriptor(source)
            try:
                document = load_geometry_text(str(descriptor["url"]))
            except ChartDataError as error:
                unavailable[source] = error
            else:
                loaded[source] = {**descriptor, "document": document}
        if source in unavailable:
            failures[chart_id] = unavailable[source]
    return json.dumps(loaded), failures
