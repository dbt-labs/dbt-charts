"""The packaged chart/styling/theme pages are generated; this keeps them so.

`scripts/gen_skill_pages.py` renders each page from a template plus the engine's
own definitions. A page edited by hand, a model that changed under it, or an
allowlist name the engine no longer has fails here.
"""

from __future__ import annotations

import importlib.util
from types import ModuleType
from typing import Literal

import pytest

from dbt_charts.core.board_grammar import board_grammar

from ..._paths import DBT_CHARTS_DIR

_MIN_GENERATED_SHARE = 0.65


@pytest.fixture(scope="module")
def gen() -> ModuleType:
    path = DBT_CHARTS_DIR / "scripts" / "gen_skill_pages.py"
    spec = importlib.util.spec_from_file_location("gen_skill_pages", path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_committed_pages_match_generator_output(gen: ModuleType) -> None:
    for name, text in gen.render_pages().items():
        committed = (gen.SKILLS_DIR / name / "SKILL.md").read_text()
        assert committed == text, (
            f"skills/{name}/SKILL.md is out of sync with the engine. "
            "Run: uv run python dbt-charts/scripts/gen_skill_pages.py"
        )


def test_every_allowlisted_name_exists_in_the_engine(gen: ModuleType) -> None:
    generator = gen.Generator(mark=False)
    for name, spec in generator.cfg["objects"].items():
        model, _, _ = gen._object_model(spec["path"], spec.get("nested"))
        for key in [*spec["keys"], *spec.get("detail", [])]:
            gen._field(model, key, f"objects.{name}")


def test_board_keys_list_a_nested_boards_visible(gen: ModuleType) -> None:
    """A tab or nested board hides with `visible`, a NestedBoard-only field."""
    assert "\n- `visible` (nested only" in gen.Generator(mark=False).keys("board")


def test_every_also_exist_key_says_what_it_does(gen: ModuleType) -> None:
    generator = gen.Generator(mark=False)
    for name in generator.cfg["objects"]:
        out = generator.keys(name)
        assert "Also exist: `" not in out, f"objects.{name}: {out}"


def test_unknown_allowlist_key_fails_generation(gen: ModuleType) -> None:
    generator = gen.Generator(mark=False)
    generator.cfg["objects"]["board"]["keys"].append("no_such_key")
    with pytest.raises(KeyError, match="no_such_key"):
        generator.keys("board")


def test_unknown_prose_key_fails_generation(gen: ModuleType) -> None:
    generator = gen.Generator(mark=False)
    assert generator.key("chart:bar.style.axis_y.title.visible") == (
        "`style.axis_y.title.visible`"
    )
    with pytest.raises(KeyError, match="no_such_key"):
        generator.key("chart:bar.style.axis_y.title.no_such_key")


def test_unknown_command_form_fails_generation(gen: ModuleType) -> None:
    generator = gen.Generator(mark=False)
    generator.cfg["commands"] = [
        {"cmd": "serve", "flags": ["--no-such-flag"], "option": "--detach"}
    ]
    with pytest.raises(KeyError, match="no-such-flag"):
        generator.commands()


def test_unknown_recipe_noun_fails_generation(gen: ModuleType) -> None:
    generator = gen.Generator(mark=False)
    generator.cfg["recipes"] = ["bullet", "no_such_shape"]
    with pytest.raises(KeyError, match="no recipe named.*no_such_shape"):
        generator.recipes()


def test_recipes_stay_out_of_the_type_enum(gen: ModuleType) -> None:
    chart_types = set(board_grammar()["chart_types"])
    assert not set(gen._CHART_SHAPE_RECIPES) & chart_types


def test_pages_are_mostly_generated(gen: ModuleType) -> None:
    pages = gen.render_pages(mark=True)
    share = gen.generated_share(pages)
    total = sum(size for _, size in share.values())
    generated = sum(made for made, _ in share.values())
    assert generated / total >= _MIN_GENERATED_SHARE, f"{generated}/{total} generated"


@pytest.mark.parametrize("name", ["chart", "styling"])
def test_pages_serve_both_surfaces(name: str) -> None:
    from dbt_charts.agent_api.skills import get_skill

    tool = get_skill(name, surface="tool")
    cli = get_skill(name, surface="cli")
    for skill in (tool, cli):
        assert "{{ s_" not in skill.body
        assert "{{#if_surface" not in skill.body
    assert "dct " not in tool.body
    assert "dct " not in tool.description
    assert "render_board" in tool.body
    assert "dct render <board>... --format text" in cli.body


def test_chart_page_teaches_serve_detach_and_custom_charts() -> None:
    from dbt_charts.agent_api.skills import get_skill

    assert "dct serve --detach" in get_skill("chart", surface="cli").body
    for surface in ("tool", "cli"):
        assert "custom-chart-build" in get_skill("chart", surface=surface).body


def test_tool_surface_keeps_boards_only_guidance() -> None:
    from dbt_charts.agent_api.skills import get_skill

    only_viz_tool = "dbt Charts is the only visualization tool here"
    assert only_viz_tool in get_skill("chart", surface="tool").body
    assert only_viz_tool not in get_skill("chart", surface="cli").body


def test_file_tool_hosts_copy_by_writing_and_change_only_what_was_asked() -> None:
    from dbt_charts.agent_api.skills import get_skill

    with_files = get_skill(
        "chart", surface="tool", available_tools={"render_board", "write_file"}
    ).body
    without_files = get_skill(
        "chart", surface="tool", available_tools={"render_board"}
    ).body
    assert "write the copy" in with_files
    assert "only what the user explicitly asked" in with_files
    assert "write the copy" not in without_files
    assert "write the copy" not in get_skill("chart", surface="cli").body


@pytest.mark.parametrize("surface", ["tool", "cli"])
def test_styling_page_pins_a_color_request_to_a_hue_alias(
    surface: Literal["tool", "cli"],
) -> None:
    from dbt_charts.agent_api.skills import get_skill

    body = " ".join(get_skill("styling", surface=surface).body.split())
    assert "pins `category.<hue>` under `style.charts.category_colors`" in body
    assert "never a raw hex" in body
    assert "name the nearest alias it does have" in body


def test_tool_names_the_pages_teach_exist_in_the_tool_registry() -> None:
    import re

    from dbt_charts.agent_api.skills import get_skill
    from dbt_charts.ai import tool_schemas

    served = {t["name"] for t in [*tool_schemas.ALL_TOOLS, *tool_schemas.FILE_TOOLS]}
    chart = get_skill("chart", surface="tool").body
    styling = get_skill("styling", surface="tool").body
    # Prose before the first reference table, the tool table, the Finish loop.
    taught = [
        chart[: chart.index("## Board")],
        chart[chart.index("## Finish") :],
        styling[styling.index("After any edit") :],
    ]
    names = {n for text in taught for n in re.findall(r"`([a-z]+(?:_[a-z]+)+)\(", text)}
    assert {"render_board", "execute_sql", "search_files", "get_skill"} <= names
    assert names <= served, f"pages teach tools the registry lacks: {names - served}"


def test_chart_page_says_formats_take_names_and_what_compact_keeps() -> None:
    from dbt_charts.agent_api.skills import get_skill

    body = get_skill("chart", surface="cli").body
    assert "A `formats:` entry takes a format name, never a spec" in body
    assert "`style.formats` (`style.formats.one_decimal" in body
    assert (
        "`compact` keeps two significant digits (1.2M, 45K) and `currency_compact`"
        " three ($1.23M, $412K)" in body
    )


def test_chart_page_lists_the_keys_of_nested_slots_one_level_down(
    gen: ModuleType,
) -> None:
    from dbt_charts.agent_api.skills import get_skill

    chart = get_skill("chart", surface="cli").body
    assert "- `position` ({edge, align, overlay})" in chart
    assert "annotations[type=note]" in chart
    styling = get_skill("styling", surface="cli").body
    assert "compact: {spec, threshold}" in styling
    assert "`style.text`:" in styling


def test_a_layer_style_does_not_list_one_chart_types_marks() -> None:
    """`layers[]` stands for every layer type, so its `marks` slots stay closed."""
    from dbt_charts.agent_api.skills import get_skill

    chart = get_skill("chart", surface="cli").body
    assert (
        "- `style` ({color: {categorical: {}}, marks: {}}): `marks` overrides the bar marks"
        in chart
    )


def test_no_page_offers_a_spreadsheet_pattern_as_a_format() -> None:
    """The validator rejects spreadsheet codes, so no page may offer one."""
    from dbt_charts.agent_api.skills import get_skill

    for name in ("chart", "styling"):
        assert "Excel pattern" not in get_skill(name, surface="cli").body, name


@pytest.mark.parametrize(
    ("canvas", "word"),
    [
        ("#FEFCF9", "cream"),
        ("#FAF7F0", "cream"),
        ("#FAFAFA", "white"),
        ("#161616", "dark"),
    ],
)
def test_a_hint_of_cream_is_cream(gen: ModuleType, canvas: str, word: str) -> None:
    assert gen._canvas_word(canvas, "dbt-grays") == word
