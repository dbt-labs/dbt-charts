"""The `dbt_charts.yml` reference renders the models `execution:` and `sources:` validate."""

from __future__ import annotations

import re
from typing import get_args

import pytest

from dbt_charts.core.board_grammar import board_reference
from dbt_charts.core.models.cache import CachePatch
from dbt_charts.core.models.config import ExecutionConfig
from dbt_charts.core.models.config_reference import project_config_reference
from dbt_charts.core.sources.models import MetricFlowConfig, SourceConfig

ANCHOR = re.compile(r'<a id="([^"]+)"></a>')


def test_execution_section_lists_every_field_as_optional() -> None:
    section = project_config_reference().split('<a id="executionconfig"></a>')[1]
    section = section.split("<a id=", 1)[0]
    for key in ExecutionConfig.model_fields:
        assert f"| `{key}` |" in section
    assert "**Required**" not in section


def test_source_section_splits_required_from_optional() -> None:
    section = project_config_reference().split('<a id="bigquerysourceconfig"></a>')[1]
    section = section.split("<a id=", 1)[0]
    required, optional = section.split("**Optional**")
    assert '| `type` | const: "bigquery" |' in required
    assert "| `project` |" in required
    assert "| `location` |" in optional
    assert (
        "| `metricflow` | str \\| [MetricFlowConfig](#metricflowconfig) |" in optional
    )


@pytest.mark.parametrize("member", get_args(SourceConfig), ids=lambda m: m.__name__)
def test_every_source_config_member_has_a_section(member: type) -> None:
    assert f"## {member.__name__}\n" in project_config_reference()


def test_nested_models_are_documented() -> None:
    assert f"## {MetricFlowConfig.__name__}\n" in project_config_reference()


def test_links_resolve_in_the_page_the_docs_build_joins() -> None:
    page = board_reference() + "\n\n" + project_config_reference()
    anchors = ANCHOR.findall(page)
    assert len(anchors) == len(set(anchors))
    links = set(re.findall(r"\]\(#([^)]+)\)", page))
    assert links <= set(anchors)


def test_board_models_are_linked_not_repeated() -> None:
    assert '<a id="cachepatch"></a>' not in project_config_reference()
    assert "[CachePatch](#cachepatch)" in project_config_reference()


def test_a_linked_board_model_has_the_keys_the_config_authors() -> None:
    """The board reference owns the section; the config's Pydantic model is the
    other copy of the same keys, so the link claims a parity this test holds."""
    owned = {
        name
        for name in re.findall(r"\]\(#([^)]+)\)", project_config_reference())
        if f'<a id="{name}"></a>' in board_reference()
    }
    assert owned == {"cachepatch"}
    section = board_reference().split('<a id="cachepatch"></a>')[1]
    section = section.split("<a id=", 1)[0]
    documented = set(re.findall(r"^\| `(\w+)` \|", section, re.MULTILINE))
    authorable = {
        name
        for name, field in CachePatch.model_fields.items()
        if not (
            isinstance(field.json_schema_extra, dict)
            and field.json_schema_extra.get("internal")
        )
    }
    assert documented == authorable


def test_reference_is_deterministic() -> None:
    first = project_config_reference()
    project_config_reference.cache_clear()
    assert project_config_reference() == first
