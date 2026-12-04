"""Helpers for reading canonical shipped chart defaults in tests."""

from functools import cache

import yaml

from dbt_charts.core.config import SHIPPED_DEFAULT_THEME_NAME, _default_config_path


@cache
def _shipped_default_config() -> dict:
    """Return the canonical built-in default config document."""
    with _default_config_path.open("r", encoding="utf-8") as fh:
        return yaml.safe_load(fh)


def shipped_default_theme_name() -> str:
    """Return the built-in default theme name.

    The default theme is a module constant in config.py (not a default_config.yml
    field). This helper returns that constant so tests stay in sync with what
    the runtime reports.
    """
    return SHIPPED_DEFAULT_THEME_NAME
