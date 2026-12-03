"""`CompiledBoard.chart_facts_json`: each chart's facts from the board's cascade."""

from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile.chart_facts import (
    ChartFactsWire,
    chart_facts,
    chart_facts_report,
)
from dbt_charts.core.compile.engine import engine_compile

BOARD = """\
queries:
  q:
    source: wh
    sql: select a, b from t
charts:
  bars:
    type: bar
    query: q
    x: a
    y: b
  own:
    type: line
    query: q
    x: a
    y: b
    style:
      color:
        categorical:
          palette:
            - "#112233"
            - "#445566"
  listed:
    type: bar
    query: q
    x: a
    y: b
    color: a
    style:
      key:
        legend:
          values:
            - x
            - y
  hidden:
    type: line
    query: q
    x: a
    y: b
    style:
      key:
        visible: false
  region:
    type: geoshape
    query: q
    geo_source: states
    lookup: a
    value: b
    style:
      color:
        gradient:
          palette: redblue
          hinge: 0
  wheel:
    type: pie
    query: q
    theta: b
  card:
    type: kpi
    query: q
    value: b
rows:
  - bars
  - own
  - listed
  - hidden
  - region
  - wheel
  - card
"""


def _write(tmp_path: Path, board: str = BOARD) -> Path:
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  wh:\n    type: duckdb\n    path: wh.duckdb\n", encoding="utf-8"
    )
    (tmp_path / "a.yml").write_text(board, encoding="utf-8")
    return tmp_path


def facts(tmp_path: Path) -> dict[str, ChartFactsWire]:
    return chart_facts(
        engine_compile(FilesystemProject(_write(tmp_path)).path("a.yml"))
    )


def test_every_chart_has_a_record(tmp_path: Path) -> None:
    assert set(facts(tmp_path)) == {
        "bars",
        "own",
        "listed",
        "hidden",
        "region",
        "wheel",
        "card",
    }


def test_the_legend_an_author_listed_is_the_facts_legend_values(tmp_path: Path) -> None:
    got = facts(tmp_path)
    assert got["listed"]["legend_values"] == ["x", "y"]
    assert got["bars"]["legend_values"] is None


def test_a_hidden_key_is_not_visible_and_a_card_has_no_legend(tmp_path: Path) -> None:
    got = facts(tmp_path)
    assert got["hidden"]["legend_visible"] is False
    assert got["bars"]["legend_visible"] is True
    assert got["card"]["legend_visible"] is None


GRADIENT_BOARD = """\
queries:
  q:
    source: wh
    sql: select a, b, c, d, e from t
  other:
    source: wh
    sql: select a, b from t
charts:
  layered:
    type: line
    query: q
    x: a
    y: b
    layers:
      - type: line
        y: c
      - type: line
        query: other
        y: b
  heat:
    type: scatter
    query: q
    x: a
    y: b
    color: c
    style:
      color:
        gradient:
          palette: blues
          hinge: auto
  plain:
    type: bar
    query: q
    x: a
    y: b
    color: c
  wide:
    type: line
    query: q
    x: a
    y: [b, c]
  grid:
    type: table
    query: q
    style:
      columns:
        b:
          format: percent
          scale:
            background:
              palette: [\"#ffffff\", \"#000000\"]
              hinge: auto
            color:
              palette: [\"#000000\", \"#ffffff\"]
  piled:
    type: bar
    query: q
    x: a
    y: b
    color: c
    style:
      stack: normalize
  steps:
    type: funnel
    query: q
    x: a
    y: b
  area_default:
    type: area
    query: q
    x: a
    y: b
  card:
    type: kpi
    query: q
    value: b
  dated:
    type: line
    query: q
    x: a
    y: b
    style:
      axis_x:
        time_unit: yearmonth
        ticks:
          visible: true
  tall:
    type: bar
    query: q
    x: a
    y: b
    style:
      orientation: horizontal
rows:
  - layered
  - heat
  - plain
  - wide
  - grid
  - piled
  - steps
  - area_default
  - card
  - dated
  - tall
"""


def gradient_facts(tmp_path: Path) -> dict[str, ChartFactsWire]:
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  wh:\n    type: duckdb\n    path: wh.duckdb\n", encoding="utf-8"
    )
    (tmp_path / "a.yml").write_text(GRADIENT_BOARD, encoding="utf-8")
    return chart_facts(engine_compile(FilesystemProject(tmp_path).path("a.yml")))


def test_a_plain_color_binds_as_a_series(tmp_path: Path) -> None:
    color = gradient_facts(tmp_path)["plain"]["resolved_channels"]["color"]
    assert (color["mode"], color["data_field"]) == ("series", "c")


def test_a_wide_chart_folds_into_its_label_field(tmp_path: Path) -> None:
    wide = gradient_facts(tmp_path)["wide"]
    assert wide["wide_measures"] == ["b", "c"]
    assert wide["resolved_channels"]["color"]["mode"] == "series"
    assert wide["resolved_channels"]["color"]["data_field"] != "c"


def test_a_chart_with_no_color_has_no_channel(tmp_path: Path) -> None:
    card = gradient_facts(tmp_path)["card"]
    assert card["resolved_channels"] == {}
    assert card["wide_measures"] == []


def test_the_stack_is_the_baked_mode_of_the_families_that_stack(tmp_path: Path) -> None:
    got = gradient_facts(tmp_path)
    assert got["piled"]["stack"] == "normalize"
    assert got["steps"]["stack"] == "center"
    assert got["area_default"]["stack"] in {"none", "zero", "normalize", "center"}


def test_a_family_with_no_stack_has_none(tmp_path: Path) -> None:
    got = gradient_facts(tmp_path)
    assert got["card"]["stack"] is None
    assert got["wide"]["stack"] is None


def test_a_derivable_chart_names_no_unavailable_field(tmp_path: Path) -> None:
    got = chart_facts_report(
        engine_compile(FilesystemProject(_write(tmp_path)).path("a.yml"))
    )
    assert got["failed"] == {}
    assert {
        c: f["unavailable"] for c, f in got["charts"].items() if f["unavailable"]
    } == {}


def test_need_raises_for_a_field_the_engine_could_not_derive() -> None:
    from dbt_charts.core.render.warnings.chart_facts import ChartFacts, FactUnavailable

    facts = ChartFacts.model_construct(id="c", unavailable={"palette": "no palette"})
    with pytest.raises(FactUnavailable, match="palette"):
        facts.need("palette")
    facts.need("stack")


def test_an_authored_x_axis_is_exported_as_the_cascade_walks_it(tmp_path: Path) -> None:
    axis = gradient_facts(tmp_path)["dated"]["axis_x"]
    assert axis is not None
    assert (axis["time_unit"], axis["ticks_visible"]) == ("yearmonth", True)
    plain = gradient_facts(tmp_path)["wide"]["axis_x"]
    assert plain is not None
    assert (plain["time_unit"], plain["ticks_visible"]) == (None, None)
    assert gradient_facts(tmp_path)["card"]["axis_x"] is None


def test_a_bar_orientation_is_exported_where_the_style_decides_it(
    tmp_path: Path,
) -> None:
    facts = gradient_facts(tmp_path)
    assert facts["tall"]["orientation"] == "horizontal"
    assert facts["plain"]["orientation"] is None
    assert "orientation" not in facts["plain"]["unavailable"]


AUTHORED_SHAPE_BOARD = """\
queries:
  q:
    source: wh
    sql: select a, b, c from t
charts:
  overlaid:
    type: bar
    query: q
    x: a
    y: b
    layers:
      - type: line
        y: c
        axis_y:
          position: right
      - type: line
        y: b
  split:
    type: line
    query: q
    x: a
    y: b
    multiples:
      columns: c
  floating:
    type: bar
    query: q
    x: a
    y: b
    y_start: c
  ring:
    type: donut
    query: q
    theta: b
    color: a
  disk:
    type: pie
    query: q
    theta: b
    color: a
rows:
  - overlaid
  - split
  - floating
  - ring
  - disk
"""


def test_the_authored_shape_of_a_chart_is_exported(tmp_path: Path) -> None:
    got = chart_facts(
        engine_compile(
            FilesystemProject(_write(tmp_path, AUTHORED_SHAPE_BOARD)).path("a.yml")
        )
    )
    assert got["overlaid"]["layer_axis_positions"] == ["right", None]
    assert got["split"]["multiples"] is True
    assert got["overlaid"]["multiples"] is False
    assert got["floating"]["y_start"] is True
    assert got["overlaid"]["y_start"] is False
    assert got["ring"]["chart_type"] == "pie"
    assert got["overlaid"]["chart_type"] == "bar"
    assert got["ring"]["inner_radius"] > 0
    assert got["disk"]["inner_radius"] == 0
    assert got["overlaid"]["inner_radius"] is None
