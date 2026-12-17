"""The engine decodes a map's geometry once per distinct content: Python hands
it each document as raw JSON text and it keeps the decoded features in a
content-addressed cache, for bundled and fetched sources alike."""

from __future__ import annotations

import json
import re
import uuid
from types import SimpleNamespace

import pytest

from dbt_charts import _engine
from dbt_charts.core.models.config import ConfigNode
from dbt_charts.core.render import renderer
from dbt_charts.core.render.geo import loader
from dbt_charts.core.render.geo.loader import geometry_fetcher_scope

from .._engine_render import render_chart_result
from .._one_chart_board import chart_svg, render_chart_board

_FETCHED = "https://example.test/fake-geo-source.json"


def _geoshape(source: str) -> dict[str, str]:
    return {"type": "geoshape", "geo_source": source, "projection": "mercator"}


def _topology(tag: str) -> bytes:
    """A one-square topology, made unique by *tag* in its feature id."""
    return json.dumps(
        {
            "type": "Topology",
            "arcs": [[[0, 0], [10, 0], [0, 10], [-10, 0], [0, -10]]],
            "objects": {
                "features": {
                    "type": "GeometryCollection",
                    "geometries": [{"type": "Polygon", "arcs": [[0]], "id": tag}],
                }
            },
        }
    ).encode()


def test_bundled_map_is_decoded_once() -> None:
    chart = _geoshape("us-states")
    first = chart_svg(chart)
    decodes = _engine.geometry_decodes()

    assert chart_svg(chart) == first
    assert _engine.geometry_decodes() == decodes


def test_fetched_map_is_decoded_once_per_distinct_content() -> None:
    chart = _geoshape(_FETCHED)
    body = _topology(uuid.uuid4().hex)
    start = _engine.geometry_decodes()
    with geometry_fetcher_scope(lambda url: body):
        first = chart_svg(chart)
        assert chart_svg(chart) == first
    assert _engine.geometry_decodes() == start + 1

    with geometry_fetcher_scope(lambda url: _topology(uuid.uuid4().hex)):
        chart_svg(chart)
    assert _engine.geometry_decodes() == start + 2


def test_a_fetched_document_that_is_not_json_fails_the_render_by_name() -> None:
    with geometry_fetcher_scope(lambda url: b"not json"):
        result = render_chart_board(_geoshape(_FETCHED))

    assert result.chart_errors == []
    error = result.board_error
    assert error is not None
    assert error.code == "ERR-GEO-SOURCE-UNAVAILABLE"
    assert re.search(f"{_FETCHED}.*not valid JSON", error.message)


def test_a_fetched_basemap_that_is_not_json_names_the_authored_source(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    registry = ConfigNode.model_validate(
        {
            "remote-city": {
                "url": _FETCHED,
                "format": "json",
                "property": "features",
                "key": "properties.name",
                "key_format": "string",
                "key_examples": ["A"],
            }
        }
    )
    registered = SimpleNamespace(geo_sources=registry)
    monkeypatch.setattr(renderer, "get_geo_sources", lambda project: registry)
    monkeypatch.setattr(loader, "get_config", lambda: registered)
    chart = {
        "type": "point_map",
        "latitude": "lat",
        "longitude": "lon",
        "projection": "mercator",
        "geo_source": "remote-city",
    }
    with geometry_fetcher_scope(lambda url: b"not json"):
        result = render_chart_result(chart, [{"lat": 40.7, "lon": -74.0}])

    assert result.chart_errors == []
    error = result.board_error
    assert error is not None
    assert error.code == "ERR-GEO-SOURCE-UNAVAILABLE"
    assert "remote-city" in error.message
    assert "https://" not in error.message
