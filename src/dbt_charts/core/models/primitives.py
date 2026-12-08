"""Cross-cutting compile primitives shared across all compile stages.

Contains leaf value types used by both authored-input models (types.py) and
compiled-output models (models/board/compiled.py, models/style/compiled.py), and therefore
cannot live in either without creating a circular import.
"""

from __future__ import annotations

import dataclasses
from datetime import date, datetime
from functools import cached_property
from typing import Annotated, Any, Literal, NamedTuple, TypeGuard, get_args
from zoneinfo import ZoneInfo

from pydantic import (
    BaseModel,
    BeforeValidator,
    ConfigDict,
    Field,
    GetCoreSchemaHandler,
    PlainSerializer,
    PositiveInt,
    SerializationInfo,
    StringConstraints,
    ValidationError,
    ValidatorFunctionWrapHandler,
    model_serializer,
    model_validator,
)
from pydantic_core import core_schema

from d3_format import LocaleDefinition
from dbt_charts import _engine
from dbt_charts.core.text.currencies import CURRENCIES, CurrencyCode, with_symbol
from dbt_charts.core.text.format_d3 import (
    VEGA_SAFE_TIME_DIRECTIVES,
    WEEKDAYS,
    HouseLocale,
    Notation,
    NumberLocaleName,
    SignPlacement,
    TimeLocaleDefinition,
    TimeLocaleName,
    WeekdayName,
    default_sign_placement,
    house_locale,
    magnitude_words,
    number_locale_definition,
    time_directive_letters,
    time_locale_definition,
    unsupported_time_directives,
)
from dbt_charts.core.text.predefined_formats import PREDEFINED_NUMBER_NAMES
from dbt_charts.core.text.time_zones import TIME_ZONE_NAMES, UTC, TimeZoneName

# A frozenset dumps in Python's per-process hash-seed order, so two otherwise-
# identical processes emit different orderings for the same set. Every model
# carrying variable names dumps them sorted for a deterministic wire shape.
VariableDependencies = Annotated[
    frozenset[str], PlainSerializer(sorted, return_type=list[str])
]


# HTML rendering tier for board body text (`html_policy` field). Ordered from
# most to least restrictive — declaration order is the canonical ordering, so
# `get_args(HtmlPolicy)` gives the tuple used by cap_html_policy. Lives here
# (not in models/board/authored or compile/config) because authored, normalized,
# resolved, and config all use it and each pair is a circular edge.
HtmlPolicy = Literal["none", "safe_subset", "trusted_raw"]

# The hyphenated tier spellings Cloud's `DCT_HTML_POLICY_CEILING` pin and deployed
# `dbt_charts.yml` files still carry. A ceiling is a wire value no board migration reaches;
# this is dropped once the pin and the shipped configs use the snake_case tiers.
LEGACY_HTML_POLICY_TIERS: dict[str, HtmlPolicy] = {
    "safe-subset": "safe_subset",
    "trusted-raw": "trusted_raw",
}


def respell_legacy_html_policy(
    value: object,  # type-state: object_annotation — runs before validation, so any input arrives
) -> object:  # type-state: object_annotation — a non-string passes through for the validator to refuse
    """A hyphenated tier as its snake_case spelling; any other value unchanged."""
    if isinstance(value, str) and value in LEGACY_HTML_POLICY_TIERS:
        return LEGACY_HTML_POLICY_TIERS[value]
    return value


HtmlPolicyCeiling = Annotated[HtmlPolicy, BeforeValidator(respell_legacy_html_policy)]


@dataclasses.dataclass(frozen=True)
class ErrorHint:
    """Annotated marker: every rule declared before it fails with ``hint``.

    A pattern or Literal states the rule once, for Python and the JSON Schema
    alike; this carries the remediation text pydantic's generic message lacks.
    ``{value}`` in the hint is the rejected value. Only errors of the ``only``
    kinds are replaced (default: a pattern or Literal mismatch); a wrong type
    keeps pydantic's own message. ``only=None`` replaces every error.
    """

    hint: str
    only: tuple[str, ...] | None = ("string_pattern_mismatch", "literal_error")

    def __get_pydantic_core_schema__(
        self,
        source: Any,  # type-state: explicit_any — pydantic's annotated type
        handler: GetCoreSchemaHandler,
    ) -> core_schema.CoreSchema:
        def with_hint(
            value: Any,  # type-state: explicit_any — raw value under validation
            inner: ValidatorFunctionWrapHandler,
        ) -> Any:  # type-state: explicit_any — whatever the inner schema returns
            try:
                return inner(value)
            except ValidationError as exc:
                if self.only is not None and any(
                    e["type"] not in self.only for e in exc.errors()
                ):
                    raise
                raise ValueError(self.hint.format(value=value)) from None

        return core_schema.no_info_wrap_validator_function(with_hint, handler(source))


# A string with at least one non-space character: YAML parses a blank value to
# null or "", which must not read as a name.
NON_BLANK = r"\S"


# Incremental refresh setting, shared by a board and its queries: a watermark column name enables the
# tail path, `false` opts out of an inherited setting, `None` inherits it. A
# bare `True` is rejected by validate_incremental_value — a single field, so
# there is no separate key field left to name a column on.
IncrementalValue = (
    Annotated[
        str,
        StringConstraints(pattern=NON_BLANK),
        ErrorHint(
            "incremental: {value!r} is not valid — give the watermark column "
            "name, or omit the field (or set false) to disable incremental refresh",
            only=None,
        ),
    ]
    | Literal[False]
    | None
)


def validate_incremental_value(
    v: Any,  # type-state: explicit_any — mode="before" validator input; raw YAML value
) -> Any:  # type-state: explicit_any — passthrough of the same boundary value
    """Reject a bare `incremental: true` — it has no watermark column to key on.

    Shared by the board and query scopes, so the message is identical at either.
    """
    if v is True:
        raise ValueError(
            "incremental: true is not valid — give the watermark column name "
            "instead, e.g. incremental: updated_at"
        )
    return v


# =============================================================================
# FORMAT CONFIG
# =============================================================================


AffixRepeat = Literal["every", "anchor"]


class FormatConfig(BaseModel):
    """Format configuration for value display.

    This model supports both simple format strings and complex formatting
    with custom prefix/suffix.

    Attributes:
        spec: D3 format string or preset name
        prefix: Custom prefix to prepend to formatted value
        suffix: Custom suffix to append to formatted value

    Example YAML:
        format:
          spec: ",.0f"
          prefix: "$"
          suffix: " USD"
    """

    model_config = ConfigDict(extra="forbid", frozen=True)

    spec: str | None = Field(
        default=None,
        description="D3 format string (`,.0f`; `.2s` writes 1.2M), or preset name (e.g., 'currency'). A format is this string alone, or a mapping with `spec`. A date also takes strftime (`%b '%y`).",
    )
    prefix: str | None = Field(
        default=None,
        description="Text placed before the formatted value (e.g., '$').",
    )
    suffix: str | None = Field(
        default=None,
        description="Text placed after the formatted value (e.g., ' USD', '%').",
    )
    notation: Notation | None = Field(
        default=None,
        description="Notation style: 'analytic' for SI-prefix (1B, 1M) or 'narrative' for prose-style (1bn, 1m).",
    )
    sign_placement: SignPlacement | None = Field(
        default=None,
        description=(
            "Where a negative sign sits against the prefix: 'before_prefix' "
            "(−€500) or 'after_prefix' (EUR −500). Unset: after_prefix when "
            "the prefix ends in a space or paints on one value only, else "
            "before_prefix. Table columns keep the sign with the digits and "
            "reject it."
        ),
    )
    repeat: AffixRepeat | None = Field(
        default=None,
        description=(
            "Whether the prefix/suffix paints on 'every' value of an axis, "
            "table column or support_table row, or on one 'anchor' value. "
            "Unset keeps each surface's default. Single-value slots ignore it."
        ),
    )


AuthoredFormat = str | FormatConfig
"""A format as authored: a spec, preset or alias name, or a format block."""


FormatAliases = dict[str, AuthoredFormat]
"""The ``style.formats`` alias table."""


_MagnitudeWord = Annotated[str, StringConstraints(pattern=r"\S")]
_MagnitudeWords = tuple[_MagnitudeWord, _MagnitudeWord, _MagnitudeWord, _MagnitudeWord]


class NumberLocale(BaseModel):
    """A d3 formatLocale definition."""

    model_config = ConfigDict(extra="forbid", frozen=True)

    decimal: str = Field(description='The decimal mark (e.g. `"."`).')
    thousands: str = Field(description='The group separator (e.g. `","`).')
    grouping: tuple[PositiveInt, ...] = Field(
        min_length=1,
        description="The group sizes (e.g. `[3]`), cycled as needed.",
    )
    currency: tuple[str, str] = Field(
        description=(
            'The currency prefix and suffix (e.g. `["$", ""]`) a `$` in a d3 '
            "spec prints."
        ),
    )
    percent: str = Field(default="%", description="The percent sign.")
    minus: str = Field(default="\u2212", description="The minus sign.")
    analytic: _MagnitudeWords = Field(
        default=magnitude_words("en-US")[0],
        description=(
            "The extra-short thousand, million, billion and trillion "
            "suffixes, where a magnitude is declared once (en-US: K, M, B, T). "
            "A leading space, where a locale wants one, is part of the "
            "suffix."
        ),
    )
    narrative: _MagnitudeWords = Field(
        default=magnitude_words("en-US")[1],
        description=(
            "The abbreviated thousand, million, billion and trillion "
            'suffixes on every value (en-US: `["k", "m", "bn", "trn"]`).'
        ),
    )


_Days = tuple[str, str, str, str, str, str, str]
_Months = tuple[str, str, str, str, str, str, str, str, str, str, str, str]


def _checked_pattern(forbidden: str) -> BeforeValidator:
    """Runs before ``pattern`` so its clearer message wins."""

    def check(
        pattern: Any,  # type-state: explicit_any — validator input, any JSON value
    ) -> Any:  # type-state: explicit_any — a non-str is left for the str schema
        if not isinstance(pattern, str):
            return pattern
        if unsupported := unsupported_time_directives(pattern):
            raise ValueError(
                f"directives {unsupported} are not painted identically by the render "
                "engine and Python; use only d3-time-format directives"
            )
        if recursive := sorted(set(time_directive_letters(pattern)) & set(forbidden)):
            raise ValueError(
                f"directives {recursive} would expand into themselves here"
            )
        return pattern

    return BeforeValidator(check)


def _token_pattern(forbidden: str) -> str:
    """Whole painted directives only, so expansion can't splice a new one."""
    letters = "".join(sorted(VEGA_SAFE_TIME_DIRECTIVES - set(forbidden)))
    return rf"^(?:[^%]|%%|%[-_0]?[{letters}])*$"


_DateTimePattern = Annotated[
    str,
    _checked_pattern("c"),
    Field(description="The `%c` pattern.", pattern=_token_pattern("c")),
]
_DatePattern = Annotated[
    str,
    _checked_pattern("cxX"),
    Field(description="The `%x` pattern.", pattern=_token_pattern("cxX")),
]
_TimePattern = Annotated[
    str,
    _checked_pattern("cxX"),
    Field(description="The `%X` pattern.", pattern=_token_pattern("cxX")),
]


class TimeLocale(BaseModel):
    """A d3 timeFormatLocale definition."""

    model_config = ConfigDict(extra="forbid", frozen=True)

    date_time: _DateTimePattern
    date: _DatePattern
    time: _TimePattern
    periods: tuple[str, str] = Field(description="The AM and PM names.")
    days: _Days = Field(description="The weekday names, Sunday first.")
    short_days: _Days = Field(description="The abbreviated weekday names.")
    months: _Months = Field(description="The month names, January first.")
    short_months: _Months = Field(description="The abbreviated month names.")
    week_start: WeekdayName = Field(description="The first day of the calendar week.")


LanguageCode = Literal[
    "en", "de", "fr", "es", "it", "pt", "nl", "sv", "da", "nb",
    "fi", "pl", "cs", "ru", "uk", "tr", "ja", "zh", "ko",
]  # fmt: skip


def _is_language_code(value: str) -> TypeGuard[LanguageCode]:
    return value in get_args(LanguageCode)


class RegionalLocale(BaseModel):
    """The d3 locales a board writes numbers and dates in."""

    model_config = ConfigDict(extra="forbid", frozen=True)

    number: NumberLocaleName | NumberLocale = Field(
        default="en-US",
        description="A d3-format locale name or definition.",
    )
    time: TimeLocaleName | TimeLocale | None = Field(
        default=None,
        description=(
            "A d3-time-format locale name or definition. Unset prints en-US "
            "with Sunday as the first weekday, and lets weekly rows on a "
            "Sunday or a Monday choose their own week start."
        ),
    )

    @property
    def resolved_time(self) -> TimeLocaleName | TimeLocale:
        """The time locale the board prints in: the stated one, else en-US."""
        return "en-US" if self.time is None else self.time


def _known_time_zone(
    value: object,  # type-state: object_annotation — raw authored input
) -> object:  # type-state: object_annotation — the enum validates the rest
    # Ahead of the enum's own error, which would list every zone.
    if not isinstance(value, str) or value not in TIME_ZONE_NAMES:
        raise ValueError(
            "unknown IANA time zone; name one like 'UTC', 'America/New_York' "
            "or 'Europe/Berlin'"
        )
    return value


class Regional(BaseModel):
    """How a board writes numbers and times: its locales, currency and zone."""

    model_config = ConfigDict(extra="forbid", frozen=True)

    locale: RegionalLocale = Field(
        default_factory=RegionalLocale,
        description="The number and time locales.",
    )
    currency: CurrencyCode | None = Field(
        default=None,
        description=(
            "ISO 4217 code whose symbol replaces the locale's own in its currency "
            "template, at the locale's placement. Unset prints the locale's own."
        ),
    )
    language: LanguageCode | None = Field(
        default=None,
        description=(
            "The language words the board generates (tab names, series counts) "
            "print in. Unset takes the language of `locale.time`, or `en` when "
            "that locale has no catalog or is a definition."
        ),
    )

    time_zone: Annotated[TimeZoneName, BeforeValidator(_known_time_zone)] = Field(
        default=UTC,
        description=(
            "IANA time zone of the board's clock: the date daterange presets "
            "resolve on, the zone of the data-freshness stamp, and the zone a "
            "query timestamp carrying a zone or offset prints, buckets and "
            "ticks in. Warehouse queries run in this zone too, so SQL date "
            "truncation and casts agree with the printed times."
        ),
    )

    fiscal_year_start_month: int = Field(
        default=1,
        ge=1,
        le=12,
        description=(
            "Calendar month (1=Jan..12=Dec) the board's fiscal year opens in: "
            "the anchor of the `fiscal_` daterange presets (`this_fiscal_quarter`). "
            "A date axis follows it unless its `axis_x.fiscal_year_start_month` states its own."
        ),
    )

    @cached_property
    def zone(self) -> ZoneInfo:
        return ZoneInfo(self.time_zone)

    def today(self, instant: datetime) -> date:
        """The board-zone date at ``instant``."""
        if instant.tzinfo is None:
            raise ValueError(
                f"the board clock needs an aware instant, got naive {instant!r}"
            )
        return instant.astimezone(self.zone).date()

    @cached_property
    def resolved_language(self) -> LanguageCode:
        """The authored language, else the one `locale.time` names (`en` for a
        custom definition or a locale with no catalog)."""
        if self.language is not None:
            return self.language
        locale = self.locale.resolved_time
        language = _engine.language_for_time_locale(
            locale if isinstance(locale, str) else None
        )
        if not _is_language_code(language):
            raise ValueError(f"the engine named an unknown language {language!r}")
        return language

    @model_validator(mode="after")
    def _currency_has_a_place(self) -> Regional:
        number = self.locale.number
        if (
            self.currency is not None
            and isinstance(number, NumberLocale)
            and not "".join(number.currency).strip()
        ):
            raise ValueError(
                "regional.currency replaces the symbol in "
                "regional.locale.number.currency, which has none: give the "
                'template one (e.g. ["$", ""]).'
            )
        return self

    @cached_property
    def format_locale(self) -> HouseLocale:
        locale = self.locale.number
        definition: LocaleDefinition
        if isinstance(locale, NumberLocale):
            definition = {
                "decimal": locale.decimal,
                "thousands": locale.thousands,
                "grouping": list(locale.grouping),
                "currency": list(locale.currency),
                "percent": locale.percent,
                "minus": locale.minus,
            }
            analytic, narrative = locale.analytic, locale.narrative
        else:
            definition = number_locale_definition(locale).copy()
            analytic, narrative = magnitude_words(locale)
        if self.currency is not None:
            template = definition.get("currency")
            if template is None:
                raise ValueError(f"locale {locale!r} has no currency template")
            before, after = template
            symbol = CURRENCIES[self.currency].symbol
            definition["currency"] = list(with_symbol((before, after), symbol))
        return house_locale(definition, analytic, narrative)

    @cached_property
    def time_locale(self) -> TimeLocaleDefinition:
        locale = self.locale.resolved_time
        if isinstance(locale, str):
            return time_locale_definition(locale)
        return {
            "dateTime": locale.date_time,
            "date": locale.date,
            "time": locale.time,
            "periods": list(locale.periods),
            "days": list(locale.days),
            "shortDays": list(locale.short_days),
            "months": list(locale.months),
            "shortMonths": list(locale.short_months),
        }

    @cached_property
    def week_start(self) -> int:
        locale = self.locale.resolved_time
        if isinstance(locale, str):
            return _engine.week_start(locale)
        return WEEKDAYS.index(locale.week_start)


"""What a style resolved without a board (a theme preview) formats with."""


class FormatTable(BaseModel):
    """What resolves a format name on one board: the author's ``style.formats``
    aliases, and the ``regional.currency`` whose minor unit ``currency_full``
    prints (None: the locale's own currency, at two decimals)."""

    model_config = ConfigDict(frozen=True, extra="forbid")

    aliases: FormatAliases
    currency: CurrencyCode | None

    def __contains__(
        self,
        name: object,  # type-state: object_annotation — the `in` protocol's signature
    ) -> bool:
        return name in self.aliases

    def __getitem__(self, name: str) -> AuthoredFormat:
        return self.aliases[name]


AUTHORED_FORMATS = "authored_formats"
"""Serialization context flag: dump each ``ResolvedFormat`` as authored board YAML."""


class BareRun(NamedTuple):
    """A run of labels printing bare digits in ``10**exponent`` units (``-2``
    for percent). A trailing zero is a precision claim: the run's ordinary
    labels (``ordinary_digits`` integer digits) print at ``pad`` places, zeros
    included, and any other label trims its zeros, up to ``decimals``."""

    exponent: int
    decimals: int
    ordinary_digits: int
    pad: int


class ResolvedFormat(FormatConfig):
    """A resolved d3 spec plus the affix/notation it cannot carry, and the
    authored spec (``raw``) house rules key on.

    Serializes to the bare spec when it carries neither affix nor ``raw``, else
    to a ``FormatConfig``-shaped object plus ``raw``.
    """

    model_config = ConfigDict(extra="forbid", frozen=True)

    spec: str = ""
    prefix: str = ""
    suffix: str = ""
    notation: Notation | None = None
    repeat: AffixRepeat | None = None
    raw: str | None = None
    # A run of line labels that joins its value axis's unit. Resolve-only,
    # never authored.
    bare: BareRun | None = None

    @model_validator(mode="before")
    @classmethod
    def _from_wire(
        cls,
        value: Any,  # type-state: explicit_any — validator boundary input
    ) -> Any:  # type-state: explicit_any — validator boundary output
        if isinstance(value, cls):
            return value
        if isinstance(value, str):
            return {"spec": value}
        if isinstance(value, FormatConfig):
            value = value.model_dump()
        if isinstance(value, dict):
            return {
                k: "" if v is None and k in ("spec", "prefix", "suffix") else v
                for k, v in value.items()
            }
        return value

    @model_serializer(mode="plain")
    def _to_wire(
        self, info: SerializationInfo
    ) -> str | dict[str, Any]:  # type-state: explicit_any — JSON object
        if info.context and info.context.get(AUTHORED_FORMATS):
            if self._is_bare:
                return self.spec if self.raw is None else self.raw
            config = self._config().model_dump(exclude_none=True)
            return config if self.raw is None else {**config, "spec": self.raw}
        if self._is_bare and self.raw is None and self.bare is None:
            return self.spec
        wire = self._config().model_dump(exclude_none=True)
        if self.raw is not None:
            wire["raw"] = self.raw
        if self.bare is not None:
            wire["bare_exponent"] = self.bare.exponent
            wire["bare_decimals"] = self.bare.decimals
            wire["bare_ordinary_digits"] = self.bare.ordinary_digits
            wire["bare_pad"] = self.bare.pad
        return wire

    @classmethod
    def __get_pydantic_json_schema__(
        cls,
        core_schema: Any,  # type-state: explicit_any — pydantic CoreSchema
        handler: Any,  # type-state: explicit_any — pydantic GetJsonSchemaHandler
    ) -> Any:  # type-state: explicit_any — JsonSchemaValue
        return {"anyOf": [{"type": "string"}, handler(core_schema)]}

    @property
    def has_affix(self) -> bool:
        return bool(self.prefix or self.suffix or self.notation is not None)

    @property
    def _is_bare(self) -> bool:
        return (
            not self.has_affix and self.repeat is None and self.sign_placement is None
        )

    @property
    def placement(self) -> SignPlacement:
        """Effective placement; ``sign_placement`` is the authored value, None
        when unset."""
        if self.sign_placement is not None:
            return self.sign_placement
        return default_sign_placement(self.prefix)

    @property
    def is_house(self) -> bool:
        """True when ``raw`` names a predefined number format (house rules apply)."""
        return self.raw is not None and self.raw in PREDEFINED_NUMBER_NAMES

    @property
    def authored(self) -> AuthoredFormat | None:
        """The authored input, to re-resolve through ``format_value``."""
        if self.raw is None or self._is_bare:
            return self.raw
        return self._config().model_copy(update={"spec": self.raw})

    def _config(self) -> FormatConfig:
        return FormatConfig(
            spec=self.spec or None,
            prefix=self.prefix or None,
            suffix=self.suffix or None,
            notation=self.notation,
            sign_placement=self.sign_placement,
            repeat=self.repeat,
        )


# =============================================================================
# SPACING PRIMITIVE
# =============================================================================


# =============================================================================
# LEAF VALUE TYPES
# =============================================================================
