"""Shared helpers for the callout style-dedup tests: a constrained CSS resolver
that answers "which color actually wins" instead of the weaker "does this
substring appear somewhere" a markdown class-scope cascade collision can pass by accident.
"""

from __future__ import annotations

import re
import xml.etree.ElementTree as ET

from ..._one_chart_board import chart_svg


def _local(tag: str) -> str:
    return tag.rsplit("}", 1)[-1]


def compute_svg_text_fills(svg: str) -> dict[str, str]:
    """Resolve the winning `fill` for every <text> element in `svg`, keyed by
    its own direct text content.

    Not a general CSS engine -- every rule the callout engine emits is a single-class
    selector already unique to its own declaration (content-addressed class
    renaming), and the one exception in these tests -- a hand-written
    stand-in for render/prose.py's bare `.md-text` rule -- is also a single
    class selector. So resolving "which rule applies to this element" needs
    nothing beyond a direct lookup of the element's own `class` attribute: no
    ancestor walk, no specificity, no source-order tiebreak.
    """
    rules: dict[str, str] = {}
    for style_match in re.finditer(r"<style>(.*?)</style>", svg, re.DOTALL):
        for line in style_match.group(1).splitlines():
            line = line.strip()
            if not line or "{" not in line:
                continue
            selector, _, rest = line.partition("{")
            decl = rest.rstrip("}").strip()
            rules[selector.strip().lstrip(".")] = decl

    root = ET.fromstring(
        svg if svg.lstrip().startswith("<svg") else f"<svg>{svg}</svg>"
    )

    results: dict[str, str] = {}
    for el in root.iter():
        if _local(el.tag) != "text":
            continue
        text_content = (el.text or "").strip()
        if not text_content:
            continue
        for cls in (el.get("class") or "").split():
            decl = rules.get(cls)
            if decl is None:
                continue
            fill_match = re.search(r"fill:\s*([^;]+)", decl)
            if fill_match:
                results[text_content] = fill_match.group(1).strip()
    return results


def tone_colors(tone: str) -> tuple[str, str, str, str]:
    """The (bg, border, title ink, message ink) an otherwise-unstyled `tone` callout paints."""
    svg = chart_svg(
        {
            "type": "callout",
            "title": "Status",
            "message": "Details",
            "style": {"tone": tone},
        }
    )
    background, border = re.findall(
        r'fill="(#[0-9a-fA-F]{6})" stroke="(#[0-9a-fA-F]{6})"', svg
    )[-1]
    fills = compute_svg_text_fills(svg)
    return background, border, fills["Status"], fills["Details"]
