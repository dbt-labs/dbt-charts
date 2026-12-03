"""The authored column surface.

Count derivation is not tested here -- it is no longer a property of this
model. The renderer decides count and width together from the measure.
"""

from __future__ import annotations

import pytest
from pydantic import ValidationError

from dbt_charts.core.compile.models.style.theme import TextColumnStyle


def test_width_field_rejected():
    """An authored column width is a pixel measure; only max_chars is offered."""
    with pytest.raises(ValidationError):
        TextColumnStyle(width=200)  # type: ignore[call-arg]
