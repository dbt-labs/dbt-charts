"""Every render warning points at the authored key it is about.

The engine names the most specific authored path a warning concerns, so the
editor squiggle lands on the field at fault rather than the whole chart block.
The anchor does not have to exist in the file: ``stamp_diagnostics`` walks up to
the nearest authored ancestor, so an anchor naming an absent key (a missing axis
format is exactly a missing ``format:`` line) degrades instead of misfiring.

A warning with nothing more specific to say than "this chart" keeps the
``charts.<id>`` path.
"""

from __future__ import annotations

from dbt_charts.core.render import render

from ..._run import Run, planned
from ..._scripted_env import ScriptedBackend, scripted_env

_POINT_MAP = """
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
charts:
  c1:
    type: point_map
    query: q
    latitude: lat
    longitude: lng
    projection: albersUsa
rows:
  - c1
"""


def test_point_map_out_of_projection_anchors_on_projection() -> None:
    rows = [
        {"lat": 34.05, "lng": -118.25},
        {"lat": 9.0, "lng": 168.0},
    ]
    run = Run(_POINT_MAP, env=scripted_env(ScriptedBackend(rows)))
    rendered = render(run.ctx, run.ledger, format="svg")

    (warning,) = [
        w for w in rendered.warnings if w.code == "WARN-POINT-MAP-OUT-OF-PROJECTION"
    ]
    assert warning.chart == "c1"
    assert warning.path == "charts.c1.projection"


class TestDeepStyleAnchorsNameRealAuthoredPaths:
    """The three anchors that reach deep into `style:` must name keys the schema
    actually has.

    A unit assertion on `Diagnostic.path` cannot catch an invented key: the
    string simply fails to resolve and the mark silently lands on a containing
    node, so the warning still "works" while pointing at the wrong line. These
    plan real YAML and assert the anchor is a key in the resulting source
    map, which is the property an invented path cannot fake.

    All three were wrong on first write — `style.color.scale.palette` (no
    `scale` node on ColorStyle), `style.axis_y.format` (pre-0.4.0 spelling;
    `format` lives on `axis_y.labels`), and `style.<family>.labels` (value
    labels are authored under `marks.<mark>.labels`).
    """

    def _source_map_keys(self, yaml: str) -> frozenset[str]:
        from dbt_charts.core.parse.source_map import build_source_index

        planned(yaml)
        return frozenset(build_source_index(yaml, "f.yaml").source_map)

    def test_palette_anchor_is_a_real_authored_path(self) -> None:
        keys = self._source_map_keys(
            """queries:
  q:
    type: values
    rows:
      - {cat: a, val: 1}
charts:
  c1:
    type: bar
    query: q
    x: cat
    y: val
    color: cat
    style:
      color:
        categorical:
          palette: RdYlGn
rows:
  - c1
"""
        )
        assert "charts.c1.style.color.categorical.palette" in keys
        assert "charts.c1.style.color.scale.palette" not in keys

    def test_axis_format_anchor_is_a_real_authored_path(self) -> None:
        keys = self._source_map_keys(
            """queries:
  q:
    type: values
    rows:
      - {month: 1, revenue_amount: 5}
charts:
  c1:
    type: bar
    query: q
    x: month
    y: revenue_amount
    style:
      axis_y:
        labels:
          format: "$,.2f"
rows:
  - c1
"""
        )
        assert "charts.c1.style.axis_y.labels.format" in keys

    def test_value_label_anchor_is_a_real_authored_path(self) -> None:
        keys = self._source_map_keys(
            """queries:
  q:
    type: values
    rows:
      - {cat: a, val: 1}
charts:
  c1:
    type: bar
    query: q
    x: cat
    y: val
    style:
      marks:
        bar:
          labels:
            visible: true
rows:
  - c1
"""
        )
        assert "charts.c1.style.marks.bar.labels" in keys
        # The family segment (`style.bar.…`) is board-level, not chart-local.
        assert "charts.c1.style.bar.marks.bar.labels" not in keys
