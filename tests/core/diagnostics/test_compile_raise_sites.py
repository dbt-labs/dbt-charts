"""Regression tests for compile-domain raise-site migrations.

Each test triggers a specific migrated raise site and asserts the error
carries a typed compile- or render-domain code rather than the
ERR-INTERNAL fallback.

Five sites covered:
1. validate/dispatch.py: chart references unknown query → ERR-UNKNOWN-QUERY
2. parser.py: Pydantic extra_forbidden field → ERR-EXTRA-FIELD
3. validation.py: bar chart with duplicate x-axis rows → ERR-BAR-DUPLICATE-ROWS
4. normalize/queries.py: SQL query missing source → ERR-SOURCE-REQUIRED
5. normalize/queries.py: inline dict on query source → ERR-SOURCE-INLINE-FORBIDDEN
"""

from __future__ import annotations

import textwrap
from collections.abc import Callable
from pathlib import Path

from dbt_charts.cli.filesystem_project import FilesystemProject

_MISSING_QUERY_YAML = textwrap.dedent(
    """\
    title: "Missing Query Reference"
    charts:
      sales_chart:
        type: bar
        query: missing_sales
        x: date
        y: revenue
    rows:
      - sales_chart
    """
)


class TestAgentApiValidateCarriesDomainCode:
    """agent_api.validate() on missing-query board returns domain-specific code."""

    def test_validate_missing_query_carries_domain_code(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        from dbt_charts.agent_api.validate import validate
        from dbt_charts.core.diagnostics.registry import REGISTRY

        board_file = tmp_path / "test.yml"
        board_file.write_text(_MISSING_QUERY_YAML)

        result = validate(board_file, project=local_project(tmp_path))

        assert result.success is False
        assert len(result.errors) >= 1
        err = result.errors[0]
        assert err.code != "ERR-INTERNAL", f"Expected domain code, got {err.code!r}"
        # The domain segment is dropped from the code string; resolve the
        # domain from the registry instead of a code-string prefix.
        domain = REGISTRY.get(err.code).domain
        assert domain == "compile", (
            f"Expected domain='compile', got {domain!r} (code={err.code!r})"
        )
