"""`type: http` queries and `http` sources were removed; old content fails loudly.

A board that still names one must say what happened and what to use instead,
not surface a generic union-tag error, and never lose the query silently (its
charts would then point at nothing).
"""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.config import load_project_sources
from dbt_charts.core.errors import CompilationError
from dbt_charts.core.sources.models import parse_source_config

_REPLACEMENT = "Load the data into your warehouse"


def _board_yaml(query_body: str) -> str:
    return f"""\
title: test
source: _test
queries:
  q:
{query_body}
rows: []
"""


_IMPORTED_HTTP_QUERIES = (
    pytest.param(
        "  api:\n    type: http\n    url: https://api.example.com/data\n",
        id="typed",
    ),
    pytest.param(
        "  api:\n    url: https://api.example.com/data\n", id="inferred_from_url"
    ),
)


def test_an_http_source_names_the_replacement() -> None:
    with pytest.raises(ValueError, match="`type: http` sources were removed") as exc:
        parse_source_config({"type": "http", "url": "https://example.com"})

    assert _REPLACEMENT in str(exc.value)
    assert "CSV, JSON or Parquet file source" in str(exc.value)


def test_an_http_source_in_the_project_config_is_a_source_config_error(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  api:\n    type: http\n    url: https://example.com\n"
    )

    with pytest.raises(CompilationError) as exc:
        load_project_sources(local_project(tmp_path))

    assert exc.value.code is not None
    assert exc.value.code.code == "ERR-SOURCE-CONFIG-INVALID"
    assert "`type: http` sources were removed" in str(exc.value)
    assert "api" in str(exc.value)
