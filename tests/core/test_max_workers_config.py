"""Tests for the three-layer max_workers override priority.

Priority (highest wins): CLI flag → DCT_MAX_WORKERS env var → config default.
"""

import pytest

from dbt_charts.core.config import (
    get_execution_config,
    reset_config,
    resolve_max_workers,
)


@pytest.fixture(autouse=True)
def _reset():
    reset_config()
    yield
    reset_config()


class TestExecutionConfig:
    def test_get_execution_config_has_max_workers(self):
        cfg = get_execution_config()
        assert isinstance(cfg.max_workers, int)
        assert cfg.max_workers > 0


class TestMaxWorkersResolution:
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
