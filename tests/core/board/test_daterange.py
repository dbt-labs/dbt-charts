"""Daterange presets resolve to inclusive windows ending on the render's date."""

from datetime import date

import pytest

from dbt_charts.core.template.daterange import (
    BoardClock,
    parse_daterange_preset,
)

_TODAY = date(2026, 10, 20)  # a Tuesday
_CLOCK = BoardClock(today=_TODAY, fiscal_start_month=1, week_start=1, time_zone="UTC")


def _window(
    preset: str,
    today: date = _TODAY,
    fiscal_start_month: int = 1,
    week_start: int = 1,
) -> tuple:
    return parse_daterange_preset(preset).window(
        BoardClock(today, fiscal_start_month, week_start, "UTC")
    )


@pytest.mark.parametrize(
    ("preset", "start"),
    [
        ("today", date(2026, 10, 20)),
        ("last_7_days", date(2026, 10, 14)),
        ("last_28_days", date(2026, 9, 23)),
        ("last_90_days", date(2026, 7, 23)),
        ("last_12_months", date(2025, 11, 1)),
        ("month_to_date", date(2026, 10, 1)),
        ("year_to_date", date(2026, 1, 1)),
    ],
)
def test_the_original_presets_keep_their_windows(preset: str, start: date) -> None:
    assert parse_daterange_preset(preset).window(_CLOCK) == (start, _TODAY)


@pytest.mark.parametrize(
    ("preset", "window"),
    [
        ("yesterday", (date(2026, 10, 19), date(2026, 10, 19))),
        ("last_1_day", (_TODAY, _TODAY)),
        ("last_30_days", (date(2026, 9, 21), _TODAY)),
        ("last_2_weeks", (date(2026, 10, 12), _TODAY)),
        ("last_1_month", (date(2026, 10, 1), _TODAY)),
        ("last_3_months", (date(2026, 8, 1), _TODAY)),
        ("last_2_quarters", (date(2026, 7, 1), _TODAY)),
        ("last_13_months", (date(2025, 10, 1), _TODAY)),
        ("last_4_quarters", (date(2026, 1, 1), _TODAY)),
        ("last_1_year", (date(2026, 1, 1), _TODAY)),
        ("previous_3_days", (date(2026, 10, 17), date(2026, 10, 19))),
        ("previous_1_week", (date(2026, 10, 12), date(2026, 10, 18))),
        ("previous_3_months", (date(2026, 7, 1), date(2026, 9, 30))),
        ("previous_3_quarters", (date(2026, 1, 1), date(2026, 9, 30))),
        ("previous_1_year", (date(2025, 1, 1), date(2025, 12, 31))),
        ("this_week", (date(2026, 10, 19), date(2026, 10, 25))),
        ("this_month", (date(2026, 10, 1), date(2026, 10, 31))),
        ("this_quarter", (date(2026, 10, 1), date(2026, 12, 31))),
        ("this_year", (date(2026, 1, 1), date(2026, 12, 31))),
        ("week_to_date", (date(2026, 10, 19), _TODAY)),
        ("quarter_to_date", (date(2026, 10, 1), _TODAY)),
    ],
)
def test_the_grammar_forms(preset: str, window: tuple) -> None:
    assert parse_daterange_preset(preset).window(_CLOCK) == window


def test_a_monday_week_holds_a_sunday_in_the_week_before() -> None:
    assert _window("this_week", date(2026, 10, 25)) == (
        date(2026, 10, 19),
        date(2026, 10, 25),
    )


def test_weeks_follow_the_board_week_start() -> None:
    # Index 0 is Sunday, as the picker calendar reads it.
    assert _window("this_week", week_start=0) == (
        date(2026, 10, 18),
        date(2026, 10, 24),
    )
    assert _window("previous_1_week", week_start=0) == (
        date(2026, 10, 11),
        date(2026, 10, 17),
    )
    assert _window("week_to_date", date(2026, 10, 25), week_start=0) == (
        date(2026, 10, 25),
        date(2026, 10, 25),
    )
    assert _window("this_week", week_start=6) == (
        date(2026, 10, 17),
        date(2026, 10, 23),
    )


def test_month_arithmetic_clamps_to_month_end() -> None:
    assert _window("last_1_month", date(2026, 3, 31)) == (
        date(2026, 3, 1),
        date(2026, 3, 31),
    )
    assert _window("last_12_months", date(2028, 2, 29)) == (
        date(2027, 3, 1),
        date(2028, 2, 29),
    )


def test_fiscal_forms_follow_the_fiscal_start_month() -> None:
    # Fiscal year opens in July: today sits in Q2 (Oct-Dec) of FY starting 2026-07.
    assert _window("this_fiscal_year", fiscal_start_month=7) == (
        date(2026, 7, 1),
        date(2027, 6, 30),
    )
    assert _window("this_fiscal_quarter", fiscal_start_month=7) == (
        date(2026, 10, 1),
        date(2026, 12, 31),
    )
    assert _window("fiscal_year_to_date", fiscal_start_month=7) == (
        date(2026, 7, 1),
        _TODAY,
    )
    assert _window("previous_1_fiscal_year", fiscal_start_month=7) == (
        date(2025, 7, 1),
        date(2026, 6, 30),
    )
    assert _window("previous_2_fiscal_quarters", fiscal_start_month=2) == (
        date(2026, 2, 1),
        date(2026, 7, 31),
    )
    assert _window("fiscal_quarter_to_date", fiscal_start_month=2) == (
        date(2026, 8, 1),
        _TODAY,
    )


@pytest.mark.parametrize(
    ("preset", "window"),
    [
        # Open lower bound: everything before the start of previous_<N>_<unit>.
        ("before_previous_1_month", (None, date(2026, 8, 31))),
        ("before_previous_2_quarters", (None, date(2026, 3, 31))),
        ("before_previous_1_year", (None, date(2024, 12, 31))),
        ("before_previous_1_week", (None, date(2026, 10, 11))),
        ("before_previous_1_day", (None, date(2026, 10, 18))),
    ],
)
def test_last_and_before_forms(preset: str, window: tuple) -> None:
    assert _window(preset) == window


def test_last_and_before_forms_cross_year_boundaries() -> None:
    assert _window("last_3_months", today=date(2026, 1, 15)) == (
        date(2025, 11, 1),
        date(2026, 1, 15),
    )
    assert _window("before_previous_1_quarter", today=date(2026, 2, 3)) == (
        None,
        date(2025, 9, 30),
    )


def test_last_and_before_forms_follow_the_fiscal_start_month() -> None:
    # Fiscal year opens in July; today sits in the quarter Oct-Dec 2026.
    assert _window("last_4_fiscal_quarters", fiscal_start_month=7) == (
        date(2026, 1, 1),
        _TODAY,
    )
    assert _window("last_2_fiscal_years", fiscal_start_month=7) == (
        date(2025, 7, 1),
        _TODAY,
    )
    assert _window("before_previous_4_fiscal_quarters", fiscal_start_month=7) == (
        None,
        date(2025, 9, 30),
    )
    assert _window("before_previous_1_fiscal_year", fiscal_start_month=2) == (
        None,
        date(2025, 1, 31),
    )


def test_a_before_preset_is_open_ended() -> None:
    assert parse_daterange_preset("before_previous_1_month").window(_CLOCK) == (
        None,
        date(2026, 8, 31),
    )


@pytest.mark.parametrize(
    "name",
    [
        "this_and_previous_2_months",
        "before_previous_0_days",
        "before_previous_quarters",
        "before_4_quarters",
        "last_0_days",
        "last_days",
        "last_3_fortnights",
        "last_2_fiscal_months",
        "this_fiscal_month",
        "this_day",
        "day_to_date",
        "fiscal_week_to_date",
        "next_7_days",
        "Last_7_days",
        "",
    ],
)
def test_a_name_outside_the_grammar_states_the_grammar(name: str) -> None:
    with pytest.raises(
        ValueError, match=rf"last_<N>_<unit>.*<unit>_to_date.*got {name!r}"
    ):
        parse_daterange_preset(name)


def test_the_grammar_text_allows_singular_and_plural_units() -> None:
    from dbt_charts.core.template.daterange import GRAMMAR

    assert "singular or plural" in GRAMMAR


@pytest.mark.parametrize(
    ("preset", "start"),
    [
        ("trailing_1_day", date(2026, 10, 20)),
        ("trailing_7_days", date(2026, 10, 14)),
        ("trailing_2_weeks", date(2026, 10, 7)),
        ("trailing_1_month", date(2026, 9, 21)),
        ("trailing_6_months", date(2026, 4, 21)),
        ("trailing_1_quarter", date(2026, 7, 21)),
        ("trailing_1_year", date(2025, 10, 21)),
        ("trailing_3_years", date(2023, 10, 21)),
    ],
)
def test_a_trailing_preset_is_the_units_ending_today(preset: str, start: date) -> None:
    assert _window(preset) == (start, _TODAY)


def test_trailing_1_years_is_not_the_year_to_date() -> None:
    assert _window("trailing_1_years") != _window("year_to_date")
    assert _window("trailing_1_years", date(2026, 1, 1)) == (
        date(2025, 1, 2),
        date(2026, 1, 1),
    )


def test_a_trailing_month_clamps_to_month_end() -> None:
    assert _window("trailing_1_month", date(2026, 3, 31)) == (
        date(2026, 3, 1),
        date(2026, 3, 31),
    )
    assert _window("trailing_1_year", date(2024, 2, 29)) == (
        date(2023, 3, 1),
        date(2024, 2, 29),
    )


def test_all_time_has_no_bounds() -> None:
    assert _window("all_time") == (None, None)


@pytest.mark.parametrize(
    "name",
    ["trailing_0_days", "trailing_days", "trailing_1_fiscal_year", "all_times"],
)
def test_the_new_forms_refuse_what_they_do_not_name(name: str) -> None:
    with pytest.raises(ValueError, match=f"got {name!r}"):
        parse_daterange_preset(name)
