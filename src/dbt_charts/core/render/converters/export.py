"""SVG to raster export: the one path every host takes to PNG and PDF.

Stage: RENDER
"""

from __future__ import annotations

from typing import Literal

from dbt_charts.core.config import get_rendering_config
from dbt_charts.core.render.converters.pdf import to_pdf
from dbt_charts.core.render.converters.png import to_png
from dbt_charts.core.render.svg_utils import strip_pagination_chrome


def export_svg(
    svg: str, fmt: Literal["png", "pdf"], scale: float | None = None
) -> bytes:
    """*svg* as PNG or PDF bytes, with the pagination chrome a raster cannot run.

    *scale* is the PNG scale; the configured one when ``None``.
    """
    svg = strip_pagination_chrome(svg)
    if fmt == "png":
        return to_png(svg, get_rendering_config().png.scale if scale is None else scale)
    return to_pdf(svg)
