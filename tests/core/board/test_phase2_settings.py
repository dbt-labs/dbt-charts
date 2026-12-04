"""Phase 2: Settings/Board split — failing tests first.

TDD: these must fail before implementation, then pass after.
"""

from __future__ import annotations

from collections.abc import Callable

import pytest
from pydantic import ValidationError

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.config import reset_config


@pytest.fixture(autouse=True)
def _reset():
    reset_config()
    yield
    reset_config()


# ---------------------------------------------------------------------------
# Test 1 — load_settings rejects style: in dbt_charts.yml
# ---------------------------------------------------------------------------


def test_settings_rejects_style_key_in_dbt_charts_yml(
    tmp_path, local_project: Callable[..., FilesystemProject]
):
    """dbt_charts.yml: style: {...} must raise ValidationError pointing to charts/meta.yml."""
    (tmp_path / "dbt_charts.yml").write_text("style:\n  frame:\n    width: 700\n")
    (tmp_path / "charts").mkdir()

    project = local_project(tmp_path)

    from dbt_charts.core.config import load_config

    with pytest.raises(ValidationError):
        load_config(project)


# ---------------------------------------------------------------------------
# Test 2 — dbt_charts.yml: theme: is no longer accepted (extra field, raises)
# ---------------------------------------------------------------------------


def test_dbt_charts_yml_theme_key_raises_validation_error(
    tmp_path, local_project: Callable[..., FilesystemProject]
):
    """dbt_charts.yml: theme: was removed — project theme lives in charts/meta.yml: extends:.
    load_config raises pydantic ValidationError (extra inputs are not permitted)."""
    from pydantic import ValidationError

    (tmp_path / "dbt_charts.yml").write_text("theme: paper\n")

    project = local_project(tmp_path)

    from dbt_charts.core.config import load_config, reset_config

    reset_config()
    try:
        with pytest.raises(ValidationError):
            load_config(project)
    finally:
        reset_config()
