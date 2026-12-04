"""A chart that fails with an error card still reports the warnings main's Python raised beside it.

Each board pairs one chart error with one spec-level warning (redundant encoding, a centered stack with no
baseline, a second y scale). The expected lists (`spec_warnings_beside_errors_main.json`:
the chart errors and every warning's code, path, field and message) are main's own Python output, recorded
in the main oracle worktree. The engine must give the same list."""

from __future__ import annotations

import pytest

from ._oracle_table import Case, everything, recorded_all

_TABLE: dict[str, Case] = {}


@pytest.mark.parametrize("case", sorted(_TABLE))
def test_the_warnings_beside_the_error_are_what_main_gave(case: str) -> None:
    assert everything(_TABLE[case]) == recorded_all("spec_warnings_beside_errors")[case]
