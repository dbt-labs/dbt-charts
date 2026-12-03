"""How ``style.title.font.case`` transforms a title's words."""

from __future__ import annotations

import dataclasses
from collections.abc import Iterator
from pathlib import Path

import pytest

from dbt_charts.core.compile.config import get_theme_style
from dbt_charts.core.compile.image_assets import image_scope
from dbt_charts.core.compile.models.style.resolved import ResolvedStyle
from dbt_charts.core.compile.resolve.style.board import resolve_style
from dbt_charts.core.compile.resolve.style.markdown_style import title_blocks
from mdsvg.types import Heading, SpanType

from ...conftest import InMemoryProject

_TALL = '<svg xmlns="http://www.w3.org/2000/svg" width="40" height="120"></svg>'
_CHARTS = "charts"


@pytest.fixture(autouse=True)
def _project() -> Iterator[None]:
    with image_scope(InMemoryProject(Path("/proj"), {"charts/tall.svg": _TALL})):
        yield


def _cased(case: str) -> ResolvedStyle:
    style = resolve_style(get_theme_style())
    font = style.title.font.model_copy(update={"case": case})
    return dataclasses.replace(
        style, title=style.title.model_copy(update={"font": font})
    )


def _cased_words(title: str, case: str) -> list[str]:
    (heading,) = title_blocks(title, title, 1, _cased(case), _CHARTS, None)
    assert isinstance(heading, Heading)
    return [s.text for s in heading.spans if s.span_type is not SpanType.IMAGE]


class TestTitleCase:
    """``style.title.font.case`` transforms a title's words as one string,
    whatever inline formatting splits them into spans."""

    def test_sentence_case_capitalizes_only_the_first_word(self) -> None:
        assert _cased_words("top 10 **customers**", "sentence") == [
            "Top 10 ",
            "customers",
        ]

    def test_title_case_treats_an_emphasized_small_word_as_mid_title(self) -> None:
        assert _cased_words("revenue **of** the year", "title") == [
            "Revenue ",
            "of",
            " the Year",
        ]

    def test_image_url_keeps_its_case(self) -> None:
        (heading,) = title_blocks(
            "![logo](tall.svg) sales",
            "![logo](tall.svg) sales",
            1,
            _cased("upper"),
            _CHARTS,
            None,
        )
        assert isinstance(heading, Heading)
        image, words = heading.spans
        assert image.url is not None and image.url.startswith("data:image/svg+xml")
        assert words.text == " SALES"

    def test_camel_case_keeps_the_formatting(self) -> None:
        assert _cased_words("top **customers**", "camel") == ["top", "customers"]

    @pytest.mark.parametrize(
        ("title", "words"),
        [
            ("re**venue** growth", ["Re", "venue", " Growth"]),
            ("**Sales**force overview", ["Sales", "force Overview"]),
            ("what it is **for**", ["What It Is ", "For"]),
        ],
    )
    def test_title_case_reads_across_emphasis(
        self, title: str, words: list[str]
    ) -> None:
        assert _cased_words(title, "title") == words

    def test_a_title_prints_as_typed_unless_the_theme_sets_a_case(self) -> None:
        style = resolve_style(get_theme_style())
        (heading,) = title_blocks(
            "re**venue** growth", "re**venue** growth", 1, style, _CHARTS, None
        )
        assert isinstance(heading, Heading)
        assert [s.text for s in heading.spans] == ["re", "venue", " growth"]

    def test_upper_case_that_lengthens_a_word_keeps_every_letter(self) -> None:
        assert _cased_words("straße **x**", "upper") == ["STRASSE ", "X"]

    @pytest.mark.parametrize("case", ["none", "title", "upper", "sentence", "camel"])
    def test_a_letter_whose_case_changes_its_length_never_raises(
        self, case: str
    ) -> None:
        # "İ".lower() is two code points: an edge counted in one casing is
        # off by one in the other.
        assert _cased_words("İstanbul **sales** x", case)

    def test_upper_case_of_a_dotted_capital_i_keeps_it(self) -> None:
        assert _cased_words("İstanbul sales", "upper") == ["İSTANBUL SALES"]

    def test_title_case_capitalizes_only_the_first_span(self) -> None:
        assert _cased_words("the lord of **the** rings", "title") == [
            "The Lord of ",
            "the",
            " Rings",
        ]

    def test_title_case_leaves_inline_code_alone(self) -> None:
        assert _cased_words("the `sql_query` guide", "title") == [
            "The ",
            "sql_query",
            " Guide",
        ]
