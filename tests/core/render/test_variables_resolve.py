"""What the host reads off variable definitions: empty-chart filters and the
text a multiselect displays."""

from __future__ import annotations

from typing import Any

from dbt_charts.core.engine.host_facts import HostVariable
from dbt_charts.core.render.variables_resolve import display_text, empty_filters


def test_a_multiselect_with_several_values_shows_a_count_and_the_first() -> None:
    """The field shows a summary, not the list: the list is what the menu's
    "Show only selected" is for, and a joined list is what grew the field. The
    count leads, so cutting a long first value never cuts the count."""
    assert display_text(None, "multiselect", ["South", "North", "East"]) == "(3) South"


def test_a_multiselect_with_one_value_shows_that_value() -> None:
    assert display_text(None, "multiselect", ["North"]) == "North"


def test_an_options_query_value_column_is_found_ignoring_case() -> None:
    from dbt_charts.core.render.variables_resolve import _option_cells

    rows = [{"Label": "East", "Value": "e"}, {"Label": "West", "Value": "w"}]
    assert _option_cells(rows, "regions", "region", None) == ["e", "w"]
    assert _option_cells(rows, "regions", "region", "label") == ["East", "West"]


def _host_variable(
    name: str, input_type: str, label: str, default: Any = None
) -> HostVariable:
    return {
        "name": name,
        "input": input_type,
        "label": label,
        "display_label": label,
        "notes": None,
        "required": False,
        "visible": True,
        "placeholder": None,
        "options_query": None,
        "options_column": None,
        "count_column": None,
        "static_options": [],
        "presets": None,
        "default": default,
        "data_type": None,
    }


_VARIABLES: dict[str, HostVariable] = {
    "source_rollup": _host_variable("source_rollup", "select", "Source rollup"),
    "regions": _host_variable("regions", "multiselect", "Regions", default=["NA"]),
    "other": _host_variable("other", "text", "Other"),
}
_DEPENDENCIES = {"filtered": ["source_rollup", "regions", "other"], "unfiltered": []}


def _filters(chart_id: str, **values: Any) -> list[tuple[str, str]]:
    return empty_filters(_DEPENDENCIES[chart_id], _VARIABLES, values)


def test_an_empty_chart_names_the_non_default_filters_it_reads() -> None:
    filters = _filters(
        "filtered", source_rollup="6sense", regions=["EMEA", "APAC"], other=""
    )
    assert filters == [("Source rollup", "6sense"), ("Regions", "EMEA, APAC")]


def test_a_filter_at_its_default_or_unset_is_not_named() -> None:
    assert _filters("filtered", source_rollup="", regions=["NA"]) == []
    assert _filters("filtered", source_rollup=None, regions=[]) == []


def test_a_filter_the_charts_query_does_not_read_is_not_named() -> None:
    assert _filters("unfiltered", source_rollup="6sense") == []


def _dated_filters(value: list[str], committed_preset: str | None) -> list:
    from dbt_charts.core.render.board_variables import daterange_presets

    window = _host_variable("window", "daterange", "Date", default="last_30_days")
    presets = {} if committed_preset is None else {"window": committed_preset}
    with daterange_presets(presets):
        return empty_filters(["window"], {"window": window}, {"window": value})


def test_a_daterange_at_its_preset_default_is_not_named() -> None:
    """Render narrows the preset to its ISO dates before the filter line reads
    it; the committed preset id is what says it is still the default."""
    assert _dated_filters(["2026-10-13", "2026-11-12"], "last_30_days") == []


def test_a_daterange_off_its_default_is_named() -> None:
    assert _dated_filters(["2026-11-05", "2026-11-12"], "last_7_days") != []
    assert _dated_filters(["2026-01-01", "2026-02-01"], None) != []
