"""The host's `DCT_HTML_POLICY_CEILING` pin, as `core/config.py` reads it."""

import pytest

from dbt_charts.core.config import html_policy_pin


def test_no_env_value_means_no_pin(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("DCT_HTML_POLICY_CEILING", raising=False)

    assert html_policy_pin() is None


@pytest.mark.parametrize("tier", ["safe-subset", "trusted-raw"])
def test_the_env_value_is_the_pin(monkeypatch: pytest.MonkeyPatch, tier: str) -> None:
    monkeypatch.setenv("DCT_HTML_POLICY_CEILING", tier)

    assert html_policy_pin() == tier


def test_an_unrecognized_env_value_raises(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("DCT_HTML_POLICY_CEILING", "not-a-policy")

    with pytest.raises(ValueError, match="DCT_HTML_POLICY_CEILING"):
        html_policy_pin()
