"""Tests for variables.position: title-inline (title + controls on one band)."""

from __future__ import annotations

import re
from collections.abc import Callable
from pathlib import Path

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render

from .._run import Run
from ._svg_render import authored_boxes, variables_box_x

_CONTROLS_BOARD = """
{title}variables:
  a:
    input: text
    default: x
width: 900
{style}queries:
  q:
    type: values
    rows:
      - {{month: Jan, revenue: 100}}
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
rows:
  - {layout}
"""
_NESTED = """rows:
      - c
    variables:
      a:
        input: text
        default: x"""


def _svg(executor: Run, variables: dict[str, object] | None = None) -> str:
    """The board's SVG from the public render, which the router wraps the engine in."""
    rendered = render(
        executor.board,
        executor.under(variables),
        executor.ledger,
        format="svg",
        variables=variables,
        strict_variables=False,
    )
    assert isinstance(rendered.output, str), rendered.board_error
    return rendered.output


def _board_svg(yaml_content: str, project: FilesystemProject) -> str:
    result = compile(yaml_content)
    assert result.success, result.errors
    executor = Run(
        result.board,
        env=build_exec_env(project),
    )
    return _svg(executor)


def _box_right_edge(svg: str) -> float:
    box = re.search(r'<rect data-dbt-variables-box="true"[^>]*\swidth="([\d.]+)"', svg)
    assert box is not None
    return variables_box_x(svg) + float(box[1])


class TestUntitledBoardControls:
    def test_end_where_a_titled_boards_controls_end(
        self, local_project: Callable[..., FilesystemProject]
    ) -> None:
        project = local_project(Path.cwd())
        titled = _board_svg(
            _CONTROLS_BOARD.format(title="title: Sales\n", style="", layout="c"),
            project,
        )
        untitled = _board_svg(
            _CONTROLS_BOARD.format(title="", style="", layout="c"), project
        )

        assert 'data-dbt-align="end"' in untitled
        assert _box_right_edge(untitled) == _box_right_edge(titled)

    def test_on_a_nested_board_pack_right(
        self, local_project: Callable[..., FilesystemProject]
    ) -> None:
        svg = _board_svg(
            _CONTROLS_BOARD.format(title="", style="", layout=_NESTED).replace(
                "variables:\n  a:\n    input: text\n    default: x\nwidth",
                "width",
                1,
            ),
            local_project(Path.cwd()),
        )

        assert 'data-dbt-align="end"' in svg

    def test_stay_on_the_left_when_authored_at_top(
        self, local_project: Callable[..., FilesystemProject]
    ) -> None:
        svg = _board_svg(
            _CONTROLS_BOARD.format(
                title="",
                style="style:\n  variables:\n    position: top\n",
                layout="c",
            ),
            local_project(Path.cwd()),
        )

        assert 'data-dbt-align="end"' not in svg


class TestTitleInlineBand:
    def test_render_inlines_variables_band_beside_title(
        self, local_project: Callable[..., FilesystemProject]
    ) -> None:
        yaml_content = """
title: "# Dashboard"
variables:
  region:
    input: text
    default: west
style:
  variables:
    position: title-inline
queries:
  q:
    type: values
    rows:
      - {month: Jan, revenue: 100}
      - {month: Feb, revenue: 150}
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
rows:
  - c
"""
        result = compile(yaml_content)
        assert result.success, result.errors
        executor = Run(
            result.board,
            env=build_exec_env(local_project(Path.cwd())),
        )
        svg = _svg(executor)
        # Two columns in one band: title group + variables group, with the
        # strip packed against the far edge opposite the title.
        assert svg.count('transform="translate(') >= 2
        assert 'data-dbt-align="end"' in svg

    def test_inline_band_falls_back_when_variables_need_more_than_two_rows(
        self,
        local_project: Callable[..., FilesystemProject],
    ) -> None:
        """Title-inline is only for compact one/two-row variable strips.

        If the controls need a third row beside the title, the renderer should
        use the less compact full-width variables band under the title instead.
        """
        yaml_content = """
title: "Pipeline"
variables:
  date_range:
    input: daterange
    label: Date Range Across Every Reporting Region
  signup_source:
    input: select
    label: Signup Source Across Every Reporting Region
    options:
      static: [a, b]
  plan:
    input: select
    label: Plan Across Every Reporting Region
    default: free
    options:
      static: [free, pro]
  segment:
    input: select
    label: Segment Across Every Reporting Region
    options:
      static: [smb, enterprise]
  owner:
    input: select
    label: Owner Across Every Reporting Region
    options:
      static: [alex, blair]
  customer_tier:
    input: select
    label: Customer Tier Across Every Reporting Region
    options:
      static: [gold, silver]
  region:
    input: select
    label: Region Across Every Reporting Region
    options:
      static: [east, west]
  channel:
    input: select
    label: Channel Across Every Reporting Region
    options:
      static: [direct, partner]
  lifecycle:
    input: select
    label: Lifecycle Across Every Reporting Region
    options:
      static: [new, renewal]
  pipeline_stage:
    input: select
    label: Pipeline Stage Across Every Reporting Region
    options:
      static: [open, won]
style:
  variables:
    position: title-inline
queries:
  q:
    type: values
    rows:
      - {month: Jan, revenue: 100}
      - {month: Feb, revenue: 150}
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
rows:
  - c
"""
        result = compile(yaml_content)
        assert result.success, result.errors
        executor = Run(
            result.board,
            env=build_exec_env(local_project(Path.cwd())),
        )
        svg = _svg(executor)

        # In fallback mode the title and variables render as separate groups,
        # so the strip keeps normal leading-edge flow instead of title-inline
        # far-edge packing.
        assert "data-dbt-variables-box" in svg
        assert 'data-dbt-align="start"' in svg
        assert 'data-dbt-align="end"' not in svg


class TestTitleSelectionBoxDoesNotOverhangVariablesColumn:
    """Regression: the title band's selection box claims card_padding on both
    horizontal sides, but its right neighbor in the band is the variables
    column, not the card edge — so the box overhangs the column by
    card_padding minus variables.gap whenever the gap is narrower than the
    padding. Computed from the rendered geometry (not the theme's literal
    16/10 defaults), so the assertion tracks whatever the theme actually
    produces rather than a value pinned here. Its regression power still
    depends on the current defaults keeping variables.gap narrower than
    frame.card_padding — if a theme edit widened the gap past the padding,
    the assertion would pass trivially regardless of the fix.
    """

    def test_title_box_right_edge_does_not_cross_variables_column_origin(
        self, local_project: Callable[..., FilesystemProject]
    ) -> None:
        yaml_content = """
title: "Sales"
variables:
  region:
    input: text
    default: west
style:
  variables:
    position: title-inline
queries:
  q:
    type: values
    rows:
      - {month: Jan, revenue: 100}
      - {month: Feb, revenue: 150}
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
rows:
  - c
"""
        result = compile(yaml_content)
        assert result.success, result.errors
        executor = Run(
            result.board,
            env=build_exec_env(local_project(Path.cwd())),
        )
        svg = _svg(executor)

        title_x, _y, title_w, _h = authored_boxes(svg, "dbt-box-outer")["title"]
        title_right_edge = title_x + title_w
        variables_x = variables_box_x(svg)

        assert title_right_edge <= variables_x, (
            f"title selection box right edge {title_right_edge} overhangs the "
            f"variables column starting at {variables_x} by "
            f"{title_right_edge - variables_x}px"
        )


class TestTitleColorCascadeSymmetry:
    """Inline-band path and non-inline title path must produce the same title
    color for the same board style. Asymmetry would mean toggling
    `variables.position` visibly changes the title color, which is a silent
    layout-dependent rendering quirk."""

    _YAML = """
title: "Sales"
variables:
  region:
    input: text
    default: west
style:
  variables:
    position: {position}
  title:
    font:
      color: "#7a7a7a"
queries:
  q:
    type: values
    rows:
      - {{month: Jan, revenue: 100}}
      - {{month: Feb, revenue: 150}}
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
rows:
  - c
"""

    def _render(
        self, position: str, local_project: Callable[..., FilesystemProject]
    ) -> str:
        result = compile(self._YAML.format(position=position))
        assert result.success, result.errors
        executor = Run(
            result.board,
            env=build_exec_env(local_project(Path.cwd())),
        )
        return _svg(executor)

    def test_title_font_color_applies_in_both_layout_modes(
        self, local_project: Callable[..., FilesystemProject]
    ) -> None:
        inline = self._render("title-inline", local_project)
        top = self._render("top", local_project)
        # Both modes must produce a <text> carrying the board's title color.
        assert 'style="fill: #7a7a7a"' in inline, inline[:500]
        assert 'style="fill: #7a7a7a"' in top, top[:500]


class TestTitleFontSizeCascadeSymmetry:
    """The title-inline band must size the title against the board's inner
    width, not the narrow title column it shares with the variable controls.
    Otherwise a short title in a wide board renders one tier smaller (H2 18px
    instead of H1 24px) the moment a filter is added, because the title's
    cramped column falls in the narrow width tier (≥360 < 560 → offset +1).
    Toggling `variables.position` must not silently change the title size.
    """

    _YAML = """
title: "Sales"
variables:
  date_range:
    input: daterange
    label: Date Range
  signup_source:
    input: select
    label: Signup Source
    options:
      static: [a, b]
width: 1440
style:
  variables:
    position: {position}
queries:
  q:
    type: values
    rows:
      - {{month: Jan, revenue: 100}}
      - {{month: Feb, revenue: 150}}
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
rows:
  - c
"""

    def _title_font_size(
        self, position: str, local_project: Callable[..., FilesystemProject]
    ) -> str:
        import re

        result = compile(self._YAML.format(position=position))
        assert result.success, result.errors
        executor = Run(
            result.board,
            env=build_exec_env(local_project(Path.cwd())),
        )
        svg = _svg(executor)
        m = re.search(
            r'<text[^>]*\bfont-size="(\d+(?:\.\d+)?)"[^>]*class="md-[0-9a-f]{8}-heading"',
            svg,
        )
        assert m is not None, f"no md-heading <text> in {position} render"
        return m.group(1)

    def test_title_font_size_matches_in_both_layout_modes(
        self, local_project: Callable[..., FilesystemProject]
    ) -> None:
        inline = self._title_font_size("title-inline", local_project)
        top = self._title_font_size("top", local_project)
        assert inline == top, (
            f"title font-size differs across position modes: "
            f"title-inline={inline}, top={top}"
        )


class TestTitleInlineVariablesJustifyContent:
    """Variable controls in a title-inline band must pack against the right
    edge of the band, beside the title. With the default `flex-start` they
    float mid-band against the title column when the title is short, which
    looks wrong — the band's whole point is title left / controls right.
    """

    def test_title_inline_variables_container_justifies_to_flex_end(
        self, local_project: Callable[..., FilesystemProject]
    ) -> None:
        yaml_content = """
title: "Sales"
variables:
  date_range:
    input: daterange
    label: Date Range
width: 1440
style:
  variables:
    position: title-inline
queries:
  q:
    type: values
    rows:
      - {month: Jan, revenue: 100}
      - {month: Feb, revenue: 150}
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
rows:
  - c
"""
        result = compile(yaml_content)
        assert result.success, result.errors
        executor = Run(
            result.board,
            env=build_exec_env(local_project(Path.cwd())),
        )
        svg = _svg(executor)
        # The runtime reads the packing edge off the anchor box, so that is
        # where the inline band's far-edge packing has to show up.
        assert 'data-dbt-align="end"' in svg
