"""Tests for the page.html Jinja template + to_html chrome slot.

TDD gate for:
  1. Byte-identical output with chrome="" vs the prior f-string (golden test in
     TestHtmlPageByteIdentity); structural element checks in TestHtmlPageTemplateStructure.
  2. Chrome slot: non-empty chrome appears raw at the top of <body>.
  3. Static render has no nav / no chrome by default.
  4. Serve passes nav via chrome= and no string-replace artifact remains.
"""

from __future__ import annotations

import re
from collections.abc import Callable
from pathlib import Path

import pytest

from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.project import Project
from dbt_charts.core.render import render
from dbt_charts.core.render.converters.html import to_html
from dbt_charts.core.render.errors import RenderError

from ..._run import Run

_BOARD_YAML = """\
title: "Test Board"
queries:
  q: {type: values, rows: [{n: 1}]}
charts:
  t: {query: q, type: table}
rows: [t]
"""


_SIZED_SVG = (
    '<svg width="960.5" height="400" viewBox="0 0 960.5 400" '
    'data-dbt-page-title="T" data-dbt-lang="en" data-dbt-font-family="Inter" '
    'data-dbt-page-background="#fff"></svg>'
)


def _wrapper_rules(html: str) -> list[str]:
    """The bodies of every rule whose whole selector is the board wrapper."""
    return [
        " ".join(body.split())
        for body in re.findall(r"(?m)^\s*\.dbt-charts-wrapper \{([^}]*)\}", html)
    ]


@pytest.fixture
def executor(tmp_path: Path, local_project: Callable[..., Project]) -> Run:
    return Run(_BOARD_YAML, env=build_exec_env(local_project(tmp_path)))


class TestHtmlPageTemplateStructure:
    """page.html with chrome='' carries the same structural elements as the old
    f-string — DOCTYPE, title, style, body wrapper. (Byte-identity is pinned
    separately in TestHtmlPageByteIdentity.)"""

    def test_html_starts_with_doctype(self, executor: Run) -> None:
        result = render(executor.ctx, executor.ledger, format="html")
        html = result.output
        assert isinstance(html, str)
        assert html.startswith("<!DOCTYPE html>")

    def test_html_has_charset_meta(self, executor: Run) -> None:
        result = render(executor.ctx, executor.ledger, format="html")
        html = result.output
        assert isinstance(html, str)
        assert 'charset="UTF-8"' in html

    def test_html_title_contains_board_title(self, executor: Run) -> None:
        result = render(executor.ctx, executor.ledger, format="html")
        html = result.output
        assert isinstance(html, str)
        assert "<title>Test Board</title>" in html

    def test_html_wrapper_reads_metadata_from_canonical_svg(
        self, executor: Run
    ) -> None:
        svg = render(executor.ctx, executor.ledger, format="svg").output
        assert isinstance(svg, str)

        html = to_html(svg)

        assert "<title>Test Board</title>" in html
        background = re.search(r'data-dbt-page-background="([^"]*)"', svg)
        assert background is not None
        assert f"background-color: {background.group(1)};" in html

    @pytest.mark.parametrize(("language", "lang"), [("fr", "fr"), (None, "en")])
    def test_html_root_declares_the_board_language(
        self,
        tmp_path: Path,
        local_project: Callable[..., Project],
        language: str | None,
        lang: str,
    ) -> None:
        regional = f"regional:\n  language: {language}\n" if language else ""
        executor = Run(
            regional + _BOARD_YAML, env=build_exec_env(local_project(tmp_path))
        )

        html = render(executor.ctx, executor.ledger, format="html").output

        assert isinstance(html, str)
        assert f'<html lang="{lang}">' in html

    def test_html_root_has_no_lang_for_a_render_stored_before_the_attribute(
        self,
    ) -> None:
        svg = (
            '<svg width="10" data-dbt-page-title="T" data-dbt-font-family="Inter" '
            'data-dbt-page-background="#fff"></svg>'
        )
        assert "<html>" in to_html(svg)

    def test_html_wrapper_emits_font_family_declaration(self) -> None:
        svg = (
            '<svg width="10" data-dbt-page-title="T" data-dbt-lang="en" '
            "data-dbt-font-family=\"'Inter', sans-serif\" "
            'data-dbt-page-background="#fff"></svg>'
        )
        assert 'font-family: "Inter", sans-serif;' in to_html(svg)

    def test_html_wrapper_does_not_parse_the_svg_body_as_xml(self) -> None:
        svg = (
            '<svg width="10" data-dbt-page-title="Errors &amp; warnings" '
            'data-dbt-lang="en" '
            'data-dbt-font-family="Inter" data-dbt-page-background="#fff">'
            "<script>if (error && warning) { show(); }</script>"
            "</svg>"
        )

        html = to_html(svg)

        assert "<title>Errors &amp; warnings</title>" in html
        assert svg in html

    def test_html_wrapper_rejects_non_svg_artifact(self) -> None:
        with pytest.raises(RenderError, match="must start with an <svg> tag"):
            to_html("<div>not a dashboard artifact</div>")

    def test_html_wrapper_rejects_svg_missing_artifact_metadata(self) -> None:
        with pytest.raises(RenderError, match="missing data-dbt-page-title"):
            to_html("<svg></svg>")

    def test_html_title_is_escaped(
        self, tmp_path: Path, local_project: Callable[..., Project]
    ) -> None:
        executor = Run(
            'title: "A & B <test>"\ntext: hello\n',
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="html")
        html = rendered.output
        assert isinstance(html, str)
        assert "<title>A &amp; B &lt;test&gt;</title>" in html
        assert "<title>A & B <test></title>" not in html

    def test_html_has_inline_style_block(self, executor: Run) -> None:
        result = render(executor.ctx, executor.ledger, format="html")
        html = result.output
        assert isinstance(html, str)
        assert "<style>" in html

    def test_style_contains_emoji_font_face(self, executor: Run) -> None:
        result = render(executor.ctx, executor.ledger, format="html")
        html = result.output
        assert isinstance(html, str)
        # The emoji font-face CSS should be present in the style block
        assert "Noto Emoji" in html

    def test_style_contains_box_sizing(self, executor: Run) -> None:
        result = render(executor.ctx, executor.ledger, format="html")
        html = result.output
        assert isinstance(html, str)
        assert "box-sizing: border-box" in html

    def test_style_contains_body_rule(self, executor: Run) -> None:
        result = render(executor.ctx, executor.ledger, format="html")
        html = result.output
        assert isinstance(html, str)
        assert "margin: 0" in html
        assert "padding: 0" in html

    def test_html_has_dbt_charts_wrapper(self, executor: Run) -> None:
        result = render(executor.ctx, executor.ledger, format="html")
        html = result.output
        assert isinstance(html, str)
        assert 'class="dbt-charts-wrapper"' in html

    def test_html_has_svg_container(self, executor: Run) -> None:
        result = render(executor.ctx, executor.ledger, format="html")
        html = result.output
        assert isinstance(html, str)
        assert "dbt-charts-svg-container" in html

    def test_svg_sizing_rule_targets_only_the_root_svg(self, executor: Run) -> None:
        """The responsive sizing rule must use the child combinator.

        A descendant selector (`.dbt-charts-svg-container svg`) also matches the
        nested per-row/per-chart `<svg>` elements inside the board. CSS geometry
        properties override their width/height attributes, so `height: auto`
        inflates every nested viewport to the full board height and the default
        preserveAspectRatio then re-centers each row's viewBox vertically —
        pushing rows out of their layout slots and clipping the board bottom.
        """

        result = render(executor.ctx, executor.ledger, format="html")
        html = result.output
        assert isinstance(html, str)
        assert ".dbt-charts-svg-container > svg" in html
        assert ".dbt-charts-svg-container svg" not in html

    def test_root_svg_fills_the_page_width(self, executor: Run) -> None:
        """The HTML page is a fit-width host: the board scales to the window.

        The root SVG carries its content-measured width as a presentation
        attribute, which a stylesheet ``width`` outranks; with the ``viewBox``
        supplying the ratio, that scales the whole board to the container.
        Anchored to the start of the declaration because a plain substring test
        cannot tell ``width: 100%`` from ``max-width: 100%`` — the latter only
        ever shrinks the board and is what this rule replaced.
        """

        result = render(executor.ctx, executor.ledger, format="html")
        html = result.output
        assert isinstance(html, str)
        rule_start = html.index(".dbt-charts-svg-container > svg")
        rule = html[rule_start : html.index("}", rule_start)]
        assert re.search(r"(?m)^\s*width: 100%;", rule)

    def test_fit_width_stops_at_a_share_of_the_board_width(self) -> None:
        """Past the ceiling the wrapper stops and its auto margins center the
        board; the ceiling is the board's own width attribute times the percent
        the caller passes."""
        html = to_html(_SIZED_SVG, fit_width_max_percent=150)

        assert _wrapper_rules(html) == [
            "width: 100%; margin: 0 auto;",
            "max-width: calc(960.5px * 150 / 100);",
        ]

    def test_a_project_fit_width_ceiling_reaches_the_rendered_page(
        self, tmp_path: Path, local_project: Callable[..., Project]
    ) -> None:
        """A project's rendering.html.fit_width_max_percent is read from that
        project on the render path, with no process-wide config loaded."""
        (tmp_path / "dbt_charts.yml").write_text(
            "rendering:\n  html:\n    fit_width_max_percent: 200\n"
        )
        run = Run(_BOARD_YAML, env=build_exec_env(local_project(tmp_path)))

        html = render(run.ctx, run.ledger, format="html").output

        assert isinstance(html, str)
        assert any(rule.endswith("* 200 / 100);") for rule in _wrapper_rules(html))

    def test_html_wrapper_rejects_svg_missing_its_width(self) -> None:
        sizeless = '<svg data-dbt-page-title="T" data-dbt-font-family="Inter" '
        with pytest.raises(RenderError, match="missing its width"):
            to_html(sizeless + 'data-dbt-page-background="#fff"></svg>')

    @pytest.mark.parametrize("mode", ["fill", "fit-height", "actual"])
    def test_other_view_modes_release_the_ceiling(self, mode: str) -> None:
        """Fill window is fit width with no ceiling, and the two modes that size
        the SVG themselves need the whole window to center or scroll it in."""
        html = to_html(_SIZED_SVG)

        released = html[html.index(".dbt-view-fill .dbt-charts-wrapper") :]
        selectors, body = released[: released.index("}")].split("{")
        assert f".dbt-view-{mode} .dbt-charts-wrapper" in selectors
        assert body.strip() == "max-width: none;"

    def test_chrome_empty_adds_nothing_before_wrapper(self, executor: Run) -> None:
        result = render(executor.ctx, executor.ledger, format="html")
        html = result.output
        assert isinstance(html, str)
        # With no chrome, the body should open directly to the wrapper div
        # (no extra content between <body> and <div class="dbt-charts-wrapper">)
        body_start = html.index("<body>")
        wrapper_start = html.index('<div class="dbt-charts-wrapper">')
        between = html[body_start + len("<body>") : wrapper_start].strip()
        assert between == "", f"Unexpected content before wrapper: {between!r}"


class TestCssFontFamilyStack:
    def test_quotes_named_families_but_not_generic_keywords(self) -> None:
        from dbt_charts.core.render.converters.html import _css_font_family_stack

        assert _css_font_family_stack("'Inter', sans-serif") == '"Inter", sans-serif'


class TestChromeSlot:
    """chrome= value must appear raw at the top of <body>, before dbt-charts-wrapper."""

    def test_chrome_appears_in_body(self, executor: Run) -> None:
        chrome_html = "<div class='dbt-nav'>Nav Here</div>"
        result = render(
            executor.ctx, executor.ledger, format="html", chrome=chrome_html
        )
        html = result.output
        assert isinstance(html, str)
        assert chrome_html in html

    def test_chrome_is_not_escaped(self, executor: Run) -> None:
        chrome_html = "<div class='dbt-nav'>X</div>"
        result = render(
            executor.ctx, executor.ledger, format="html", chrome=chrome_html
        )
        html = result.output
        assert isinstance(html, str)
        # Must appear as raw HTML, not escaped
        assert "<div class='dbt-nav'>" in html
        assert "&lt;div" not in html

    def test_chrome_appears_before_wrapper(self, executor: Run) -> None:
        chrome_html = "<div class='dbt-nav'>Nav</div>"
        result = render(
            executor.ctx, executor.ledger, format="html", chrome=chrome_html
        )
        html = result.output
        assert isinstance(html, str)
        chrome_pos = html.index(chrome_html)
        wrapper_pos = html.index('class="dbt-charts-wrapper"')
        assert chrome_pos < wrapper_pos, "chrome must appear before dbt-charts-wrapper"

    def test_chrome_appears_after_body_tag(self, executor: Run) -> None:
        chrome_html = "<div class='dbt-nav'>Nav</div>"
        result = render(
            executor.ctx, executor.ledger, format="html", chrome=chrome_html
        )
        html = result.output
        assert isinstance(html, str)
        body_pos = html.index("<body>")
        chrome_pos = html.index(chrome_html)
        assert body_pos < chrome_pos, "chrome must appear after <body>"

    def test_to_html_accepts_chrome_kwarg(self, executor: Run) -> None:
        """to_html reads chrome from **options."""

        chrome_html = "<nav>CHROME</nav>"
        svg = render(executor.ctx, executor.ledger, format="svg").output
        assert isinstance(svg, str)
        html = to_html(svg, chrome=chrome_html)
        assert "<nav>CHROME</nav>" in html
        assert "&lt;nav&gt;" not in html

    def test_to_html_default_chrome_is_empty(self, executor: Run) -> None:
        """to_html with no chrome= must produce no extra content before wrapper."""

        svg = render(executor.ctx, executor.ledger, format="svg").output
        assert isinstance(svg, str)
        html = to_html(svg)
        body_start = html.index("<body>")
        wrapper_start = html.index('<div class="dbt-charts-wrapper">')
        between = html[body_start + len("<body>") : wrapper_start].strip()
        assert between == ""


class TestHtmlPageEscaping:
    """Security-critical HTML escaping must hold for titles with special characters."""

    def test_title_with_special_chars_is_html_escaped(
        self, tmp_path: Path, local_project: Callable[..., Project]
    ) -> None:
        # Title with a quote + ampersand + angle bracket exercises the escaping.
        executor = Run(
            "title: 'Sales \"Q3\" & <co>'\ntext: hi\n",
            env=build_exec_env(local_project(tmp_path)),
        )

        svg = render(executor.ctx, executor.ledger, format="svg").output
        assert isinstance(svg, str)
        html = to_html(svg, chrome="")

        # charset and structural elements must be present
        assert 'charset="UTF-8"' in html
        assert 'class="dbt-charts-wrapper"' in html
        assert "Noto Emoji" in html

        # Security-critical: the <title> element specifically must not contain raw
        # quote, angle, or ampersand characters — they must all be entity-escaped.
        title_match = re.search(r"<title>([^<]*)</title>", html)
        assert title_match is not None, "Expected a <title> element in rendered HTML"
        title_inner = title_match.group(1)
        assert '"' not in title_inner
        assert "<" not in title_inner
        # Every `&` must be the start of an HTML entity — no bare ampersand survives.
        assert re.search(r"&(?!amp;|lt;|gt;|quot;|#)", title_inner) is None
        # Title content survives escaping (sanity check on the happy path).
        assert "Sales" in title_inner


class TestHostilePageBackground:
    def test_css_breaking_page_background_raises(self) -> None:
        svg = (
            '<svg width="10" data-dbt-page-title="t" data-dbt-font-family="serif" '
            'data-dbt-page-background="red;} body{x:y}"></svg>'
        )
        with pytest.raises(RenderError):
            to_html(svg)


class TestTruncatedNotice:
    """The engine words the page notice on the root when a limit cut a chart's data;
    the page shows it above the board."""

    _ROOT = (
        '<svg width="10" data-dbt-page-title="T" data-dbt-lang="en" '
        'data-dbt-font-family="Inter" data-dbt-page-background="#fff"'
    )

    def test_cut_board_shows_the_notice(self) -> None:
        svg = self._ROOT + ' data-dbt-truncated-notice="Some &lt;numbers&gt;"></svg>'

        html = to_html(svg)

        notice = re.search(
            r'<p class="dbt-truncated-notice" role="status">(.*?)</p>', html
        )
        assert notice is not None
        assert notice.group(1) == "Some &lt;numbers&gt;"
        assert html.index('class="dbt-truncated-notice"') < html.index(
            '<div class="dbt-charts-wrapper"'
        )

    def test_uncut_board_has_no_notice(self) -> None:
        assert 'class="dbt-truncated-notice"' not in to_html(self._ROOT + "></svg>")
