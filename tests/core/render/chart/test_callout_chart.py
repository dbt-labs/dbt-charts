"""Tests for callout chart type (replaces type: error)."""

from __future__ import annotations

import re
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.config import reset_config
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render
from dbt_charts.core.render.svg_utils import extract_svg_dimensions

from ...._run import Run, planned
from ..._engine_render import render_chart_result
from ..._one_chart_board import chart_svg
from ..._svg_render import render_board_to_svg
from ._callout_test_helpers import compute_svg_text_fills, tone_colors


@pytest.fixture(autouse=True)
def reset_config_autouse():
    reset_config()
    yield
    reset_config()


# --- Color resolution by tone ---


def test_callout_default_tone_is_info() -> None:
    """When tone is omitted, authored callouts resolve info.* palette roles."""
    svg = _render_callout(None)

    _assert_colors(svg, tone_colors("info"))
    assert "info.bg" not in svg


# --- Authored colors vs. tone: the tone fills only what the author left unset ---

_AUTHORED_COLORS = {
    "background": "#0b1f3a",
    "border": {"color": "#ff8800"},
    "title": {"font": {"color": "#fefefe"}},
    "message": {"font": {"color": "#dddddd"}},
}


def _render_callout(style: dict | None, board_style: dict | None = None) -> str:
    """Draw one callout, titled and messaged, in a board; return the svg."""
    return chart_svg(
        {
            "type": "callout",
            "title": "Status",
            "message": "Details",
            **({"style": style} if style else {}),
        },
        board_style=board_style,
    )


def _assert_colors(svg: str, expected: tuple[str, str, str, str]) -> None:
    """The callout paints (background, border, title ink, message ink)."""
    background, border, title, message = expected
    assert f'fill="{background}" stroke="{border}"' in svg
    fills = compute_svg_text_fills(svg)
    assert (fills["Status"], fills["Details"]) == (title, message)


def test_authored_colors_beat_a_non_default_tone() -> None:
    svg = _render_callout({"tone": "warning", **_AUTHORED_COLORS})

    _assert_colors(svg, ("#0b1f3a", "#ff8800", "#fefefe", "#dddddd"))
    assert tone_colors("warning")[0] not in svg


def test_tone_fills_only_the_colors_left_unset() -> None:
    svg = _render_callout({"tone": "warning", "background": "#0b1f3a"})

    _bg, border, solid, text = tone_colors("warning")
    _assert_colors(svg, ("#0b1f3a", border, solid, text))


def test_board_callout_colors_beat_tone_and_chart_tone_rederives_the_rest() -> None:
    """A board-authored color survives a chart-local tone change; the colors
    the board left unset follow the chart's tone, not the board's."""
    board = {
        "charts": {
            "callout": {
                "tone": "warning",
                "background": "#0b1f3a",
                "title": {"font": {"color": "#fefefe"}},
            }
        }
    }
    svg = _render_callout({"tone": "positive"}, board)

    _bg, border, _solid, text = tone_colors("positive")
    _assert_colors(svg, ("#0b1f3a", border, "#fefefe", text))


def test_board_message_color_beats_tone() -> None:
    board = {"charts": {"callout": {"message": {"font": {"color": "#dddddd"}}}}}
    svg = _render_callout({"tone": "warning"}, board)

    assert compute_svg_text_fills(svg)["Details"] == "#dddddd"


def test_board_tone_alone_colors_the_callout() -> None:
    svg = _render_callout(None, {"charts": {"callout": {"tone": "warning"}}})

    _assert_colors(svg, tone_colors("warning"))


def test_chart_color_beats_board_color() -> None:
    board = {"charts": {"callout": {"background": "#0b1f3a"}}}
    svg = _render_callout({"background": "#123456"}, board)

    assert 'fill="#123456"' in svg
    assert 'fill="#0b1f3a"' not in svg


def test_board_font_color_does_not_override_tone_ink() -> None:
    """A board-wide font color is not a callout color: the tone still inks
    the title and message."""
    board = {"font": {"color": "#123456"}, "charts": {"font": {"color": "#654321"}}}
    svg = _render_callout({"tone": "warning"}, board)

    _assert_colors(svg, tone_colors("warning"))


def test_chart_by_tone_follows_the_tone_after_a_board_set_a_color() -> None:
    board = {
        "charts": {"callout": {"background": "#0b1f3a", "border": {"color": "#ff8800"}}}
    }
    svg = _render_callout(
        {"tone": "warning", "background": "by_tone", "border": {"color": "by_tone"}},
        board,
    )

    _assert_colors(svg, tone_colors("warning"))


def test_no_by_tone_survives_into_the_resolved_callout() -> None:
    svg = _render_callout({"tone": "negative"})

    assert "by_tone" not in svg


def test_authored_palette_tokens_resolve_to_hex() -> None:
    board = {"charts": {"callout": {"border": {"color": "positive.border"}}}}
    svg = _render_callout(
        {"background": "warning.bg", "title": {"font": {"color": "negative.solid"}}},
        board,
    )

    _assert_colors(
        svg,
        (
            tone_colors("warning")[0],
            tone_colors("positive")[1],
            tone_colors("negative")[2],
            tone_colors("info")[3],
        ),
    )
    assert "warning.bg" not in svg
    assert "positive.border" not in svg


# --- Render behavior ---


def test_callout_renders_message_and_title() -> None:
    svg = chart_svg(
        {
            "type": "callout",
            "title": "Important Notice",
            "message": "This chart requires review.",
        }
    )
    assert "Important Notice" in svg
    assert "This chart requires review" in svg
    assert "add data" not in svg.lower()


def test_callout_plans_no_query_and_renders_its_message() -> None:
    """A callout reads no query of its own, so its board plans none to run."""
    run = Run(
        "charts:\n  c:\n    type: callout\n    message: No query should run\n"
        "rows:\n  - c\n",
        env=build_exec_env(FilesystemProject(Path.cwd())),
    )
    assert run.ctx.plan["queries"] == {}
    rendered = render(run.ctx, run.ledger, format="svg")
    assert not rendered.chart_errors
    assert isinstance(rendered.output, str)
    svg_text = re.sub(r"\s+", " ", re.sub(r"<[^>]+>", " ", rendered.output)).strip()
    assert "No query should run" in svg_text


def test_callout_compiles_successfully() -> None:
    planned(
        """
charts:
  notice:
    type: callout
    message: "This dashboard is under construction."
rows:
  - notice
"""
    )


def test_callout_with_tone_compiles_successfully() -> None:
    planned(
        """
charts:
  warn:
    type: callout
    style:
      tone: warning
    message: "Some data may be incomplete."
rows:
  - warn
"""
    )


# --- Callout card render ---

_MISSING_COLUMN_ROWS = [{"region": "East", "revenue": 10}]


def _text_nodes(svg: str) -> list[str]:
    """The inner markup of every painted `<text>`: not the attributes, such as the
    chart root's `data-chart-title`, that carry the title as authored."""
    return re.findall(r"<text[^>]*>(.*?)</text>", svg, re.DOTALL)


def _failed_tile_svg(column: str) -> str:
    """A bar chart whose `y` names a column the query lacks, drawn as an error tile."""
    result = render_chart_result(
        {"type": "bar", "x": "region", "y": column}, _MISSING_COLUMN_ROWS
    )
    assert [e.code for e in result.chart_errors] == ["ERR-CHART-COLUMN-NOT-IN-RESULT"]
    assert isinstance(result.output, str)
    return result.output


def test_callout_section_gap_sets_the_card_height() -> None:
    chart = {
        "type": "callout",
        "title": "Migration test",
        "message": "structural style must come from charts.callout",
    }
    tall = chart_svg({**chart, "style": {"section_gap": 42}})

    assert (
        extract_svg_dimensions(tall).height
        > extract_svg_dimensions(chart_svg(chart)).height
    )


def test_callout_without_title_skips_fabricated_heading() -> None:
    """No title means message-only; the renderer must not invent a chart-id heading."""
    svg = chart_svg({"type": "callout", "message": "All values are reported in USD."})

    assert "All values are reported in USD." in svg
    assert "Callout:" not in svg
    assert "quiet_note" not in svg


def test_callout_without_code_has_no_doc_link() -> None:
    svg = chart_svg({"type": "callout", "message": "Something went wrong."})

    assert "<a href=" not in svg


def test_error_tile_with_code_badge_converts_to_png() -> None:
    """The badge's <a> must use plain SVG2 href — xlink:href without an
    xmlns:xlink declaration crashes vl_convert's PNG rasterization."""
    from dbt_charts.core.render.converters.png import to_png

    png_bytes = to_png(_failed_tile_svg("revenu"))

    assert png_bytes.startswith(b"\x89PNG")


# --- Markdown rendering in title and message ---


def test_message_renders_bold_and_inline_code() -> None:
    """**bold** and `code` in message must produce SVG styling, not literal markdown syntax."""
    svg = chart_svg({"type": "callout", "message": "This is **bold** and `code` text."})

    assert "**bold**" not in svg
    assert "`code`" not in svg
    assert "bold" in svg
    assert "code" in svg
    # mdsvg emits font-weight inline for bold spans
    assert "font-weight: bold" in svg or "font-weight:bold" in svg


def test_title_supports_markdown() -> None:
    """title with **bold** must produce bold SVG styling, not literal asterisks."""
    svg = chart_svg(
        {"type": "callout", "title": "**Important** Notice", "message": "Details here."}
    )

    painted = " ".join(re.sub(r"<[^>]+>", "", t) for t in _text_nodes(svg))
    assert "**Important**" not in painted
    assert "Important" in painted
    assert "font-weight: bold" in svg or "font-weight:bold" in svg


def test_message_with_link_produces_anchor_element() -> None:
    """[text](url) in message must produce an SVG <a> element, not literal bracket syntax."""
    svg = chart_svg(
        {
            "type": "callout",
            "message": "See the [docs](https://example.com/docs) for details.",
        }
    )

    assert "[docs]" not in svg
    assert "docs" in svg
    assert "<a " in svg
    assert "example.com" in svg


def test_height_accounts_for_markdown_list_content() -> None:
    """A bullet list in message must produce a taller card than a single-line message."""
    svg_single = chart_svg({"type": "callout", "message": "Short message."})
    svg_list = chart_svg(
        {
            "type": "callout",
            "message": "Issues found:\n- First issue here\n- Second issue here\n- Third issue here",
        }
    )

    assert (
        extract_svg_dimensions(svg_list).height
        > extract_svg_dimensions(svg_single).height
    )


def test_authored_callout_message_renders_markdown() -> None:
    """Authored callouts parse bold and inline code."""
    svg = chart_svg(
        {
            "type": "callout",
            "message": "**Column not found** in source table. Column: `revenue`.",
        }
    )

    assert "**Column" not in svg
    assert "`revenue`" not in svg
    assert "revenue" in svg
    assert "font-weight: bold" in svg or "font-weight:bold" in svg


def test_runtime_error_callout_underscores_render_as_literal_text() -> None:
    """Runtime error callouts must not parse _name_ as italic.

    Python identifiers like _variable_name_, SQL table names, and traceback
    fragments routinely contain underscores and asterisks that Markdown would
    otherwise interpret as italic/bold markers.
    """
    svg = _failed_tile_svg("_revenue_total_")

    assert "_revenue_total_" in svg
    assert "font-style: italic" not in re.sub(r"@font-face\s*\{[^}]*\}", "", svg)


def test_error_tile_link_label_is_short_and_the_url_stays_in_href() -> None:
    """The doc URL stays in href, not as visible card text."""
    svg = _failed_tile_svg("revenu")

    link = re.search(r'<a href="([^"]+)"[^>]*>', svg)
    assert link is not None
    text_contents = re.findall(r"<text[^>]*>([^<]*)</text>", svg)
    assert "About this error" in text_contents
    assert link.group(1) not in text_contents


def test_title_renders_in_tone_solid_color_not_message_color() -> None:
    """Title must use {tone}.solid color, not {tone}.text (message color).

    Regression: when only the message style_block was emitted, both title and
    message elements shared the same .md-text CSS rule, so the title rendered in
    the wrong color. The fix (mdsvg scopes each renderer's `.md-*` classes to a
    hash of its own style) gives title and message distinct scopes whenever
    their colors differ, so the two rules coexist without collision.
    """
    _bg, _border, title_color, message_color = tone_colors("warning")
    assert title_color != message_color, "pre-condition: warning.solid ≠ warning.text"

    svg = chart_svg(
        {
            "type": "callout",
            "title": "**Important** Warning",
            "message": "Check your settings.",
            "style": {"tone": "warning"},
        }
    )

    # Title and message text land on distinct scoped classes, not one shared rule.
    text_classes = set(re.findall(r'class="(md-[0-9a-f]{8}-text)"', svg))
    assert len(text_classes) == 2, f"expected two distinct .md-*-text scopes: {svg}"
    # Both tone colors appear in the SVG (in their respective scoped CSS rules).
    assert title_color in svg, f"title color {title_color!r} must appear in SVG"
    assert message_color in svg, f"message color {message_color!r} must appear in SVG"


def test_link_href_with_md_path_segment_is_not_corrupted() -> None:
    """Class scoping must never rewrite .md-* substrings in link hrefs or text.

    Regression: an earlier implementation applied a CSS-selector regex (`.md-X`)
    to rendered elements (not just the style block), which would silently
    corrupt any href or text containing a `.md-<letters>` substring.
    """
    url = "https://docs.example.com/.md-guide/config"
    svg = chart_svg(
        {"type": "callout", "message": f"See the [guide]({url}) for details."}
    )

    assert url in svg, f"href {url!r} must be preserved verbatim; got: {svg[:800]}"


def test_javascript_link_href_is_stripped() -> None:
    """javascript: hrefs must not render as live anchors — XSS sink.

    Regression: mdsvg applies no URL-scheme filtering; callout SVGs are
    inlined into the Cloud HTML page so a live <a href="javascript:...">
    is directly clickable by any user viewing the dashboard.
    """
    svg = chart_svg(
        {
            "type": "callout",
            "message": "[click here](javascript:alert(document.cookie))",
        }
    )

    assert "javascript:" not in svg, (
        "javascript: href must be stripped from callout SVG"
    )


def test_different_width_same_content_produces_distinct_clip_ids() -> None:
    """Same title/message/tone at different widths must not share clip-path ids.

    Regression: width was excluded from callout_hash, so identical-content
    callouts at different column widths shared the same clip-path id. In a
    shared SVG root, duplicate ids resolve to the first definition, causing
    the second callout to clip to the wrong geometry.
    """
    board = "width: {width}\ncharts:\n  c:\n    type: callout\n    message: {message}\nrows:\n  - c\n"
    long_message = "word " * 150  # long enough to trigger clipping at narrow widths

    svg_narrow = render_board_to_svg(board.format(width=180, message=long_message))
    svg_wide = render_board_to_svg(board.format(width=480, message=long_message))

    narrow_clip_ids = set(re.findall(r'id="((?:msg|title)-clip-[^"]+)"', svg_narrow))
    wide_clip_ids = set(re.findall(r'id="((?:msg|title)-clip-[^"]+)"', svg_wide))

    # If either produces clip-path defs (long enough to overflow), ids must differ.
    if narrow_clip_ids and wide_clip_ids:
        shared = narrow_clip_ids & wide_clip_ids
        assert not shared, f"Clip-path id collision at different widths: {shared}"


def test_callout_code_paints_in_the_theme_code_font() -> None:
    """A callout's markdown code takes the theme's code family, the font it is
    measured in."""
    svg = chart_svg(
        {"type": "callout", "message": "use `x`"},
        board_style={"text": {"code": {"font": {"family": "'Fira Code', monospace"}}}},
    )

    code_rule = next(line for line in svg.splitlines() if "-code {" in line)
    assert "Fira Code" in code_rule


def test_board_with_same_tone_callouts_shares_one_style_block() -> None:
    """End-to-end: two same-tone callouts on one board, rendered through the
    real render() pipeline, share one style block -- pins that
    the board's style-block dedup pass actually runs on a real
    board (each callout emits its own complete, content-addressed CSS on its
    own, via mdsvg's own class scoping; the pass collapses the two identical
    copies once they land in one document). Resolves the actual cascade
    winner for each callout's text, not just that both colors appear
    somewhere in the document, and that the dedup pass didn't drop a rule
    some element still needs."""
    svg = render_board_to_svg(
        """
title: Callout Dedup Board
charts:
  c1:
    type: callout
    message: First message
  c2:
    type: callout
    message: Second message
cols: [c1, c2]
"""
    )
    assert "First message" in svg
    assert "Second message" in svg

    rendered = compute_svg_text_fills(svg)
    assert rendered["First message"] == rendered["Second message"]

    # The actual dedup: the two callouts' identical CSS collapses to one block.
    charts_svg = svg.split('id="chart-c1"', 1)[1]
    assert charts_svg.count("<style>") == 1


def test_board_dedup_pass_never_drops_a_rule_a_class_still_needs() -> None:
    """End-to-end completeness check: on a board with several callouts (some
    sharing a tone, some not) mixed with `text:` prose, every content-derived
    `class="md-<hash>-*"` token an element actually carries resolves to some
    rule still present in the final SVG -- and, since this board also mixes
    tones, that each callout's text actually resolves to its own tone's
    color through the real dedup pass, not a hand-concatenated string."""
    svg = render_board_to_svg(
        """
text: Board intro copy
charts:
  c1:
    type: callout
    message: First info callout
  c2:
    type: callout
    message: Second info callout
  c3:
    type: callout
    message: A warning callout
    style:
      tone: warning
cols: [c1, c2, c3]
"""
    )
    used = {
        cls
        for m in re.finditer(r'class="([^"]*)"', svg)
        for cls in m.group(1).split()
        if cls.startswith("md-")
    }
    defined = set(re.findall(r"\.(md-[0-9a-f]+-[a-z]+)\s*\{", svg))
    assert used, "test setup should exercise at least one mdsvg class"
    assert used <= defined, f"classes used with no matching rule: {used - defined}"

    rendered = compute_svg_text_fills(svg)
    info_color = rendered["First info callout"]
    assert rendered["Second info callout"] == info_color
    assert rendered["A warning callout"] != info_color


def test_visible_callout_is_unaffected_by_a_hidden_sibling_sharing_its_style() -> None:
    """The dedup pass runs on the fully assembled board SVG, after layout has
    already decided what's visible -- a `visible: false` item's content never
    reaches that string in the first place, so it can neither contribute a
    rule to dedupe against nor be depended on by anything that does ship."""
    svg = render_board_to_svg(
        """
title: Hidden Sibling Dedup
charts:
  visible_callout:
    type: callout
    message: Visible message
  hidden_callout:
    type: callout
    message: Hidden message
rows:
  - visible_callout
  - visible: false
    rows:
      - hidden_callout
"""
    )
    assert "Visible message" in svg
    assert "Hidden message" not in svg

    rendered = compute_svg_text_fills(svg)
    assert "Visible message" in rendered
