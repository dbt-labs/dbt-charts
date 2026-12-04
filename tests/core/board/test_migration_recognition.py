"""Recognition must not treat a *newer* construct as a reason to skip migration.

Recognition answers one question: which transition chain does this document
enter at? A document carrying a key that postdates every retained grammar is
still an old document — the newer key is not evidence of a different grammar.
Scoring it as a mismatch silently disabled migration and surfaced the stale
syntax as unrelated validation errors, with no signal that a migration had been
skipped.
"""

from __future__ import annotations

import warnings
from copy import deepcopy
from datetime import date
from typing import cast

import pytest

from dbt_charts.core.migrations import (
    SchemaMigrationWarning,
    migrate_board_yaml_text,
    prepare_board_mapping,
)
from dbt_charts.core.schema_catalog import JsonObject


def test_the_file_writer_will_not_strip_a_chart_named_after_a_deletion_tail() -> None:
    """The disk half of the collision, which the in-memory tests cannot reach.

    ``dct migrate`` rewrites files. Before the positional gate it stripped a
    ``tooltip:`` block from a chart the author had named ``bar`` and wrote the
    result back — the collision, made permanent. The in-memory guard cannot
    catch that on its own: with both appliers ungated they agree, so the
    text-vs-memory divergence check passes and the file is written.

    Pinned on the real writer rather than through ``compile()``, because the two
    appliers are separate code paths and only one of them is gated.
    """
    from dbt_charts.core.migrations import (
        IncompleteMigrationError,
    )

    text = (
        "title: T\n"
        "queries:\n"
        "  q1:\n"
        '    sql: "select 1 as a, 2 as b"\n'
        "    source: test\n"
        "charts:\n"
        "  bar:\n"  # the author's chart id collides with the `bar` family tail
        "    type: bar\n    query: q1\n    x: a\n    y: b\n"
        "    tooltip: {enabled: true}\n"
        "  other:\n"  # a genuinely retired tail, so the boundary is recognized
        "    type: line\n    query: q1\n    x: a\n    y: b\n"
        "    style:\n"
        '      tooltip: {format: ".2f"}\n'
        "rows: [bar, other]\n"
    )

    with pytest.raises(IncompleteMigrationError):
        migrate_board_yaml_text(text)


def _at(document: JsonObject, *keys: str) -> JsonObject:
    node = document
    for key in keys:
        node = cast(JsonObject, node[key])
    return node


def _retired_board(**root: object) -> JsonObject:
    """A board whose only defect is a construct the real catalog can migrate.

    ``style.axis_y.format`` moved under ``labels:`` in a retained transition;
    the tests below assert it actually migrated, so this fixture fails loudly
    rather than passing vacuously if that transition ages out of the window.
    """
    return cast(
        JsonObject,
        {
            "source": "s",
            "queries": {"q": {"sql": "select 1 as a, 2 as b"}},
            "charts": {
                "c": {
                    "query": "q",
                    "type": "line",
                    "x": "a",
                    "y": "b",
                    "style": {"axis_y": {"format": ".2%"}},
                }
            },
            "style": {"charts": {"animation_duration": 100}},
            "rows": [{"cols": ["c"]}],
            **root,
        },
    )


_RECOGNITION_DAY = date(2000, 1, 1)


def _prepared(board: JsonObject) -> JsonObject:
    """Migrate through the real catalog, with the support window taken out.

    ``today=_RECOGNITION_DAY`` because these tests are about *recognition*, not the
    six-month window — otherwise they inherit the release date of whichever
    retired construct ``_retired_board`` uses and acquire an expiry of their own.
    """
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", SchemaMigrationWarning)
        return prepare_board_mapping(board, today=_RECOGNITION_DAY)


def test_theme_key_migrates_identically_to_extends() -> None:
    """The reported case: `theme: X` and `extends: X` are the same document."""
    via_extends = _prepared(_retired_board(extends="vivid"))
    via_theme = _prepared(_retired_board(theme="vivid"))
    assert "format" not in _at(via_extends, "charts", "c", "style", "axis_y"), (
        "fixture no longer exercises a retired construct — pick a live one"
    )
    assert {key: value for key, value in via_theme.items() if key != "theme"} == {
        key: value for key, value in via_extends.items() if key != "extends"
    }


def test_retired_root_key_migrates_alongside_a_newer_root_key() -> None:
    """`allow_html:` (retired) and `theme:` (newer) both sit at the root.

    The live instance of the case that rules out deciding recognition by where
    the two grammars disagree: an unexpected root key is reported *at the root*,
    so the retired key and the newer key are indistinguishable by location.
    """
    prepared = _prepared(_retired_board(allow_html=True, theme="vivid"))
    assert "allow_html" not in prepared
    assert "html_policy" in prepared


def test_unfinished_migration_is_announced() -> None:
    """A migration that runs but cannot finish must say so.

    A document that still fails the current-grammar gate after its retired
    constructs migrate (here, a `rows:` that is not a list) is handed to the parser
    unmigrated. That is survivable; doing it silently is what made the reported
    bug undiagnosable from the error text.
    """
    board = _retired_board()
    board["rows"] = "not-a-list"
    with pytest.warns(
        SchemaMigrationWarning, match="could not finish migrating.*at rows: "
    ):
        prepared = prepare_board_mapping(board, today=_RECOGNITION_DAY)
    assert prepared == board


def test_a_board_that_was_never_old_is_not_announced_as_a_skipped_migration() -> None:
    """The other half of the split, and the reason it exists.

    A board that fails recognition because it is simply invalid had no migration
    to skip. Announcing one sends the author looking for retired syntax that is
    not there. Widen the warning to the parent error class and this catches it.
    """
    invalid = _retired_board()
    _at(invalid, "charts", "c")["type"] = "not_a_chart_type"
    del _at(invalid, "charts", "c", "style")["axis_y"]
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        prepare_board_mapping(invalid)
    assert [w for w in caught if issubclass(w.category, SchemaMigrationWarning)] == []


def test_a_migration_that_cannot_be_applied_reaches_the_parser_not_the_user() -> None:
    """``prepare_board_mapping`` returns a mapping or defers to the parser.

    It never raises — a board carrying both spellings of a renamed key is an
    author mid-migration, exactly the person this machinery exists to serve, and
    a traceback out of the loader is the worst possible answer for them. The
    conflict is real and must still be reported; the parser reports it.
    """
    board = cast(
        JsonObject,
        {
            "title": "Mid-migration",
            "text": "x",
            "allow_html": True,
            "html_policy": "none",
        },
    )
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        prepared = prepare_board_mapping(board, today=_RECOGNITION_DAY)
    assert prepared == board
    assert [
        w
        for w in caught
        if issubclass(w.category, SchemaMigrationWarning)
        and "both fields exist" in str(w.message)
    ], "a migration that could not be applied must not be silent"


_CHART_BODY = '      type: bar\n      query: q1\n      x: a\n      y: b\n      style:\n        tooltip: {format: ".2f"}\n'

_PREAMBLE = (
    'title: T\nqueries:\n  q1:\n    sql: "select 1 as a, 2 as b"\n    source: test\n'
)


def test_an_expired_grammar_is_announced_not_raised() -> None:
    """Falling out of the support window must not crash the loader either.

    The board comes back unchanged with a notice saying no migration was
    attempted, not that one could not finish: nothing ran.
    """
    raw = _retired_board()
    with pytest.warns(SchemaMigrationWarning, match="did not migrate") as caught:
        prepared = prepare_board_mapping(deepcopy(raw), today=date(2100, 1, 1))
    assert prepared == raw
    assert all("could not finish" not in str(w.message) for w in caught)


def test_a_discarded_migration_does_not_claim_it_dropped_anything() -> None:
    """A drop warning is a data-loss notice, so it must describe reality.

    A conditional move that cannot relocate a value drops it and says so. But
    when the migrated result then fails the current-grammar gate, the caller
    keeps the *original* mapping — the value is still in the file, and telling
    the author it was destroyed sends them looking for damage that never
    happened. So the warnings are held until the gate passes.

    Both halves asserted together: move the emission back inside the transition
    loop and the second case starts warning again.
    """
    dropped = {
        "title": "T",
        "queries": {"q": {"sql": "select 1 as revenue"}},
        "charts": {
            "k": {
                "type": "kpi",
                "query": "q",
                "value": "revenue",
                "style": {"tone": "positive"},
            }
        },
        "rows": ["k"],
    }

    def drop_warnings_for(board: JsonObject) -> list[str]:
        with warnings.catch_warnings(record=True) as caught:
            warnings.simplefilter("always")
            prepare_board_mapping(deepcopy(board), today=_RECOGNITION_DAY)
        return [str(w.message) for w in caught if "dropped" in str(w.message)]

    assert drop_warnings_for(cast(JsonObject, dropped)), (
        "fixture no longer drops anything — pick a live conditional move"
    )
    survived = deepcopy(dropped)
    survived["rows"] = "not-a-list"
    assert drop_warnings_for(cast(JsonObject, survived)) == []


_BAR_BOARD = (
    _PREAMBLE + "charts:\n  c:\n    type: bar\n    query: q1\n    x: a\n    y: b\n"
)
