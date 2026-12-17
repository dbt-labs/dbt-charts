"""Tests for the width a render gives its warnings, and for render() end to end.

Regression coverage for the CONFIRMED case in
ai_notes/charts/chart-chrome-vs-plot-dimensions-2026-07-20.md (#5): the warning
pass measured a chart against the theme-family default width — never the
chart's real, laid-out slot width. A chart squeezed into a narrow column can
render with visibly unreadable bar bands while BAR_BAND_WIDTH_TOO_NARROW stays
silent, because the check used the wrong (too-wide) number.
"""

from __future__ import annotations

import re
from collections.abc import Callable
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any

import duckdb
import pytest
import yaml

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.board import render_dashboard
from dbt_charts.core.diagnostics.codes import ERR_QUERY_FORMAT_COLUMN_MISSING
from dbt_charts.core.diagnostics.execution import ExecutionError, QueryError
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.execute.lookup import Ledger
from dbt_charts.core.execute.plan import make_context, utc_now
from dbt_charts.core.project import InMemoryBoard
from dbt_charts.core.render import render
from dbt_charts.core.template.daterange import BoardClock, parse_daterange_preset

from ..._run import Run, plan_of
from ..._scripted_env import ScriptedBackend, rows_by_sql, scripted_env
from .._svg_render import render_board_to_svg


def _daily_rows(n: int) -> list[dict[str, object]]:
    return [{"day": date(2026, 1, 1) + timedelta(days=i), "val": i} for i in range(n)]


def _category_rows(n: int) -> list[dict[str, object]]:
    return [{"cat": f"c{i}", "val": i} for i in range(n)]


def _make_executor(board: str, rows: list[dict[str, object]]) -> Run:
    return Run(board, env=scripted_env(ScriptedBackend(rows)))


_BOARD_YAML = """
title: Narrow bar column
charts:
  narrow_chart:
    query: q
    type: bar
    x: day
    y: val
  filler:
    query: q
    type: bar
    x: day
    y: val
queries:
  q:
    sql: SELECT day, val FROM t
    source: test_source
cols:
  - id: narrow
    width: 150
    rows:
      - narrow_chart
  - filler
"""


def test_bar_band_width_warning_uses_real_layout_width_not_theme_default() -> None:
    """100 daily bars: 6px/band at the 600px theme default (no fire), 1.5px/band
    at the chart's real 150px column width (fires). The detector must see the
    real width — a chart this narrow ships genuinely unreadable ghost bands.
    """
    executor = _make_executor(_BOARD_YAML, _daily_rows(100))

    render_result = render(executor.ctx, executor.ledger, format="svg")

    codes = {w.code for w in render_result.warnings}
    assert "WARN-BAR-BAND-WIDTH-TOO-NARROW" in codes, (
        "narrow_chart is laid out at ~150px for 100 daily bands (~1.5px/band, "
        "well under the 4px floor) — the detector must fire using the real "
        "layout width, not the unrelated theme-default width"
    )
    narrow_warning = next(
        w
        for w in render_result.warnings
        if w.code == "WARN-BAR-BAND-WIDTH-TOO-NARROW" and w.chart == "narrow_chart"
    )
    assert narrow_warning.chart == "narrow_chart"


_DONUT_NARROW_SLOT_YAML = """
title: Narrow donut with large total
charts:
  donut_chart:
    query: q
    type: donut
    theta: amount
    total:
      visible: true
      format: integer
    style:
      inner_radius: 0.6
      total:
        value:
          font:
            size: 18
queries:
  q:
    sql: SELECT amount FROM t
    source: test_source
rows:
  - height: 120
    cols:
      - width: 150
        rows:
          - donut_chart
      - filler:
          query: q
          type: donut
          theta: amount
"""


def test_pie_total_exceeds_inner_radius_uses_layout_height() -> None:
    """1,000,000 formatted as integer ('1,000,000' ~86px) overflows the hole
    (~64.8px) in a 150px-wide, 120px-tall slot (min(150,120)*0.9*0.6=64.8px).
    The detector must fire using the slot's layout height.
    """
    executor = _make_executor(_DONUT_NARROW_SLOT_YAML, [{"amount": 1_000_000}])

    render_result = render(executor.ctx, executor.ledger, format="svg")

    codes = {w.code for w in render_result.warnings}
    assert "WARN-PIE-TOTAL-EXCEEDS-INNER-RADIUS" in codes, (
        "donut_chart has '1,000,000' (~86px) overflowing the hole in a "
        "150px-wide slot — the detector must fire from the slot's layout height"
    )


_SHARED_CHART_TWO_WIDTHS_YAML = """
title: Shared chart, no tabs
charts:
  s:
    query: q
    type: bar
    x: cat
    y: val
    style:
      orientation: vertical
  filler_a:
    query: q
    type: bar
    x: cat
    y: val
    style:
      orientation: vertical
  filler_b:
    query: q
    type: bar
    x: cat
    y: val
    style:
      orientation: vertical
queries:
  q:
    sql: SELECT cat, val FROM t
    source: test_source
rows:
  - cols: [s]
  - cols: [s, filler_a, filler_b]
"""


def test_bar_band_width_warning_uses_narrowest_placement_no_tabs() -> None:
    """A chart placed twice with no tabs involved at all: full-width in row 1,
    a 3-way column split (narrow) in row 2. 200 categories are unreadable at
    the narrow width but comfortably readable at the full width — the
    detector must fire, judged at the narrowest real placement. This is the
    same width-selection bug ``tabs`` scoping introduced (silencing a
    detector by picking the widest of two placements), reproduced on a board
    that never uses ``tabs`` at all.
    """
    executor = _make_executor(_SHARED_CHART_TWO_WIDTHS_YAML, _category_rows(200))

    render_result = render(executor.ctx, executor.ledger, format="svg")

    codes = {(w.chart, w.code) for w in render_result.warnings}
    assert ("s", "WARN-BAR-BAND-WIDTH-TOO-NARROW") in codes, (
        "chart 's' is unreadable at its narrow (3-column) placement — the "
        "detector must not be silenced by also appearing full-width "
        f"elsewhere on the same (non-tabbed) board: {render_result.warnings}"
    )


def test_truncated_titles_warn_once_for_a_chart_placed_twice() -> None:
    """Each placement paints the chart; the narrowest one speaks, once per field."""
    long_text = (
        "Connections Timeline Count Connections Observed Across All Categories "
        "Over The Past Twelve Months"
    ) * 6
    yaml = _SHARED_CHART_TWO_WIDTHS_YAML.replace(
        "    x: cat\n    y: val\n",
        f"    x: cat\n    y: val\n    title: {long_text}\n    y_label: {long_text}\n",
        1,
    )
    executor = _make_executor(yaml, _category_rows(3))

    render_result = render(executor.ctx, executor.ledger, format="svg")

    paths = sorted(
        str(w.path)
        for w in render_result.warnings
        if w.code in {"WARN-AXIS-TITLE-TRUNCATED", "WARN-CHART-TITLE-TRUNCATED"}
    )
    assert paths == ["charts.s.title", "charts.s.y_label"]


_PER_LAYER_QUERY_YAML = """
title: Migrated multi-metric tile
charts:
  tile:
    query: revenue_q
    type: bar
    x: month
    y: revenue
    layers:
      - type: line
        query: rate_q
        y: rate
queries:
  revenue_q:
    sql: SELECT month, revenue FROM t
    source: test_source
  rate_q:
    sql: SELECT month, rate FROM t
    source: test_source
rows:
  - tile
"""

_PER_LAYER_ROWS: dict[str, list[dict[str, object]]] = {
    "revenue_q": [
        {"month": "2026-01", "revenue": 5_000_000.0},
        {"month": "2026-02", "revenue": 4_800_000.0},
        {"month": "2026-03", "revenue": 5_200_000.0},
    ],
    "rate_q": [
        {"month": "2026-01", "rate": 0.45},
        {"month": "2026-02", "rate": 0.55},
        {"month": "2026-03", "rate": 0.50},
    ],
}


def _make_per_query_executor(
    board: str, rows_by_query: dict[str, list[dict[str, object]]]
) -> Run:
    """Executor whose backend returns a different result set per query."""
    queries = yaml.safe_load(board)["queries"]
    backend = ScriptedBackend(
        side_effect=rows_by_sql(
            {queries[name]["sql"]: rows for name, rows in rows_by_query.items()}
        )
    )
    return Run(board, env=scripted_env(backend))


def test_y_scale_mismatch_fires_when_a_layer_has_its_own_query() -> None:
    """The shape the deterministic migrator emits: one query per chart layer.

    'revenue' (~5M) and 'rate' (~0.5) share one y-axis at a ~10,000,000x
    ratio, so the rate line is drawn as a flat zero. The detector reads the
    layer's own result set from ctx.layer_results — chart_results, keyed by
    chart id, only ever holds the base query's rows.
    """
    executor = _make_per_query_executor(_PER_LAYER_QUERY_YAML, _PER_LAYER_ROWS)

    render_result = render(executor.ctx, executor.ledger, format="svg")

    mismatches = [
        w
        for w in render_result.warnings
        if w.code == "WARN-LAYERED-CHART-SHARED-Y-AXIS-SCALE-MISMATCH"
    ]
    assert mismatches, (
        "tile's layer draws 'rate' ([0, 1]) on the same axis as 'revenue' "
        f"(millions) — the detector must fire: {render_result.warnings}"
    )
    assert "revenue" in mismatches[0].message and "rate" in mismatches[0].message


_GROUPED_HORIZONTAL_YAML = """
title: Grouped horizontal bar
charts:
  grouped_chart:
    query: q
    type: bar
    style:
      orientation: horizontal
    x: month
    y: val
    color: series
queries:
  q:
    sql: SELECT month, series, val FROM t
    source: test_source
"""


def _grouped_series_rows(n_x: int, n_series: int) -> list[dict[str, object]]:
    return [
        {"month": f"m{x}", "series": f"s{s}", "val": x + s}
        for x in range(n_x)
        for s in range(n_series)
    ]


def test_bar_band_width_warning_fires_on_grouped_horizontal_bar() -> None:
    """A real compile -> execute -> render pass for a horizontal bar grouped
    by a 12-value color field: the emitter's own height floor
    (`min_height_for_horizontal_bar_categories`) only budgets room for one
    bar per category, never for the yOffset sub-bands a color channel adds,
    so the per-series band still collapses under the readability floor even
    though the whole render path (including the auto-grown height) ran for
    real.
    """
    executor = _make_executor(_GROUPED_HORIZONTAL_YAML, _grouped_series_rows(20, 12))

    render_result = render(executor.ctx, executor.ledger, format="svg")
    assert not render_result.chart_errors, render_result.chart_errors

    narrow = [
        w
        for w in render_result.warnings
        if w.code == "WARN-BAR-BAND-WIDTH-TOO-NARROW" and w.chart == "grouped_chart"
    ]
    assert narrow, (
        "grouped_chart divides 20 categories x 12 series across a real, "
        "laid-out height, well under the 4px floor per sub-band, but the "
        f"detector stayed silent: {render_result.warnings}"
    )
    assert "12 series" in narrow[0].message


def test_no_fire_on_comfortable_grouped_horizontal_bar() -> None:
    """Same shape, only 2 series: comfortably above the floor, must stay silent."""
    executor = _make_executor(_GROUPED_HORIZONTAL_YAML, _grouped_series_rows(20, 2))

    render_result = render(executor.ctx, executor.ledger, format="svg")
    assert not render_result.chart_errors, render_result.chart_errors

    codes = {w.code for w in render_result.warnings}
    assert "WARN-BAR-BAND-WIDTH-TOO-NARROW" not in codes


_DENSE_SINGLE_SERIES_HORIZONTAL_YAML = """
title: Dense single-series horizontal bar
charts:
  dense_chart:
    query: q
    type: bar
    height: 80
    style:
      orientation: horizontal
    x: day
    y: val
queries:
  q:
    sql: SELECT day, val FROM t
    source: test_source
"""


def test_no_fire_on_dense_single_series_horizontal_bar() -> None:
    """500 daily categories in an 80px-tall authored slot: no color channel,
    so there is no yOffset sub-band to collapse. the engine's own
    minimum-height floor for horizontal-bar categories grows the real rendered
    height well past the authored 80px, exactly the way it would for a
    live chart, so BAR_BAND_WIDTH_TOO_NARROW must stay silent here (a
    too-small authored height is WARN-PLOT-HEIGHT-BELOW-MINIMUM's concern,
    not this detector's).
    """
    executor = _make_executor(_DENSE_SINGLE_SERIES_HORIZONTAL_YAML, _daily_rows(500))

    render_result = render(executor.ctx, executor.ledger, format="svg")
    assert not render_result.chart_errors, render_result.chart_errors

    codes = {w.code for w in render_result.warnings}
    assert "WARN-BAR-BAND-WIDTH-TOO-NARROW" not in codes


_LAYOUT_WRAPPER_CLAMPED_HORIZONTAL_YAML = """
title: Layout-wrapper clamped horizontal bar
rows:
  - height: 300
    rows:
      - dense_chart
charts:
  dense_chart:
    query: q
    type: bar
    style:
      orientation: horizontal
    x: day
    y: val
queries:
  q:
    sql: SELECT day, val FROM t
    source: test_source
"""


def test_no_fire_on_layout_wrapper_clamped_single_series_horizontal_bar() -> None:
    """200 daily categories, single series, wrapped in a `rows:` item with
    its OWN authored `height: 300` -- unlike a chart-root `height:` (see
    test_no_fire_on_dense_single_series_horizontal_bar), a layout-wrapper
    height is a ceiling `sizing.py`'s `_clamp_to_authored_ceiling` keeps
    even when the chart's real content resolves taller, so
    `ctx.layout_chart_heights` reads the clamped 300px here, not the
    ~7872px the 200 categories actually need. The chart still paints at
    ~7872px (WARN-LAYOUT-MIN-EXCEEDS-HEIGHT says so in the same render), so
    a detector that dropped the floor re-application would report a
    fabricated ~1.5px band width on bars that actually paint ~39px wide.
    """
    executor = _make_executor(_LAYOUT_WRAPPER_CLAMPED_HORIZONTAL_YAML, _daily_rows(200))

    render_result = render(executor.ctx, executor.ledger, format="svg")
    assert not render_result.chart_errors, render_result.chart_errors

    codes = {w.code for w in render_result.warnings}
    assert "WARN-BAR-BAND-WIDTH-TOO-NARROW" not in codes, render_result.warnings
    assert "WARN-LAYOUT-MIN-EXCEEDS-HEIGHT" in codes


_GENEROUS_HEIGHT_GROUPED_HORIZONTAL_YAML = _GROUPED_HORIZONTAL_YAML.replace(
    "    type: bar\n    style:",
    "    type: bar\n    height: 1500\n    style:",
)


def test_no_fire_when_authored_height_clears_the_floor() -> None:
    """Same 20 categories x 12 series shape as
    test_bar_band_width_warning_fires_on_grouped_horizontal_bar, but with a
    generous authored height (1500px): the chart's real laid-out slot is
    tall enough that the per-series band clears the readability floor, so
    the detector must stay silent even though the same 12-series shape
    fires at the default height. Proves ctx.layout_chart_heights (not a
    fixed authored-shape assumption) is what the verdict actually tracks.
    """
    executor = _make_executor(
        _GENEROUS_HEIGHT_GROUPED_HORIZONTAL_YAML, _grouped_series_rows(20, 12)
    )

    render_result = render(executor.ctx, executor.ledger, format="svg")
    assert not render_result.chart_errors, render_result.chart_errors

    codes = {w.code for w in render_result.warnings}
    assert "WARN-BAR-BAND-WIDTH-TOO-NARROW" not in codes


# Daterange presets through a full render: text, queries, the control.
_BOARD = """
title: "From {{ span[0] }}"
variables:
  span:
    input: daterange
    default: last_7_days
queries:
  q:
    source: db
    sql: |
      SELECT 'recent' AS w FROM (SELECT current_date - 3 AS d) t
      WHERE {{ filter_date_range('d', span) }}
charts:
  c:
    query: q
    type: table
rows:
  - c
"""

# The value reaches only text: no query coerces it, no control draws it.
_HIDDEN = """
title: "From {{ span[0] }}"
variables:
  span:
    input: daterange
    visible: false
queries:
  q:
    source: db
    sql: SELECT 1 AS n
charts:
  c:
    query: q
    type: table
rows:
  - c
"""


def _render_with_duckdb(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    yaml_text: str,
    variables: dict[str, str],
    clock: Callable[[], datetime] = utc_now,
) -> str:
    (tmp_path / "dbt_charts.yml").write_text(
        'sources:\n  db:\n    type: duckdb\n    path: ":memory:"\n'
    )
    project = local_project(tmp_path)
    executor = Run(
        yaml_text,
        env=build_exec_env(project),
        base_dir=project.directory(),
        clock=clock,
        variables=variables,
    )
    svg = render(
        executor.ctx,
        executor.ledger,
        format="svg",
        variables=variables,
        controls=True,
    ).output
    assert isinstance(svg, str)
    return svg


@pytest.mark.parametrize(
    ("variables", "preset"),
    [({}, "last_7_days"), ({"span": "last_90_days"}, "last_90_days")],
)
def test_a_preset_reaches_text_as_dates_and_the_control_as_its_id(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    variables: dict[str, str],
    preset: str,
) -> None:
    now = utc_now()
    svg = _render_with_duckdb(tmp_path, local_project, _BOARD, variables, lambda: now)
    start, _ = parse_daterange_preset(preset).window(
        BoardClock(now.date(), 1, 1, "UTC")
    )

    assert f"From {start.isoformat()}" in svg
    assert "recent" in svg
    assert re.search(rf'data-dbt-variable="span"[^>]*data-dbt-value="{preset}"', svg)


# 03:00 UTC on Oct 21 is still Oct 20 in New York: last_7_days is Oct 14..20 there.
_ZONED = """
title: "From {{ span[0] }}"
regional:
  time_zone: America/New_York
variables:
  span:
    input: daterange
    default: last_7_days
queries:
  q:
    source: db
    sql: |
      SELECT 'hit' AS w FROM (SELECT DATE '2026-10-14' AS d) t
      WHERE {{ filter_date_range('d', span) }}
charts:
  c:
    query: q
    type: table
rows:
  - c
"""


def test_a_preset_dates_on_the_board_zone_clock(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    svg = _render_with_duckdb(
        tmp_path,
        local_project,
        _ZONED,
        {},
        clock=lambda: datetime(2026, 10, 21, 3, 0, tzinfo=UTC),
    )

    assert "From 2026-10-14" in svg
    assert "hit" in svg


# 03:00 UTC on Oct 21 is Oct 20 in New York, so the SQL's own truncation must
# run on the board clock or the printed day is off by one.
_TRUNC = """
regional:
  time_zone: {zone}
queries:
  q:
    source: db
    sql: SELECT date_trunc('day', TIMESTAMPTZ '2026-10-21 03:00:00+00')::DATE AS d
charts:
  c:
    query: q
    type: table
rows:
  - c
"""


@pytest.mark.parametrize(
    ("zone", "machine_zone", "day"),
    [
        # Each connection starts in a machine zone on the other side of midnight
        # from the board's, so a session left in it prints the wrong day.
        ("America/New_York", "Asia/Tokyo", "20 Oct 2026"),
        ("UTC", "America/Los_Angeles", "21 Oct 2026"),
    ],
)
def test_sql_date_truncation_runs_in_the_board_time_zone(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    monkeypatch: pytest.MonkeyPatch,
    zone: str,
    machine_zone: str,
    day: str,
) -> None:
    open_connection = duckdb.connect

    def connect_in_machine_zone(*args: Any, **kwargs: Any) -> Any:
        connection = open_connection(*args, **kwargs)
        connection.execute("SET TimeZone = ?", [machine_zone])
        return connection

    monkeypatch.setattr(duckdb, "connect", connect_in_machine_zone)
    svg = _render_with_duckdb(tmp_path, local_project, _TRUNC.format(zone=zone), {})

    assert day in svg


def test_an_unknown_preset_in_a_template_raises_naming_the_presets(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    with pytest.raises(ExecutionError, match="last_<N>_<unit>"):
        _render_with_duckdb(tmp_path, local_project, _HIDDEN, {"span": "last_week"})


# A timestamp column is passed bare; a preset name literal dates on the board clock.
_LITERAL = """
queries:
  q:
    source: db
    sql: |
      SELECT 'hit' AS w FROM (SELECT TIMESTAMP '2026-10-14 15:30:00' AS d) t
      WHERE {{ filter_date_range('d', 'last_7_days') }}
charts:
  c:
    query: q
    type: table
rows:
  - c
"""


def test_a_preset_name_literal_in_filter_date_range_dates_on_the_board_clock(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    svg = _render_with_duckdb(
        tmp_path,
        local_project,
        _LITERAL,
        {},
        clock=lambda: datetime(2026, 10, 20, 12, 0, tzinfo=UTC),
    )
    assert "hit" in svg

    stale = _render_with_duckdb(
        tmp_path,
        local_project,
        _LITERAL,
        {},
        clock=lambda: datetime(2026, 10, 22, 12, 0, tzinfo=UTC),
    )
    assert "hit" not in stale


def test_a_preset_name_literal_resolves_when_the_executor_runs_outside_a_render(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    (tmp_path / "dbt_charts.yml").write_text(
        'sources:\n  db:\n    type: duckdb\n    path: ":memory:"\n'
    )
    project = local_project(tmp_path)
    executor = Run(
        _LITERAL,
        env=build_exec_env(project),
        base_dir=project.directory(),
        clock=lambda: datetime(2026, 10, 20, 12, 0, tzinfo=UTC),
    )

    assert executor.execute_query("q") == [{"w": "hit"}]


_COLLECTED_YAML = """
title: Collected
queries:
  q_good:
    source: db
    sql: "SELECT 42 AS value"
  q_bad:
    source: db
    sql: "SELECT * FROM missing_table"
charts:
  good:
    type: kpi
    query: q_good
    value: value
  bad:
    type: kpi
    query: q_bad
    value: value
cols:
  - good
  - bad
"""


def _collected_executor(tmp_path: Path) -> Run:
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  db:\n    type: duckdb\n    path: local.duckdb\n"
    )
    duckdb.connect(str(tmp_path / "local.duckdb")).close()
    project = FilesystemProject(tmp_path)
    return Run(
        _COLLECTED_YAML,
        env=build_exec_env(project),
        base_dir=project.directory(),
    )


@pytest.mark.parametrize("format", ["svg", "json", "text", "terminal"])
def test_render_never_calls_the_executor_after_collect(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, format: str
) -> None:
    executor = _collected_executor(tmp_path)

    def forbidden(
        *args: Any, **kwargs: Any
    ) -> None:  # type-state: explicit_any — test stub
        raise AssertionError("render executed a query after collect")

    monkeypatch.setattr(Run, "execute_query", forbidden)

    result = render(executor.ctx, executor.ledger, format=format)

    assert result.board_error is None
    assert [e.code for e in result.chart_errors], "q_bad's failure is per-chart"


_HIDDEN_TAB_YAML = """
title: Hidden tab
queries:
  opts:
    columns: [country]
    values:
      - [US]
      - [CA]
tabs:
  A:
    text: "tab a"
  B:
    rows:
      - title: Section
        variables:
          country:
            input: select
            options:
              query: opts
        rows:
          - text: "tab b"
"""


def test_strict_override_of_a_tab_variable_under_an_all_queries_plan_checks_options(
    tmp_path: Path,
) -> None:
    executor = Run(
        _HIDDEN_TAB_YAML,
        env=build_exec_env(FilesystemProject(tmp_path)),
    )

    rendered = render(executor.ctx, executor.ledger, variables={"country": "US"})

    assert rendered.board_error is None, rendered.board_error


@pytest.mark.parametrize("strict", [True, False])
def test_a_hidden_tab_variables_value_does_not_read_its_unplanned_options(
    tmp_path: Path, strict: bool
) -> None:
    env = build_exec_env(FilesystemProject(tmp_path))
    variables = {"country": "US"}
    planned = plan_of(_HIDDEN_TAB_YAML, env, utc_now(), variables, active_tab_only=True)

    rendered = render(
        make_context(planned, env),
        Ledger(),
        variables=variables,
        strict_variables=strict,
    )

    assert rendered.board_error is None, rendered.board_error
    assert isinstance(rendered.output, str)
    assert "tab a" in rendered.output


_FORMAT_HIT_YAML = """
title: Format hit
queries:
  q:
    source: db
    sql: "SELECT 'east' AS region, 1 AS revenue"
    formats:
      nope: currency
charts:
  c:
    type: bar
    query: q
    x: region
    y: revenue
rows:
  - c
"""


def test_a_memo_hit_missing_a_formats_column_fails_only_its_chart(
    tmp_path: Path,
) -> None:
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  db:\n    type: duckdb\n    path: local.duckdb\n"
    )
    duckdb.connect(str(tmp_path / "local.duckdb")).close()
    project = FilesystemProject(tmp_path)
    executor = Run(
        _FORMAT_HIT_YAML,
        env=build_exec_env(project),
        base_dir=project.directory(),
    )
    with pytest.raises(QueryError):
        executor.execute_query("q", {})  # leaves the rows in the memo

    rendered = render(executor.ctx, executor.ledger)

    assert rendered.board_error is None
    assert [d.code for d in rendered.chart_errors] == [
        ERR_QUERY_FORMAT_COLUMN_MISSING.code
    ]


_EMBEDDED_UPSTREAM_YAML = """
title: Embedded upstream
source: scripted
queries:
  base:
    sql: SELECT 'a' AS cat, 1 AS val FROM wide_table
  per_cat:
    sql: SELECT cat, SUM(val) AS val FROM {{ queries.base }} GROUP BY 1
charts:
  by_cat:
    query: per_cat
    type: bar
    x: cat
    y: val
rows:
  - by_cat
"""


def test_render_runs_an_embedded_upstream_only_inside_its_reader() -> None:
    backend = ScriptedBackend([{"cat": "a", "val": 1}])
    env = scripted_env(backend)
    planned = plan_of(_EMBEDDED_UPSTREAM_YAML, env, utc_now())
    ledger = Ledger()

    rendered = render(make_context(planned, env), ledger)

    assert rendered.board_error is None
    executed = [call.args[1].sql for call in backend.execute.call_args_list]
    assert len(executed) == 1, executed
    assert "GROUP BY" in executed[0]


_EXPRESSION_BOARD = """
theme: {theme}
queries:
  bounds:
    type: values
    rows:
      - {{lo: 0, hi: 90000}}
  sales:
    type: values
    rows:
      - {{month: Jan, revenue: 5000, cost: 3}}
      - {{month: Feb, revenue: 7000, cost: 4}}
charts:
  trend:
    type: bar
    query: sales
    x: month
    y: revenue
    style:
      axis_y:
        scale:
          continuous:
            domain: {domain}
  detail:
    type: table
    query: sales
    style:
      columns:
        cost:
          visible: {visible}
variables:
  dark:
    input: checkbox
    default: false
  show_cost:
    input: checkbox
    default: true
rows:
  - trend
  - detail
"""


@pytest.mark.parametrize(("dark", "show_cost"), [(True, False), (False, True)])
def test_style_expressions_draw_as_the_values_they_read(
    dark: bool, show_cost: bool
) -> None:
    """A board whose theme, domain and column visibility are expressions draws as the same board
    with the values its variables and query hold written in."""
    variables = {"dark": dark, "show_cost": show_cost}
    expressed = render_board_to_svg(
        _EXPRESSION_BOARD.format(
            theme="\"{{ 'neon' if dark else 'paper' }}\"",
            domain='["{{ queries.bounds.lo }}", "{{ queries.bounds.hi }}"]',
            visible='"{{ show_cost }}"',
        ),
        variables=variables,
    )
    written = render_board_to_svg(
        _EXPRESSION_BOARD.format(
            theme="neon" if dark else "paper",
            domain="[0, 90000]",
            visible=str(show_cost).lower(),
        ),
        variables=variables,
    )
    assert expressed == written
    assert (">Cost<" in expressed) is show_cost


def test_an_expression_over_many_rows_fails_the_render_at_its_path(
    tmp_path: Path,
) -> None:
    project = FilesystemProject(tmp_path)
    board = _EXPRESSION_BOARD.format(
        theme="paper", domain="[0, 90000]", visible='"{{ queries.sales.cost }}"'
    )
    result = render_dashboard(
        board=InMemoryBoard(board, path=project.path("charts/_t.yml")),
        project=project,
        env=build_exec_env(project, read_only=False),
        result_cache=None,
        format="svg",
    )
    assert result.status == "failed"
    paths = [d.path for d in result.validation_errors]
    assert "charts.detail.style.columns.cost.visible" in paths, paths
