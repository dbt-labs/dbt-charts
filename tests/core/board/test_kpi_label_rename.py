"""KPI ``label:`` behavior through the engine.

* Jinja in ``label:`` resolves before drawing
* ``data-chart-title`` is sourced from ``label`` for a KPI, ``title`` otherwise
"""

from __future__ import annotations

from .._kpi_board import kpi_svg
from .._svg_render import render_board_to_svg, render_board_to_terminal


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
