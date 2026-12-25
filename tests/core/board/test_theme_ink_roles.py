"""Every theme states its muted and accent inks once, as the roles of those names."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import pytest
import yaml

import dbt_charts.core.defaults.themes as themes
from dbt_charts.core.engine.style_facts import theme_style
from dbt_charts.core.utils import YAML_LOADER

THEMES = ("stark", "clarity", "paper", "vivid", "neon", "inkwell")


def _theme_doc(theme: str) -> dict[str, Any]:
    path = Path(next(iter(themes.__path__))) / f"{theme}.yaml"
    return yaml.load(path.read_text(), Loader=YAML_LOADER)


def _style(theme: str) -> dict[str, Any]:
    return _theme_doc(theme)["style"]


def _folded_roles(theme: str) -> dict[str, Any]:
    doc = _theme_doc(theme)
    extends = doc.get("extends")
    parents = [extends] if isinstance(extends, str) else (extends or [])
    roles: dict[str, Any] = {}
    for parent in parents:
        roles.update(_folded_roles(parent))
    roles.update(doc.get("style", {}).get("roles", {}))
    return roles


def test_base_accent_names_its_role() -> None:
    assert _style("_base")["accent"] == "accent"


def test_base_secondary_font_names_the_muted_role() -> None:
    assert _style("_base")["fonts"]["secondary"]["color"] == "muted"


@pytest.mark.parametrize("theme", THEMES)
@pytest.mark.parametrize("ink", ["muted", "accent"])
def test_a_theme_rebinds_the_role_not_the_root_key(theme: str, ink: str) -> None:
    assert ink not in _style(theme)


@pytest.mark.parametrize("theme", THEMES)
def test_every_theme_binds_its_muted_ink(theme: str) -> None:
    assert "muted" in _folded_roles(theme)


def _weights(node: object, path: str) -> list[tuple[str, int]]:
    if not isinstance(node, dict):
        return []
    found = []
    for key, value in node.items():
        here = f"{path}{key}"
        weight_key = (
            key == "weight" or key.endswith("_weight") or key.startswith("weight_")
        )
        if weight_key and not isinstance(value, dict) and value is not None:
            found.append((here, int(float(value))))
        found += _weights(value, f"{here}.")
    return found


def test_inkwell_prints_text_in_two_weights() -> None:
    other = {
        path: weight
        for path, weight in _weights(theme_style("inkwell"), "")
        if weight not in (500, 600)
    }
    assert not other


def test_inkwell_narrow_cards_keep_the_title_weights() -> None:
    style = theme_style("inkwell")
    for title in (style["title"], style["charts"]["title"]):
        assert title["compact_weight"] == title["font"]["weight"]
