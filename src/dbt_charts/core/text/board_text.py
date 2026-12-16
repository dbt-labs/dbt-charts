"""The text vocabulary a board's `regional:` and number formats are authored in.

The locale names the engine vendors, the notation and sign-placement choices, the
board's language scope (`board_word` reads it), and the glyph shown for an absent
value. The engine formats every number and date; nothing here does.
"""

from __future__ import annotations

import re
from collections.abc import Generator
from contextlib import contextmanager
from contextvars import ContextVar
from typing import Literal, get_args

from dbt_charts import _engine

Notation = Literal["analytic", "narrative"]

# Where a leading sign sits against an authored prefix: "−€500" or "EUR −500".
SignPlacement = Literal["before_prefix", "after_prefix"]


# The d3-format locales the engine vendors (`_engine.number_locales()`).
NumberLocaleName = Literal[
    "ar-AE",
    "ar-BH",
    "ar-DJ",
    "ar-DZ",
    "ar-EG",
    "ar-EH",
    "ar-ER",
    "ar-IL",
    "ar-IQ",
    "ar-JO",
    "ar-KM",
    "ar-KW",
    "ar-LB",
    "ar-LY",
    "ar-MA",
    "ar-MR",
    "ar-OM",
    "ar-PS",
    "ar-QA",
    "ar-SA",
    "ar-SD",
    "ar-SO",
    "ar-SS",
    "ar-SY",
    "ar-TD",
    "ar-TN",
    "ar-YE",
    "ca-ES",
    "cs-CZ",
    "da-DK",
    "de-CH",
    "de-DE",
    "en-CA",
    "en-GB",
    "en-IE",
    "en-IN",
    "en-US",
    "es-BO",
    "es-ES",
    "es-MX",
    "fi-FI",
    "fr-CA",
    "fr-FR",
    "he-IL",
    "hu-HU",
    "it-IT",
    "ja-JP",
    "ko-KR",
    "mk-MK",
    "nl-NL",
    "pl-PL",
    "pt-BR",
    "pt-PT",
    "ru-RU",
    "sl-SI",
    "sv-SE",
    "uk-UA",
    "zh-CN",
]


MagnitudeWords = tuple[str, str, str, str]
"""Thousand, million, billion, trillion; a word carries its own gap."""


def magnitude_words(name: NumberLocaleName) -> tuple[MagnitudeWords, MagnitudeWords]:
    """``name``'s analytic and narrative magnitude words, as the engine's locale
    folder names them."""
    analytic, narrative = _engine.magnitude_words(name)
    return _four(analytic), _four(narrative)


def _four(words: list[str]) -> MagnitudeWords:
    thousand, million, billion, trillion = words
    return thousand, million, billion, trillion


# The d3-time-format locales the engine vendors (`_engine.time_locales()`).
TimeLocaleName = Literal[
    "ar-EG",
    "ar-SY",
    "ca-ES",
    "cs-CZ",
    "da-DK",
    "de-CH",
    "de-DE",
    "en-CA",
    "en-GB",
    "en-US",
    "es-ES",
    "es-MX",
    "fa-IR",
    "fi-FI",
    "fr-CA",
    "fr-FR",
    "he-IL",
    "hr-HR",
    "hu-HU",
    "it-IT",
    "ja-JP",
    "ko-KR",
    "mk-MK",
    "nb-NO",
    "nl-BE",
    "nl-NL",
    "pl-PL",
    "pt-BR",
    "ru-RU",
    "sv-SE",
    "tr-TR",
    "uk-UA",
    "vi-VN",
    "zh-CN",
    "zh-TW",
]


WeekdayName = Literal[
    "sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"
]
WEEKDAYS: tuple[WeekdayName, ...] = get_args(WeekdayName)


_LANGUAGE: ContextVar[str] = ContextVar("dct_language", default="en")


@contextmanager
def language_scope(language: str) -> Generator[None]:
    """Open the word-language scope: the language `board_word` and `active_language`
    read (a board's own, the controls runtime's English slice, authoring warnings)."""
    token = _LANGUAGE.set(language)
    try:
        yield
    finally:
        _LANGUAGE.reset(token)


def active_language() -> str:
    return _LANGUAGE.get()


def board_word(message_id: str, count: int | None = None, **args: str) -> str:
    """Message `message_id` in the board's language (`regional.language`);
    `count` picks a plural form and fills `{n}`, `args` fill other placeholders."""
    return _engine.message(_LANGUAGE.get(), message_id, count, args)


# Rendered wherever a value is absent — never a per-surface literal. A wrong
# result that merely looks right (a stray "-" mistaken for a value) is worse
# than an obviously-blank cell, so every surface renders the same character.
NULL_DISPLAY = "—"

# A literal-percent escape (matched first, so "%%-d" is not misread as a modified
# directive starting at the second `%`) or a directive with an optional padding
# modifier.
_TIME_DIRECTIVE_RE = re.compile(r"%%|%([-_0])?([A-Za-z])")

# The d3-time-format directive letters a locale pattern may use: the ones d3 and Vega
# agree on, bare and under every padding modifier. Every other letter is either not
# d3-time-format grammar (Vega paints the literal letter) or one whose output differs
# between hosts (`%Z`, `%s`, `%f`, `%g`).
VEGA_SAFE_TIME_DIRECTIVES = frozenset("aAbBcdeGHIjLmMpqQSuUVwWxXyY")


def time_directive_letters(fmt: str) -> list[str]:
    """The directive letters ``fmt`` uses, ``%%`` escapes and modifiers aside."""
    return [letter for _, letter in _TIME_DIRECTIVE_RE.findall(fmt) if letter]


def unsupported_time_directives(fmt: str) -> list[str]:
    """Directive letters in ``fmt`` outside ``VEGA_SAFE_TIME_DIRECTIVES``, sorted
    and de-duplicated."""
    return sorted(
        {
            letter
            for letter in time_directive_letters(fmt)
            if letter not in VEGA_SAFE_TIME_DIRECTIVES
        }
    )
