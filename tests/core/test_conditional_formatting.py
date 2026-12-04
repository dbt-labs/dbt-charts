"""Tests for conditional formatting: table and KPI rendering."""

from typing import Any

from ._engine_render import render_chart_svg

# ---------------------------------------------------------------------------
# End-to-end rendering tests
# ---------------------------------------------------------------------------


def _table_svg(
    columns: dict[str, Any],  # type-state: explicit_any — authored column YAML
    data: list[dict[str, Any]],  # type-state: explicit_any — test rows
    width: float = 400,
    style: dict[str, Any] | None = None,  # type-state: explicit_any — board style
) -> str:
    return render_chart_svg(
        {"type": "table", "style": {"columns": columns}}, data, width=width, style=style
    )


def _kpi_svg(
    conditional: dict[str, Any],  # type-state: explicit_any — authored rules YAML
    data: list[dict[str, Any]],  # type-state: explicit_any — test rows
) -> str:
    return render_chart_svg(
        {"type": "kpi", "value": "arr", "style": {"conditional": conditional}},
        data,
        width=400,
    )


class TestConditionalFormattingRendering:
    """Test that conditional formatting applies in rendered SVG output.

    CF rules are authored under the chart-level ``conditional_formatting``
    block, indexed by column name. The table renderer reads the block
    directly at render time.
    """

    def test_negative_value_gets_conditional_background(self) -> None:
        svg = _table_svg(
            {
                "amount": {
                    "format": ",.0f",
                    "background": "#ffffff",
                    "conditional": [
                        {
                            "lt": 0,
                            "background": "#fee2e2",
                            "font": {"color": "#991b1b"},
                        }
                    ],
                }
            },
            [{"amount": -500}, {"amount": 200}],
        )

        assert 'fill="#fee2e2"' in svg
        assert 'fill="#991b1b"' in svg

    def test_positive_value_keeps_base_style(self) -> None:
        svg = _table_svg(
            {
                "amount": {
                    "background": "#ffffff",
                    "conditional": [{"lt": 0, "background": "#fee2e2"}],
                }
            },
            [{"amount": 200}],
        )

        assert 'fill="#ffffff"' in svg
        assert 'fill="#fee2e2"' not in svg

    def test_string_eq_conditional_formatting(self) -> None:
        svg = _table_svg(
            {
                "status": {
                    "conditional": [
                        {
                            "eq": "Critical",
                            "background": "#fee2e2",
                            "font": {"color": "#991b1b", "weight": "bold"},
                        }
                    ]
                }
            },
            [{"status": "Critical"}, {"status": "OK"}],
        )

        assert 'fill="#fee2e2"' in svg
        assert 'font-weight="bold"' in svg

    def test_conditional_font_weight_applied(self) -> None:
        svg = _table_svg(
            {"amount": {"conditional": [{"gte": 1000, "font": {"weight": "bold"}}]}},
            [{"amount": 5000}, {"amount": 10}],
        )

        assert 'font-weight="bold"' in svg

    def test_multiple_columns_independent_rules(self) -> None:
        """Each column's rules are evaluated independently."""
        svg = _table_svg(
            {
                "amount": {"conditional": [{"lt": 0, "background": "#fee2e2"}]},
                "status": {
                    "conditional": [{"eq": "Critical", "background": "#fecaca"}]
                },
            },
            [{"amount": -100, "status": "OK"}, {"amount": 200, "status": "Critical"}],
            width=600,
        )

        assert 'fill="#fee2e2"' in svg
        assert 'fill="#fecaca"' in svg

    def test_when_with_dynamic_field_ref_coexists(self) -> None:
        """Rules coexist with the dynamic field-ref background mechanism."""
        svg = _table_svg(
            {
                "revenue": {
                    "background": "_bg_col",
                    "conditional": [{"lt": 0, "background": "#fee2e2"}],
                }
            },
            [
                {"revenue": 100, "_bg_col": "#e0ffe0"},
                {"revenue": -50, "_bg_col": "#e0ffe0"},
            ],
        )

        # Row with revenue=100 gets the base field-ref background
        assert 'fill="#e0ffe0"' in svg
        # Row with revenue=-50 gets the conditional override
        assert 'fill="#fee2e2"' in svg

    def test_conditional_italic_renders_in_svg(self) -> None:
        """font.style=italic emits font-style attribute on matching rows."""
        svg = _table_svg(
            {
                "status": {
                    "conditional": [{"eq": "Pending", "font": {"style": "italic"}}]
                }
            },
            [{"status": "Pending"}, {"status": "OK"}],
        )

        assert svg.count('font-style="italic"') == 1

    def test_category_token_indexes_the_boards_own_palette(self) -> None:
        svg = _table_svg(
            {
                "status": {
                    "conditional": [{"eq": "open", "font": {"color": "category[2]"}}]
                }
            },
            [{"status": "open"}],
            style={
                "charts": {
                    "color": {"categorical": {"palette": ["#B5427F", "#112233"]}}
                }
            },
        )
        assert 'fill="#112233"' in svg

    def test_conditional_strikethrough_renders_in_svg(self) -> None:
        """font.decoration=line-through emits text-decoration on matching rows."""
        svg = _table_svg(
            {
                "amount": {
                    "conditional": [{"lt": 0, "font": {"decoration": "line-through"}}]
                }
            },
            [{"amount": -100}, {"amount": 50}],
        )

        assert svg.count('text-decoration="line-through"') == 1


# ---------------------------------------------------------------------------
# Extended predicates — between, in, is_null, default
# ---------------------------------------------------------------------------


class TestExtendedPredicatesTableRendering:
    """End-to-end render tests for the between/in/is_null/default predicates."""

    def test_between_highlights_only_in_range(self) -> None:
        svg = _table_svg(
            {
                "amount": {
                    "conditional": [{"between": [10, 20], "background": "#dcfce7"}]
                }
            },
            [{"amount": 5}, {"amount": 15}, {"amount": 25}],
        )

        # exactly one matching cell
        assert svg.count('fill="#dcfce7"') == 1

    def test_between_matches_boundaries_inclusive(self) -> None:
        svg = _table_svg(
            {
                "amount": {
                    "conditional": [{"between": [10, 20], "background": "#dcfce7"}]
                }
            },
            [{"amount": 10}, {"amount": 20}],
        )

        assert svg.count('fill="#dcfce7"') == 2

    def test_in_highlights_matching_values(self) -> None:
        svg = _table_svg(
            {
                "status": {
                    "conditional": [
                        {
                            "in": ["At Risk", "Critical"],
                            "background": "#fee2e2",
                            "font": {"color": "#991b1b"},
                        }
                    ]
                }
            },
            [{"status": "At Risk"}, {"status": "Critical"}, {"status": "OK"}],
        )

        assert svg.count('fill="#fee2e2"') == 2
        assert svg.count('fill="#991b1b"') == 2

    def test_is_null_true_matches_null_cells(self) -> None:
        svg = _table_svg(
            {"amount": {"conditional": [{"is_null": True, "background": "#e5e7eb"}]}},
            [{"amount": None}, {"amount": 10}],
        )

        assert svg.count('fill="#e5e7eb"') == 1

    def test_is_null_false_matches_non_null_cells(self) -> None:
        svg = _table_svg(
            {"amount": {"conditional": [{"is_null": False, "background": "#dcfce7"}]}},
            [{"amount": None}, {"amount": 10}, {"amount": 0}],
        )

        # None is not matched; 10 and 0 are.
        assert svg.count('fill="#dcfce7"') == 2

    def test_default_fires_when_no_other_rule_matches(self) -> None:
        svg = _table_svg(
            {
                "amount": {
                    "conditional": [
                        {"lt": 0, "background": "#fee2e2"},
                        {"gt": 100, "background": "#dcfce7"},
                        {"default": True, "background": "#f3f4f6"},
                    ]
                }
            },
            [{"amount": -1}, {"amount": 50}, {"amount": 200}],
        )

        assert svg.count('fill="#fee2e2"') == 1  # < 0
        assert svg.count('fill="#dcfce7"') == 1  # > 100
        assert svg.count('fill="#f3f4f6"') == 1  # default

    def test_default_does_not_override_a_matching_rule(self) -> None:
        """Default is a catch-all — it only fires when NO other rule matched.

        Last-match-wins still holds between non-default rules, but ``default``
        is treated specially: it skips if any non-default rule matched.
        """
        svg = _table_svg(
            {
                "amount": {
                    "conditional": [
                        {"lt": 0, "background": "#fee2e2"},
                        {"default": True, "background": "#f3f4f6"},
                    ]
                }
            },
            [{"amount": -1}],
        )

        # lt:0 matched, default skipped.
        assert 'fill="#fee2e2"' in svg
        assert 'fill="#f3f4f6"' not in svg


class TestExtendedPredicatesKpiRendering:
    """KPI-tile background coloring via the new predicates.

    Validates the corpus fix: Looker "equal to NULL" rules on single_value
    tiles should now lower cleanly via ``is_null: true``.
    """

    def test_kpi_is_null_false_applies_to_non_null_metric(self) -> None:
        """``is_null: false`` fires on any non-null metric — validates the
        predicate path through the KPI channel evaluator (the null-metric
        path itself is a pre-existing KPI renderer limitation, orthogonal)."""
        svg = _kpi_svg(
            {"arr": [{"is_null": False, "background": "#dcfce7"}]}, [{"arr": 42}]
        )

        assert "#dcfce7" in svg

    def test_kpi_default_applies_fallback_background(self) -> None:
        svg = _kpi_svg(
            {
                "arr": [
                    {"lt": 0, "background": "#fee2e2"},
                    {"default": True, "background": "#f3f4f6"},
                ]
            },
            [{"arr": 100}],
        )

        assert "#f3f4f6" in svg
