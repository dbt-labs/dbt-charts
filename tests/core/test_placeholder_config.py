"""Tests for placeholder config living under style.placeholder.

Placeholder is a visual/authorable style (overlay text, colors, font, opacity),
so it lives in the theme under `style.placeholder` — not as a top-level engine
config block. Color nests inside `overlay.font.color`.
"""

from dbt_charts.core.config import get_config, reset_config


def setup_function() -> None:
    reset_config()


def teardown_function() -> None:
    reset_config()


def test_placeholder_not_at_top_level():
    """Top-level config.placeholder is gone — single home under style.placeholder."""
    cfg = get_config()
    assert "placeholder" not in dict(cfg)


def test_get_placeholder_config_getter_is_removed():
    """The top-level narrow getter was dropped — callers read style.placeholder."""
    from dbt_charts.core import config as config_module

    assert not hasattr(config_module, "get_placeholder_config")
