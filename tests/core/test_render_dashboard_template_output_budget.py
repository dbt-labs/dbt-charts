"""End-to-end: render_dashboard() opens the render-scoped template-output
budget around compile + execute + render, so an amplifying templated field
fails the whole board render with ERR-TEMPLATE-OUTPUT-TOO-LARGE instead of
exhausting memory.

Proves the real per-board-render entry point (not a hand-opened
template_output_budget() scope) — the seam Cloud's renders worker
(apps/cloud/apps/renders/tasks.py) and the CLI both go through. The
cumulative-across-different-call-sites property itself (many fields, each
individually under the ceiling, tripping it combined) is proven
deterministically at the unit level in test_output_budget.py, which drives
resolve_jinja_template()/render_parameterized() directly under one manually
opened scope — not repeated here through a chart query, whose execution
happens on the query executor's thread pool with its own caching and
per-chart error-isolation behavior, orthogonal to this bound.
"""

from __future__ import annotations

from pathlib import Path

import pytest

_CODE = "ERR-TEMPLATE-OUTPUT-TOO-LARGE"


def _render(tmp_path: Path, board_yaml: str, *, format: str = "svg"):
    from dbt_charts.cli.filesystem_project import FilesystemProject
    from dbt_charts.core.board import render_dashboard
    from dbt_charts.core.execute.env import (
        build_exec_env,
    )

    project = FilesystemProject(tmp_path)
    (tmp_path / "charts").mkdir(exist_ok=True)
    board_path = tmp_path / "charts" / "board.yml"
    board_path.write_text(board_yaml)
    (tmp_path / "dbt_charts.yml").write_text("sources:\n  db:\n    type: duckdb\n")

    registry = build_exec_env(project)
    return render_dashboard(
        board=project.path("charts/board.yml").read_board(),
        project=project,
        env=registry,
        result_cache=None,
        format=format,
    )


class TestAmplificationPayloadFailsTheWholeRender:
    """A nested-loop title template must fail the render with a coded
    error, quickly — not after materializing 10**10 characters."""

    def test_title_amplification_payload(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setenv("DCT_MAX_TEMPLATE_OUTPUT_BYTES_CEILING", "1000")
        # range(40) x range(40) = 1,600 chars: over the 1000-byte ceiling
        # either way, but small enough that a disengaged budget still fails
        # the assert below in milliseconds rather than hanging — the title
        # also feeds render/sizing.py's mdsvg.measure(), which is quadratic
        # in string length, so a much larger payload here would hang on a
        # disengaged budget the same way the unit-level amplification
        # payload would (that one, and its bounded-peak assertion, lives in
        # test_output_budget.py, which never reaches sizing).
        board_yaml = (
            "title: >-\n"
            "  {% for i in range(40) %}{% for j in range(40) %}x"
            "{% endfor %}{% endfor %}\n"
            "text: Marker\n"
        )

        result = _render(tmp_path, board_yaml)

        assert result.status == "failed"
        assert result.board_error is not None
        assert result.board_error.code == _CODE, result.board_error


_PLACED_TWICE_BOARD = """\
variables:
  mood:
    input: text
    default: happy
queries:
  q:
    type: values
    columns: [label, n]
    values:
      - [A, 5]
charts:
  t:
    query: q
    type: table
    title: "{{ mood }} T"
rows:
  - t
  - visible: false
    rows:
      - t
  - t
  - rows:
      - t
"""


def _over_budget(ceiling: int, stopped_after: int) -> tuple[str, str]:
    return (
        _CODE,
        f"This board render's templated fields (queries, titles, markdown, \u2026) "
        f"emitted more than {ceiling} bytes combined, stopping after "
        f"{stopped_after} bytes. This is a render-wide cumulative cap, not a "
        "per-field one \u2014 a nested loop, a runaway variable expansion, or "
        "genuinely oversized content anywhere in the board can trip it. Reduce "
        "the amount of text a templated field (or their combination) produces.",
    )


class TestEngineFailsChartsPerPlacement:
    """A chart the budget fails is listed once per drawn placement; one it fails while
    resolving a placement nothing sized fails only the placements walked after it."""

    @pytest.mark.parametrize(
        ("ceiling", "stopped_after", "listed"), [(20, 26, 3), (38, 40, 2), (60, 0, 0)]
    )
    def test_chart_errors_per_placement(
        self,
        tmp_path: Path,
        monkeypatch: pytest.MonkeyPatch,
        ceiling: int,
        stopped_after: int,
        listed: int,
    ) -> None:
        monkeypatch.setenv("DCT_MAX_TEMPLATE_OUTPUT_BYTES_CEILING", str(ceiling))
        result = _render(tmp_path, _PLACED_TWICE_BOARD)
        assert [(e.code, e.message) for e in result.chart_errors] == [
            _over_budget(ceiling, stopped_after)
        ] * listed


_RAISING_CHART_IN_COLS_BOARD = """\
variables:
  mood:
    input: text
    default: happy
queries:
  q:
    type: values
    columns: [label, n]
    values:
      - [A, 5]
charts:
  fine:
    query: q
    type: table
    title: "{{ mood }} fine"
  broken:
    query: q
    type: table
    title: "{{ mood }} broken"
    style:
      column_layout:
        freeze: 1
      row_numbers:
        visible: true
        header: Rank of the row in the account list
cols:
  - title: "{{ mood }} left"
    rows:
      - fine
  - title: "{{ mood }} right"
    text: "{{ mood }} note that wraps onto a second line of the band"
    rows:
      - broken
      - fine
"""


class TestEngineChargesAChartThatRaisesWhileSized:
    """A chart that raises is sized as its error card in both of its sizing passes (the
    second runs when a cols row shifts a nested board), so the budget is drawn down
    even when the table's own layout raises (`freeze` past the slot) while the engine
    probes which nested boards shift."""

    @pytest.mark.parametrize(
        ("ceiling", "stopped_after"),
        [(600, 601), (650, 659), (800, 804), (880, 889)],
    )
    def test_budget_fails_the_board(
        self,
        tmp_path: Path,
        monkeypatch: pytest.MonkeyPatch,
        ceiling: int,
        stopped_after: int,
    ) -> None:
        monkeypatch.setenv("DCT_MAX_TEMPLATE_OUTPUT_BYTES_CEILING", str(ceiling))
        result = _render(tmp_path, _RAISING_CHART_IN_COLS_BOARD)
        assert result.status == "failed"
        assert result.board_error is not None
        assert (
            result.board_error.code,
            result.board_error.message,
        ) == _over_budget(ceiling, stopped_after)
        assert result.chart_errors == []

    def test_under_the_budget_the_raising_chart_is_its_own_card(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setenv("DCT_MAX_TEMPLATE_OUTPUT_BYTES_CEILING", "900")
        result = _render(tmp_path, _RAISING_CHART_IN_COLS_BOARD)
        assert result.status == "partial"
        assert result.board_error is None
        assert [(e.code, e.message) for e in result.chart_errors] == [
            (
                "ERR-TABLE-FREEZE-INVALID",
                "table 'broken': column_layout.freeze pins 310px of columns, "
                "more than 50% of the table's 234px; freeze fewer columns or "
                "give the table more width.",
            )
        ]
