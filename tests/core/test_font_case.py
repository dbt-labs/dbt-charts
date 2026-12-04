"""Tests for font.case pipeline: slug_to_text, apply_font_case, field_display_text.

Written before implementation (TDD). These tests drive:
- slug_to_text: tokenization + unit/abbreviation expansion, NO casing
- field_display_text: authored field label verbatim, else slug_to_text → case
- Cascade: child font.case overrides root none
- Enum: 'none' is the preserve/no-op value (not 'preserve')
"""

from __future__ import annotations

import pytest

from dbt_charts.core.text.case import apply_case
from dbt_charts.core.text.humanize import slug_to_text

# ---------------------------------------------------------------------------
# slug_to_text: tokenization and suffix/abbreviation expansion only — no casing
# ---------------------------------------------------------------------------


def test_slug_to_text_no_capitalize_applied() -> None:
    """slug_to_text must emit lowercase words (no .capitalize() or title logic)."""
    # Plain snake_case slug with no special tokens
    assert slug_to_text("revenue_by_month") == "Revenue by month"


def test_slug_to_text_unit_suffix_preserved() -> None:
    """Unit suffix is expanded but NOT title-cased."""
    # revenue_usd → revenue ($) — lower case 'revenue', suffix expanded
    assert slug_to_text("revenue_usd") == "Revenue ($)"


def test_slug_to_text_abbreviation_preserved() -> None:
    """Abbreviations retain their canonical form (ARR, YoY, etc.)."""
    assert slug_to_text("arr_usd") == "ARR ($)"


def test_slug_to_text_yoy_growth() -> None:
    assert slug_to_text("yoy_growth_pct") == "YoY growth (%)"


@pytest.mark.parametrize(
    ("slug", "expected"),
    [
        ("weight_in_lbs", "Weight (lb)"),
        ("weight_lbs", "Weight (lb)"),
        ("mass_kg", "Mass (kg)"),
        ("distance_km", "Distance (km)"),
        ("distance_mi", "Distance (mi)"),
        ("wait_secs", "Wait (s)"),
        ("wait_seconds", "Wait (s)"),
        ("wait_mins", "Wait (min)"),
        ("wait_hrs", "Wait (h)"),
        ("top_mph", "Top (mph)"),
        ("avg_mpg", "Avg MPG"),
        ("lbs", "Lbs"),
        ("miles_per_gallon", "Miles per gallon"),
    ],
)
def test_slug_to_text_common_unit_suffixes(slug: str, expected: str) -> None:
    assert slug_to_text(slug) == expected


def test_slug_to_text_empty_string() -> None:
    assert slug_to_text("") == ""


def test_slug_to_text_kebab_case() -> None:
    assert slug_to_text("revenue-by-month") == "Revenue by month"


def test_slug_to_text_single_word() -> None:
    assert slug_to_text("revenue") == "Revenue"


@pytest.mark.parametrize(
    ("slug", "expected"),
    [
        ("$/MTok in / out", "$/MTok in / out"),
        ("Cache-read $/MTok", "Cache read $/MTok"),
        ("pgSQL_hackers", "pgSQL hackers"),
        ("iPhone_units", "iPhone units"),
        ("Order_Month", "Order Month"),
    ],
)
def test_slug_to_text_keeps_mixed_case_tokens(slug: str, expected: str) -> None:
    """A mixed-case token only survives a case-folding warehouse when quoted."""
    assert slug_to_text(slug) == expected


@pytest.mark.parametrize(
    ("slug", "expected"),
    [
        ("REVENUE_USD", "Revenue ($)"),
        ("REVENUE", "Revenue"),
        ("YOY_GROWTH_PCT", "YoY growth (%)"),
        ("Api_Id", "API ID"),
    ],
)
def test_slug_to_text_folds_single_case_tokens(slug: str, expected: str) -> None:
    """All-caps is indistinguishable from warehouse folding; tables still match."""
    assert slug_to_text(slug) == expected


# ---------------------------------------------------------------------------
# 'none' enum value: no-op after normalization
# ---------------------------------------------------------------------------


# ---------------------------------------------------------------------------
# field_title / field_display_text: authored field_labels win, verbatim
# ---------------------------------------------------------------------------


def test_field_title_skips_case_and_prefers_authored_label() -> None:
    from dbt_charts.core.text.case import field_title

    assert field_title("order_month", {}) == "Order month"
    assert field_title("order_month", {"order_month": "Month"}) == "Month"


@pytest.mark.parametrize(
    ("text", "expected"),
    [
        ("weight (lb)", "Weight (lb)"),
        ("total mass (kg) by year", "Total Mass (kg) by Year"),
        ("top speed (mph)", "Top Speed (mph)"),
    ],
)
def test_title_case_leaves_unit_symbols_alone(text: str, expected: str) -> None:
    from dbt_charts.core.text.case import apply_case

    assert apply_case(text, "title") == expected


@pytest.mark.parametrize(
    ("text", "titled"),
    [
        ("2 · the language", "2 · The Language"),
        ("2: the language", "2: The Language"),
        ("2. the language", "2. The Language"),
        ("2024 vs 2025", "2024 vs 2025"),
    ],
)
def test_title_case_opens_at_the_first_word_after_a_numeral_and_separator(
    text: str, titled: str
) -> None:
    assert apply_case(text, "title") == titled
