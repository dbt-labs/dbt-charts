"""Tests for the merge-engine foundation: Merge marker, strategy(), merge_patches().

TDD: these tests are written before the implementation.
No D-NN tokens in this file.
"""

from __future__ import annotations

from typing import Annotated

import pytest
from pydantic import BaseModel, ConfigDict

from dbt_charts.core.models.markers import Exclusive, Merge, Strategy


class _InnerPatch(BaseModel):
    model_config = ConfigDict(extra="forbid")
    x: str | None = None
    y: int | None = None


class _SimplePatch(BaseModel):
    """Minimal patch model: scalar + list + dict + nested model."""

    model_config = ConfigDict(extra="forbid")

    title: Annotated[str | None, Merge(Strategy.OVERRIDE)] = None
    tags: Annotated[list[str] | None, Merge(Strategy.OVERRIDE)] = None
    mapping: Annotated[dict[str, str] | None, Merge(Strategy.BY_KEY)] = None
    nested: Annotated[_InnerPatch | None, Merge(Strategy.DEEP)] = None


def test_merge_marker_valid_strategies() -> None:
    assert Merge(Strategy.OVERRIDE).file == Strategy.OVERRIDE
    assert Merge(Strategy.BY_KEY).file == Strategy.BY_KEY


def test_merge_marker_all_strategies_accepted() -> None:
    for strat in (Strategy.OVERRIDE, Strategy.DEEP, Strategy.BY_KEY):
        assert Merge(strat).file == strat


def test_strategy_enum_str_compat() -> None:
    """Strategy members compare equal to their string values (str subclass)."""
    assert Strategy.OVERRIDE == "override"
    assert Strategy.DEEP == "deep"
    assert Strategy.BY_KEY == "by_key"


def test_strategy_enum_merge_field_identity() -> None:
    """Merge(Strategy.DEEP).file is the enum member, not a bare string."""
    m = Merge(Strategy.DEEP)
    assert m.file is Strategy.DEEP
    assert isinstance(m.file, Strategy)


def test_strategy_enum_invalid_raises() -> None:
    """Strategy("bogus") raises ValueError — enum IS the validation."""
    with pytest.raises(ValueError, match="bogus"):
        Strategy("bogus")


def test_strategy_reads_explicit_file_marker() -> None:
    from dbt_charts.core.merge import strategy

    field = _SimplePatch.model_fields["tags"]
    assert strategy(field) == "override"


def test_strategy_type_inferred_model() -> None:
    """Field with no Merge marker whose type is a BaseModel -> 'deep'."""
    from dbt_charts.core.merge import strategy

    class _NakedPatch(BaseModel):
        sub: _InnerPatch | None = None

    field = _NakedPatch.model_fields["sub"]
    assert strategy(field) == "deep"


def test_strategy_type_inferred_dict() -> None:
    from dbt_charts.core.merge import strategy

    class _NakedPatch(BaseModel):
        d: dict[str, str] | None = None

    field = _NakedPatch.model_fields["d"]
    assert strategy(field) == "by_key"


def test_strategy_type_inferred_scalar() -> None:
    from dbt_charts.core.merge import strategy

    class _NakedPatch(BaseModel):
        s: str | None = None

    field = _NakedPatch.model_fields["s"]
    assert strategy(field) == "override"


def test_strategy_infers_override_for_an_unmarked_list() -> None:
    from dbt_charts.core.merge import strategy

    class _NakedListPatch(BaseModel):
        items: list[str] | None = None

    field = _NakedListPatch.model_fields["items"]
    assert strategy(field) == "override"


def test_merge_patches_override_empty_model_upper_changes_nothing() -> None:
    """An empty block (``x: {}``) sets no field, so it replaces nothing.

    The rule is general, not cache-specific: OVERRIDE is the default strategy
    for any un-annotated field, and every other strategy already merges an
    all-unset patch to a no-op — override is the one that would otherwise
    clobber the lower value with a blank model.
    """
    from dbt_charts.core.merge import merge_patches

    class _OuterPatch(BaseModel):
        model_config = ConfigDict(extra="forbid")

        # No Merge marker: OVERRIDE is the default for un-annotated fields.
        inner: _InnerPatch | None = None

    lo = _OuterPatch.model_validate({"inner": {"x": "keep", "y": 1}})
    hi = _OuterPatch.model_validate({"inner": {}})
    assert hi.inner is not None and not hi.inner.model_fields_set

    result = merge_patches(lo, hi)
    assert result.inner is not None
    assert (result.inner.x, result.inner.y) == ("keep", 1)


def test_merge_patches_returns_same_type() -> None:
    from dbt_charts.core.merge import merge_patches

    lo = _SimplePatch()
    hi = _SimplePatch()
    result = merge_patches(lo, hi)
    assert type(result) is _SimplePatch


def _make(model: type[BaseModel], **kwargs: object) -> BaseModel:
    """Construct a patch with exactly the given fields set (all others unset)."""
    return model.model_validate(kwargs)


class _LayoutPatch(BaseModel):
    model_config = ConfigDict(extra="forbid")
    rows: Annotated[list[str] | None, Exclusive("layout")] = None
    cols: Annotated[list[str] | None, Exclusive("layout")] = None
    title: Annotated[str | None, Merge(Strategy.OVERRIDE)] = None


def test_merge_patches_override_upper_wins() -> None:
    from dbt_charts.core.merge import merge_patches

    lo = _make(_SimplePatch, title="base")
    hi = _make(_SimplePatch, title="override")
    result = merge_patches(lo, hi)
    assert result.title == "override"


def test_merge_patches_unset_upper_keeps_lower() -> None:
    from dbt_charts.core.merge import merge_patches

    lo = _make(_SimplePatch, title="base")
    hi = _SimplePatch()  # title not in model_fields_set
    assert "title" not in hi.model_fields_set
    result = merge_patches(lo, hi)
    assert result.title == "base"


def test_merge_patches_explicit_null_clears() -> None:
    from dbt_charts.core.merge import merge_patches

    lo = _make(_SimplePatch, title="base")
    # Explicitly set title=None — must be in model_fields_set
    hi = _SimplePatch.model_construct(title=None)
    # model_construct doesn't track fields_set; validate instead:
    hi = _make(_SimplePatch, title=None)
    # model_validate({"title": None}) sets model_fields_set = {"title"}
    assert "title" in hi.model_fields_set
    result = merge_patches(lo, hi)
    assert result.title is None


def test_merge_patches_by_key_merges_dicts() -> None:
    from dbt_charts.core.merge import merge_patches

    lo = _make(_SimplePatch, mapping={"a": "1"})
    hi = _make(_SimplePatch, mapping={"b": "2"})
    result = merge_patches(lo, hi)
    assert result.mapping == {"a": "1", "b": "2"}


def test_merge_patches_by_key_upper_wins_collision() -> None:
    from dbt_charts.core.merge import merge_patches

    lo = _make(_SimplePatch, mapping={"a": "old"})
    hi = _make(_SimplePatch, mapping={"a": "new"})
    result = merge_patches(lo, hi)
    assert result.mapping == {"a": "new"}


def test_merge_patches_deep_recurses() -> None:
    from dbt_charts.core.merge import merge_patches

    lo = _make(_SimplePatch, nested={"x": "from_lo", "y": 1})
    hi = _make(_SimplePatch, nested={"x": "from_hi"})
    result = merge_patches(lo, hi)
    assert result.nested is not None
    assert result.nested.x == "from_hi"
    assert result.nested.y == 1  # preserved from lo, unset in hi


def test_merge_patches_lo_none_takes_hi() -> None:
    """When lo.field is None and hi.field is set, take hi regardless of strategy."""
    from dbt_charts.core.merge import merge_patches

    lo = _SimplePatch()  # mapping not set (None)
    hi = _make(_SimplePatch, mapping={"k": "v"})
    result = merge_patches(lo, hi)
    assert result.mapping == {"k": "v"}


def test_cross_axis_layout_lower_cleared() -> None:
    """When lower has rows and upper has cols, lower's rows are cleared."""
    from dbt_charts.core.merge import merge_patches

    lo = _make(_LayoutPatch, rows=["x"], title="keep")
    hi = _make(_LayoutPatch, cols=["y"])
    result = merge_patches(lo, hi)
    assert result.rows is None
    assert result.cols == ["y"]
    assert result.title == "keep"  # non-layout field unaffected


def test_same_kind_layout_replaces() -> None:
    from dbt_charts.core.merge import merge_patches

    lo = _make(_LayoutPatch, rows=["x"])
    hi = _make(_LayoutPatch, rows=["y"])
    result = merge_patches(lo, hi)
    assert result.rows == ["y"]
