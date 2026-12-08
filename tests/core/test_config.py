"""The host's `DCT_HTML_POLICY_CEILING` pin, as `core/config.py` reads it."""

import pytest
from pydantic import TypeAdapter

from dbt_charts.core.config import html_policy_pin
from dbt_charts.core.models.primitives import HtmlPolicyCeiling


def test_no_env_value_means_no_pin(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("DCT_HTML_POLICY_CEILING", raising=False)

    assert html_policy_pin() is None


@pytest.mark.parametrize("tier", ["safe_subset", "trusted_raw"])
def test_the_env_value_is_the_pin(monkeypatch: pytest.MonkeyPatch, tier: str) -> None:
    monkeypatch.setenv("DCT_HTML_POLICY_CEILING", tier)

    assert html_policy_pin() == tier


@pytest.mark.parametrize(
    ("legacy", "tier"),
    [("safe-subset", "safe_subset"), ("trusted-raw", "trusted_raw")],
)
def test_a_hyphenated_env_value_still_pins_its_tier(
    monkeypatch: pytest.MonkeyPatch, legacy: str, tier: str
) -> None:
    """Cloud's deployment pins the hyphenated spelling until its release reads the new one."""
    monkeypatch.setenv("DCT_HTML_POLICY_CEILING", legacy)

    assert html_policy_pin() == tier


@pytest.mark.parametrize(
    ("authored", "tier"),
    [
        ("safe-subset", "safe_subset"),
        ("trusted-raw", "trusted_raw"),
        ("safe_subset", "safe_subset"),
        ("none", "none"),
    ],
)
def test_the_project_ceiling_reads_a_hyphenated_tier(authored: str, tier: str) -> None:
    assert TypeAdapter(HtmlPolicyCeiling).validate_python(authored) == tier


def test_an_unrecognized_env_value_raises(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("DCT_HTML_POLICY_CEILING", "not-a-policy")

    with pytest.raises(ValueError, match="DCT_HTML_POLICY_CEILING"):
        html_policy_pin()
