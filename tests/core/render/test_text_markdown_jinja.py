from __future__ import annotations

from xml.etree import ElementTree

from .._svg_render import render_board_svg_result

_BOARD = """
variables:
  segment:
    default: Enterprise
text: |
  Current segment: **{{ segment }}**

  ```yaml
  text: "{{ segment }}"
  ```
"""


def test_text_jinja_resolution_skips_markdown_code_fences() -> None:
    result = render_board_svg_result(_BOARD)
    assert result.board_error is None and isinstance(result.output, str)
    text_content = "".join(ElementTree.fromstring(result.output).itertext())

    assert "Current segment:" in text_content
    assert "Enterprise" in text_content
    assert "{{ segment }}" in text_content
    assert 'text: "Enterprise"' not in text_content
