"""The host inputs the router feeds the engine: the directory builtins."""

from __future__ import annotations

from dbt_charts.core.render import dir_context


def test_a_lazy_listing_is_read_only_where_the_boards_text_names_it() -> None:
    scans: list[str] = []

    def lazy(name: str) -> object:
        def thunk() -> list[str]:
            scans.append(name)
            return [name]

        return dir_context._Lazy(thunk)  # noqa: SLF001

    builtins = {
        "this_dir": {"name": "r"},
        "siblings": lazy("siblings"),
        "tree": lazy("tree"),
    }
    values = dir_context.engine_values(builtins, lambda: "text: {{ siblings }}")
    assert values == {"this_dir": {"name": "r"}, "siblings": ["siblings"]}
    assert scans == ["siblings"]
