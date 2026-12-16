"""Tests for the board-level html_policy field.

When html_policy is set on a board, the body text rendering is governed by the
tier:
- "none" (default): HTML in text is escaped / rendered as plain markdown.
- "safe_subset": fails closed — no foreignObject.
- "trusted_raw": HTML in text IS rendered via foreignObject (the
  engine's raw-HTML path), sanitized by ammonia. TRUSTED-CONTENT ONLY.

Covers:
- html_policy="none" (default): HTML in text is NOT rendered via foreignObject.
- html_policy="safe_subset": HTML in text is NOT rendered via foreignObject
  (fail-closed).
- html_policy="trusted_raw": HTML in text IS rendered via foreignObject.
- Reflected-XSS regression: a viewer-controlled variable interpolated on its
  own line does not produce event handlers in rendered output.
- Ceiling render: DCT_HTML_POLICY_CEILING=safe_subset prevents foreignObject
  even when the board explicitly requests trusted_raw.
"""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

import pytest

from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.project import Project

from ..._run import Run


def _render_svg(
    board_yaml: str,
    tmp_path: object,
    local_project: Callable[..., Project],
    variables: dict[str, str] | None = None,
) -> str:
    """Plan board_yaml, render to SVG, and return the SVG string."""
    assert isinstance(tmp_path, Path)
    run = Run(
        board_yaml,
        env=build_exec_env(local_project(tmp_path)),
        variables=variables,
    )
    output = run.render(format="svg", variables=variables).output
    assert isinstance(output, str)
    return output


_HTML_TEXT = '<div style="display:flex">hello</div>'

_BOARD_DEFAULT = f"""\
title: Test
text: |
  {_HTML_TEXT}
"""

_BOARD_NONE = f"""\
title: Test
html_policy: "none"
text: |
  {_HTML_TEXT}
"""

_BOARD_SAFE_SUBSET = f"""\
title: Test
html_policy: "safe_subset"
text: |
  {_HTML_TEXT}
"""

_BOARD_TRUSTED_RAW = f"""\
title: Test
html_policy: "trusted_raw"
text: |
  {_HTML_TEXT}
"""

# XSS payload that would execute if onerror is not stripped.  Placed on its own
# line so the markdown parser's HTML-block detector (line starts with "<") routes it
# through the raw-HTML sanitizer rather than escaping it as plain paragraph text.
_XSS_PAYLOAD = "<img src=x onerror=alert(1)>"

_BOARD_VAR_TRUSTED_RAW = """\
title: Test
html_policy: "trusted_raw"
text: |
  {{ xss_var }}
"""

_BOARD_VAR_SAFE_SUBSET = """\
title: Test
html_policy: "safe_subset"
text: |
  {{ xss_var }}
"""


class TestHtmlPolicyRender:
    def test_policy_none_does_not_produce_foreignobject(
        self, tmp_path: object, local_project: Callable[..., Project]
    ) -> None:
        output = _render_svg(_BOARD_DEFAULT, tmp_path, local_project)
        assert "<foreignObject" not in output

    def test_policy_safe_subset_does_not_produce_foreignobject(
        self, tmp_path: object, local_project: Callable[..., Project]
    ) -> None:
        """safe_subset fails closed — no foreignObject."""
        output = _render_svg(_BOARD_SAFE_SUBSET, tmp_path, local_project)
        assert "<foreignObject" not in output

    def test_policy_trusted_raw_produces_foreignobject(
        self, tmp_path: object, local_project: Callable[..., Project]
    ) -> None:
        output = _render_svg(_BOARD_TRUSTED_RAW, tmp_path, local_project)
        assert "<foreignObject" in output
        assert "<div" in output


_BOARD_ROW_TEXT = f"""\
title: Test
html_policy: "trusted_raw"
rows:
  - text: |
      {_HTML_TEXT}
"""

_BOARD_ROW_TEXT_OVERRIDE = f"""\
title: Test
html_policy: "trusted_raw"
rows:
  - html_policy: "none"
    text: |
      {_HTML_TEXT}
"""

_BOARD_TAB_TEXT = f"""\
title: Test
html_policy: "trusted_raw"
tabs:
  One:
    text: |
      {_HTML_TEXT}
"""

_BOARD_TAB_ROWS_TEXT = f"""\
title: Test
html_policy: "trusted_raw"
tabs:
  One:
    rows:
      - text: |
          {_HTML_TEXT}
"""


class TestHtmlPolicyInheritedByNestedBoards:
    """A layout `- text:` row or tab is a nested board; it inherits the parent's tier."""

    @pytest.mark.parametrize(
        "yaml_", [_BOARD_ROW_TEXT, _BOARD_TAB_TEXT, _BOARD_TAB_ROWS_TEXT]
    )
    def test_nested_text_inherits_trusted_raw(
        self,
        yaml_: str,
        tmp_path: object,
        local_project: Callable[..., Project],
    ) -> None:
        output = _render_svg(yaml_, tmp_path, local_project)
        assert "<foreignObject" in output
        assert "&lt;div" not in output

    def test_nested_authored_policy_wins_over_parent(
        self, tmp_path: object, local_project: Callable[..., Project]
    ) -> None:
        output = _render_svg(_BOARD_ROW_TEXT_OVERRIDE, tmp_path, local_project)
        assert "<foreignObject" not in output
        assert "&lt;div" in output

    def test_ceiling_caps_inherited_policy(
        self,
        tmp_path: object,
        local_project: Callable[..., Project],
        monkeypatch: pytest.MonkeyPatch,
    ) -> None:
        monkeypatch.setenv("DCT_HTML_POLICY_CEILING", "safe_subset")
        output = _render_svg(_BOARD_ROW_TEXT, tmp_path, local_project)
        assert "<foreignObject" not in output


class TestReflectedXssViaBoardVariable:
    """Regression: URL-variable reflected-XSS path is closed by the ammonia sanitizer.

    board_variables_from_query (view_state.py) passes request.GET directly as
    variable values — the viewer controls the variable, not the board author.  A
    board with html_policy above "none" whose body text interpolates a dashboard
    variable on its own line is the attack surface: the resolved value starts with
    "<", which the markdown parser's HTML-block detector parses as a raw HTML block and
    routes through the raw-HTML sanitizer.

    - trusted_raw: the payload reaches the raw-HTML sanitizer, which strips onerror.
    - safe_subset: fails closed — no foreignObject, so the payload never
      reaches the raw-HTML code path.
    """

    def test_trusted_raw_strips_event_handler_from_interpolated_variable(
        self, tmp_path: object, local_project: Callable[..., Project]
    ) -> None:
        """trusted_raw: ammonia sanitizer strips onerror from a viewer-controlled variable."""
        output = _render_svg(
            _BOARD_VAR_TRUSTED_RAW, tmp_path, local_project, {"xss_var": _XSS_PAYLOAD}
        )
        # The payload started a line with "<" — the markdown parser read it as a raw
        # HTML block and routed it through the raw-HTML sanitizer.  foreignObject appears, but the
        # event handler must not survive the ammonia allowlist walk.
        assert "<foreignObject" in output
        assert "onerror" not in output

    def test_safe_subset_excludes_raw_html_from_interpolated_variable(
        self, tmp_path: object, local_project: Callable[..., Project]
    ) -> None:
        """safe_subset: fails closed — no foreignObject, so no raw HTML at all.

        The XSS payload is escaped as SVG display text (safe), not injected as
        HTML.  "onerror" may appear as visible text content in the SVG; what
        matters is that no unescaped <img element and no foreignObject exist.
        """
        output = _render_svg(
            _BOARD_VAR_SAFE_SUBSET, tmp_path, local_project, {"xss_var": _XSS_PAYLOAD}
        )
        assert "<foreignObject" not in output
        # The "<" in <img is HTML-escaped, so the element never appears literally.
        assert "<img" not in output


class TestHtmlPolicyCeilingRender:
    """Regression: ceiling-capped trusted_raw boards produce safe SVG output.

    These confirm the rendered SVG has no <foreignObject> — the ceiling applies
    end-to-end.

    A deployment that pins DCT_HTML_POLICY_CEILING=safe_subset must render
    a board that explicitly requests trusted_raw without any foreignObject.
    """

    def test_ceiling_safe_subset_prevents_foreignobject(
        self,
        tmp_path: object,
        local_project: Callable[..., Project],
        monkeypatch: pytest.MonkeyPatch,
    ) -> None:
        """DCT_HTML_POLICY_CEILING=safe_subset: trusted_raw board has no foreignObject.

        A deployment that pins the ceiling to safe_subset gets fail-closed
        rendering — no raw HTML reaches the browser regardless of the board's
        authored html_policy.
        """
        monkeypatch.setenv("DCT_HTML_POLICY_CEILING", "safe_subset")
        output = _render_svg(_BOARD_TRUSTED_RAW, tmp_path, local_project)
        assert "<foreignObject" not in output
