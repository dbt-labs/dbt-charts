"""Tests for LinkContext construction."""

import pytest

from dbt_charts.core.render.board_links import LinkContext
from dbt_charts.core.render.errors import RenderError


class TestLinkContextValidation:
    """LinkContext rejects malformed root and origin values at construction."""

    def test_root_must_start_with_slash(self) -> None:
        with pytest.raises(RenderError, match="root"):
            LinkContext(root="charts")

    def test_root_must_not_end_with_slash(self) -> None:
        with pytest.raises(RenderError, match="root"):
            LinkContext(root="/charts/")

    def test_origin_must_not_end_with_slash(self) -> None:
        with pytest.raises(RenderError, match="origin"):
            LinkContext(origin="https://example.com/")

    def test_empty_root_accepted(self) -> None:
        ctx = LinkContext(root="")
        assert ctx.root == ""

    def test_empty_origin_accepted(self) -> None:
        ctx = LinkContext(origin="")
        assert ctx.origin == ""

    def test_valid_root_accepted(self) -> None:
        ctx = LinkContext(root="/org/proj/d")
        assert ctx.root == "/org/proj/d"

    def test_valid_origin_accepted(self) -> None:
        ctx = LinkContext(origin="https://example.com")
        assert ctx.origin == "https://example.com"
