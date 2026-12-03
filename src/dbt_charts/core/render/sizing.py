"""Which layout items a render draws: the active tab and each item's ``visible:``."""

from __future__ import annotations

from typing import Any

from dbt_charts.core.compile.conditions import is_drawn
from dbt_charts.core.compile.models.board.normalized import (
    Layout,
    LayoutItem,
    VariableValues,
)
from dbt_charts.core.diagnostics.codes_render import ERR_TAB_UNKNOWN
from dbt_charts.core.render.errors import RenderError

# Height of a paginated table's control bar: the slack a table slot may grow by
# before pagination chrome is worth reserving (the engine draws the bar itself).
TABLE_PAGINATION_CONTROL_HEIGHT = 28


def resolve_active_tab_index(
    n_items: int,
    tab_variable: str | None,
    tab_slugs: list[str] | None,
    variable_values: dict[str, Any] | None,
) -> int:
    """Resolve which tab is active: a variable override wins, else the first
    tab.

    Single source of truth for tab-active resolution, so the reserved height
    always matches the tab the engine draws. The variable value is runtime user input, so a
    value naming no tab raises rather than quietly showing another tab.
    """
    active = 0
    if tab_variable and tab_slugs and variable_values:
        var_value = variable_values.get(tab_variable)
        if var_value:
            if str(var_value) not in tab_slugs:
                raise RenderError.from_code(
                    ERR_TAB_UNKNOWN,
                    variable=tab_variable,
                    value=str(var_value),
                    slugs=list(tab_slugs),
                )
            active = tab_slugs.index(str(var_value))
    return min(active, n_items - 1)


def active_layout_items(
    layout: Layout, variable_values: VariableValues
) -> list[LayoutItem]:
    """Items that are drawn: the one place a layout decides what is painted.

    A hidden item (``visible:`` false) takes no space and nothing of it is
    measured or resolved. A tabs layout renders exactly one tab at a time; every other tree walk
    that recurses into nested boards (nested-board sizing, slot-height
    fixups, cols alignment, resolved-variant bookkeeping) must recurse into
    that same one item, not all of them — the other tabs are never emitted,
    so resolving or rendering their charts is pure discarded work.
    """
    items = layout.items
    if layout.type == "tabs" and items:
        active = resolve_active_tab_index(
            len(items),
            layout.tab_variable,
            layout.tab_slugs,
            variable_values,
        )
        items = [items[active]]
    return [i for i in items if is_drawn(i.visible, variable_values)]
