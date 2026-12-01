"""Tests for the WARN_LOW_TEXT_CONTRAST render-warning detector.

Detection rule: ``check_text_contrast``/``check_markdown_contrast``
(``render/contrast_warning.py``) run wherever a text block's resolved font
is about to paint — heading and body ink — and record a ``ContrastRecord``
when the ink and its opaque background clear less than the configured WCAG
floor (``constants/contrast.py``).
``render/warnings/low_text_contrast.py`` turns each record into a
``Diagnostic``.

Colors are authored explicitly on every board below (never a bare theme
default) per the repo rule against pinning theme/default values in tests.
"""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path
from typing import TYPE_CHECKING, Any

import pytest

from dbt_charts.core.execute.env import ExecEnv

from ..._scripted_env import ScriptedBackend, scripted_env

if TYPE_CHECKING:
    from dbt_charts.cli.filesystem_project import FilesystemProject
    from dbt_charts.core.board import BoardRenderResult


def _mock_adapter(rows: list[dict[str, Any]]) -> ExecEnv:
    """Exec env mock that returns ``rows`` for every query."""
    registry = scripted_env(ScriptedBackend(rows))
    return registry


def _render(
    board_yaml: str,
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    *,
    format: str = "svg",
    rows: list[dict[str, Any]] | None = None,
) -> BoardRenderResult:
    from dbt_charts.core.board import render_dashboard
    from dbt_charts.core.project import InMemoryBoard

    project = local_project(tmp_path)
    registry = _mock_adapter(rows or [])
    board = InMemoryBoard(board_yaml, path=project.path("charts/_t.yml"))
    return render_dashboard(
        board=board,
        env=registry,
        format=format,
        project=project,
        result_cache=None,
    )


# ── the authored case: a text row inside rows: with its own background ─────

_NAVY_ROW_BOARD = """
rows:
  - text: |
      # Sales overview

      Body line here.
    style:
      background: "#0B1F3A"
"""


def test_navy_row_warns_in_text_and_json_formats(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    """Render-time warnings are collected during the one draw every format
    performs, so the code must reach text and json results too."""
    from dbt_charts.core.diagnostics import WARN_LOW_TEXT_CONTRAST

    for fmt in ("text", "json"):
        result = _render(_NAVY_ROW_BOARD, tmp_path, local_project, format=fmt)
        codes = {w.code for w in result.warnings}
        assert WARN_LOW_TEXT_CONTRAST.code in codes, f"format={fmt}: got {codes}"


# ── the painted canvas, not style.charts.background ─────────────────────────


# ── a container's own bg_rect paints under its own children too, not just
#    under the nested-board level above it (an alpha container's layout-level
#    ``_bg_rect`` is a real, separate paint the canvas must account for) ──────

# Same alpha container nested one level inside each of the four layout
# kinds -- {0} is the ink color, so one template covers the still-warns and
# the silent-once-correct cases below.
_ALPHA_CONTAINER_BOARD_TEMPLATE = """
style:
  background: "#FFFFFF"
rows:
  - style:
      background: "#0B1F3A50"
      font:
        color: "{ink}"
    {child}"""

_ALPHA_CONTAINER_CHILDREN = {
    "rows": "rows:\n      - text: Body text here.\n",
    "cols": "cols:\n      - text: Body text here.\n",
    "grid": "grid:\n      items:\n        - item:\n            text: Body text here.\n",
    "tabs": ("tabs:\n      Tab 1:\n        text: Body text here.\n"),
}


def _render_alpha_container(
    container_key: str,
    ink: str,
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
) -> BoardRenderResult:
    board_yaml = _ALPHA_CONTAINER_BOARD_TEMPLATE.format(
        ink=ink, child=_ALPHA_CONTAINER_CHILDREN[container_key]
    )
    return _render(board_yaml, tmp_path, local_project)


@pytest.mark.parametrize("container_key", ["rows", "cols", "grid", "tabs"])
def test_alpha_container_still_warns_with_the_full_composite_depth(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    container_key: str,
) -> None:
    """White ink on this container warns against the composite of every
    ``_bg_rect`` the SVG actually stacks (the container's own nested-board-level
    paint plus its layout-level paint; the leaf board wrapping the bare
    ``text:`` paints nothing) -- any other count reports the wrong canvas."""
    from dbt_charts.core.diagnostics import WARN_LOW_TEXT_CONTRAST
    from dbt_charts.core.render.contrast_warning import composite_over_canvas

    result = _render_alpha_container(container_key, "#FFFFFF", tmp_path, local_project)
    svg = result.data
    assert isinstance(svg, str)
    layer_count = svg.lower().count('fill="#0b1f3a50"')

    expected_canvas = "#ffffff"
    for _ in range(layer_count):
        composited = composite_over_canvas("#0B1F3A50", expected_canvas)
        assert composited is not None
        expected_canvas = composited

    matches = [w for w in result.warnings if w.code == WARN_LOW_TEXT_CONTRAST.code]
    assert len(matches) == 1, (
        f"expected white ink on the {layer_count}-layer composite "
        f"{expected_canvas} to warn; got: {result.warnings}"
    )
    assert expected_canvas in matches[0].message, (
        f"reported background must be the real {layer_count}-layer composite "
        f"{expected_canvas}, matching every rect the SVG actually painted: "
        f"{matches[0].message}"
    )


@pytest.mark.parametrize("container_key", ["rows", "cols", "grid", "tabs"])
def test_alpha_container_silent_once_the_full_composite_passes(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    container_key: str,
) -> None:
    """Black ink on this same container is readable against the two stacked
    layers of alpha navy; counting a phantom third layer reports a darker
    canvas and falsely warns."""
    from dbt_charts.core.diagnostics import WARN_LOW_TEXT_CONTRAST

    result = _render_alpha_container(container_key, "#000000", tmp_path, local_project)
    codes = {w.code for w in result.warnings}
    assert WARN_LOW_TEXT_CONTRAST.code not in codes, (
        f"black ink on the fully-composited two-layer canvas is readable: "
        f"{result.warnings}"
    )


def test_quick_guide_example_reports_the_real_backgrounds(
    local_project: Callable[..., FilesystemProject],
) -> None:
    """The shipped ``quick-guide`` example nests a text row with its own
    dark background inside a board whose ``style.charts.background`` is
    white. Its styling-demo section once shipped a body paragraph below the
    WCAG floor against the board's own cream background (fixed by the
    public-board audit); this pins the fixed, warning-free state so a
    regression — any text painted under the floor against its real resolved
    background, not ``charts.background`` — is caught again."""
    from dbt_charts.core.board import plan_for_board
    from dbt_charts.core.compile import compile_file
    from dbt_charts.core.diagnostics import WARN_LOW_TEXT_CONTRAST
    from dbt_charts.core.execute.env import build_exec_env
    from dbt_charts.core.execute.lookup import Ledger
    from dbt_charts.core.execute.plan import make_context, utc_now
    from dbt_charts.core.execute.plan_reader import env_sources
    from dbt_charts.core.render import render

    from ..._paths import DBT_CHARTS_DIR

    project = local_project(DBT_CHARTS_DIR)
    board_file = project.path(
        "examples/playground/charts/reference/quick-guide.yml"
    ).read_board()
    result = compile_file(board_file)
    assert result.success, result.errors
    assert result.board is not None
    env = build_exec_env(project)
    ctx = make_context(
        plan_for_board(
            board_file,
            project,
            None,
            None,
            utc_now(),
            False,
            False,
            sources=env_sources(env),
        ),
        env,
    )
    rendered = render(result.board, ctx, Ledger(), format="svg")
    matches = [w for w in rendered.warnings if w.code == WARN_LOW_TEXT_CONTRAST.code]
    assert matches == [], (
        f"the shipped quick-guide example should carry no low-contrast text: {matches}"
    )


# ── validation ordering and unparseable backgrounds ─────────────────────────


def test_short_title_sizes_reports_the_real_validation_error(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    """A ``style.fonts.heading.sizes`` override with fewer than 6 entries plus a
    heading must surface the engine's own "must have 6 entries" message —
    not an unrelated ``min() iterable argument is empty`` from the contrast
    check racing ahead of that validation."""
    board_yaml = """
style:
  fonts:
    heading:
      sizes: [30, 20]
rows:
  - text: |
      ### A heading
"""
    result = _render(board_yaml, tmp_path, local_project)
    assert result.board_error is not None
    assert "must have 6 entries" in result.board_error.message
    assert "min()" not in result.board_error.message


def test_unparseable_background_skips_rather_than_false_positive(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    """A pattern/gradient background this engine's color parser cannot read
    gives no basis for a contrast check — it must not silently fall back to
    an ancestor's background and compare against the wrong thing."""
    from dbt_charts.core.diagnostics import WARN_LOW_TEXT_CONTRAST

    board_yaml = """
rows:
  - text: |
      Body line here.
    style:
      background: "linear-gradient(#000000,#111111)"
      font:
        color: "#FFFFFF"
"""
    result = _render(board_yaml, tmp_path, local_project)
    codes = {w.code for w in result.warnings}
    assert WARN_LOW_TEXT_CONTRAST.code not in codes, (
        f"expected a skip, not a check against the wrong background: {result.warnings}"
    )


# ── unit-level: check_text_contrast / config threshold ──────────────────────


def test_composite_over_canvas_transparent_layer_falls_through_to_parent() -> None:
    from dbt_charts.core.render.contrast_warning import composite_over_canvas

    assert composite_over_canvas("transparent", "#0b1f3a") == "#0b1f3a"


def test_composite_over_canvas_unparseable_layer_makes_the_result_unknown() -> None:
    """A pattern/gradient/url() reference this engine's parser cannot read
    leaves no basis to assume either its own paint or whatever is behind
    it — the result is None, not a silent fall-through to the parent."""
    from dbt_charts.core.render.contrast_warning import composite_over_canvas

    assert composite_over_canvas("linear-gradient(#000,#111)", "#ffffff") is None
    assert composite_over_canvas("linear-gradient(#000,#111)", None) is None


def test_composite_over_canvas_opaque_layer_ignores_the_parent() -> None:
    from dbt_charts.core.render.contrast_warning import composite_over_canvas

    assert composite_over_canvas("#0b1f3a", None) == "#0b1f3a"
    assert composite_over_canvas("#0b1f3a", "#ffffff") == "#0b1f3a"
