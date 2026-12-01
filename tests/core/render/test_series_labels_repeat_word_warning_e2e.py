"""End-to-end: WARN-SERIES-LABELS-REPEAT-WORD surfaces from render() on both routes, and only where every
series label repeats a word the title or `y_label` can say once."""

from __future__ import annotations

import datetime
import json
from collections.abc import Iterator
from pathlib import Path
from typing import Any

import pytest
import yaml

from dbt_charts.core.compile import compile
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import engine_router, render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_CODE = "WARN-SERIES-LABELS-REPEAT-WORD"
_DOCS = ["documents_created", "documents_completed"]
_Expect = tuple[str, tuple[str, ...], tuple[str, ...]] | None


def _wide(
    y: list[str], title: str | None, **chart: Any
) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    fields = {"y": y, **({"title": title} if title else {}), **chart}
    return fields, [{"month": "Jan", **dict.fromkeys(y, 1)}]


def _colored(
    values: list[Any], title: str | None, **chart: Any
) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    fields = {
        "y": "value",
        "color": "g",
        **({"title": title} if title else {}),
        **chart,
    }
    return fields, [{"month": "Jan", "value": 1, "g": v} for v in values]


# name -> (chart fields beyond type/query/x, rows, expectation: (path, fix must hold, fix must not hold); None when silent)
_CASES: dict[str, tuple[dict[str, Any], list[dict[str, Any]], _Expect]] = {
    "wide measures sharing a word": (
        *_wide(_DOCS, "Document Volume"),
        ("charts.c.y", ("'created'", "completed", "already says"), ()),
    ),
    "long-form color values the title says": (
        *_colored(["Documents Created", "Documents Completed"], "Document Volume"),
        ("charts.c.color", ("already says",), ()),
    ),
    "a trailing shared word": (
        *_wide(["created_documents", "completed_documents"], "Document Volume"),
        ("charts.c.y", ("'Created'", "Completed"), ()),
    ),
    "a single series": (*_wide(["documents_created"], "Document Volume"), None),
    "a label that would become empty": (
        *_wide(["documents", "documents_created"], "Document Volume"),
        None,
    ),
    "wide measures crossed with color": (
        {
            "type": "bar",
            "y": _DOCS,
            "color": "region",
            "title": "Document Volume",
        },
        [
            {
                "month": "Jan",
                "documents_created": 1,
                "documents_completed": 2,
                "region": "US",
            }
        ],
        None,
    ),
    "a wide scatter": (
        *_wide(_DOCS, "Document Volume", type="scatter"),
        ("charts.c.y", (), ()),
    ),
    "a short leading word": (
        *_wide(["us_documents_created", "us_documents_completed"], "Document Volume"),
        ("charts.c.y", ("'Us created'",), ()),
    ),
    "a repeat at both ends": (
        *_wide(
            ["documents_created_trend", "documents_completed_trend"],
            "Document Volume Trend",
        ),
        ("charts.c.y", ("'created', 'completed'",), ()),
    ),
    "snake_case color values": (
        *_colored(["documents_created", "documents_completed"], "Document Volume"),
        ("charts.c.color", (), ()),
    ),
    "a filler word": (*_wide(["ad_clicks", "ad_views"], "Ad Performance"), None),
    "a fix that folds two series": (
        *_wide(["paid_order", "paid_orders"], "Order Volume"),
        None,
    ),
    "a color column with one value": (
        *_colored(["Documents Created"], "Document Volume"),
        None,
    ),
    "a word the y_label says": (
        *_wide(_DOCS, "Volume Over Time", y_label="Documents"),
        ("charts.c.y", ("already says",), ()),
    ),
    "a word the title lacks moves to it": (
        *_wide(["avg_order_value", "avg_basket_size"], "Basket Metrics"),
        ("charts.c.y", ("'order value', 'basket size'",), ("already says",)),
    ),
    "no title": (*_wide(_DOCS, None), ("charts.c.y", (), ("already says",))),
    "a remainder that cannot stand alone": (
        *_wide(["region_a", "region_b"], "Sales"),
        None,
    ),
    "date color values": (
        *_colored([datetime.date(2026, m, 1) for m in (1, 2, 3)], None),
        None,
    ),
    "title punctuation": (
        *_wide(_DOCS, "Documents: Created vs Completed"),
        ("charts.c.y", ("already says",), ()),
    ),
    "color values sharing a word the title lacks": (
        *_colored(["North America", "South America"], "Sales by Region"),
        None,
    ),
    "color values sharing a word the title says": (
        *_colored(["Pro Plan", "Starter Plan"], "Revenue by Plan"),
        ("charts.c.color", ("already says",), ()),
    ),
    "color values sharing a word the y_label says": (
        *_colored(["Google Ads", "Bing Ads"], "Signups", y_label="Ad Signups"),
        ("charts.c.color", (), ()),
    ),
}

# Cases beyond the table above: Unicode folding and splitting, and cells that are not strings. Their outputs, with the table's, are the
# values the Python detector gave before it was deleted (series_labels_repeat_word_main.json).
_MORE: dict[str, tuple[dict[str, Any], list[dict[str, Any]]]] = {
    "sharp s and its capital fold to ss": _colored(
        ["Straße Alpha", "STRASSE Beta"], "Strasse Volume"
    ),
    "capital sharp s": _colored(["Maßen Alpha", "MAẞEN Beta"], "Massen Volume"),
    "dotless i is its own letter": _colored(["Işık North", "Işık South"], "Işık Index"),
    "dotless i does not fold to i": _colored(["ısı North", "isi South"], "Isi Index"),
    "dotted capital I folds to i and a dot": _colored(
        ["İstanbul Alpha", "istanbul Beta"], "Istanbul Volume"
    ),
    "a composed and a decomposed e acute": _colored(
        ["Caf\u00e9 Alpha", "Cafe\u0301 Beta"], "Café Volume"
    ),
    "combining marks inside a shared word": _colored(
        ["Cafe\u0301 Alpha", "Cafe\u0301 Beta"], "Cafe\u0301 Volume"
    ),
    "CJK labels": _colored(["销售额 北京", "销售额 上海"], "销售额"),
    "CJK labels without a space": _colored(["销售额北京", "销售额上海"], "销售额"),
    "a non-ASCII word split by punctuation": _colored(
        ["Ärzte–Nord", "Ärzte–Süd"], "Ärzte Volume"
    ),
    "float color cells": _colored([1.5, 2.5, 1e20], "Score"),
    "int color cells": _colored([1, 2, 3], "Score"),
    "bool color cells": _colored([True, False], "True False"),
    "None among string color cells": _colored(
        ["Pro Plan", None, "Starter Plan"], "Revenue by Plan"
    ),
    "a float and a word": _colored([1.5, "x"], "Score"),
}
_ORACLE = json.loads(
    (Path(__file__).parent / "series_labels_repeat_word_main.json").read_text()
)


def _warnings(
    fields: dict[str, Any], rows: list[dict[str, Any]], mode: engine_router.EngineMode
) -> list[Diagnostic]:
    board = {
        "queries": {"q": {"sql": "SELECT * FROM t", "source": "test_source"}},
        "charts": {"c": {"type": "line", "query": "q", "x": "month", **fields}},
        "rows": ["c"],
        "width": 600,
    }
    engine_router.set_engine_mode(mode)
    result = compile(yaml.safe_dump(board))
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(rows)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    assert rendered.board_error is None and rendered.output
    return [w for w in rendered.warnings if w.code == _CODE]


@pytest.fixture(autouse=True)
def _auto_mode() -> Iterator[None]:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


@pytest.mark.parametrize(
    "mode", [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]
)
@pytest.mark.parametrize("case", sorted(_CASES))
def test_series_labels_warn_only_where_they_all_repeat_a_word(
    case: str, mode: engine_router.EngineMode
) -> None:
    fields, rows, expected = _CASES[case]
    found = _warnings(fields, rows, mode)
    if expected is None:
        assert found == []
        return
    path, has, lacks = expected
    (warning,) = found
    assert (warning.chart, warning.path, warning.field) == ("c", path, None)
    fix = warning.fix or ""
    assert all(text in fix for text in has), fix
    assert not any(text in fix for text in lacks), fix


@pytest.mark.parametrize("case", sorted([*_CASES, *_MORE]))
def test_the_warning_is_what_the_python_detector_gave(case: str) -> None:
    """One value per case, recorded from the Python detector before its deletion: the message, fix, path and
    field of its one warning, or null where it stayed silent. LEGACY and AUTO both give it."""
    fields, rows = (_CASES.get(case) or _MORE[case])[:2]
    for mode in (engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO):
        found = [
            {
                "path": w.path,
                "field": w.field,
                "message": w.message,
                "fix": w.fix,
                "fields": dict(w.fields),
            }
            for w in _warnings(fields, rows, mode)
        ]
        assert found == ([_ORACLE[case]] if _ORACLE[case] else []), mode
