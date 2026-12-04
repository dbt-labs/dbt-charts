"""What the Python compiler refused and the engine must refuse too, seen as a user sees it.

Each case is a board written to a file and validated, or rendered, through the agent API; the
engine owns the decision, so these pin its codes and messages, not its internals.
"""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path
from typing import Literal

import pytest

from dbt_charts.agent_api import ProjectSession
from dbt_charts.agent_api.validate import validate_paths
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.board import BoardRenderResult
from dbt_charts.core.project import InMemoryBoard

LocalProject = Callable[..., FilesystemProject]

_QUERY = """
queries:
  q:
    type: values
    rows:
      - {month: Jan, revenue: 100, region: east}
      - {month: Feb, revenue: 120, region: west}
"""

_BAR = """
charts:
  c:
    type: bar
    query: q
    x: month
    y: revenue
rows:
  - c
"""


def _validate(
    tmp_path: Path, local_project: LocalProject, board: str, **files: str
) -> list[tuple[str, str]]:
    charts = tmp_path / "charts"
    charts.mkdir(exist_ok=True)
    for name, text in {"b.yml": board, **files}.items():
        (charts / name).write_text(text)
    [result] = validate_paths([charts / "b.yml"], project=local_project(tmp_path))
    return [(e.code, e.message) for e in result.errors]


def _render(
    tmp_path: Path,
    local_project: LocalProject,
    board: str,
    format: Literal["json", "svg"] = "json",
) -> BoardRenderResult:
    project = local_project(tmp_path)
    with ProjectSession.from_project(project) as session:
        return session.render_board(
            board=InMemoryBoard(board, path=project.path("charts/b.yml")),
            variables=None,
            format=format,
            strict_variables=True,
        )


def _chart_errors(result: BoardRenderResult) -> list[tuple[str, str]]:
    return [(d.code, d.message) for d in result.chart_errors]


def _refusal(result: BoardRenderResult) -> tuple[str, str]:
    assert result.board_error is not None, result
    return result.board_error.code, result.board_error.message


def test_a_default_rule_must_be_last(
    tmp_path: Path, local_project: LocalProject
) -> None:
    board = (
        _QUERY
        + """
charts:
  c:
    type: bar
    query: q
    x: month
    y: revenue
    style:
      conditional:
        revenue:
          - default: true
            marks:
              bar:
                color: red
          - lt: 0
            marks:
              bar:
                color: blue
rows:
  - c
"""
    )
    [(code, message)] = _validate(tmp_path, local_project, board)
    assert code == "ERR-VALIDATION-FIELD"
    assert "A rule with default: true must be the last entry" in message
    assert "charts.c.style.conditional.revenue" in message


@pytest.mark.parametrize(
    ("orientation", "position", "axis"),
    [("vertical", "left", "horizontal"), ("horizontal", "top", "vertical")],
)
def test_a_support_table_position_that_does_not_fit_the_bar_is_refused(
    tmp_path: Path,
    local_project: LocalProject,
    orientation: str,
    position: str,
    axis: str,
) -> None:
    board = (
        _QUERY
        + f"""
charts:
  c:
    type: bar
    query: q
    x: month
    y: revenue
    support_table:
      - source: revenue
    style:
      orientation: {orientation}
      support_table:
        position: {position}
rows:
  - c
"""
    )
    code, message = _refusal(_render(tmp_path, local_project, board))
    assert code == "ERR-SUPPORT-TABLE-POSITION-INVALID"
    assert f"'{position}' is invalid on chart 'c'" in message
    assert f"the category axis is {axis}" in message


def test_a_log_point_map_size_over_a_negative_value_is_refused(
    tmp_path: Path, local_project: LocalProject
) -> None:
    board = """
queries:
  q:
    type: values
    rows:
      - {lat: 1, lon: 2, delta: -3}
      - {lat: 2, lon: 3, delta: 5}
charts:
  c:
    type: bubble_map
    query: q
    latitude: lat
    longitude: lon
    size: delta
    projection: mercator
    style:
      size:
        range: [9, 2500]
        type: log
rows:
  - c
"""
    [(code, message)] = _chart_errors(_render(tmp_path, local_project, board))
    assert code == "ERR-LOG-SIZE-SCALE-REQUIRES-POSITIVE-DATA"
    assert "size column 'delta' has a value <= 0" in message


@pytest.mark.parametrize(
    ("text", "surface"),
    [
        ('title: "{{ queries.nope.one.x }}"\ntext: body\n', "Board title"),
        ('text: "{{ queries.nope.one.x }}"\n', "Board text"),
        (
            "charts:\n  c:\n    type: kpi\n    query: q\n    value: revenue\n"
            '    label: "{{ queries.nope.one.x }}"\nrows:\n  - c\n',
            "Chart 'c' label",
        ),
        (
            "rows:\n  - type: kpi\n    query: q\n    value: revenue\n"
            '    label: "{{ queries.nope.one.x }}"\n',
            "Chart 'rows.0' label",
        ),
    ],
)
def test_text_reading_an_unknown_query_names_its_surface(
    tmp_path: Path, local_project: LocalProject, text: str, surface: str
) -> None:
    [(code, message)] = _validate(tmp_path, local_project, text + _QUERY)
    assert code == "ERR-TEXT-UNKNOWN-QUERY"
    assert f"{surface} references unknown query 'nope'" in message
    assert "Defined queries: q" in message


def test_a_nested_board_that_authors_links_is_refused(
    tmp_path: Path, local_project: LocalProject
) -> None:
    board = (
        "title: t\nrows:\n  - title: Inner\n    links:\n      auto: true\n    text: x\n"
    )
    [(code, message)] = _validate(tmp_path, local_project, board)
    assert code == "ERR-LINKS-NESTED"
    assert "move `links:` to the root board" in message


def test_a_tab_with_an_empty_id_is_an_empty_slug(
    tmp_path: Path, local_project: LocalProject
) -> None:
    board = (
        'title: t\ntabs:\n  Overview:\n    id: ""\n    text: a\n  Raw:\n    text: b\n'
    )
    [(code, message)] = _validate(tmp_path, local_project, board)
    assert code == "ERR-TAB-TITLE-EMPTY-SLUG"
    assert "Tab label 'Overview' produces an empty slug" in message


def test_a_kpi_background_column_the_result_lacks_is_the_charts_error(
    tmp_path: Path, local_project: LocalProject
) -> None:
    board = """
queries:
  q:
    type: values
    rows:
      - {revenue: 1}
charts:
  k:
    type: kpi
    query: q
    value: revenue
    style:
      background:
        column: nope
        scale:
          palette: ["#ffffff", "#000000"]
rows:
  - k
"""
    [(code, message)] = _chart_errors(_render(tmp_path, local_project, board))
    assert code == "ERR-CHART-COLUMN-NOT-IN-RESULT"
    assert "channel 'background' references column 'nope'" in message


def test_a_chart_placed_twice_paints_one_ink_in_both_placements(
    tmp_path: Path, local_project: LocalProject
) -> None:
    pair = (
        "theme: paper\n"
        + _QUERY
        + "charts:\n"
        + "".join(
            f"  {name}:\n    type: bar\n    query: q\n    x: month\n    y: revenue\n"
            for name in "ab"
        )
    )
    twice = _render(
        tmp_path, local_project, pair + "rows:\n  - a\n  - b\n  - a\n", "svg"
    )
    assert twice.chart_errors == []
    bar_fills = [
        part.split('"')[0]
        for part in str(twice.data).split('fill="')[1:]
        if 'roledescription="bar"' in part.split(">")[0]
    ]
    assert len(bar_fills) == 6
    assert len(set(bar_fills)) == 2
    assert bar_fills[0] == bar_fills[1] == bar_fills[4] == bar_fills[5]
    assert bar_fills[2] == bar_fills[3] != bar_fills[0]


@pytest.mark.parametrize(
    ("format", "refused"),
    [("%H:%M", True), ("%T", True), ("%H:%M %Z", False), ("%Y-%m-%d", False)],
)
def test_a_timestamp_format_that_hides_the_zone_is_refused(
    tmp_path: Path, local_project: LocalProject, format: str, refused: bool
) -> None:
    board = f'style:\n  timestamp:\n    format: "{format}"\n' + _QUERY + _BAR
    found = _validate(tmp_path, local_project, board)
    if refused:
        [(code, message)] = found
        assert code == "ERR-VALIDATION-FIELD"
        assert "prints a clock time but never shows the board's zone" in message
    else:
        assert found == []


@pytest.mark.parametrize(
    ("text", "code", "message"),
    [
        (
            'text: "{{ glob_boards(path) }}"\n',
            "ERR-TEXT-LISTING-NONLITERAL",
            "glob_boards takes exactly one literal string pattern",
        ),
        (
            "title: \"{{ glob_boards('*') }}\"\ntext: x\n",
            "ERR-TEXT-LISTING-PATTERN",
            "only board text can list boards, not a board title",
        ),
    ],
)
def test_a_listing_call_that_board_text_does_not_allow_is_refused(
    tmp_path: Path, local_project: LocalProject, text: str, code: str, message: str
) -> None:
    [(found, found_message)] = _validate(tmp_path, local_project, text)
    assert found == code
    assert message in found_message


def test_a_chart_two_placed_files_declare_names_both_files(
    tmp_path: Path, local_project: LocalProject
) -> None:
    child = _QUERY + _BAR
    board = "rows:\n  - ./c1.yml\n  - ./c2.yml\n"
    [(code, message)] = _validate(
        tmp_path, local_project, board, **{"c1.yml": child, "c2.yml": child}
    )
    assert code == "ERR-DUPLICATE-CHART-NAME"
    assert "declared in charts/c1.yml and charts/c2.yml" in message


_PALETTE_BOARD = """
style:
  charts:
    color:
      categorical:
        palette: PALETTE
"""


@pytest.mark.parametrize(
    ("palette", "code", "ends_with"),
    [
        ("category", "ERR-PALETTE-UNKNOWN", None),
        (
            "vivid-10:14",
            "ERR-PALETTE-STYLE-INVALID",
            "palette 'vivid-10' has 10 stops; cannot return 14. Pick a different "
            "palette or reduce steps.",
        ),
        ("nosuch:3", "ERR-PALETTE-STYLE-INVALID", "unknown palette 'nosuch'"),
        (
            "vivd-10:5",
            "ERR-PALETTE-STYLE-INVALID",
            "unknown palette 'vivd-10'. Did you mean 'vivid-10'?",
        ),
        ("vivid-11", "ERR-PALETTE-UNKNOWN", None),
        ("negative", "ERR-PALETTE-STYLE-INVALID", None),
        ("viridis", "ERR-PALETTE-STYLE-INVALID", None),
        ("rainbow", "ERR-PALETTE-STYLE-INVALID", None),
    ],
)
def test_a_board_palette_the_theme_cannot_resolve_is_a_palette_error(
    tmp_path: Path,
    local_project: LocalProject,
    palette: str,
    code: str,
    ends_with: str | None,
) -> None:
    board = _PALETTE_BOARD.replace("PALETTE", palette) + _QUERY + _BAR
    [(found, message)] = _validate(tmp_path, local_project, board)
    assert found == code
    if ends_with is not None:
        assert message.endswith(ends_with)


@pytest.mark.parametrize(
    "palette",
    ['["currentColor", "#4e79a7"]', '["bloo", "#4e79a7"]', '["category", "#4e79a7"]']
    + ['["navy", "#4e79a7"]', '["rgb(10,20,30)", "#4e79a7"]', "vivid-10"],
)
def test_a_board_palette_naming_colors_or_a_shipped_palette_compiles(
    tmp_path: Path, local_project: LocalProject, palette: str
) -> None:
    board = _PALETTE_BOARD.replace("PALETTE", palette) + _QUERY + _BAR
    assert _validate(tmp_path, local_project, board) == []


def test_a_role_bound_to_a_missing_palette_is_a_field_error(
    tmp_path: Path, local_project: LocalProject
) -> None:
    board = "style:\n  palettes:\n    category: no-such-palette\n" + _QUERY + _BAR
    [(code, message)] = _validate(tmp_path, local_project, board)
    assert code == "ERR-VALIDATION-FIELD"
    assert "no-such-palette" in message
