"""Tests for tabs and details (collapsible sections) features.

Tests variable-controlled tabs and details sections:
- Tab normalization: auto-generated invisible variables, slugs, variable names
- Details normalization: invisible boolean variables, summary metadata
- Tab rendering: clickable SVG links, active tab from variable
- Details rendering: summary bar with disclosure triangle, toggle URL
"""

import re

import pytest

from dbt_charts.core.compile import compile
from dbt_charts.core.compile.normalize.dispatch import slugify
from dbt_charts.core.render.converters import to_html

from ._dash import is_stretched
from ._svg_render import render_board_to_svg


def _compile_and_build_executor(yaml_content, local_project, variables=None):
    from pathlib import Path

    from dbt_charts.core.execute.env import build_exec_env

    from .._run import Run

    result = compile(yaml_content)
    assert result.success, f"Compile failed: {result.errors}"
    board = result.board
    executor = Run(
        board,
        env=build_exec_env(local_project(Path.cwd())),
        variables=variables,
    )
    return board, executor


class TestSlugify:
    """Tests for the slugify helper."""

    def test_basic(self):
        assert slugify("Overview") == "overview"

    def test_spaces(self):
        assert slugify("Raw Data") == "raw_data"

    def test_special_chars(self):
        assert slugify("My Tab!") == "my_tab"

    def test_hyphens(self):
        assert slugify("some-tab") == "some_tab"

    def test_mixed(self):
        assert slugify("Tab 1: Charts & Data") == "tab_1_charts_data"

    def test_leading_trailing_hyphens_stripped(self):
        # Regression: titles with leading/trailing punctuation must not produce
        # leading/trailing underscores in board IDs or tab slugs.
        assert slugify("-My Dashboard-") == "my_dashboard"

    def test_leading_trailing_spaces_stripped(self):
        assert slugify("  Overview  ") == "overview"


class TestTabNormalization:
    """Tests for tab layout normalization with variable generation."""

    def test_tabs_generate_hidden_variable(self):
        """Tabs should auto-generate an invisible select variable with _ prefix."""
        yaml_content = """
title: Test
tabs:
  Overview:
    text: "Overview content"
  Details:
    text: "Details content"
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"

        board = result.board
        # Should have a hidden "_tab_{board_id}" variable (board_id="test" from title)
        assert "_tab_test" in board.variable_registry
        var = board.variable_registry["_tab_test"]
        assert var.visible is False
        assert var.input == "select"
        assert var.default == "overview"

    def test_tabs_slugs_on_layout(self):
        """Layout should have tab_slugs for URL values."""
        yaml_content = """
title: Test
tabs:
  Overview:
    text: "Overview content"
  Raw Data:
    text: "Raw content"
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"

        layout = result.board.layout
        assert layout.tab_slugs == ["overview", "raw_data"]
        assert layout.tab_variable == "_tab_test"
        assert layout.tab_titles == ["Overview", "Raw Data"]

    def test_a_tab_with_an_id_is_selected_by_its_id(self):
        """A tab that has an ``id`` is linked by it, so renaming its title keeps links."""
        yaml_content = """
title: Test
tabs:
  Overview:
    id: summary
    text: "Overview content"
  Raw Data:
    text: "Raw content"
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"

        layout = result.board.layout
        assert layout.tab_slugs == ["summary", "raw_data"]
        assert layout.tab_titles == ["Overview", "Raw Data"]
        var = result.board.variable_registry["_tab_test"]
        assert var.default == "summary"
        assert var.options.static == ["summary", "raw_data"]

    def test_a_tab_id_colliding_with_another_tab_is_refused(self):
        """An id is a slug like any other: it must not repeat or be empty."""
        for first_id in ("raw_data", '""'):
            yaml_content = f"""
title: Test
tabs:
  Overview:
    id: {first_id}
    text: "Overview content"
  Raw Data:
    text: "Raw content"
"""
            result = compile(yaml_content)
            assert not result.success
            assert {e.code for e in result.errors} & {
                "ERR-TAB-TITLE-DUPLICATE-SLUG",
                "ERR-TAB-TITLE-EMPTY-SLUG",
            }, result.errors

    def test_tabs_variable_options(self):
        """Tab variable should have slugified titles as options."""
        yaml_content = """
title: Test
tabs:
  Summary View:
    text: "Summary"
  Detail View:
    text: "Detail"
"""
        result = compile(yaml_content)
        assert result.success

        var = result.board.variable_registry["_tab_test"]
        assert var.options.static == ["summary_view", "detail_view"]


class TestDetailsNormalization:
    """Tests for details (collapsible section) normalization."""

    def test_details_generates_hidden_variable(self):
        """Details should auto-generate an invisible checkbox variable."""
        yaml_content = """
title: Test
rows:
  - details: "Show More"
    text: "Hidden content"
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"

        board = result.board
        # Should have a hidden details variable in the registry
        # The variable name is based on the item id
        registry = board.variable_registry
        details_vars = {k: v for k, v in registry.items() if "details" in k}
        assert len(details_vars) >= 1
        var = next(iter(details_vars.values()))
        assert var.visible is False
        assert var.input == "checkbox"
        assert var.default is False  # Collapsed by default

    def test_details_expanded_default(self):
        """Details with expanded: true inside the block should default to open."""
        yaml_content = """
title: Test
rows:
  - details:
      summary: "Show More"
      expanded: true
    text: "Visible content"
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"

        registry = result.board.variable_registry
        details_vars = {k: v for k, v in registry.items() if "details" in k}
        assert len(details_vars) >= 1
        var = next(iter(details_vars.values()))
        assert var.default is True

    def test_details_metadata_on_layout_item(self):
        """Details metadata should be stored on the LayoutItem."""
        yaml_content = """
title: Test
rows:
  - details:
      summary: "Revenue Breakdown"
      expanded_title: "Hide Breakdown"
    text: "Breakdown content"
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"

        layout = result.board.layout
        assert len(layout.items) >= 1
        item = layout.items[0]
        assert item.details_summary == "Revenue Breakdown"
        assert item.details_expanded_summary == "Hide Breakdown"
        assert item.details_variable is not None

    def test_details_with_custom_id(self):
        """Details with explicit id should use it for the variable name."""
        yaml_content = """
title: Test
rows:
  - details: "Show More"
    id: breakdown
    text: "Hidden content"
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"

        # The variable name should be "breakdown"
        assert "breakdown" in result.board.variable_registry

    def test_multiple_details_get_unique_variables(self):
        """Multiple details sections should each get a unique variable."""
        yaml_content = """
title: Test
rows:
  - details: "Section A"
    text: "Content A"
  - details: "Section B"
    text: "Content B"
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"

        registry = result.board.variable_registry
        details_vars = {k: v for k, v in registry.items() if "details" in k}
        # Should have 2 distinct details variables
        assert len(details_vars) >= 2


class TestBoardDetailsModel:
    """Tests for the BoardDetails block (finding 2.4)."""

    def test_str_shorthand_still_compiles(self):
        """details: "text" string shorthand must still work after BoardDetails introduction."""
        yaml_content = """
title: Test
rows:
  - details: "Show More"
    text: "Hidden content"
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"
        item = result.board.layout.items[0]
        assert item.details_summary == "Show More"

    def test_block_form_compiles(self):
        """details: {summary: ..., expanded_title: ..., expanded: ...} block form must compile."""
        yaml_content = """
title: Test
rows:
  - details:
      summary: "Show More"
      expanded_title: "Hide Content"
      expanded: true
    text: "Content"
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"
        item = result.board.layout.items[0]
        assert item.details_summary == "Show More"
        assert item.details_expanded_summary == "Hide Content"
        # expanded: true → variable default is True
        registry = result.board.variable_registry
        details_vars = {k: v for k, v in registry.items() if "details" in k}
        assert len(details_vars) >= 1
        var = next(iter(details_vars.values()))
        assert var.default is True

    def test_block_form_without_expanded_title_defaults_to_summary(self):
        """details block without expanded_title falls back to summary as expanded label."""
        yaml_content = """
title: Test
rows:
  - details:
      summary: "Show More"
    text: "Content"
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"
        item = result.board.layout.items[0]
        assert item.details_summary == "Show More"
        assert item.details_expanded_summary == "Show More"

    def test_old_flat_expanded_title_on_inline_board_raises(self):
        """expanded_title at the inline item level (outside details block) must raise."""
        yaml_content = """
title: Test
rows:
  - details: "Show More"
    expanded_title: "Hide"
    text: "Content"
"""
        result = compile(yaml_content)
        assert not result.success
        assert any("expanded_title" in str(e) for e in result.errors)

    def test_old_flat_expanded_on_inline_board_raises(self):
        """expanded at the inline item level (outside details block) must raise."""
        yaml_content = """
title: Test
rows:
  - details: "Show More"
    expanded: true
    text: "Content"
"""
        result = compile(yaml_content)
        assert not result.success
        assert any("expanded" in str(e) for e in result.errors)


class TestStylePatchTextAlignDeletion:
    """Tests for deletion of flat text_align key from styled surfaces (finding 2.6).

    The correct path is style.text.align; flat text_align/text-align keys
    are rejected by StylePatch's extra="forbid".
    """

    def test_flat_text_align_in_style_patch_raises(self):
        """style: {text_align: center} must raise — extra key rejected."""
        from pydantic import ValidationError

        from dbt_charts.core.compile.models.style.authored import StylePatch

        with pytest.raises(ValidationError):
            StylePatch.model_validate({"text_align": "center"})

    def test_css_text_align_in_style_patch_raises(self):
        """style: {text-align: center} must raise — extra key rejected."""
        from pydantic import ValidationError

        from dbt_charts.core.compile.models.style.authored import StylePatch

        with pytest.raises(ValidationError):
            StylePatch.model_validate({"text-align": "center"})

    def test_text_align_via_text_block_works(self):
        """style: {text: {align: center}} must work through StylePatch."""
        from dbt_charts.core.compile.models.style.authored import StylePatch

        patch = StylePatch.model_validate({"text": {"align": "center"}})
        assert patch.text is not None
        assert patch.text.align == "center"


class TestTabInteractiveScript:
    """The canonical SVG embeds variables.js for tab navigation."""

    def test_variables_script_embedded_for_tabs_without_variable_controls(self):
        """Tab-only board (no variables: section) must still embed variables.js.

        Variables.js intercepts SVG <a href="?..."> clicks and posts them to
        the parent playground iframe.  Without it, tab clicks do nothing in
        blob-URL iframes.
        """
        svg = render_board_to_svg(
            """
title: Tab Test
tabs:
  "Alpha":
    text: "Content A"
  "Beta":
    text: "Content B"
"""
        )

        # The artifact stays script-free apart from the chart hover runtime...
        assert "__dfVariablesInitialized" not in svg

        # ...but a live host still ships the controls runtime for a board with
        # no variables at all: it also intercepts the <a href="?..."> clicks a
        # tabbed board renders.
        page = to_html(svg, controls=True)
        assert "__dfVariablesInitialized" in page


class TestLayoutNotes:
    """Tests for layout-level notes metadata."""

    def test_layout_item_notes_from_chart_wrapper(self):
        """rows/cols chart wrappers should preserve notes on LayoutItem."""
        yaml_content = """
title: Test
queries:
  q:
    type: values
    rows:
      - {value: 1}
charts:
  c:
    query: q
    type: table
rows:
  - notes: "Primary table used for quick QA checks"
    rows:
      - c
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"

        item = result.board.layout.items[0]
        assert item.notes == "Primary table used for quick QA checks"

    def test_layout_item_notes_from_grid_item(self):
        """grid.items[].notes should be copied to LayoutItem."""
        yaml_content = """
title: Test
queries:
  q:
    type: values
    rows:
      - {value: 1}
charts:
  c:
    query: q
    type: table
grid:
  columns: 24
  items:
    - item: c
      notes: "Grid cell for executive summary table"
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"

        item = result.board.layout.items[0]
        assert item.notes == "Grid cell for executive summary table"

    def test_layout_item_notes_from_tab_item(self):
        """tabs[].notes should be copied to LayoutItem and tab board."""
        yaml_content = """
title: Test
tabs:
  Overview:
    notes: "High-level KPI overview"
    text: "Hello"
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"

        item = result.board.layout.items[0]
        assert item.notes == "High-level KPI overview"
        assert item.board.notes == "High-level KPI overview"


class TestTabSlugCollisions:
    """Tests for tab slug collision detection."""

    def test_duplicate_slugs_raise_error(self):
        """Tabs with titles that produce the same slug should fail."""
        yaml_content = """
title: Test
tabs:
  "My Tab":
    text: "Content 1"
  "my tab":
    text: "Content 2"
"""
        result = compile(yaml_content)
        assert not result.success
        assert any("Duplicate tab slug" in str(e) for e in result.errors)
        assert [e.code for e in result.errors] == ["ERR-TAB-TITLE-DUPLICATE-SLUG"]

    def test_empty_tab_title_raises_error(self):
        """Tabs with empty titles should fail (produces empty slug)."""
        yaml_content = """
title: Test
tabs:
  "":
    text: "Content"
  "Valid":
    text: "Content"
"""
        result = compile(yaml_content)
        assert not result.success
        assert any("empty slug" in str(e) for e in result.errors)
        assert [e.code for e in result.errors] == ["ERR-TAB-TITLE-EMPTY-SLUG"]


_TWO_TAB_BOARD = """
title: Test
tabs:
  First:
    text: "First content"
  Second Tab:
    text: "Second content"
"""


class TestUnknownTabValue:
    """An unknown tab slug is an error, never a silent fall back to tab one."""

    def test_unknown_tab_variable_raises_at_render(self, local_project):
        from dbt_charts.core.diagnostics.codes_render import ERR_TAB_UNKNOWN
        from dbt_charts.core.render.renderer import render

        board, executor = _compile_and_build_executor(_TWO_TAB_BOARD, local_project)
        result = render(
            board, executor.ctx, executor.ledger, variables={"_tab_test": "nope"}
        )

        assert result.output is None
        assert result.board_error is not None
        assert result.board_error.code == ERR_TAB_UNKNOWN.code
        assert result.board_error.fields == {
            "variable": "_tab_test",
            "value": "nope",
            "slugs": ["first", "second_tab"],
        }

    def test_known_tab_variable_renders_that_tab(self, local_project):
        from dbt_charts.core.render.renderer import render

        board, executor = _compile_and_build_executor(_TWO_TAB_BOARD, local_project)
        variables = {"_tab_test": "second_tab"}
        svg = render(
            board, executor.under(variables), executor.ledger, variables=variables
        ).output
        assert "Second content" in svg
        assert "First content" not in svg


_DATERANGE_TAB_BOARD = (
    """
variables:
  span:
    input: daterange
  regions:
    input: multiselect
    options:
      static: [East, West, North]
"""
    + _TWO_TAB_BOARD
)


def _tab_link_values(svg: str) -> dict[str, object]:
    import html
    import re
    from urllib.parse import parse_qsl, urlparse

    from dbt_charts.core.compile.template.variables import (
        parse_variable_json_strings,
    )

    match = re.search(r'<a [^>]*href="(\?[^"]+)"', svg)
    assert match is not None
    query = urlparse(html.unescape(match.group(1))).query
    return parse_variable_json_strings(dict(parse_qsl(query)))


class TestToggleLinkCarriesVariables:
    """A tab link commits every other variable in the form a host reads back."""

    def test_daterange_dates_round_trip(self, local_project):
        from dbt_charts.core.render.renderer import render

        board, executor = _compile_and_build_executor(
            _DATERANGE_TAB_BOARD, local_project
        )
        span = ["2026-10-20", "2026-10-26"]
        variables = {"span": span}
        svg = render(
            board, executor.under(variables), executor.ledger, variables=variables
        ).output
        assert _tab_link_values(svg)["span"] == span

    def test_daterange_preset_keeps_its_id(self, local_project):
        from dbt_charts.core.render.renderer import render

        variables = {"span": "last_7_days"}
        board, executor = _compile_and_build_executor(
            _DATERANGE_TAB_BOARD, local_project, variables
        )
        svg = render(board, executor.ctx, executor.ledger, variables=variables).output
        assert _tab_link_values(svg)["span"] == "last_7_days"

    def test_multiselect_round_trips(self, local_project):
        from dbt_charts.core.render.renderer import render

        board, executor = _compile_and_build_executor(
            _DATERANGE_TAB_BOARD, local_project
        )
        regions = ["East", "West"]
        variables = {"regions": regions}
        svg = render(
            board, executor.under(variables), executor.ledger, variables=variables
        ).output
        assert _tab_link_values(svg)["regions"] == regions


class TestAutoGeneratedVariablePrefix:
    """Tests that auto-generated variables use _ prefix to avoid collisions."""

    def test_auto_tab_variable_has_prefix(self):
        """Auto-generated tab variable should have _ prefix."""
        yaml_content = """
title: Test
tabs:
  Overview:
    text: "Content"
"""
        result = compile(yaml_content)
        assert result.success

        # _tab_{board_id}, not bare "tab"
        assert "_tab_test" in result.board.variable_registry
        assert "tab" not in result.board.variable_registry

    def test_auto_details_variable_has_prefix(self):
        """Auto-generated details variable should have _ prefix."""
        yaml_content = """
title: Test
rows:
  - details: "Show More"
    text: "Hidden"
"""
        result = compile(yaml_content)
        assert result.success

        registry = result.board.variable_registry
        # All auto-generated details vars should start with _
        details_vars = [k for k in registry if "details" in k]
        assert all(k.startswith("_") for k in details_vars)


class TestNestedTabsNoCollision:
    """Tests that multiple tabs layouts in nested boards don't cause variable collisions."""

    def test_tabs_inside_rows_with_sibling_tabs(self):
        """Two tabs layouts in sibling rows should each get their own _tab variable."""
        yaml_content = """
title: Test
rows:
  - title: "Section 1"
    tabs:
      Overview:
        text: "Section 1 overview"
      Details:
        text: "Section 1 details"
  - title: "Section 2"
    tabs:
      Tab A:
        text: "Section 2 tab A"
      Tab B:
        text: "Section 2 tab B"
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"

        # Both sections should have their own _tab variable without collision
        registry = result.board.variable_registry
        tab_vars = [k for k in registry if "tab" in k.lower()]
        assert len(tab_vars) >= 2, f"Expected 2+ tab variables, got {tab_vars}"

    def test_tabs_nested_inside_tab(self):
        """Tabs inside a tab item (deep nesting) should compile without collision."""
        yaml_content = """
title: Test
tabs:
  Outer A:
    tabs:
      Inner 1:
        text: "Nested tab content"
      Inner 2:
        text: "Nested tab content"
  Outer B:
    text: "Simple content"
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"

    def test_imported_board_with_tabs_no_collision(self):
        """A board containing tabs nested inside another board with tabs should compile."""
        yaml_content = """
title: Outer Dashboard
rows:
  - title: "Main Tabs"
    tabs:
      Overview:
        text: "Overview content"
      Metrics:
        text: "Metrics content"
  - title: "Nested Dashboard"
    rows:
      - title: "Inner Tabs"
        tabs:
          Chart View:
            text: "Chart content"
          Table View:
            text: "Table content"
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"

        # The variable registry should have separate tab variables
        registry = result.board.variable_registry
        tab_vars = [k for k in registry if "tab" in k.lower()]
        assert len(tab_vars) >= 2, f"Expected 2+ tab variables, got {tab_vars}"


class TestExpandedDetailsSectionBorder:
    """render/chart/rendering.py's expanded-details section_border rect."""

    def test_expanded_details_section_border_dash_array_emits_svg_dasharray(
        self, local_project
    ):
        """style.layout.details.border.dash_array reaches the expanded section's
        wrapping border rect (render_chart_item's section_border, distinct from
        render_details_summary's own summary-bar border)."""
        from pathlib import Path

        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render.renderer import render

        from .._run import Run

        yaml_content = """
title: Test
style:
  layout:
    details:
      border:
        width: 2
        color: "#333333"
        radius: 0
        dash_array: [4, 4]
        line_cap: round
queries:
  q:
    type: values
    rows:
      - {a: 1}
charts:
  tbl:
    query: q
    type: table
rows:
  - details:
      summary: "Details"
      expanded: true
    rows:
      - tbl
"""
        result = compile(yaml_content)
        assert result.success, f"Compile failed: {result.errors}"
        board = result.board
        executor = Run(
            board,
            env=build_exec_env(local_project(Path.cwd())),
        )

        svg = render(board, executor.ctx, executor.ledger, format="svg").output
        assert isinstance(svg, str)
        dash = re.search(r'stroke-dasharray="([^"]*)"', svg)
        assert dash and is_stretched(dash.group(1), (4, 4))
        assert 'stroke-linecap="round"' in svg


class TestActiveTabSizing:
    """Regression: a tabbed board sizes to the active tab, not the union.

    The renderer already knows which tab is active — sizing must measure
    the same subtree, resolved the same way render_tabs_layout resolves it
    (runtime variable override > authored default > first tab).
    """

    _MANY_CHARTS_YAML = """
title: Test
queries:
  q:
    type: values
    rows:
      - {a: 1}
charts:
  c1: {query: q, type: table}
  c2: {query: q, type: table}
  c3: {query: q, type: table}
  c4: {query: q, type: table}
  c5: {query: q, type: table}
  c6: {query: q, type: table}
  c7: {query: q, type: table}
  c8: {query: q, type: table}
  c9: {query: q, type: table}
tabs:
  One:
    rows: [{cols: [c1]}]
  Nine:
    rows:
      - {cols: [c2, c3, c4]}
      - {cols: [c5, c6, c7]}
      - {cols: [c8, c9, c1]}
"""

    def _build_executor(self, yaml_content: str, local_project):
        return _compile_and_build_executor(yaml_content, local_project)

    def _render_height(self, board, executor, variables=None) -> float:
        from dbt_charts.core.render.renderer import render
        from dbt_charts.core.render.svg_utils import extract_svg_dimensions

        result = render(
            board,
            executor.under(variables),
            executor.ledger,
            format="svg",
            variables=variables,
        )
        assert not result.warnings, f"Unexpected warnings: {result.warnings}"
        svg = result.output
        assert isinstance(svg, str)
        return extract_svg_dimensions(svg).height

    def test_default_and_overridden_tab_size_independently(self, local_project):
        """Regression pin: one chart vs nine, across a runtime tab override.

        Before the fix both tabs rendered at the SAME (union) height. The
        default tab must now be shorter, and switching the active tab via a
        runtime variable override (a URL param, in production) must size the
        board for the NEWLY active tab — not whichever was the compiled
        default.
        """
        board, executor = self._build_executor(self._MANY_CHARTS_YAML, local_project)

        one_height = self._render_height(board, executor)
        nine_height = self._render_height(
            board, executor, variables={"_tab_test": "nine"}
        )

        assert one_height < nine_height, (
            f"one-chart tab ({one_height}px) should be shorter than the "
            f"nine-chart tab ({nine_height}px) — sizing must follow the "
            f"active tab, not the union of every tab"
        )
        assert one_height < 400.0, f"one-chart tab reserved {one_height}px"

    def test_single_tab_sizing(self, local_project):
        """A tabs layout with exactly one tab must still size correctly."""
        yaml_content = """
title: Test
queries:
  q:
    type: values
    rows:
      - {a: 1}
charts:
  c1: {query: q, type: table}
tabs:
  Only:
    rows: [{cols: [c1]}]
"""
        board, executor = self._build_executor(yaml_content, local_project)

        height = self._render_height(board, executor)
        assert height > 0

    def test_many_tabs_sizes_to_active_only(self, local_project):
        """With several differently-sized tabs, only the active one counts."""
        yaml_content = """
title: Test
queries:
  q:
    type: values
    rows:
      - {a: 1}
charts:
  c1: {query: q, type: table}
  c2: {query: q, type: table}
  c3: {query: q, type: table}
  c4: {query: q, type: table}
  c5: {query: q, type: table}
  c6: {query: q, type: table}
  c7: {query: q, type: table}
  c8: {query: q, type: table}
  c9: {query: q, type: table}
tabs:
  Empty:
    text: "nothing here"
  Small:
    rows: [{cols: [c1]}]
  Medium:
    rows: [{cols: [c1, c2]}]
  Large:
    rows:
      - {cols: [c1, c2, c3]}
      - {cols: [c4, c5, c6]}
      - {cols: [c7, c8, c9]}
"""
        board, executor = self._build_executor(yaml_content, local_project)

        empty_height = self._render_height(
            board, executor, variables={"_tab_test": "empty"}
        )
        small_height = self._render_height(
            board, executor, variables={"_tab_test": "small"}
        )
        large_height = self._render_height(
            board, executor, variables={"_tab_test": "large"}
        )

        assert empty_height < small_height < large_height, (
            f"empty={empty_height}px, small={small_height}px, "
            f"large={large_height}px — each active tab must size to its own "
            f"content"
        )


class TestInactiveTabDataAwareResolution:
    """An inactive tab's charts are never laid out, so no geometry detector may
    judge them, while the active tab's detectors still fire."""

    def _build(self, yaml_content: str, local_project):
        return _compile_and_build_executor(yaml_content, local_project)

    def test_inactive_tab_wide_chart_does_not_warn_at_width_zero(self, local_project):
        """HIGH regression: an inactive tab's chart must not be judged by
        warning detectors at width 0 — it is never laid out (no vl-convert
        measurement for a tab nobody is looking at), so its layout width
        stays 0.0. Uses ``bar``, not a ``NON_ASPECT_RATIO_TYPES`` family —
        table/kpi/spark_bar/callout skip the vega_spec warning path
        entirely, which would make this test pass for the wrong reason.

        Positive control: ``active_chart`` also has a placement in the
        Hidden tab (after ``wide_chart``), so the width map's tree walk
        overwrites its real active-tab width with the inactive placement's
        0.0 last — reproducing the last-write-wins/first-write-wins
        mismatch between ``_collect_layout_chart_widths`` and
        ``board.charts``. Its zero-row query must still warn despite that.
        An absence-only assertion on ``wide_chart`` alone would also pass if
        the width guard over-fired and silently dropped every detector for
        the active tab too — exactly the regression this pins.
        """
        from dbt_charts.core.diagnostics import WARN_QUERY_RETURNED_ZERO_ROWS
        from dbt_charts.core.render.renderer import render

        categories = "\n".join(f"      - {{cat: c{i}, value: {i}}}" for i in range(60))
        yaml_content = f"""
title: Test
queries:
  empty_q:
    type: values
    rows: []
  wide_q:
    type: values
    rows:
{categories}
charts:
  active_chart:
    query: empty_q
    type: bar
    x: cat
    y: value
  wide_chart:
    query: wide_q
    type: bar
    x: cat
    y: value
    title: "A very long axis title that will not fit at a narrow width whatsoever"
tabs:
  Active:
    rows: [{{cols: [active_chart]}}]
  Hidden:
    rows: [{{cols: [wide_chart, active_chart]}}]
"""
        board, executor = self._build(yaml_content, local_project)
        result = render(board, executor.ctx, executor.ledger, format="json")
        warning_keys = {(w.chart, w.code) for w in result.warnings}

        assert ("active_chart", WARN_QUERY_RETURNED_ZERO_ROWS.code) in warning_keys, (
            "positive control: active_chart's zero-row query must still warn "
            f"— the width guard silenced the active tab too: {result.warnings}"
        )
        assert not any(chart == "wide_chart" for chart, _ in warning_keys), (
            f"inactive tab's wide_chart must not warn at width 0: {result.warnings}"
        )


class TestDetectorKindGate:
    """Regression: the width guard must not silence a chart's DATA detectors
    just because it has no GEOMETRY (unmeasured — an inactive tab or a
    collapsed ``details:`` section). WARN-QUERY-RETURNED-ZERO-ROWS is data —
    the query ran and returned nothing regardless of whether the chart is
    on-screen; WARN-CHART-TITLE-TRUNCATED and WARN-BAR-BAND-WIDTH-TOO-NARROW
    are geometry — they judge a rendered pixel width that never existed for
    an unmeasured chart. See ``render/warnings/registry.py``'s module
    docstring for the classification.
    """

    def _build(self, yaml_content, local_project):
        return _compile_and_build_executor(yaml_content, local_project)

    def test_collapsed_details_chart_keeps_data_loses_geometry(self, local_project):
        """A collapsed `details:` chart is present but never laid out — its
        DATA detector must still fire; its GEOMETRY detector must not."""
        from dbt_charts.core.diagnostics import (
            WARN_CHART_TITLE_TRUNCATED,
            WARN_QUERY_RETURNED_ZERO_ROWS,
        )
        from dbt_charts.core.render.renderer import render

        yaml_content = """
title: Test
queries:
  empty_q:
    type: values
    rows: []
charts:
  collapsed_chart:
    query: empty_q
    type: bar
    x: cat
    y: value
    title: "A very long chart title that would truncate if this chart were ever actually laid out and measured at any real width"
rows:
  - details:
      summary: "Details"
      expanded: false
    rows:
      - collapsed_chart
"""
        board, executor = self._build(yaml_content, local_project)
        result = render(board, executor.ctx, executor.ledger, format="json")
        warning_keys = {(w.chart, w.code) for w in result.warnings}

        assert (
            "collapsed_chart",
            WARN_QUERY_RETURNED_ZERO_ROWS.code,
        ) in warning_keys, (
            "a collapsed details chart's zero-row query is a real authoring "
            f"defect regardless of visibility: {result.warnings}"
        )
        assert not any(
            chart == "collapsed_chart" and code == WARN_CHART_TITLE_TRUNCATED.code
            for chart, code in warning_keys
        ), (
            "a collapsed details chart was never laid out at any width — "
            f"title truncation must not fire: {result.warnings}"
        )

    def test_inactive_tab_chart_keeps_data_loses_geometry(self, local_project):
        """An inactive-tab-only chart's DATA detector must still fire; its
        GEOMETRY detector must not — mirrors the collapsed-details case
        above for the other unmeasured shape."""
        from dbt_charts.core.diagnostics import (
            WARN_CHART_TITLE_TRUNCATED,
            WARN_QUERY_RETURNED_ZERO_ROWS,
        )
        from dbt_charts.core.render.renderer import render

        yaml_content = """
title: Test
queries:
  ok_q:
    type: values
    rows:
      - {month: Jan, revenue: 100}
  empty_q:
    type: values
    rows: []
charts:
  active_chart:
    query: ok_q
    type: bar
    x: month
    y: revenue
  hidden_chart:
    query: empty_q
    type: bar
    x: month
    y: revenue
    title: "A very long chart title that would truncate if this chart were ever actually laid out and measured at any real width"
tabs:
  Active:
    rows: [{cols: [active_chart]}]
  Hidden:
    rows: [{cols: [hidden_chart]}]
"""
        board, executor = self._build(yaml_content, local_project)
        result = render(board, executor.ctx, executor.ledger, format="json")
        warning_keys = {(w.chart, w.code) for w in result.warnings}

        assert (
            "hidden_chart",
            WARN_QUERY_RETURNED_ZERO_ROWS.code,
        ) in warning_keys, (
            "an inactive tab's zero-row query is a real authoring defect "
            f"regardless of visibility: {result.warnings}"
        )
        assert not any(
            chart == "hidden_chart" and code == WARN_CHART_TITLE_TRUNCATED.code
            for chart, code in warning_keys
        ), (
            f"an inactive tab's chart was never laid out — title truncation "
            f"must not fire: {result.warnings}"
        )

    def test_chart_shared_by_active_and_inactive_tab_keeps_both_kinds(
        self, local_project
    ):
        """A chart placed in both the active tab (narrow — band width below
        the readability floor) and an inactive tab (full width — comfortably
        above it) must: keep its DATA detector (a sibling's zero-row query,
        proving the width gate isn't over-silencing the whole render), and
        fire its own GEOMETRY detector judged at the ACTIVE width, not the
        wide inactive placement's."""
        from dbt_charts.core.diagnostics import (
            WARN_BAR_BAND_WIDTH_TOO_NARROW,
            WARN_QUERY_RETURNED_ZERO_ROWS,
        )
        from dbt_charts.core.render.renderer import render

        categories = "\n".join(f"      - {{cat: c{i}, value: {i}}}" for i in range(200))
        yaml_content = f"""
title: Test
queries:
  empty_q:
    type: values
    rows: []
  many_q:
    type: values
    rows:
{categories}
charts:
  active_chart:
    query: empty_q
    type: bar
    x: cat
    y: value
  shared:
    query: many_q
    type: bar
    x: cat
    y: value
    style:
      orientation: vertical
tabs:
  Active:
    rows: [{{cols: [active_chart, shared]}}]
  Hidden:
    rows: [shared]
"""
        board, executor = self._build(yaml_content, local_project)
        result = render(board, executor.ctx, executor.ledger, format="json")
        warning_keys = {(w.chart, w.code) for w in result.warnings}

        assert (
            "active_chart",
            WARN_QUERY_RETURNED_ZERO_ROWS.code,
        ) in warning_keys, (
            "active_chart's zero-row query must still warn — the width "
            f"guard must not over-fire on the active tab: {result.warnings}"
        )
        assert (
            "shared",
            WARN_BAR_BAND_WIDTH_TOO_NARROW.code,
        ) in warning_keys, (
            "shared's 200 categories at its narrow active-tab column width "
            "must warn — judged against the wide inactive placement "
            f"instead, it would not: {result.warnings}"
        )

    def test_pie_placed_twice_at_different_widths_keeps_title_truncation(
        self, local_project
    ):
        """A pie chart placed in both an inactive tab (full width) and the
        active tab (a narrow two-column split) must have its GEOMETRY
        judged at the active tab's own real width — read straight off that
        placement's ``ResolvedLayoutItem``, never off ``ResolvedBoard.charts``'
        single catalog entry, which can hold a different placement's baked
        width entirely. Judging geometry off the catalog either uses the
        wrong width (the original bug) or, if the mismatch is detected and
        skipped instead, silently drops the detection-pass VL render that
        ``WARN-CHART-TITLE-TRUNCATED`` depends on — both silence a warning
        for a pie the user is actually looking at."""
        from dbt_charts.core.diagnostics import (
            WARN_CHART_TITLE_TRUNCATED,
            WARN_PIE_DOMINANT_SEGMENT,
        )
        from dbt_charts.core.render.renderer import render

        segments = "\n".join(
            f"      - {{cat: c{i}, value: {1000 if i == 0 else 1}}}" for i in range(8)
        )
        yaml_content = f"""
title: Test
queries:
  q:
    type: values
    rows:
{segments}
charts:
  shared_pie:
    query: q
    type: pie
    theta: value
    color: cat
    title: "A very long pie chart title that will not fit at a narrow two-column active-tab width whatsoever"
  spacer:
    query: q
    type: bar
    x: cat
    y: value
tabs:
  Inactive:
    rows: [{{cols: [shared_pie]}}]
  Active:
    rows: [{{cols: [shared_pie, spacer]}}]
"""
        board, executor = self._build(yaml_content, local_project)
        result = render(board, executor.ctx, executor.ledger, format="json")

        warning_keys = {(w.chart, w.code) for w in result.warnings}
        assert (
            "shared_pie",
            WARN_PIE_DOMINANT_SEGMENT.code,
        ) in warning_keys, (
            "pie's own DATA detector (dominant slice) must fire regardless "
            f"of which placement is judged: {result.warnings}"
        )
        assert (
            "shared_pie",
            WARN_CHART_TITLE_TRUNCATED.code,
        ) in warning_keys, (
            "a pie placed twice at different widths must still have its "
            f"title truncation judged at a real, laid-out width: {result.warnings}"
        )
