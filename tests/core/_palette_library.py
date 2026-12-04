"""Shipped palette colors for tests: the engine's library, and the scaffold ladders' data files."""

from __future__ import annotations

import yaml

from dbt_charts.core.engine.style_facts import palette_library

from .._paths import DBT_CHARTS_PKG_DIR


def palette_stops(name: str) -> list[str]:
    """The stops of the shipped palette *name*; raises if the library has none."""
    for family in palette_library():
        for palette in family["palettes"]:
            if palette["name"] == name:
                return palette["stops"]
    raise ValueError(f"no shipped palette named {name!r}")


def scaffold_step(name: str, step: int) -> str:
    """The hex at 1-indexed *step* of the scaffold ladder *name* (`dbt-grays`)."""
    path = DBT_CHARTS_PKG_DIR / "core" / "defaults" / "palettes" / "scaffold"
    colors = yaml.safe_load((path / f"{name}.yml").read_text(encoding="utf-8"))[
        "colors"
    ]
    return colors[step - 1]
