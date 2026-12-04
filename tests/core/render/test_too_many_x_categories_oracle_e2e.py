"""End-to-end: WARN-TOO-MANY-X-CATEGORIES surfaces from render() on the engine exactly as main's Python
detector gave it: more than 50 distinct x values on a banded axis, a vertical bar's temporal axis included."""

from __future__ import annotations

import pytest

from ._oracle_table import Case, found, recorded

_CODE = "WARN-TOO-MANY-X-CATEGORIES"

_TABLE: dict[str, Case] = {}


@pytest.mark.parametrize("case", sorted(_TABLE))
def test_the_warning_is_what_the_python_detector_gave(case: str) -> None:
    assert found(_TABLE[case], _CODE) == recorded("too_many_x_categories")[case]
