"""A top legend sits above annotation text that reaches past the plot, in every family that draws annotations."""

from __future__ import annotations

import re
import xml.etree.ElementTree as ET
from collections.abc import Iterator
from datetime import UTC, datetime
from pathlib import Path

import pytest
from typer.testing import CliRunner

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.cli.main import app
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import engine_router, render

from .._run import Run
from .._svg_normalize import normalize_same_run_svg

RULES = """    annotations:
      - type: rule
        x: {a}
        text: Removed registration gating
      - type: rule
        x: {b}
        text: Binary auto-install
      - type: rule
        x: {c}
        text: v1 Compatibility Mode
"""

LINE_ROWS = "".join(
    f'      - ["2026-0{m}-0{d}", {m + d}, {m * d}]\n'
    for m in (1, 2)
    for d in (1, 2, 3, 4)
)

BOARDS = {
    "line": (
        "queries:\n  q:\n    columns: [day, a, b]\n    values:\n"
        + LINE_ROWS
        + "charts:\n  c:\n    query: q\n    type: line\n    x: day\n    y: [a, b]\n"
        "    style:\n      legend:\n        position: top\n"
        + RULES.format(a='"2026-01-03"', b='"2026-01-04"', c='"2026-02-01"')
        + "rows:\n  - c\n"
    ),
    "bar": (
        "queries:\n  q:\n    columns: [m, a, b]\n    values:\n      - [Jan, 3, 4]\n      - [Feb, 5, 2]\n"
        "      - [Mar, 4, 4]\n      - [Apr, 6, 3]\n      - [May, 5, 5]\n      - [Jun, 7, 4]\n      - [Jul, 6, 6]\n"
        "charts:\n  c:\n    query: q\n    type: bar\n    x: m\n    y: [a, b]\n"
        "    style:\n      orientation: vertical\n      legend:\n        position: top\n"
        + RULES.format(a="Mar", b="Apr", c="May")
        + "rows:\n  - c\n"
    ),
    "scatter": (
        "queries:\n  q:\n    columns: [x, y, g]\n    values:\n      - [1, 3, a]\n      - [4, 5, b]\n"
        "      - [7, 6, a]\n      - [10, 5, b]\n"
        "charts:\n  c:\n    query: q\n    type: scatter\n    x: x\n    y: y\n    color: g\n"
        "    style:\n      legend:\n        position: top\n"
        + RULES.format(a="4", b="4.5", c="5")
        + "rows:\n  - c\n"
    ),
}


def _texts(svg: str) -> dict[str, float]:
    """Each text's absolute baseline y, by its string, through the ancestors' translates."""
    found: dict[str, float] = {}

    def walk(node: ET.Element, dy: float) -> None:
        match = re.search(
            r"translate\(\s*[-\d.]+[ ,]+([-\d.]+)\s*\)", node.get("transform", "")
        )
        dy += float(match.group(1)) if match else 0.0
        if node.tag.endswith("text") and node.get("y") is not None:
            found["".join(node.itertext()).strip()] = dy + float(node.get("y", "0"))
        for child in node:
            walk(child, dy)

    walk(ET.fromstring(svg), 0.0)
    return found


@pytest.mark.parametrize("family", sorted(BOARDS))
def test_the_top_legend_clears_crowded_rule_labels(
    family: str, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    (tmp_path / "dbt_charts.yml").write_text("{}\n")
    monkeypatch.chdir(tmp_path)
    board, out = tmp_path / "b.yml", tmp_path / "b.svg"
    board.write_text(BOARDS[family])
    result = CliRunner().invoke(
        app, ["render", str(board), "--format", "svg", "-o", str(out)]
    )
    assert result.exit_code == 0, result.output
    texts = _texts(out.read_text())
    labels = [
        texts[t]
        for t in (
            "Removed registration gating",
            "Binary auto-install",
            "v1 Compatibility Mode",
        )
    ]
    legend = [y for t, y in texts.items() if t in {"A", "B", "a", "b"}]
    assert legend, texts
    assert max(legend) < min(labels) - 8, (legend, labels)


def _render_in(mode: engine_router.EngineMode, yaml: str, tmp_path: Path) -> str:
    engine_router.set_engine_mode(mode)
    result = compile_board(yaml)
    assert result.success and result.board is not None, result.errors
    run = Run(
        result.board,
        build_exec_env(FilesystemProject(tmp_path)),
        clock=lambda: datetime(2026, 1, 15, 12, 0, tzinfo=UTC),
    )
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    assert rendered.board_error is None, rendered.board_error
    assert isinstance(rendered.output, str)
    return normalize_same_run_svg(rendered.output)


@pytest.fixture
def auto_mode() -> Iterator[None]:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


def _routed(yaml: str, tmp_path: Path) -> dict[str, int]:
    before = engine_router.routing_counts()
    _render_in(engine_router.EngineMode.AUTO, yaml, tmp_path)
    after = engine_router.routing_counts()
    return {key: after[key] - before[key] for key in ("engine", "fallback")}


@pytest.mark.usefixtures("auto_mode")
@pytest.mark.parametrize(
    ("legend_edge", "rules"), [("top", 0), ("right", 3), ("bottom", 3)]
)
def test_a_chart_without_annotation_text_over_its_top_legend_stays_on_the_engine(
    legend_edge: str, rules: int, tmp_path: Path
) -> None:
    head, rest = BOARDS["scatter"].split("    annotations:\n")
    kept = "      - type: rule\n".join(
        ["    annotations:\n"]
        + rest.split("rows:")[0].split("      - type: rule\n")[1:][:rules]
    )
    yaml = head.replace("position: top", f"position: {legend_edge}")
    yaml += (kept if rules else "") + "rows:\n  - c\n"
    assert _routed(yaml, tmp_path) == {"engine": 1, "fallback": 0}


WIDE_ROWS = "queries:\n  q:\n    columns: [day, r, a, b]\n    values:\n" + "".join(
    f'      - ["2026-01-0{d}", {"x" if d % 2 else "y"}, {10 * d}, {100 * d}]\n'
    for d in (1, 2, 3)
)


def _wide_board(family: str, annotation: str, color: bool) -> str:
    chart = (
        f"charts:\n  c:\n    query: q\n    type: {family}\n    x: day\n    y: [a, b]\n"
    )
    if color:
        chart += "    color: r\n"
    return WIDE_ROWS + chart + annotation + "rows:\n  - c\n"


@pytest.mark.usefixtures("auto_mode")
@pytest.mark.parametrize("family", ["line", "area", "bar"])
def test_a_wide_chart_scopes_a_named_y_column_as_production_does(
    family: str, tmp_path: Path
) -> None:
    annotation = (
        "    annotations:\n      - type: rule\n        y: avg()\n"
        "        y_column: b\n        text: 'avg is {{ value }}'\n"
    )
    board = _wide_board(family, annotation, color=False)
    legacy = _texts(_render_in(engine_router.EngineMode.LEGACY, board, tmp_path))
    engine = _texts(_render_in(engine_router.EngineMode.ENGINE, board, tmp_path))
    assert "avg is 200.0" in legacy, legacy
    assert set(engine) == set(legacy)


@pytest.mark.usefixtures("auto_mode")
@pytest.mark.parametrize("family", ["line", "area", "bar"])
def test_a_wide_chart_with_a_color_dimension_draws_its_annotation(
    family: str, tmp_path: Path
) -> None:
    annotation = (
        "    annotations:\n      - type: rule\n        y: 50\n        text: Target\n"
    )
    board = _wide_board(family, annotation, color=True)
    legacy = _texts(_render_in(engine_router.EngineMode.LEGACY, board, tmp_path))
    engine = _texts(_render_in(engine_router.EngineMode.ENGINE, board, tmp_path))
    assert "Target" in legacy, legacy
    assert set(engine) == set(legacy)
