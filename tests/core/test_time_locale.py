"""``regional.locale.time`` names a board's months, days and periods."""

from __future__ import annotations

import json
import re
from datetime import UTC, datetime

import pytest
import vl_convert as vlc
from pydantic import ValidationError

from dbt_charts.core.compile import compile
from dbt_charts.core.compile.models.primitives import (
    Regional,
    RegionalLocale,
    TimeLocale,
)
from dbt_charts.core.render.variables_resolve import (
    format_date_label,
    format_daterange_label,
)
from dbt_charts.core.text.format_d3 import (
    TimeLocaleName,
    portable_strftime,
    regional_scope,
    time_locale_definition,
)

from ._svg_render import render_board_to_svg

_INSTANTS = [
    datetime(2023, 5, 17, 13, 4, 5, tzinfo=UTC),
    datetime(2023, 1, 5, 1, 2, 3, tzinfo=UTC),
    datetime(2023, 12, 31, 0, 0, 0, tzinfo=UTC),
]
_ARIA_LABEL_RE = re.compile(r'aria-label="label: (.*?)"')


def _vega_utc_format(instant: datetime, fmt: str, locale: TimeLocaleName) -> str:
    spec = {
        "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
        "data": {"values": [{"value": int(instant.timestamp() * 1000)}]},
        "transform": [
            {
                "calculate": f"utcFormat(datum.value, {json.dumps(fmt)})",
                "as": "label",
            }
        ],
        "mark": "text",
        "encoding": {"text": {"field": "label", "type": "nominal"}},
    }
    match = _ARIA_LABEL_RE.search(vlc.vegalite_to_svg(spec, time_format_locale=locale))
    assert match
    return match.group(1)


def test_a_bare_locale_name_is_rejected() -> None:
    with pytest.raises(ValidationError):
        Regional.model_validate({"locale": "de-DE"})


def test_the_time_locale_must_have_a_d3_time_set() -> None:
    with pytest.raises(ValidationError, match="de-DE"):
        RegionalLocale.model_validate({"time": "pt-PT"})
    assert RegionalLocale.model_validate({"number": "pt-PT"}).number == "pt-PT"


def test_an_authored_time_locale_needs_seven_days_and_twelve_months() -> None:
    definition = time_locale_definition("de-DE")
    authored = {
        "date_time": definition["dateTime"],
        "date": definition["date"],
        "time": definition["time"],
        "periods": definition["periods"],
        "days": definition["days"],
        "short_days": definition["shortDays"],
        "months": definition["months"],
        "short_months": definition["shortMonths"],
        "week_start": "monday",
    }
    assert TimeLocale.model_validate(authored)
    with pytest.raises(ValidationError):
        TimeLocale.model_validate({**authored, "months": definition["months"][:11]})


def test_an_authored_time_locale_reaches_vega_as_a_d3_definition() -> None:
    definition = time_locale_definition("fr-FR")
    authored = TimeLocale.model_validate(
        {
            "date_time": definition["dateTime"],
            "date": definition["date"],
            "time": definition["time"],
            "periods": definition["periods"],
            "days": definition["days"],
            "short_days": definition["shortDays"],
            "months": definition["months"],
            "short_months": definition["shortMonths"],
            "week_start": "sunday",
        }
    )
    regional = Regional(locale=RegionalLocale(time=authored))
    assert regional.time_locale == definition


def test_the_default_time_locale_is_en_us() -> None:
    assert Regional().time_locale == time_locale_definition("en-US")


@pytest.mark.parametrize("locale", ["de-DE", "fr-FR", "ja-JP", "ar-EG", "en-US"])
@pytest.mark.parametrize("directive", ["a", "A", "b", "B", "p", "c", "x", "X"])
@pytest.mark.parametrize("instant", _INSTANTS)
def test_portable_strftime_names_match_vega(
    locale: TimeLocaleName, directive: str, instant: datetime
) -> None:
    regional = Regional(locale=RegionalLocale(time=locale))
    with regional_scope(
        regional.format_locale,
        regional.time_locale,
        regional.week_start,
        regional.zone,
    ):
        actual = portable_strftime(instant, f"%{directive}")
    assert actual == _vega_utc_format(instant, f"%{directive}", locale)


def test_a_percent_in_a_locale_word_prints_literally() -> None:
    definition = time_locale_definition("en-US")
    months = ["100%"] + definition["shortMonths"][1:]
    custom = TimeLocale.model_validate(
        {
            "date_time": definition["dateTime"],
            "date": definition["date"],
            "time": definition["time"],
            "periods": definition["periods"],
            "days": definition["days"],
            "short_days": definition["shortDays"],
            "months": definition["months"],
            "short_months": months,
            "week_start": "sunday",
        }
    )
    regional = Regional(locale=RegionalLocale(time=custom))
    with regional_scope(
        regional.format_locale,
        regional.time_locale,
        regional.week_start,
        regional.zone,
    ):
        assert portable_strftime(datetime(2023, 1, 5), "%b") == "100%"


def test_a_padding_modifier_on_a_name_directive_still_names_it() -> None:
    regional = Regional(locale=RegionalLocale(time="de-DE"))
    with regional_scope(
        regional.format_locale,
        regional.time_locale,
        regional.week_start,
        regional.zone,
    ):
        assert portable_strftime(datetime(2023, 3, 5), "%-b") == "Mrz"


_BOARD = """
title: Locale
regional:
  locale:
    number: de-DE
    time: de-DE
queries:
  q:
    type: values
    rows:
      - {month: 2023-03-01, revenue: 10}
      - {month: 2023-05-01, revenue: 20}
      - {month: 2023-10-01, revenue: 30}
charts:
  line:
    query: q
    type: line
    x: month
    y: revenue
rows:
  - line
"""


def test_a_de_de_board_names_its_axis_months_in_german() -> None:
    svg = render_board_to_svg(_BOARD)
    assert "Mrz" in svg
    assert "Okt" in svg
    assert "Mar<" not in svg
    assert "Oct<" not in svg


def _authored_time(**overrides: object) -> dict[str, object]:
    d = time_locale_definition("en-US")
    return {
        "date_time": d["dateTime"],
        "date": d["date"],
        "time": d["time"],
        "periods": d["periods"],
        "days": d["days"],
        "short_days": d["shortDays"],
        "months": d["months"],
        "short_months": d["shortMonths"],
        "week_start": "sunday",
        **overrides,
    }


@pytest.mark.parametrize("field", ["date_time", "date", "time"])
def test_a_pattern_with_a_directive_vega_paints_differently_is_rejected(
    field: str,
) -> None:
    with pytest.raises(ValidationError, match=r"\['k'\]"):
        TimeLocale.model_validate(_authored_time(**{field: "%k"}))


def test_a_locale_pattern_may_hold_an_escaped_composite() -> None:
    assert TimeLocale.model_validate(_authored_time(date_time="%%c"))
    assert TimeLocale.model_validate(_authored_time(date="100%%x"))


@pytest.mark.parametrize(
    ("field", "pattern"),
    [
        ("date_time", "%c"),
        ("date", "%c"),
        ("date", "%x"),
        ("time", "%X"),
        ("time", "%-x"),
    ],
)
def test_a_composite_pattern_may_not_expand_into_itself(
    field: str, pattern: str
) -> None:
    with pytest.raises(ValidationError):
        TimeLocale.model_validate(_authored_time(**{field: pattern}))


def test_a_nested_composite_expands_through_the_locale() -> None:
    custom = TimeLocale.model_validate(
        _authored_time(date_time="%x %X", date="%d.%m.%Y", time="%H:%M")
    )
    regional = Regional(locale=RegionalLocale(time=custom))
    with regional_scope(
        regional.format_locale,
        regional.time_locale,
        regional.week_start,
        regional.zone,
    ):
        assert (
            portable_strftime(datetime(2023, 3, 5, 14, 7), "%c") == "05.03.2023 14:07"
        )


_NESTED = """
title: Root
regional:
  locale:
    number: de-DE
    time: de-DE
queries:
  q:
    type: values
    rows:
      - {v: 1}
charts:
  c:
    query: q
    type: kpi
    value: v
rows:
  - title: Inner
    regional:
      locale:
        number: LOCALE
    rows:
      - c
"""


def test_a_nested_board_may_author_only_part_of_the_locale() -> None:
    assert compile(_NESTED.replace("LOCALE", "de-DE")).success


def test_a_nested_mismatch_names_only_what_the_nested_board_authored() -> None:
    result = compile(_NESTED.replace("LOCALE", "fr-FR"))
    assert not result.success
    message = result.errors[0].message
    assert result.errors[0].code == "ERR-REGIONAL-NESTED-MISMATCH"
    assert "fr-FR" in message and "en-US" not in message


_NESTED_UNSTATED_TIME = _NESTED.replace("    time: de-DE\n", "").replace(
    "    number: de-DE\n", "    number: en-US\n"
)


def test_a_nested_board_may_restate_the_en_us_time_locale_its_root_leaves_unstated() -> (
    None
):
    nested = _NESTED_UNSTATED_TIME.replace(
        "        number: LOCALE\n", "        time: en-US\n"
    )
    assert compile(nested).success


def test_a_nested_time_locale_under_an_unstated_root_names_the_locales_not_the_currency() -> (
    None
):
    nested = _NESTED_UNSTATED_TIME.replace(
        "        number: LOCALE\n", "        time: de-DE\n"
    )
    result = compile(nested)
    assert not result.success
    assert result.errors[0].code == "ERR-REGIONAL-NESTED-MISMATCH"
    message = result.errors[0].message
    assert "locale.time: de-DE" in message and "locale.time: en-US" in message
    assert "currency" not in message


def test_date_variable_labels_use_the_time_locale() -> None:
    regional = Regional(locale=RegionalLocale(time="de-DE"))
    with regional_scope(
        regional.format_locale,
        regional.time_locale,
        regional.week_start,
        regional.zone,
        language=regional.resolved_language,
    ):
        assert format_date_label("2023-03-05") == "5. Mrz 2023"
        assert format_daterange_label("2023-03-05", "2023-10-09").startswith("5. Mrz")
    assert format_date_label("2023-03-05") == "5 Mar 2023"


def test_the_looping_locale_is_rejected_at_parse() -> None:
    with pytest.raises(ValidationError):
        TimeLocale.model_validate(_authored_time(date_time="%x%X", date="%", time="c"))


@pytest.mark.parametrize("field", ["date_time", "date", "time"])
@pytest.mark.parametrize("pattern", ["%", "100%", "%-", "a%"])
def test_a_pattern_ending_in_a_lone_percent_is_rejected(
    field: str, pattern: str
) -> None:
    with pytest.raises(ValidationError):
        TimeLocale.model_validate(_authored_time(**{field: pattern}))


@pytest.mark.parametrize("field", ["date_time", "date", "time"])
@pytest.mark.parametrize("pattern", ["100%%", "%%x", "%d %B"])
def test_a_pattern_of_whole_tokens_is_accepted(field: str, pattern: str) -> None:
    assert TimeLocale.model_validate(_authored_time(**{field: pattern}))


def test_the_board_schema_carries_the_pattern_of_every_pattern_field() -> None:
    from dbt_charts.core.compile.schema.introspection import introspect
    from dbt_charts.core.compile.schema.renderers.json_schema import (
        render_yaml_schema,
    )

    defs = render_yaml_schema(introspect())["$defs"]
    properties = defs["TimeLocale"]["properties"]
    for field in ("date_time", "date", "time"):
        assert "pattern" in json.dumps(properties[field]), field


@pytest.mark.parametrize("field", ["date_time", "date", "time"])
@pytest.mark.parametrize("value", [None, 5, ["%d"]])
def test_a_non_string_pattern_is_a_validation_error(field: str, value: object) -> None:
    with pytest.raises(ValidationError):
        TimeLocale.model_validate(_authored_time(**{field: value}))


@pytest.mark.parametrize(
    ("name", "start"),
    [
        ("en-US", 0),
        ("de-DE", 1),
        ("pt-BR", 0),
        ("fa-IR", 6),
        ("ar-EG", 6),
        ("en-GB", 1),
    ],
)
def test_a_named_time_locale_starts_its_week_where_cldr_says(
    name: TimeLocaleName, start: int
) -> None:
    assert Regional(locale=RegionalLocale(time=name)).week_start == start


def test_an_authored_week_start_is_a_weekday_name() -> None:
    custom = TimeLocale.model_validate(_authored_time(week_start="saturday"))
    assert Regional(locale=RegionalLocale(time=custom)).week_start == 6
    with pytest.raises(ValidationError):
        TimeLocale.model_validate(_authored_time(week_start="mon"))
    missing = _authored_time()
    del missing["week_start"]
    with pytest.raises(ValidationError):
        TimeLocale.model_validate(missing)


def test_only_a_board_naming_a_time_locale_states_a_week_start() -> None:
    assert Regional().stated_week_start is None
    assert Regional(locale=RegionalLocale(time="en-US")).stated_week_start == 0
    assert Regional(locale=RegionalLocale(time="de-DE")).stated_week_start == 1


def test_the_stated_week_start_reaches_the_render_payload() -> None:
    from dbt_charts.core.compile.config import get_theme_style
    from dbt_charts.core.compile.resolve.style.board import (
        resolve_style_and_context,
    )
    from dbt_charts.core.render.engine import board_style_envelope
    from dbt_charts.core.text.format_d3 import active_stated_week_start

    regional = Regional(locale=RegionalLocale(time="de-DE"))
    with regional_scope(
        regional.format_locale,
        regional.time_locale,
        regional.week_start,
        regional.zone,
        stated_week_start=regional.stated_week_start,
    ):
        assert active_stated_week_start() == 1
    assert active_stated_week_start() is None
    style, _ = resolve_style_and_context(get_theme_style())
    envelope = board_style_envelope(
        style, regional.format_locale, regional.time_locale, "UTC", 1, "en", 1
    )
    assert envelope["week_start_stated"] == 1
