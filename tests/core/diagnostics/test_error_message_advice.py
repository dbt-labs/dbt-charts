"""Error and warning text gives advice that works and lives where agents read it.

`Diagnostic` serializes message, fix and hint; a code's `doc` is never sent. So a
next step must be in the message or `fix`, and every file, key and flag a fix
names must exist.
"""

from __future__ import annotations

import pytest

from dbt_charts.core.diagnostics import build_diagnostic
from dbt_charts.core.diagnostics.codes_compile import WARN_HTML_POLICY_CAPPED
from dbt_charts.core.diagnostics.codes_render import (
    ERR_ENGINE_REFUSED,
    ERR_LAYERED_NO_PALETTE,
    WARN_PALETTE_UNSUPPORTED,
)
from dbt_charts.core.diagnostics.registry import REGISTRY
from dbt_charts.core.errors import CompilationError, ParseError

from ..._paths import DBT_CHARTS_PKG_DIR

SRC = DBT_CHARTS_PKG_DIR


def test_engine_refused_says_retrying_the_same_yaml_fails() -> None:
    err = ParseError.from_code(ERR_ENGINE_REFUSED, message="stacked foo")
    diagnostic = build_diagnostic(err)
    assert "retrying the same YAML fails the same way" in diagnostic.message
    assert diagnostic.message.endswith("stacked foo")
    assert "same YAML" in diagnostic.message
    assert diagnostic.fix


@pytest.mark.parametrize(
    "code",
    [
        "ERR-WAREHOUSE-CONNECTION",
        "ERR-ENGINE-REFUSED",
        "ERR-WAREHOUSE-RESULT-WARNING",
        "ERR-RESULT-COLUMN-TYPE",
        "ERR-RESULT-NO-TYPE-READER",
        "ERR-DBT-PROFILE-UNRESOLVED",
        "ERR-LAYERED-NO-PALETTE",
    ],
)
def test_next_step_is_in_fix_not_only_doc(code: str) -> None:
    assert REGISTRY.get(code).fix_template


def test_layered_no_palette_names_chart_and_palette_key() -> None:
    err = CompilationError.from_code(ERR_LAYERED_NO_PALETTE, chart_id="revenue")
    diagnostic = build_diagnostic(err)
    assert "revenue" in diagnostic.message
    assert diagnostic.fix is not None
    assert "style.palette" in diagnostic.fix


def test_html_policy_fix_names_the_real_config_key() -> None:
    fix = WARN_HTML_POLICY_CAPPED.fix_template
    assert "markdown.html_policy_ceiling" not in fix
    assert "html_policy_ceiling" in fix


def test_palette_fixes_do_not_link_a_missing_guide() -> None:
    assert (
        "docs/guides/palette-resolver.md" not in WARN_PALETTE_UNSUPPORTED.fix_template
    )


def test_no_message_sends_users_to_repo_tests_or_a_nonexistent_flag() -> None:
    loader = (SRC / "core/execute/backends/dbt_macro_loader.py").read_text()
    assert "test_dbt_macro_loader.py" not in loader
    assert (
        "--model" not in (SRC / "ai/llm.py").read_text().split("def create_client")[1]
    )
