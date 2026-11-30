"""The geo-source descriptor baked for the engine: the registry law without a chart's override."""

from __future__ import annotations

from dbt_charts.core.compile.config import get_config
from dbt_charts.core.compile.models.config import ConfigNode
from dbt_charts.core.compile.resolve.chart.geo import _geo_source_descriptor


def _registered(name: str) -> dict[str, object]:
    return _geo_source_descriptor(name, get_config().geo_sources.get(name))


def test_a_registry_name_describes_its_entry_with_its_projection_name() -> None:
    assert _registered("us-states") == {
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
    projection = _registered("sf-neighborhoods")["projection"]
    assert isinstance(projection, dict)
    assert projection["type"] == "mercator"
    assert projection["scale"] == 80000


def test_a_raw_url_is_a_topojson_features_source_with_no_name_or_projection() -> None:
    assert _geo_source_descriptor("bundled:world-110m.json", None) == {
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


def test_a_registry_projection_that_does_not_validate_is_left_out() -> None:
    malformed = ConfigNode.model_validate(
        {"url": "bundled:us-10m.json", "projection": "robinson"}
    )
    assert _geo_source_descriptor("mine", malformed)["projection"] is None
