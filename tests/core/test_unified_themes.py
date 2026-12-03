"""Tests for the unified themes/ directory.

Covers: directory structure, YAML parse/validate, extends chain, get_theme_style,
and compiled Vega-Lite config output.
"""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

import dbt_charts as _dbt_charts_pkg
from dbt_charts.core.compile.config import user_facing_theme_names

DBT_CHARTS_PKG_DIR = Path(_dbt_charts_pkg.__file__).resolve().parent

_THEMES_DIR = DBT_CHARTS_PKG_DIR / "core" / "defaults" / "themes"


def test_stark_theme_parses_as_compiled_style():
    """themes/stark.yaml compiles to a valid Style through the inheritance chain.

    stark.yaml extends _base and holds only stark's own identity values.
    Compilation via get_theme_style() merges _base + stark into a full Style.
    """
    from dbt_charts.core.compile.config import get_theme_style
    from dbt_charts.core.compile.models.style.theme import Style

    theme_path = _THEMES_DIR / "stark.yaml"
    assert theme_path.exists(), "themes/stark.yaml not found"

    cs = get_theme_style("stark")
    assert isinstance(cs, Style)


@pytest.mark.parametrize(
    "theme", [t for t in user_facing_theme_names() if t != "stark"]
)
def test_stark_is_a_leaf(theme: str) -> None:
    """No user-facing theme inherits from stark, so a stark choice stays on stark."""
    import yaml

    from dbt_charts.core.utils import YAML_LOADER

    chain: list[str] = []
    name = theme
    while name != "_base":
        chain.append(name)
        text = (_THEMES_DIR / f"{name}.yaml").read_text()
        name = yaml.load(text, Loader=YAML_LOADER)["extends"]
    assert "stark" not in chain, f"{theme} extends stark via {chain}"


def test_get_theme_style_returns_compiled_style():
    """get_theme_style('clarity') returns a Style instance."""
    from dbt_charts.core.compile.config import get_theme_style
    from dbt_charts.core.compile.models.style.theme import Style

    cs = get_theme_style("clarity")
    assert isinstance(cs, Style)


def test_get_theme_style_default_is_dbt_charts_default():
    """get_theme_style(None) returns a Style (the default theme)."""
    from dbt_charts.core.compile.config import get_theme_style
    from dbt_charts.core.compile.models.style.theme import Style

    cs = get_theme_style(None)
    assert isinstance(cs, Style)


def test_sibling_themes_resolve_their_own_background():
    """Sibling leaves each bind their own canvas."""
    from dbt_charts.core.compile.config import get_theme_style

    neon = get_theme_style("neon")
    stark = get_theme_style("stark")
    assert neon.background != stark.background


def test_vega_config_helper_returns_dict():
    """The compiled Vega-Lite config is a dict."""
    from ._board_utils import _default_resolved_style

    result = _default_resolved_style().vega_config
    assert isinstance(result, dict)


def test_get_theme_style_raises_for_unknown_theme():
    """get_theme_style raises CompilationError for an unknown theme name."""
    from dbt_charts.core.compile.config import get_theme_style, reset_config
    from dbt_charts.core.compile.errors import CompilationError

    reset_config()
    with pytest.raises(CompilationError, match="nonexistent-theme-xyz"):
        get_theme_style("nonexistent-theme-xyz")


def test_board_style_fields_reachable():
    """A theme override on frame.margin propagates to the compiled style."""
    from dbt_charts.core.compile.config import get_theme_style, reset_config

    reset_config()
    base = get_theme_style("clarity")
    # Distinctive override — 999.0 cannot be confused with any real theme value.
    updated = base.model_copy(
        update={"frame": base.frame.model_copy(update={"margin": 999.0})}
    )
    assert updated.frame.margin == 999.0
    # Original unaffected
    assert base.frame.margin != 999.0


def test_charts_dimensions_reachable():
    """A theme override on charts.aspect_ratio propagates to the compiled style."""
    from dbt_charts.core.compile.config import get_theme_style, reset_config

    reset_config()
    base = get_theme_style("clarity")
    updated = base.model_copy(
        update={"charts": base.charts.model_copy(update={"aspect_ratio": 2.0})}
    )
    assert updated.charts.aspect_ratio == 2.0
    assert base.charts.aspect_ratio != 2.0


def test_default_background_self_token_propagates_to_knockout_strokes():
    """The shipped default theme's background feeds knockout strokes.

    Chart strokes that knockout against ``theme.background`` (pie/donut slice
    separator, geoshape/map region halos) must track the theme's own
    background via the self-token mechanism, whatever that background is.
    """
    from dbt_charts.core.compile.config import get_theme_style, reset_config
    from dbt_charts.core.compile.resolve.style.board import (
        resolve_chart_style_context,
    )

    reset_config()
    default = resolve_chart_style_context(get_theme_style("clarity")).pre_style
    # Self-token cascade: pie.marks.slice stroke is the donut-slice knockout
    # separator; marks.geoshape stroke is the region halo. Both track
    # theme.background once the style is resolved (marks namespace).
    assert default.charts.marks.slice.stroke.color == default.background
    assert default.charts.marks.geoshape.stroke.color == default.background


@pytest.mark.slow
def test_diagnostics_themes_compile_and_resolve():
    """Nightly-lane check for the diagnostics-* stress-knob themes.

    These themes exercise extreme values for individual style fields (title
    angle, font size, color, etc.) and are carved out of the fast-lane
    compiled_themes fixture to keep PR CI snappy. The slow nightly run is the
    safety net that catches any theme that fails to compile or resolve.
    """
    from dbt_charts.core.compile.config import get_theme_style, list_built_in_themes
    from dbt_charts.core.compile.models.style.theme import Style
    from dbt_charts.core.compile.resolve.style.board import resolve_style

    names = [n for n in list_built_in_themes() if n.startswith("diagnostics-")]
    assert names, "No diagnostics-* themes found — update the fixture carve-out logic"
    errors: list[str] = []
    for name in names:
        try:
            theme = get_theme_style(name)
            assert isinstance(theme, Style)
            resolve_style(theme)
        except Exception as exc:  # noqa: BLE001 — batch-collects all compile failures
            errors.append(f"{name}: {exc}")
    assert not errors, "Diagnostics themes failed:\n" + "\n".join(errors)


def test_bar_theme_default_stack_is_none_string():
    """_base.yaml sets bar.stack to 'none'; stark (and all themes) inherit it."""
    from dbt_charts.core.compile.config import get_theme_style

    # Use stark (the first complete standalone theme; _base alone is incomplete).
    theme = get_theme_style("stark")
    assert theme.charts.bar.stack == "none"


def test_bar_chart_resolved_chart_stack_defaults_to_none_string():
    """Bar chart built through the cascade gets stack='none', not Python None."""
    from dbt_charts.core.compile.config import get_theme_style
    from dbt_charts.core.compile.models.chart.normalized import BarChart
    from dbt_charts.core.compile.resolve import resolve
    from dbt_charts.core.compile.resolve.style.board import resolve_chart_style_context

    # Construct a bare bar chart with no explicit stack — V2 resolve must produce
    # stack='none' from the theme default, not leave it as Python None.
    chart = BarChart(id="test_bar", type="bar", x="month", y="revenue", query_name="q")
    board_style = resolve_chart_style_context(get_theme_style())
    resolved = resolve(chart, [], chart_style_context=board_style)
    assert resolved.stack == "none", f"expected 'none', got {resolved.stack!r}"


def test_list_built_in_themes_enumerates_via_iterdir_not_glob(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    no_glob_traversable: Callable[[Path], Any],
) -> None:
    """Regression: list_built_in_themes must enumerate via iterdir(), never
    glob()/.stem — neither is part of the importlib.resources.Traversable
    protocol, and this test's double implements only the protocol."""
    from dbt_charts.core.compile import config as config_mod

    for name in ("zeta", "alpha", "mid"):
        (tmp_path / f"{name}.yaml").write_text("style: {}\n")
    (tmp_path / "not-a-theme.txt").write_text("ignore me\n")

    monkeypatch.setattr(
        config_mod, "_built_in_unified_theme_dir", no_glob_traversable(tmp_path)
    )
    config_mod.list_built_in_theme_fragments.cache_clear()
    try:
        names = config_mod.list_built_in_themes()
    finally:
        config_mod.list_built_in_theme_fragments.cache_clear()

    assert names == ["alpha", "mid", "zeta"]


@pytest.mark.parametrize("theme_name", user_facing_theme_names())
def test_title_color_matches_prose_color_in_every_built_in_theme(
    theme_name: str,
) -> None:
    """Titles, headings, and prose share one ink in every built-in theme.

    style.title.font is an InheritSlot: no pin means it inherits font.color.
    """
    from dbt_charts.core.compile.config import get_theme_style
    from dbt_charts.core.compile.resolve.style.board import resolve_style

    resolved_style = resolve_style(get_theme_style(theme_name))

    assert resolved_style.title.font.color == resolved_style.font.color


def test_built_in_themes_describe_themselves_without_leaking_into_boards():
    """Each user-facing theme carries a one-line `notes:` for the skill page; a
    board extending it keeps its own (empty) notes."""
    import yaml

    from dbt_charts.core.compile import compile

    for name in user_facing_theme_names():
        notes = yaml.safe_load((_THEMES_DIR / f"{name}.yaml").read_text())["notes"]
        assert notes and "\n" not in notes, name
    result = compile("extends: stark\ntext: hi\n")
    assert result.board is not None
    assert not result.board.notes


def test_inkwell_extends_base_and_is_hidden_from_every_theme_list() -> None:
    """A hidden theme resolves under `extends:` but is offered nowhere."""
    from typing import get_args

    import yaml

    from dbt_charts.core.compile import compile
    from dbt_charts.core.compile.config import list_built_in_themes
    from dbt_charts.core.compile.models.schema_names import ThemeName
    from dbt_charts.core.utils import YAML_LOADER

    inkwell = yaml.load((_THEMES_DIR / "inkwell.yaml").read_text(), Loader=YAML_LOADER)
    assert inkwell["extends"] == "_base"
    assert "inkwell" in list_built_in_themes()
    assert "inkwell" not in user_facing_theme_names()
    assert "inkwell" not in get_args(ThemeName)

    assert compile("title: t\nextends: inkwell\ntext: hi\n").success
    unknown = compile("title: t\nextends: no-such-theme\ntext: hi\n")
    assert [e.code for e in unknown.errors] == ["ERR-UNKNOWN-THEME"]
    assert "inkwell" not in unknown.errors[0].message


# Slots that hold no flat ink: the palettes' own colors, the semantic tones, the
# table and error-card chrome that no inkwell chart family draws, and the comment
# highlights, which are tints of the ink.
_INKWELL_UNBOUND = (
    "style.comments",
    "style.tones",
    "style.chart_defaults.tones",
    "style.chart_defaults.spark",
    "style.vega_config",
    "style.chart_defaults.palette",
    "style.chart_defaults.dark_companion_palette",
    "style.chart_defaults.table",
    "style.chart_defaults.spark_bar",
    "style.chart_defaults.callout_error",
)


def _inkwell_leaves() -> list[tuple[str, str]]:
    """Every hex color the resolved inkwell style holds outside `_INKWELL_UNBOUND`."""
    import re
    from dataclasses import fields, is_dataclass

    from pydantic import BaseModel

    from dbt_charts.core.compile.config import get_theme_style
    from dbt_charts.core.compile.resolve.style.board import resolve_style

    hex_color = re.compile(r"#[0-9a-fA-F]{6,8}")
    leaves: list[tuple[str, str]] = []
    seen: set[int] = set()

    def walk(node: object, path: str) -> None:
        if path.startswith(_INKWELL_UNBOUND):
            return
        if isinstance(node, str):
            if hex_color.fullmatch(node):
                leaves.append((path, node.upper()))
        elif id(node) in seen:
            return
        elif isinstance(node, BaseModel):
            seen.add(id(node))
            for name in type(node).model_fields:
                walk(getattr(node, name), f"{path}.{name}")
        elif is_dataclass(node) and not isinstance(node, type):
            seen.add(id(node))
            for field in fields(node):
                walk(getattr(node, field.name), f"{path}.{field.name}")
        elif isinstance(node, dict):
            for key, value in node.items():
                walk(value, f"{path}[{key}]")
        elif isinstance(node, list | tuple):
            for index, value in enumerate(node):
                walk(value, f"{path}[{index}]")

    walk(resolve_style(get_theme_style("inkwell")), "style")
    return leaves


def _inkwell_ink_and_canvas(leaves: list[tuple[str, str]]) -> tuple[str, str]:
    paths = dict(leaves)
    return paths["style.font.color"], paths["style.background"]


def test_inkwell_paints_only_its_ink_and_its_canvas() -> None:
    """Every text and chrome color the theme resolves is the ink (or the canvas)."""
    leaves = _inkwell_leaves()
    ink, canvas = _inkwell_ink_and_canvas(leaves)
    assert ink != canvas
    stray = [
        f"{path} = {color}" for path, color in leaves if color not in {ink, canvas}
    ]
    assert not stray, "\n".join(stray)


def test_inkwell_binds_the_one_ink_fill_and_line_palettes() -> None:
    from dbt_charts.core.compile.config import get_theme_style

    palettes = get_theme_style("inkwell").palettes
    assert palettes is not None
    assert palettes["fill_category"] == "pattern-one-ink"
    assert palettes["line_category"] == "line-one-ink"


def test_inkwell_draws_every_series_in_its_ink() -> None:
    """A palette list names no role, so the series lists hold the ink itself."""
    from dbt_charts.core.compile.config import get_theme_style

    ink, _ = _inkwell_ink_and_canvas(_inkwell_leaves())
    categorical = get_theme_style("inkwell").charts.color.categorical
    assert [c.upper() for c in categorical.palette] == [ink]
    assert [c.upper() for c in categorical.single_series_palette] == [ink]


def _inline_board(theme_line: str, chart_type: str, values: list[int]) -> str:
    rows = "\n".join(f"      - [m{i}, {v}]" for i, v in enumerate(values))
    return (
        f"{theme_line}title: t\nwidth: 640\n"
        f"queries:\n  q:\n    columns: [m, v]\n    values:\n{rows}\n"
        f"charts:\n  c:\n    query: q\n    type: {chart_type}\n    x: m\n    y: v\n"
        "rows:\n  - c\n"
    )


@pytest.mark.parametrize(
    ("chart_type", "values", "marker"),
    [
        ("area", [10, 14, 13, 19], 'class="mark-rule role-axis-tick"'),
        ("line", [40, 55, 50, 70], 'class="torn-baseline"'),
    ],
)
def test_inkwell_draws_no_tick_marks_or_torn_edge_while_base_does(
    chart_type: str, values: list[int], marker: str
) -> None:
    """Inkwell hides the grid, so its area draws no ticks and its non-zero line
    no torn edge; the base theme keeps both."""
    from ._svg_render import render_board_to_svg

    inkwell = render_board_to_svg(
        _inline_board("extends: inkwell\n", chart_type, values)
    )
    base = render_board_to_svg(_inline_board("", chart_type, values))
    assert marker in base
    assert marker not in inkwell
