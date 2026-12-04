"""Parity gate: every chart family's painted headline run carries a resolvable
``data-authored-kind`` leaf marker.

This is the test that should have caught the table gap before it shipped
(the table's title/subtitle runs painted no marker at all, so a table's
title only ever selected the chart for the Design panel — inline edit never
opened, unlike the same gesture on a bar chart). Building it surfaced two more
instances of the identical gap, fixed alongside it: the callout's title and
``spark_bar``'s title/subtitle. KPI needed no fix — its label run already
carried the marker.

The families iterated are the ``fixtures/parity`` files (plus the queryless
callout): a family drawn by another family's code (funnel, donut, map) is
covered by that family's fixture.
"""

from __future__ import annotations

from pathlib import Path
from typing import Any

import pytest
import yaml

from ..._one_chart_board import chart_svg

_FIXTURE_DIR = Path(__file__).parent / "fixtures" / "parity"

_TESTED_TYPES = sorted([*(p.stem for p in _FIXTURE_DIR.glob("*.yml")), "callout"])


def _expected_kind(chart_type: str) -> str:
    """The authored key a chart type's headline run is edited through.

    KPI is the one outlier: its authored field is ``label:``, not ``title:``
    (``title:``/``subtitle:`` are rejected outright on ``type: kpi``).
    """
    return "label" if chart_type == "kpi" else "title"


def _supports_subtitle(chart_type: str) -> bool:
    """KPI has no subtitle concept; callout's model carries ``title`` only."""
    return chart_type not in ("kpi", "callout")


def _render_svg(chart_type: str) -> str:
    """Render one titled (and, where supported, subtitled) chart of
    ``chart_type`` as a board of one chart."""
    if chart_type == "callout":
        # No fixture: a callout is a static message with no query.
        return chart_svg({"type": "callout", "message": "hi", "title": "Chart Title"})
    raw = yaml.safe_load((_FIXTURE_DIR / f"{chart_type}.yml").read_text("utf-8"))
    chart: dict[str, Any] = dict(raw["chart"])
    queries = {
        name: {"type": "values", **query} for name, query in raw["queries"].items()
    }
    if chart_type == "kpi":
        chart["label"] = "Chart Title"
    else:
        chart["title"] = "Chart Title"
        if _supports_subtitle(chart_type):
            chart["subtitle"] = "Chart Subtitle"
    return chart_svg(chart, queries)


@pytest.mark.parametrize("chart_type", _TESTED_TYPES)
def test_title_run_carries_authored_kind(chart_type: str) -> None:
    svg = _render_svg(chart_type)
    kind = _expected_kind(chart_type)
    assert f'data-authored-kind="{kind}"' in svg, (
        f"{chart_type!r}'s painted {kind!r} run has no data-authored-kind leaf "
        "marker — inline-edit can select the chart but never opens the overlay"
    )


@pytest.mark.parametrize(
    "chart_type", [t for t in _TESTED_TYPES if _supports_subtitle(t)]
)
def test_subtitle_run_carries_authored_kind(chart_type: str) -> None:
    svg = _render_svg(chart_type)
    assert 'data-authored-kind="subtitle"' in svg, (
        f"{chart_type!r}'s painted subtitle run has no data-authored-kind leaf marker"
    )
