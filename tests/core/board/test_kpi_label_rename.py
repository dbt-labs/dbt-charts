"""KPI ``label:`` behavior through the engine.

* A KPI draws its authored label; an omitted or empty one stays empty (chart ids are
  not user-facing prose)
* Jinja in ``label:`` resolves before drawing
* ``data-chart-title`` is sourced from ``label`` for a KPI, ``title`` otherwise
"""

from __future__ import annotations

from .._kpi_board import kpi_svg
from .._svg_render import render_board_to_svg, render_board_to_terminal

_KPI_BOARD = """
title: T
queries:
  q:
    type: values
    rows:
      - revenue: 1500000
charts:
  {chart_id}:
    query: q
    type: kpi
    value: revenue
{extra}
rows:
  - {chart_id}
"""


class TestLabelAcceptedOnKpi:
    def test_kpi_with_label_draws_its_label(self):
        svg = render_board_to_svg(
            _KPI_BOARD.format(chart_id="rev", extra='    label: "Quarterly revenue"')
        )
        assert "Quarterly revenue" in svg


def _id_prose_forms(chart_id: str) -> set[str]:
    """The ways a chart id could be spelled out as user-facing prose."""
    words = chart_id.replace("_", " ")
    return {words, words.title(), words.capitalize()}


class TestOmittedDisplayText:
    def test_kpi_omitted_label_stays_empty(self):
        svg = render_board_to_svg(
            _KPI_BOARD.format(chart_id="quarterly_revenue", extra="")
        )
        assert not any(form in svg for form in _id_prose_forms("quarterly_revenue"))

    def test_kpi_explicit_empty_label_is_respected(self):
        svg = render_board_to_svg(
            _KPI_BOARD.format(chart_id="quarterly_revenue", extra='    label: ""')
        )
        assert not any(form in svg for form in _id_prose_forms("quarterly_revenue"))

    def test_non_kpi_omitted_title_stays_empty(self):
        svg = render_board_to_svg(
            """
title: T
queries:
  q:
    type: values
    rows:
      - {x: a, y: 1}
charts:
  monthly_revenue:
    query: q
    type: bar
    x: x
    y: y
rows:
  - monthly_revenue
"""
        )
        assert not any(form in svg for form in _id_prose_forms("monthly_revenue"))


class TestKpiLabelJinjaResolution:
    """Variables in ``label:`` must be resolved before the KPI renderer reads
    the field — otherwise the SVG embeds the literal ``{{ var }}``."""

    _BOARD_YAML = """
title: T
variables:
  region:
    input: text
    default: "EMEA"
queries:
  q:
    type: values
    rows:
      - revenue: 1500000
charts:
  rev:
    query: q
    type: kpi
    value: revenue
    label: "{{ region }} revenue"
rows:
  - rev
"""

    def test_kpi_label_jinja_resolves_at_render_time(self):
        svg = render_board_to_svg(self._BOARD_YAML, variables={"region": "EMEA"})
        # The variable must be resolved (jinja braces gone) and EMEA present
        assert "EMEA" in svg
        assert "{{ region }}" not in svg

    def test_kpi_label_jinja_resolves_in_terminal_path(self):
        # The terminal format mirrors the SVG path: the label is filled before
        # it prints, never the literal ``{{ region }}``.
        output = render_board_to_terminal(self._BOARD_YAML)
        assert "EMEA revenue" in output
        assert "{{ region }}" not in output


class TestDataChartTitleAttributeContract:
    """The HTML wrapper attribute stays ``data-chart-title`` for both KPI and
    non-KPI charts. Value sources from ``chart.label`` for KPI / ``chart.title``
    otherwise — verified at the wire level via the board render."""

    def test_kpi_emits_data_chart_title_from_label(self):
        svg = kpi_svg(
            {"value": "revenue", "label": "Quarterly revenue"},
            [{"revenue": 1500000}],
        )
        assert 'data-chart-title="Quarterly revenue"' in svg
        assert "data-chart-label=" not in svg

    def test_bar_emits_data_chart_title_from_title(self):
        svg = render_board_to_svg(
            """
title: T
queries:
  q:
    type: values
    rows:
      - {x: a, y: 1}
      - {x: b, y: 2}
charts:
  rev:
    query: q
    type: bar
    x: x
    y: y
    title: "Quarterly revenue"
rows:
  - rev
"""
        )
        assert 'data-chart-title="Quarterly revenue"' in svg
