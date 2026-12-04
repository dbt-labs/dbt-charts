"""The part of a rendered one-chart board that is the chart itself, without the board's
own chrome (the `<style>` font blocks, the footer, the data-as-of line)."""

from xml.etree import ElementTree

_SVG = "http://www.w3.org/2000/svg"
ElementTree.register_namespace("", _SVG)


def chart_element(svg: str, chart_id: str = "c") -> ElementTree.Element:
    """The element of the chart `chart_id` in the board `svg`."""
    return next(
        node
        for node in ElementTree.fromstring(svg).iter()
        if node.get("data-chart-id") == chart_id
    )


def chart_markup(svg: str, chart_id: str = "c") -> str:
    """The markup of the chart `chart_id` in the board `svg`."""
    return ElementTree.tostring(chart_element(svg, chart_id), encoding="unicode")
