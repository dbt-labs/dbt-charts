"""The geo sources the engine's board draw is sent."""

from __future__ import annotations

import json
from types import SimpleNamespace

import pytest

from dbt_charts import _engine
from dbt_charts.core.config import get_config
from dbt_charts.core.diagnostics.chart_data import ChartDataError
from dbt_charts.core.diagnostics.codes import ERR_GEO_SOURCE_UNAVAILABLE
from dbt_charts.core.models.config import ConfigNode
from dbt_charts.core.render.geo import sources
from dbt_charts.core.render.geo.loader import geometry_fetcher_scope
from dbt_charts.core.render.geo.sources import geo_wire


def geo_descriptor(source: str) -> dict[str, object]:
    registry = json.dumps(get_config().geo_sources.to_plain_dict())
    return json.loads(_engine.resolve_geo_source(registry, source))


def test_a_board_without_maps_sends_no_geo() -> None:
    assert geo_wire({}, set()) == ("{}", {})


def test_the_wire_keys_a_source_by_the_name_a_chart_authors_and_carries_its_document() -> (
    None
):
    text, failures = geo_wire(
        {"a": "us-states", "b": "us-states", "c": "bundled:world-110m.json"}, set()
    )
    wire = json.loads(text)
    assert failures == {}
    assert list(wire) == ["us-states", "bundled:world-110m.json"]
    assert json.loads(wire["us-states"]["document"])["type"] == "Topology"


def test_an_unloadable_source_is_left_out_and_fails_each_chart_naming_it() -> None:
    def fetch(url: str) -> bytes:
        if "none" in url:
            raise OSError("connection refused")
        return b'{"type":"Topology","objects":{},"arcs":[]}'

    sources = {
        "a": "https://example.test/none.json",
        "b": "https://example.test/none.json",
        "c": "https://example.test/ok.json",
    }
    with geometry_fetcher_scope(fetch):
        text, failures = geo_wire(sources, set())
    assert list(json.loads(text)) == ["https://example.test/ok.json"]
    assert set(failures) == {"a", "b"}
    for error in failures.values():
        assert isinstance(error, ChartDataError)
        assert error.code == ERR_GEO_SOURCE_UNAVAILABLE


def test_a_chart_that_already_failed_loads_nothing() -> None:
    def fetch(url: str) -> bytes:
        raise AssertionError("fetched")

    with geometry_fetcher_scope(fetch):
        text, failures = geo_wire({"a": "https://example.test/x.json"}, {"a"})
    assert (text, failures) == ("{}", {})


def test_a_registry_entry_the_engine_cannot_read_fails_each_chart_naming_it(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    registry = ConfigNode.model_validate(
        {"mine": {"url": "bundled:us-10m.json", "format": "shp"}}
    )
    monkeypatch.setattr(
        sources, "get_config", lambda: SimpleNamespace(geo_sources=registry)
    )
    with pytest.raises(ValueError, match="mine"):
        geo_descriptor("mine")
    text, failures = geo_wire({"a": "mine"}, set())
    assert text == "{}"
    assert failures["a"].code == ERR_GEO_SOURCE_UNAVAILABLE


def test_an_unregistered_name_that_is_no_url_fails_the_chart_naming_it() -> None:
    text, failures = geo_wire({"a": "nowhere"}, set())
    assert text == "{}"
    assert failures["a"].code == ERR_GEO_SOURCE_UNAVAILABLE


def test_a_registry_name_describes_its_entry_with_its_projection_name() -> None:
    assert geo_descriptor("us-states") == {
        "url": "bundled:us-10m.json",
        "format_type": "topojson",
        "feature": "states",
        "property": None,
        "join_key": "id",
        "key_format": "numeric",
        "key_examples": ["6", "48", "36"],
        "source_name": "us-states",
        "projection": "albersUsa",
    }


def test_a_registry_projection_block_is_its_plain_mapping() -> None:
    projection = geo_descriptor("sf-neighborhoods")["projection"]
    assert isinstance(projection, dict)
    assert projection["type"] == "mercator"
    assert projection["scale"] == 80000


def test_a_raw_url_is_a_topojson_features_source_with_no_name_or_projection() -> None:
    assert geo_descriptor("bundled:world-110m.json") == {
        "url": "bundled:world-110m.json",
        "format_type": "topojson",
        "feature": "features",
        "property": None,
        "join_key": "id",
        "key_format": "",
        "key_examples": [],
        "source_name": "",
        "projection": None,
    }
