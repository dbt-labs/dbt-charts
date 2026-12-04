"""Tests for the Inter default typography rollout."""

from __future__ import annotations

import io

from PIL import Image, ImageChops

from dbt_charts.core.config import reset_config
from dbt_charts.core.render.converters.pdf import to_pdf
from dbt_charts.core.render.converters.png import to_png


def setup_function() -> None:
    """Reset config before each test."""
    reset_config()


def teardown_function() -> None:
    """Reset config after each test."""
    reset_config()


def test_svg_exports_to_pdf_and_png_with_inter() -> None:
    svg = (
        '<svg xmlns="http://www.w3.org/2000/svg" width="200" height="50">'
        '<text x="10" y="30" font-family="Inter" font-size="20">12345</text>'
        "</svg>"
    )
    pdf = to_pdf(svg)
    png = to_png(svg)
    assert png[:4] == b"\x89PNG", f"Expected PNG magic bytes, got {png[:4]!r}"
    assert pdf[:4] == b"%PDF", f"Expected PDF magic bytes, got {pdf[:4]!r}"


def test_png_export_renders_visible_text_for_inter_via_vl_convert_boundary_fix() -> (
    None
):
    svg = (
        '<svg xmlns="http://www.w3.org/2000/svg" width="220" height="60">'
        '<rect width="100%" height="100%" fill="white"/>'
        '<text x="10" y="38" font-family="Inter" font-size="24">Visible</text>'
        "</svg>"
    )

    png = to_png(svg)
    image = Image.open(io.BytesIO(png)).convert("RGB")
    blank = Image.new("RGB", image.size, (255, 255, 255))
    non_white_pixels = ImageChops.difference(image, blank).getbbox()

    assert non_white_pixels is not None
