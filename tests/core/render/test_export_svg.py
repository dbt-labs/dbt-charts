"""One SVG-to-raster export path, shared by core render and Cloud."""

from __future__ import annotations

from dbt_charts.core.render.converters import export_svg, to_pdf, to_png
from dbt_charts.core.render.svg_utils import strip_pagination_chrome

_PAGER = '<g class="dbt-paginator"><rect x="2" y="2" width="6" height="6"/></g>'
_SVG = (
    '<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20">'
    f'<rect width="20" height="20" fill="#fff"/>{_PAGER}</svg>'
)


def test_png_export_strips_the_paginator() -> None:
    assert export_svg(_SVG, "png") == to_png(strip_pagination_chrome(_SVG))
    assert export_svg(_SVG, "png") != to_png(_SVG)


def test_pdf_export_strips_the_paginator() -> None:
    assert export_svg(_SVG, "pdf") == to_pdf(strip_pagination_chrome(_SVG))


def test_png_scale_is_the_argument_when_given() -> None:
    assert export_svg(_SVG, "png", scale=2.0) == to_png(
        strip_pagination_chrome(_SVG), 2.0
    )
