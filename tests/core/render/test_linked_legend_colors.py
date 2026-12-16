"""A linked legend lists the options its chart can draw and keeps each series' color after a filter.

A chart whose ``link: "?metric={{ color }}"`` sets a choice variable lists the
options its own query returns with that variable cleared, and a filter must not
recolor a series. An option no row can draw (``__none__``, first in option order)
takes no entry and no color slot of its own for the others.
"""

from __future__ import annotations

import re
import tempfile
import threading
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import RenderResult, render, renderer

from ..._run import Run

_SOURCES_DIR = Path(tempfile.mkdtemp(prefix="dct-linked-legend-"))
(_SOURCES_DIR / "dbt_charts.yml").write_text(
    'sources:\n  mem:\n    type: duckdb\n    path: ":memory:"\n'
)

# Not alphabetical, so a color by alphabetical rank cannot pass for option order.
_OPTIONS = ["strict", "loose", "lenient"]

_HEAD = """
variables:
  metric:
    input: select
    options:
      static: [__none__, strict, loose, lenient]
queries:
  rates:
    source: mem
    sql: >
      SELECT * FROM (VALUES
        ('ac', 'strict', 0.3), ('ac', 'loose', 0.5), ('ac', 'lenient', 0.7),
        ('bd', 'strict', 0.4), ('bd', 'loose', 0.6), ('bd', 'lenient', 0.8),
        ('bd', '__none__', 0.0)
      ) AS t(arm, metric, rate)
      WHERE rate <> 0 {% if metric %}AND metric = '{{ metric }}'{% endif %}
"""

_TWO_CHARTS = """
charts:
  by_metric:
    query: rates
    type: bar
    x: arm
    y: rate
    color: metric
    link: "?metric={{ color }}"
  also_by_metric:
    query: rates
    type: bar
    x: arm
    y: rate
    color: metric
rows:
  - by_metric
  - also_by_metric
"""

_PINNED = """
style:
  charts:
    category_colors:
      metric:
        values:
          loose: "#123456"
"""

_ONE_CHART = """
charts:
  by_metric:
    query: rates
    type: bar
    x: arm
    y: rate
    color: metric
    link: "?metric={{ color }}"
rows:
  - by_metric
"""


def _render(
    yaml_content: str, metric: str, *, strict_variables: bool = True
) -> RenderResult:
    project = FilesystemProject(_SOURCES_DIR)
    executor = Run(
        yaml_content,
        env=build_exec_env(project),
        variables={"metric": metric},
    )
    return render(
        executor.ctx,
        executor.ledger,
        variables={"metric": metric},
        strict_variables=strict_variables,
    )


def _svg(yaml_content: str, metric: str) -> str:
    rendered = _render(yaml_content, metric)
    assert rendered.board_error is None, rendered.board_error
    assert isinstance(rendered.output, str)
    return rendered.output


def _legends(svg: str) -> list[tuple[str, str]]:
    """``(label, swatch paint at rest)`` of every legend entry, in order."""
    swatches = re.findall(
        r'<g class="mark-symbol role-legend-symbol"[^>]*><(?:rect|path)([^>]*)>', svg
    )
    labels = re.findall(
        r'<g class="mark-text role-legend-label"[^>]*><text[^>]*>([^<]*)<', svg
    )

    def at_rest(attrs: str) -> str:
        rest = re.search(r'data-dbt-rest-fill="([^"]*)"', attrs)
        fill = re.search(r' fill="([^"]*)"', attrs)
        assert fill is not None, attrs
        return (rest or fill).group(1)

    return list(zip(labels, (at_rest(attrs) for attrs in swatches), strict=True))


def _assert_filter_keeps_every_option_and_color(
    yaml_content: str,
) -> tuple[list[tuple[str, str]], list[tuple[str, str]]]:
    """Both filtered renders' legends; the linked chart's lead, in option order."""
    strict = _legends(_svg(yaml_content, "strict"))
    lenient = _legends(_svg(yaml_content, "lenient"))
    options = len(_OPTIONS)
    assert [label for label, _ in strict[:options]] == _OPTIONS
    assert "__none__" not in [label for label, _ in strict + lenient]
    assert lenient[:options] == strict[:options]
    assert len({fill for _, fill in strict[:options]}) == options
    return strict, lenient


def test_a_field_two_charts_encode_keeps_every_option_and_color_after_a_filter() -> (
    None
):
    strict, lenient = _assert_filter_keeps_every_option_and_color(_HEAD + _TWO_CHARTS)
    # The sibling chart lists only the series its rows hold, in the same colors.
    assert strict[3] == strict[0]
    assert lenient[3] == lenient[2]


def test_a_pinned_field_keeps_every_option_and_color_after_a_filter() -> None:
    legends, _ = _assert_filter_keeps_every_option_and_color(
        _HEAD + _PINNED + _ONE_CHART
    )
    assert ("loose", "#123456") in legends


def test_an_unbound_field_keeps_every_option_and_color_after_a_filter() -> None:
    _assert_filter_keeps_every_option_and_color(_HEAD + _ONE_CHART)


def test_a_stacked_bar_lists_only_the_options_it_can_draw() -> None:
    stacked = _ONE_CHART.replace(
        '    link: "?metric={{ color }}"\n',
        '    link: "?metric={{ color }}"\n'
        "    style:\n"
        "      stack: zero\n"
        "      key:\n"
        "        legend:\n"
        "          position:\n"
        "            edge: top\n",
    )
    strict = _legends(_svg(_HEAD + stacked, "strict"))
    lenient = _legends(_svg(_HEAD + stacked, "lenient"))
    assert sorted(label for label, _ in strict) == sorted(_OPTIONS)
    assert sorted(lenient) == sorted(strict)


def test_a_failing_options_query_is_a_board_error_not_an_exception() -> None:
    yaml_content = """
variables:
  metric:
    input: select
    options:
      query: metric_options
queries:
  metric_options:
    source: mem
    sql: SELECT metric FROM no_such_table
  rates:
    source: mem
    sql: SELECT 'ac' AS arm, 'strict' AS metric, 0.3 AS rate
charts:
  by_metric:
    query: rates
    type: bar
    x: arm
    y: rate
    color: metric
    link: "?metric={{ color }}"
rows:
  - by_metric
"""
    rendered = _render(yaml_content, "strict", strict_variables=False)
    assert rendered.output is None
    assert rendered.board_error is not None
    assert rendered.board_error.code == "ERR-VARIABLE-OPTIONS-FAILED"


def test_a_legend_over_the_cap_is_dropped_with_a_warning() -> None:
    yaml_content = """
variables:
  metric:
    input: select
    options:
      static: [v0, v1]
queries:
  rates:
    source: mem
    sql: >
      SELECT 'ac' AS arm, 'v' || CAST(i AS VARCHAR) AS metric, 1.0 AS rate
      FROM range(60) AS t(i)
      WHERE true {% if metric %}AND 'v' || CAST(i AS VARCHAR) = '{{ metric }}'{% endif %}
charts:
  by_metric:
    query: rates
    type: bar
    x: arm
    y: rate
    color: metric
    link: "?metric={{ color }}"
rows:
  - by_metric
"""
    rendered = _render(yaml_content, "v0")
    assert rendered.board_error is None, rendered.board_error
    codes = [warning.code for warning in rendered.warnings]
    assert "WARN-LINKED-LEGEND-DROPPED" in codes, codes


def test_the_legend_read_runs_beside_the_default_view_read(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    # Each read waits for the other: run one after the other, the barrier breaks.
    both = threading.Barrier(2, timeout=10)

    def meeting(read: Callable[..., Any]) -> Callable[..., Any]:
        def met(*args: Any) -> Any:
            both.wait()
            return read(*args)

        return met

    for name in ("read_linked_legends", "_collect_default_view"):
        monkeypatch.setattr(renderer, name, meeting(getattr(renderer, name)))

    assert _legends(_svg(_HEAD + _ONE_CHART, "strict"))
