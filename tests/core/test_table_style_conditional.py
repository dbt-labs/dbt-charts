"""A column's conditional rules live at ``style.columns.<col>.conditional``.

Each rule is one predicate plus the column style it applies, restricted to the
fields of the column style a rule may set, and ``tone``. Rules evaluate in order:
every matching rule applies its keys, the later match wins per key, and
``default`` applies only when nothing else matched.
"""

from __future__ import annotations

import re
from typing import Any

import pytest

from dbt_charts._engine import CompileError
from dbt_charts.core.migrations import migrate_yaml_text
from dbt_charts.core.parse.parser import load_yaml_mapping

from .._run import Run, planned
from .._scripted_env import ScriptedBackend, scripted_env
from ._engine_render import one_chart_board, render_chart_result, render_chart_svg


def _columns_style(
    conditional: dict[str, Any], style: dict[str, Any] | None = None
) -> dict[str, Any]:
    columns = dict((style or {}).get("columns", {}))
    for column, rules in conditional.items():
        columns[column] = {**columns.get(column, {}), "conditional": rules}
    return {**(style or {}), "columns": columns}


def _refusal(chart: dict[str, Any], data: list[dict[str, Any]]) -> str:
    """The text the engine refuses `chart` with, at compile or at render."""
    try:
        result = render_chart_result(chart, data, width=600)
    except CompileError as refusal:
        return str(refusal)
    errors = [*result.chart_errors, *filter(None, [result.board_error])]
    assert errors, "neither the compile nor the render raised anything"
    return " ".join(error.message for error in errors)


def _compile_refusal(conditional: dict[str, Any], **style: Any) -> str:
    chart = {"type": "table", "style": _columns_style(conditional, style)}
    with pytest.raises(CompileError) as raised:
        planned(one_chart_board(chart, [{"a": 1, "status": "x", "delta": 1}]))
    return str(raised.value)


def _render(conditional: dict[str, Any], data: list[dict[str, Any]], **kw: Any) -> str:
    style = kw.pop("style", {})
    chart = {"type": "table", "style": _columns_style(conditional, style), **kw}
    return render_chart_svg(chart, data, width=600.0)


def test_rule_paints_background_and_font() -> None:
    svg = _render(
        {
            "status": [
                {
                    "eq": "active",
                    "background": "#e7f2ec",
                    "font": {"color": "#256b4a", "weight": "bold"},
                },
                {"default": True, "background": "#f7eee2"},
            ]
        },
        [{"status": "active"}, {"status": "idle"}],
    )
    assert "#e7f2ec" in svg
    assert "#256b4a" in svg
    assert 'font-weight="bold"' in svg
    assert "#f7eee2" in svg


def test_default_does_not_fire_beside_a_match() -> None:
    svg = _render(
        {
            "status": [
                {"eq": "active", "background": "#e7f2ec"},
                {"default": True, "background": "#f7eee2"},
            ]
        },
        [{"status": "active"}],
    )
    assert "#e7f2ec" in svg
    assert "#f7eee2" not in svg


def test_overlapping_rules_apply_together_and_the_later_wins_per_key() -> None:
    svg = _render(
        {
            "share": [
                {
                    "gte": 0.9,
                    "background": "#aaaaaa",
                    "font": {"weight": "bold"},
                },
                {"gte": 0.98, "background": "#bbbbbb"},
            ]
        },
        [{"share": 0.99}],
    )
    assert "#bbbbbb" in svg
    assert "#aaaaaa" not in svg
    assert 'font-weight="bold"' in svg


def test_rule_glyph_and_tone_paint() -> None:
    svg = _render(
        {"delta": [{"gt": 0, "glyph": "▲", "tone": "positive"}]},
        [{"delta": 5}],
    )
    assert "▲" in svg


def test_a_sibling_rule_glyph_satisfies_tone() -> None:
    chart = {
        "type": "table",
        "style": _columns_style(
            {"delta": [{"lt": 0, "glyph": "▼"}, {"gt": 0, "tone": "positive"}]}
        ),
    }
    planned(one_chart_board(chart, [{"delta": 5}]))


def test_tone_takes_the_glyph_from_the_column() -> None:
    chart = {
        "type": "table",
        "style": _columns_style(
            {"delta": [{"gt": 0, "tone": "positive"}]},
            {"columns": {"delta": {"glyph": "▲"}}},
        ),
    }
    result = render_chart_result(chart, [{"delta": 5}], width=600)
    assert not result.chart_errors


def test_unknown_column_is_refused() -> None:
    chart = {
        "type": "table",
        "style": _columns_style({"nope": [{"eq": 1, "background": "#fff"}]}),
    }
    assert "not in the query result" in _refusal(chart, [{"a": 1}])


def test_pivot_rules_skip_the_column_check() -> None:
    data = [
        {"region": "N", "quarter": "Q1", "sales": 1},
        {"region": "S", "quarter": "Q1", "sales": 2},
    ]
    svg = _render(
        {"Q1": [{"gt": 1, "background": "#112233"}]},
        data,
        rows=["region"],
        columns=["quarter"],
        values=["sales"],
    )
    assert "#112233" in svg


@pytest.mark.parametrize(
    "paint",
    [{"align": "right"}, {"font": {"size": 12}}],
    ids=["align", "font-size"],
)
def test_a_style_that_cannot_vary_per_row_is_refused(paint: dict[str, Any]) -> None:
    message = _compile_refusal({"status": [{"eq": 1, **paint}]})
    assert re.search(r"columns\.status\.conditional\.0", message)


def test_pagination_cannot_be_set_in_a_rule() -> None:
    message = _compile_refusal({"status": [{"eq": 1, "pagination": 5}]})
    assert re.search(r"columns\.status\.conditional\.0\.pagination", message)


def test_two_predicates_in_one_rule_are_refused() -> None:
    message = _compile_refusal({"a": [{"eq": 1, "gt": 2, "background": "#fff"}]})
    assert "exactly one condition operator" in message


def test_a_rule_with_no_predicate_is_refused() -> None:
    message = _compile_refusal({"a": [{"background": "#fff"}]})
    assert "exactly one condition operator" in message


_BOARD = """title: T
queries:
  q1: {{sql: "select 1 as a", source: test}}
{board_style}charts:
  c1:
    type: table
    query: q1
{chart_style}rows: [c1]
"""


def test_a_table_refuses_style_conditional() -> None:
    chart = {
        "type": "table",
        "style": {"conditional": {"a": [{"eq": 1, "background": "#fff"}]}},
    }
    with pytest.raises(CompileError, match="conditional"):
        planned(one_chart_board(chart, [{"a": 1}]))


def test_column_defaults_refuses_conditional() -> None:
    chart = {
        "type": "table",
        "style": {
            "column_defaults": {"conditional": [{"eq": 1, "background": "#fff"}]}
        },
    }
    with pytest.raises(CompileError, match="conditional"):
        planned(one_chart_board(chart, [{"a": 1}]))


def test_rules_on_a_hidden_column_are_refused() -> None:
    chart = {
        "type": "table",
        "style": {
            "columns": {
                "a": {
                    "visible": False,
                    "conditional": [{"eq": 1, "background": "#fff"}],
                }
            }
        },
    }
    with pytest.raises(CompileError, match="visible"):
        planned(one_chart_board(chart, [{"a": 1}]))


_OLD = """    # keep this comment
    conditional_formatting:
      status:
        when:
          - eq: active
            background: "#e7f2ec"
            font:
              color: "#256b4a"
              weight: bold
          - default: true
            glyph: "●"
            tone: warning
"""
_NEW_RULES = {
    "status": [
        {
            "eq": "active",
            "background": "#e7f2ec",
            "font": {"color": "#256b4a", "weight": "bold"},
        },
        {"default": True, "glyph": "●", "tone": "warning"},
    ]
}


def _render_old(text: str) -> str:
    """The board's SVG, its one query answered with an `active` status."""
    env = scripted_env(ScriptedBackend([{"status": "active"}]))
    output = Run(text, env=env).render(format="svg").output
    assert isinstance(output, str)
    return output


def _old_board() -> str:
    return _BOARD.format(board_style="", chart_style=_OLD).replace(
        "select 1 as a", "select 'active' as status"
    )


def test_text_rewrite_moves_the_rules_to_their_columns_and_keeps_comments() -> None:
    migrated = migrate_yaml_text(_old_board())
    assert "# keep this comment" in migrated
    chart = load_yaml_mapping(migrated)["charts"]["c1"]
    assert "conditional_formatting" not in chart
    assert chart["style"]["columns"]["status"]["conditional"] == _NEW_RULES["status"]


def test_old_spelling_compiles_in_memory() -> None:
    svg = _render_old(_old_board())
    assert "#e7f2ec" in svg


def test_a_kpi_conditional_formatting_block_migrates_too() -> None:
    text = """title: T
queries:
  q1: {sql: "select 1 as v", source: test}
charts:
  c1:
    type: kpi
    query: q1
    value: v
    conditional_formatting:
      v:
        when:
          - gt: 0
            font:
              color: "#256b4a"
rows: [c1]
"""
    migrated = migrate_yaml_text(text)
    chart = load_yaml_mapping(migrated)["charts"]["c1"]
    assert "conditional_formatting" not in chart
    assert chart["style"]["conditional"] == {
        "v": [{"gt": 0, "value": {"font": {"color": "#256b4a"}}}]
    }


def test_rules_merge_into_an_existing_column_entry() -> None:
    text = _old_board().replace(
        "    # keep this comment\n",
        "    style:\n      columns:\n        status:\n          label: State  # kept\n"
        "        other:\n          width: 40\n",
    )
    migrated = migrate_yaml_text(text)
    assert "# kept" in migrated
    columns = load_yaml_mapping(migrated)["charts"]["c1"]["style"]["columns"]
    assert columns["status"]["label"] == "State"
    assert columns["status"]["conditional"] == _NEW_RULES["status"]
    assert columns["other"] == {"width": 40}


def test_rules_merge_into_an_existing_column_entry_in_memory() -> None:
    text = _old_board().replace(
        "    # keep this comment\n",
        "    style:\n      columns:\n        status:\n          label: State\n",
    )
    assert "#e7f2ec" in _render_old(text)
