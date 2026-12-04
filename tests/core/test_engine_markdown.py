"""`_engine` reads a markdown board: its board mapping, the other frontmatter keys, the fences."""

import datetime

import pytest

from dbt_charts import _engine
from dbt_charts.core.parse.markdown_board import (
    ChartFence,
    markdown_board_yaml,
    read_markdown_board,
)

BOARD_WITH_A_FENCE = (
    "---\nowner: me\nboard:\n  title: T\n  queries:\n    q:\n      rows:\n"
    "        - n: 1\n---\nIntro\n\n```charts\ntype: kpi\nquery: q\nvalue: n\n```\n\nOutro\n"
)


def test_a_document_is_its_prose_and_every_frontmatter_key_is_metadata() -> None:
    read = read_markdown_board(
        "---\nstatus: open\ndue: 2026-01-02\n---\n# Title\n\nprose\n"
    )

    assert read.board == {"rows": [{"text": "# Title\n\nprose"}]}
    assert read.metadata == {"status": "open", "due": datetime.date(2026, 1, 2)}
    assert read.fences == []


def test_a_board_fence_becomes_a_row_between_the_prose_rows() -> None:
    read = read_markdown_board(BOARD_WITH_A_FENCE)

    assert read.board == {
        "title": "T",
        "queries": {"q": {"rows": [{"n": 1}]}},
        "rows": [
            {"text": "Intro"},
            {"type": "kpi", "query": "q", "value": "n"},
            {"text": "Outro"},
        ],
    }
    assert read.metadata == {"owner": "me"}


def test_a_fence_reports_its_lines_and_its_row_in_that_order() -> None:
    assert read_markdown_board(BOARD_WITH_A_FENCE).fences == [ChartFence(11, 15, 1)]

    named = read_markdown_board("```charts\nrows:\n  - text: hi\n```\n\nafter\n")

    assert named.board == {"rows": [{"rows": [{"text": "hi"}]}, {"text": "after"}]}
    assert named.fences == [ChartFence(0, 3, 0)]


def test_a_board_without_a_body_keeps_an_empty_text() -> None:
    assert read_markdown_board("---\nboard:\n  title: T\n---\n").board == {
        "title": "T",
        "text": "",
    }


def test_the_compile_yaml_is_the_board_mapping_dumped_in_order() -> None:
    assert (
        markdown_board_yaml("---\nboard:\n  title: T\n---\n") == "title: T\ntext: ''\n"
    )


@pytest.mark.parametrize(
    ("text", "message"),
    [
        (
            "---\nboard: nope\n---\n",
            "'board:' in markdown frontmatter must be a YAML mapping",
        ),
        (
            "```charts title=x\nrows: []\n```\n",
            "A `charts` fence takes no options, got 'title=x'",
        ),
    ],
)
def test_a_board_the_engine_cannot_read_is_a_value_error(
    text: str, message: str
) -> None:
    with pytest.raises(ValueError, match="ERR-VALIDATION-FIELD") as raised:
        read_markdown_board(text)
    assert message in str(raised.value)


@pytest.mark.parametrize(
    ("text", "in_boards", "named", "is_board"),
    [
        ("# notes\n", False, False, False),
        ("# notes\n", False, True, False),
        ("# notes\n", True, False, True),
        ("---\nboard:\n  title: t\n---\nbody\n", False, False, True),
        ("```charts\nrows: []\n```\n", False, False, False),
        ("```charts\nrows: []\n```\n", False, True, True),
        ("```charts\nrows: []\n```\n", True, False, True),
    ],
)
def test_a_file_is_a_board_by_its_place_its_name_or_its_frontmatter(
    text: str, in_boards: bool, named: bool, is_board: bool
) -> None:
    assert _engine.is_markdown_board_content(text, in_boards, named) is is_board


def test_a_chart_fence_is_found_without_reading_what_is_in_it() -> None:
    assert _engine.has_chart_fence("```charts\nnot: [valid\n```\n")
    assert not _engine.has_chart_fence("```python\nprint(1)\n```\n")
