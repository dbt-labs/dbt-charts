"""Ceiling resolvers and the max_workers priority chain.

Every ``<name>`` below resolves a project config value clamped to an optional
``DCT_<NAME>_CEILING`` deployment ceiling: the ceiling env var can only lower the
effective value, never raise it above the config value.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import NamedTuple

import pytest

from dbt_charts.core.config import (
    get_execution_config,
    reset_config,
    resolve_file_source_max_bytes,
    resolve_file_source_max_bytes_ceiling,
    resolve_file_source_max_tables,
    resolve_file_source_max_tables_ceiling,
    resolve_max_result_bytes,
    resolve_max_result_bytes_ceiling,
    resolve_max_rows,
    resolve_max_rows_ceiling,
    resolve_max_template_output_bytes,
    resolve_max_template_output_bytes_ceiling,
    resolve_max_workers,
)


class Ceiling(NamedTuple):
    name: str
    resolve: Callable[[], int]
    resolve_ceiling: Callable[[], int | None]

    @property
    def env(self) -> str:
        return f"DCT_{self.name.upper()}_CEILING"

    @property
    def config_value(self) -> int:
        return getattr(get_execution_config(), self.name)


_CEILINGS = [
    Ceiling(
        "file_source_max_bytes",
        resolve_file_source_max_bytes,
        resolve_file_source_max_bytes_ceiling,
    ),
    Ceiling(
        "file_source_max_tables",
        resolve_file_source_max_tables,
        resolve_file_source_max_tables_ceiling,
    ),
    Ceiling(
        "max_result_bytes", resolve_max_result_bytes, resolve_max_result_bytes_ceiling
    ),
    Ceiling("max_rows", resolve_max_rows, resolve_max_rows_ceiling),
    Ceiling(
        "max_template_output_bytes",
        resolve_max_template_output_bytes,
        resolve_max_template_output_bytes_ceiling,
    ),
]
ceilings = pytest.mark.parametrize("ceiling", _CEILINGS, ids=lambda c: c.name)


@pytest.fixture(autouse=True)
def _reset_config() -> None:
    reset_config()
    yield
    reset_config()


@ceilings
def test_no_env_var_returns_none(
    ceiling: Ceiling, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.delenv(ceiling.env, raising=False)
    assert ceiling.resolve_ceiling() is None


@ceilings
def test_env_var_returns_int(ceiling: Ceiling, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv(ceiling.env, "1024")
    assert ceiling.resolve_ceiling() == 1024


@ceilings
@pytest.mark.parametrize("raw", ["-1", "0", "not-a-number"])
def test_negative_zero_and_non_integer_env_var_raise(
    ceiling: Ceiling, raw: str, monkeypatch: pytest.MonkeyPatch
) -> None:
    # A silent min(config, -1) == -1 would push LIMIT 0 and slice rows[:-1]:
    # every chart on the board renders empty with no clear error.
    monkeypatch.setenv(ceiling.env, raw)
    with pytest.raises(ValueError, match=ceiling.env):
        ceiling.resolve_ceiling()


@ceilings
def test_no_ceiling_returns_config_value(
    ceiling: Ceiling, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.delenv(ceiling.env, raising=False)
    assert ceiling.resolve() == ceiling.config_value


@ceilings
def test_ceiling_below_config_clamps(
    ceiling: Ceiling, monkeypatch: pytest.MonkeyPatch
) -> None:
    tighter = ceiling.config_value - 1
    monkeypatch.setenv(ceiling.env, str(tighter))
    assert ceiling.resolve() == tighter


@ceilings
def test_ceiling_above_config_does_not_raise_it(
    ceiling: Ceiling, monkeypatch: pytest.MonkeyPatch
) -> None:
    config_value = ceiling.config_value
    monkeypatch.setenv(ceiling.env, str(config_value + 1000))
    assert ceiling.resolve() == config_value


class TestMaxWorkersResolution:
    """Priority, highest wins: CLI flag, then DCT_MAX_WORKERS, then the config default."""

    def test_get_execution_config_has_max_workers(self) -> None:
        assert get_execution_config().max_workers > 0

    def test_explicit_param_beats_env_var_and_config(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setenv("DCT_MAX_WORKERS", "12")
        assert resolve_max_workers(3) == 3

    def test_env_var_used_when_no_param(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setenv("DCT_MAX_WORKERS", "12")
        assert resolve_max_workers(None) == 12

    def test_config_default_used_when_no_param_no_env(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.delenv("DCT_MAX_WORKERS", raising=False)
        assert resolve_max_workers(None) == get_execution_config().max_workers
