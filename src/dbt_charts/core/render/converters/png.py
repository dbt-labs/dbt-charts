"""PNG format conversion.

Stage: RENDER
Purpose: Convert SVG output to PNG with the engine's rasterizer.
"""

from __future__ import annotations

from dbt_charts import _engine
from dbt_charts.core.diagnostics.codes_render import ERR_FORMAT_CONVERSION_FAILED
from dbt_charts.core.fonts import get_fonts_dir
from dbt_charts.core.render.errors import FormatError


def to_png(svg_content: str, scale: float = 1.0) -> bytes:
    """Convert SVG to PNG.

    Args:
        svg_content: SVG string to convert
        scale: Scale factor for the output image; the engine snaps it to a quarter
            step when the SVG carries a pattern fill (tile edges must land on whole
            device pixels)

    Returns:
        PNG image as bytes

    Raises:
        FormatError: If conversion fails
    """
    try:
        return _engine.svg_to_png(svg_content, scale, get_fonts_dir())
    except ValueError as e:
        raise FormatError.from_code(
            ERR_FORMAT_CONVERSION_FAILED,
            format="png",
            detail=str(e),
            alt_formats="HTML",
        ) from e
