"""Chart rendering subpackage.

Holds the orchestration that hands every chart family to the Rust engine.
"""

from __future__ import annotations

from dbt_charts.core.render.utils import slug_to_text

__all__ = ["slug_to_text"]
