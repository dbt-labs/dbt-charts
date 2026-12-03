"""PDF format conversion.

Stage: RENDER
Purpose: Convert SVG output to PDF with the engine's exporter.
"""

from __future__ import annotations

from dbt_charts import _engine
from dbt_charts.core.diagnostics.codes_render import ERR_FORMAT_CONVERSION_FAILED
from dbt_charts.core.fonts import get_fonts_dir
from dbt_charts.core.render.errors import FormatError


def to_pdf(svg_content: str) -> bytes:
    """Convert SVG to PDF with selectable text.

    Args:
        svg_content: SVG string to convert

    Returns:
        PDF document as bytes

    Raises:
        FormatError: If conversion fails
    """
    try:
        return _engine.svg_to_pdf(svg_content, get_fonts_dir())
    except ValueError as e:
        raise FormatError.from_code(
            ERR_FORMAT_CONVERSION_FAILED,
            format="pdf",
            detail=str(e),
            alt_formats="PNG or HTML",
        ) from e
