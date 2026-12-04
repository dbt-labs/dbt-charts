"""Default numeric formatting for table cells lacking an explicit ``format:``.

When a numeric cell has no explicit column format, ``default_number_format()``
returns the predefined name ``"number"``, which the engine resolves to
``.3~s``: big numbers read as SI (``452 M``), fractions as plain digits
(``0.67``), instead of full float or full-precision-string output.

``"number"`` is an engine-owned predefined name. It does not need to
live in the theme's ``formats`` dict; a board that redefines the name replaces
the default. An explicit column
format always wins.
"""

from __future__ import annotations

from dbt_charts.core.format_value import format_kpi_parts

# Any non-empty formats dict.
_FORMATS = {"mine": ",.2f"}


class TestUnformattedNumericDefault:
    def test_kpi_parts_splits_si_suffix(self) -> None:
        # Table numeric-lane cells go through format_kpi_parts with
        # default_number=True; the SI suffix splits into its own lane.
        assert format_kpi_parts(
            452342060.8737367, None, _FORMATS, default_number=True
        ) == (
            "",
            "452",
            "M",
        )

    def test_kpi_parts_integer_default(self) -> None:
        assert format_kpi_parts(849, None, _FORMATS, default_number=True) == (
            "",
            "849",
            "",
        )

    def test_kpi_parts_without_default_keeps_exact_digits(self) -> None:
        # KPI callers pass no default: below-threshold values render exactly
        # (their digit-integrity contract), not SI-compacted.
        assert format_kpi_parts(131.5, None, _FORMATS) == ("", "131.5", "")
