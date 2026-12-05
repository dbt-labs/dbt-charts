"""The engine's row wire: cells JSON cannot carry exactly are tagged."""

from __future__ import annotations

import pytest

from dbt_charts.core.execute.rows_wire import encode_cells


@pytest.mark.parametrize("value", [10**20, -(10**19), 2**64])
def test_an_int_past_64_bits_is_tagged_with_its_digits(value: int) -> None:
    assert encode_cells({"n": [value]}) == {"n": [{"int": str(value)}]}


@pytest.mark.parametrize("value", [True, 2**63 - 1, -(2**63), 2**64 - 1])
def test_an_int_the_engine_reads_exactly_is_left_as_written(value: int) -> None:
    assert encode_cells(value) is value
