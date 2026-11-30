"""The geo sources the engine's whole-board route is sent."""

from __future__ import annotations

import json

from dbt_charts.core.compile.models.chart.resolved import ResolvedGeoshapeChart
from dbt_charts.core.diagnostics.chart_data import ChartDataError
from dbt_charts.core.diagnostics.codes_render import ERR_GEO_SOURCE_UNAVAILABLE
from dbt_charts.core.render.engine import geo_wire
from dbt_charts.core.render.geo.loader import geometry_fetcher_scope

_DESCRIPTOR = {
    "format_type": "topojson",
    "feature": "features",
    "property": None,
    "join_key": "id",
    "key_format": "",
    "key_examples": [],
    "source_name": "",
    "projection": None,
}


def _chart(name: str, url: str) -> ResolvedGeoshapeChart:
    return ResolvedGeoshapeChart.model_construct(
        geo_source_name=name,
        geo_url=url,
        engine_geo_source={**_DESCRIPTOR, "url": url},
    )


def test_a_board_without_maps_sends_no_geo() -> None:
    assert geo_wire({}, set()) == ("{}", {})


def test_the_wire_keys_a_source_by_the_name_a_chart_authors_and_carries_its_document() -> (
    None
):
    named = _chart("us-states", "bundled:us-10m.json")
    raw = _chart("", "bundled:world-110m.json")
    text, failures = geo_wire({"a": named, "b": named, "c": raw}, set())
    wire = json.loads(text)
    assert failures == {}
    assert list(wire) == ["us-states", "bundled:world-110m.json"]
    assert json.loads(wire["us-states"]["document"])["type"] == "Topology"


def test_an_unloadable_source_is_left_out_and_fails_each_chart_naming_it() -> None:
    def fetch(url: str) -> bytes:
        if "none" in url:
            raise OSError("connection refused")
        return b'{"type":"Topology","objects":{},"arcs":[]}'

    charts = {
        "a": _chart("", "https://example.test/none.json"),
        "b": _chart("", "https://example.test/none.json"),
        "c": _chart("", "https://example.test/ok.json"),
    }
    with geometry_fetcher_scope(fetch):
        text, failures = geo_wire(charts, set())
    assert list(json.loads(text)) == ["https://example.test/ok.json"]
    assert set(failures) == {"a", "b"}
    for error in failures.values():
        assert isinstance(error, ChartDataError)
        assert error.code == ERR_GEO_SOURCE_UNAVAILABLE


def test_a_chart_that_already_failed_loads_nothing() -> None:
    def fetch(url: str) -> bytes:
        raise AssertionError("fetched")

    with geometry_fetcher_scope(fetch):
        text, failures = geo_wire(
            {"a": _chart("", "https://example.test/x.json")}, {"a"}
        )
    assert (text, failures) == ("{}", {})
