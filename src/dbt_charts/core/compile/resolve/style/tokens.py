"""Color-token and emoji-family resolution for the style cascade.

Resolves palette-dotted color tokens (``dbt-grays.8``, ``category[2]``)
and theme-self tokens (``theme.background``) against a compiled ``Style``
tree, and inserts the emoji font family into CSS font-family stacks.
"""

from __future__ import annotations

from collections.abc import Mapping
from typing import Any

from pydantic import BaseModel

from dbt_charts.core.colors import is_color_token, is_unknown_color_name
from dbt_charts.core.compile.models.markers import AUTO, Color
from dbt_charts.core.compile.models.style.theme import Style
from dbt_charts.core.compile.models.style.theme.category_colors import (
    CategoryColorBinding,
)
from dbt_charts.core.compile.resolve.style.fonts import FONT_SLOT_TYPES
from dbt_charts.core.fonts import NOTO_EMOJI_FONT_FAMILY

# `is_color_token` lives in the neutral core.colors leaf so the authored
# models can validate token *shape* without importing this cascade module
# (models -> resolve would close an import cycle).

# Theme-self tokens: strings that stand for the canvas the chart paints on. The
# canonical use is canvas coupling — a field that should track the effective
# background (knockout strokes, halos) is set to ``theme.background``.
#
# The token survives theme loading and every patch merge. ``_resolve_self_tokens``
# substitutes it once, in ``_resolve_canvas_tokens`` (resolve/style/board.py),
# with the card canvas: ``style.charts.background`` over ``style.background``
# over the parent's canvas. A project layer or board that changes either fill
# re-colors every knockout, and a transparent nested board reads its parent's
# canvas. A patch's own root ``background: theme.background`` takes the base
# theme's canvas at patch time, since the merged canvas does not exist yet.
_THEME_SELF_TOKENS = {"theme.background"}

# "The series color": a theme value that stands for the ink of the series an
# annotation is derived from. It is not the canvas, so ``_resolve_self_tokens``
# leaves it; annotation resolve substitutes it per series with
# ``substitute_tokens``, since only a chart knows its series.
SERIES_COLOR_TOKEN = "theme.series"
_ANNOTATIONS_FIELD = "annotations"


def _is_kept_token(node: str, in_annotations: bool) -> bool:
    return node in _THEME_SELF_TOKENS or (in_annotations and node == SERIES_COLOR_TOKEN)


# Fields on Style that hold the resolver's own lookup tables rather than
# styled content. roles maps a role name to a token address
# (ink -> chrome[10]); walking it would resolve the addresses and
# leave the table pointing at hex, so every later lookup through it would fail.
_RESOLUTION_CONTEXT_FIELDS = frozenset({"palettes", "roles"})

# Field names that may hold a bare color string on a model reached through a
# keyed collection. `TableColumnConfig` is the first such model that carries
# free text and URLs beside its colors, and `label: "U.S"` / `link:
# "orders.html"` match the token regex exactly as `negative.text` does — routing
# those through it turns an ordinary board into ERR-INTERNAL. Outside a keyed
# collection the contract at the top of this file is unchanged: every string is
# a token candidate.
_COLOR_FIELD_NAMES = frozenset({"color", "background", "null_color", "glyph_color"})


def board_ink(style: Style) -> str | None:
    """The board's ink: ``style.roles.ink`` where it is a hex, which no derived
    mark or label ink moves. A themed role (a palette token) is no board ink."""
    assert style.roles is not None, "the theme seeds style.roles"
    target = style.roles.get("ink")
    return target if target is not None and target.startswith("#") else None


def _holds_color(
    node: Any,  # type-state: explicit_any — recursive walk over heterogeneous Style nodes
    color: str,
) -> bool:
    """Whether a leaf under ``node`` is ``color``, in ``substitute_tokens``' walk."""
    if isinstance(node, BaseModel):
        return any(
            _holds_color(value, color)
            for name, value in node
            if not (isinstance(node, Style) and name in _RESOLUTION_CONTEXT_FIELDS)
        )
    if isinstance(node, list | dict):
        return any(
            _holds_color(value, color)
            for value in (node if isinstance(node, list) else node.values())
        )
    return isinstance(node, str) and node.lower() == color.lower()


def draws_in_ink(
    style: Style, ink: str | None, *, outside_charts: bool = False
) -> bool:
    """Whether a leaf of ``style`` is ``ink``; ``outside_charts`` leaves out the
    ``charts`` subtree, whose text paints on each chart's own canvas."""
    return ink is not None and any(
        _holds_color(value, ink)
        for name, value in style
        if name not in _RESOLUTION_CONTEXT_FIELDS
        and not (outside_charts and name == "charts")
    )


def charts_draw_in_ink(cascaded: Style, ink: str | None) -> bool:
    """Whether the cascaded ``charts`` subtree holds ``ink``, directly or by
    inheritance (``font.color``). The chart title is left out: it inherits the
    board title's ink whether or not a chart draws one, so a titled chart is
    checked on its own."""
    return ink is not None and any(
        _holds_color(value, ink) for name, value in cascaded.charts if name != "title"
    )


def _self_token_replacement(token: str, canvas: str) -> str:
    """Look up a theme-self token's replacement value.

    ``token`` is guaranteed to be a member of ``_THEME_SELF_TOKENS`` by the
    caller; raises ``ValueError`` for any unknown token so a future
    ``_THEME_SELF_TOKENS`` addition without a matching branch fails loudly
    instead of silently leaking the literal sentinel into compiled output.
    """
    if token == "theme.background":
        return canvas
    raise ValueError(f"Unknown theme-self token: {token!r}")


def _resolve_self_tokens(
    node: Any,  # type-state: explicit_any — recursive walk over heterogeneous Style nodes
    canvas: str,
) -> Any:  # type-state: explicit_any — the same node shape, substituted
    """Walk a Style subtree and substitute theme-self tokens with ``canvas``.

    ``canvas`` is the opaque canvas the board paints on (see
    ``resolve_style_and_context``), so a knockout tracks what the reader sees
    rather than the base theme's own fill.
    """
    return substitute_tokens(
        node, {t: _self_token_replacement(t, canvas) for t in _THEME_SELF_TOKENS}
    )


def substitute_tokens(
    node: Any,  # type-state: explicit_any — recursive walk over heterogeneous Style nodes
    replacements: Mapping[str, str],
    in_keyed_collection: bool = False,
) -> Any:  # type-state: explicit_any — the same node shape, substituted
    """Walk a Style subtree and replace every string in ``replacements``.

    The resolver's lookup tables and the non-color text of keyed-collection
    models are skipped, as in ``_resolve_color_tokens``.
    """
    if isinstance(node, BaseModel):
        updates: dict[str, Any] = {}
        for name, value in node:
            if isinstance(node, Style) and name in _RESOLUTION_CONTEXT_FIELDS:
                continue
            if (
                in_keyed_collection
                and isinstance(value, str)
                and name not in _COLOR_FIELD_NAMES
            ):
                continue
            new = substitute_tokens(value, replacements, in_keyed_collection)
            if new is not value:
                updates[name] = new
        return node.model_copy(update=updates) if updates else node
    if isinstance(node, str):
        return replacements.get(node, node)  # type-state: silent_fallback — non-token
    if isinstance(node, list):
        new_list = [
            substitute_tokens(item, replacements, in_keyed_collection) for item in node
        ]
        return (
            new_list
            if any(a is not b for a, b in zip(new_list, node, strict=True))
            else node
        )
    if isinstance(node, dict):
        new_dict = {
            k: substitute_tokens(v, replacements, True) for k, v in node.items()
        }
        return new_dict if any(new_dict[k] is not v for k, v in node.items()) else node
    return node


def _resolve_one_color_token(
    token: str,
    palettes: Mapping[str, str] | None,
    roles: dict[str, str] | None,
    single_series_palette: list[str] | None = None,
    categorical_palette: list[str] | None = None,
) -> str:
    """Resolve a single color token (dotted or bracket form) to hex.

    Tries the direct ``palette.slot`` path first.  If the left-hand side is not
    a known palette name the token is a role-indirected address (dotted alias
    like ``chrome.white``, or bracket stop like ``chrome[11]`` or ``category[2]``, or the
    ``single_series[N]`` list-indirected form); try ``color_from_theme()`` with
    the theme palettes/roles/single-series context.  Raises
    ``UnknownColorError`` if both paths fail.
    """
    from dbt_charts.core.compile.resolve.style.palette import (
        UnknownColorError,
        UnknownPaletteError,
        _get_index,
        color as resolve_palette_color,
        color_from_theme,
    )

    try:
        return resolve_palette_color(token)
    except (UnknownColorError, UnknownPaletteError):
        # A shipped palette that is not also a theme role can only mean
        # itself, so its own error (unknown alias, bad slot) is the real cause.
        head, dot, _ = token.partition(".")
        bound_role = palettes is not None and head in palettes
        if dot and not bound_role and head in _get_index():
            raise

    if palettes is not None:
        return color_from_theme(
            token,
            palettes=palettes,
            roles=roles,
            single_series_palette=single_series_palette,
            categorical_palette=categorical_palette,
        )

    raise UnknownColorError(
        f"color token '{token}' is not a known palette.slot address and no "
        "theme palettes context is available for role-indirection lookup"
    )


def _color_marker(node: BaseModel, name: str) -> Color | None:
    field = type(node).model_fields.get(name)
    if field is None:
        return None
    return next((m for m in field.metadata if isinstance(m, Color)), None)


def _is_role_color(
    node: BaseModel,
    name: str,
    value: object,  # type-state: object_annotation — a model field holds any type
    roles: dict[str, str] | None,
) -> bool:
    """A bare theme role name (``muted``) in a ``Color()`` field.

    Only a color field reads a bare word as a role: anywhere else it is an
    enum value or text that happens to share the name, and in a field that
    takes a column it names the column.
    """
    color = _color_marker(node, name)
    return (
        isinstance(value, str)
        and roles is not None
        and value in roles
        and color is not None
        and not color.column_ref
    )


def _unknown_color_name(
    node: BaseModel,
    name: str,
    value: object,  # type-state: object_annotation — a model field holds any type
) -> str | None:
    """The reason ``value`` is not a color, when it sits in a ``Color()`` field.

    ``None`` for a value that is fine, or a field that does not hold a color.
    """
    color = _color_marker(node, name)
    if (
        not isinstance(value, str)
        or color is None
        or color.column_ref
        or value in color.keywords
        or not is_unknown_color_name(value)
    ):
        return None
    return f"'{value}' is not a CSS color name or a palette token"


def _resolve_color_tokens(
    node: Any,
    palettes: Mapping[str, str] | None = None,
    roles: dict[str, str] | None = None,
    in_keyed_collection: bool = False,
    single_series_palette: list[str] | None = None,
    keep_self_tokens: bool = False,
    in_annotations: bool = False,
    categorical_palette: list[str] | None = None,
) -> Any:
    """Walk a Style subtree and resolve every dotted palette token to hex.

    ``keep_self_tokens`` leaves ``theme.background`` in place for
    ``_resolve_self_tokens``, and ``theme.series`` inside an ``annotations``
    subtree for annotation resolve; only the theme-load walk sets it. A
    chart-local patch has its ``theme.background`` substituted before this walk
    (``merge_chart_style``'s ``_resolve_self_tokens``), so the default only ever
    raises on ``theme.series`` outside an annotation.

    Strings that don't look like a palette token (literal hex, rgb()/rgba(),
    CSS named colors, font-family lists, etc.) pass through unchanged. Lists
    are walked element-by-element so ``charts.palette`` slots that happen to
    be tokens (rare) are also resolved.

    Dict *values* are walked too, and keys are left alone: a dict here is a
    keyed collection of style models (``TableChartStyle.columns`` is
    ``dict[str, TableColumnConfig]``, keyed by column name), never a mapping
    whose keys carry color. This branch used to be absent, on the premise that
    no color-bearing dict existed on Style — ``columns`` was added later and
    every per-column color silently stopped resolving, which is the failure
    ``test_tokens_walk_dicts.py`` pins.

    ``palettes`` and ``roles`` are extracted from the root Style at call time
    and passed through the recursion so role-indirected tokens (e.g.
    ``chrome[11]`` where ``chrome`` maps to a palette name via the theme's
    ``palettes:`` block) resolve correctly alongside direct palette.slot tokens.
    ``single_series_palette`` is caller-supplied (never extracted from a
    ``Style`` node here) for the ``single_series[N]`` form — at theme-load
    time the theme's own single-series ink is itself mid-resolution, so
    that form only resolves when a caller with an already-cascaded value
    (a board or chart style context) threads it through.
    ``categorical_palette`` is likewise caller-supplied: the board's effective
    categorical stops, which a bare ``category[N]`` indexes in place of the
    ``category`` role's bound palette. The walk withholds it from the
    ``palette``/``single_series_palette`` lists, whose own ``category[N]`` items
    name the role's palette (``palette: [category[3], category[1]]`` reorders
    the theme's colors).

    Run once at theme-load time inside ``get_theme_style()`` so cached
    themes carry hex.  Board-level patches that introduce color tokens are
    resolved by ``_resolve_tokens_on_patch`` (O(patch fields)) before the
    deep-merge, so this full-tree walk is not repeated on every cascade call.

    Also the resolver for a *chart-local* ``palette``/``single_series_palette``
    override (``resolve/style/chart_context.py`` calls this directly on the
    chart's own style patch): a literal-name + variant scalar there
    (``category-6-tonal-blue.dark``) is dispatched through ``palette()``
    (whole-list), not the generic single-color branch below -- see the
    ``_PALETTE_FIELDS`` check in the model loop.
    """
    from dbt_charts.core.compile.models.primitives import might_be_palette_role
    from dbt_charts.core.compile.models.style.theme import Style
    from dbt_charts.core.compile.resolve.style.palette import (
        UnknownColorError,
        UnknownPaletteError,
        palette_with_warning,
    )

    categorical_color_style_types = _categorical_color_style_types()

    if isinstance(node, Style):
        # Extract palettes/roles context from the root Style for this walk.
        palettes = node.palettes
        roles = node.roles
    if isinstance(node, BaseModel):
        updates: dict[str, Any] = {}
        for name, value in node:
            inner_categorical = (
                None
                if isinstance(node, categorical_color_style_types)
                and name in _PALETTE_FIELDS
                else categorical_palette
            )
            # `palettes` and `roles` are the resolver's own lookup tables, not
            # styled content: `roles` maps a role name to a token *address*
            # (`ink` -> `chrome[10]`). Resolving those would rewrite the
            # indirection table into hex and destroy the indirection — which is
            # exactly what happened when the dict branch below first landed
            # without this guard.
            if isinstance(node, Style) and name in _RESOLUTION_CONTEXT_FIELDS:
                continue
            # Inside a keyed collection, only a color-named field may claim a
            # bare string. `TableColumnConfig` is the first model the walk
            # reaches that carries free text and URLs beside its colors, and
            # `label: "U.S"` / `link: "orders.html"` match the token regex as
            # readily as `negative.text` does — routing those through it turns
            # an ordinary board into ERR-INTERNAL.
            if in_keyed_collection and isinstance(value, str):
                if name not in _COLOR_FIELD_NAMES:
                    continue
            # `CategoricalColorStyle.palette`/`.single_series_palette` name a
            # whole list, not a single color -- the generic string branch
            # below dispatches any dotted/bracket-shaped string to
            # `_resolve_one_color_token` (`color_from_theme`, single-color),
            # which is wrong here: a literal-name + variant scalar
            # (`category-6-tonal-blue.dark`) matches the same shape a role
            # token does, and resolves as an unbound theme role instead of a
            # palette name -- ERR-INTERNAL. `palette_with_warning()` is the
            # whole-list resolver these two fields need -- not bare
            # `palette()`: it also reports whether *value* is a known
            # anti-pattern name (`RdYlGn`, and its shorthand forms
            # `RdYlGn:5`/`RdYlGn_r` -- stripped the same way
            # `_parse_palette_reference` does before the `PALETTE_WARN_RECOMMENDATIONS`
            # check, so a shorthand form is caught exactly like the bare
            # name is), in which case the literal string is left as-is:
            # `chart_context.py`'s own detector re-derives
            # `warned_palette` from exactly this string, later, and
            # needs it to still be one -- a resolved list here would read as
            # "not warned" and silently drop WARN-PALETTE-UNSUPPORTED.
            # Scoped to this one model by isinstance, not by field name
            # alone: `ScaleTargetConfig.palette` is a same-named,
            # differently-shaped field where a Vega scheme name is legal --
            # the skip below keeps it out of every resolver on this walk.
            if (
                isinstance(node, categorical_color_style_types)
                and name in _PALETTE_FIELDS
                and isinstance(value, str)
            ):
                try:
                    stops, requested = palette_with_warning(value)
                except UnknownPaletteError:
                    if not might_be_palette_role(value):
                        raise
                    # A theme's own default (`palette: category`) is a role
                    # reference, not a literal name -- unresolvable here
                    # (the theme's own `palettes:` map is not what this
                    # walk has). `expand_palette_refs`
                    # (`config.py::get_theme_style`, right after this walk)
                    # substitutes the role and expands the result; nothing
                    # downstream sees a bare role name.
                    continue
                if requested is not None:
                    continue
                # `stops` (the resolved list) can never equal `value` (the
                # string it was resolved from) -- always a change, unlike
                # the generic `is not value` check below.
                updates[name] = stops
                continue
            # Every other `palette` string is a *name* for a whole list --
            # `ScaleTargetConfig.palette` on a gradient/scale slot, which
            # `bake_scale_target_stops` resolves at channel time and which
            # may legally be a Vega scheme name (`blues`) no palette
            # resolver knows. Never a color token: `is_color_token` matches
            # a `name.variant` scalar (`vivid-10.dark`, authored or written
            # by the in-memory migration) by shape alone, and routing it to
            # the single-color path below reads `vivid-10` as an unbound
            # theme role -- ERR-INTERNAL at render. Skipped by field name,
            # as `_walk` does, so the name reaches the bake untouched.
            if name in _PALETTE_FIELDS and isinstance(value, str):
                continue
            if _is_role_color(node, name, value, roles):
                updates[name] = _resolve_one_color_token(
                    value, palettes, roles, single_series_palette, categorical_palette
                )
                continue
            if reason := _unknown_color_name(node, name, value):
                raise UnknownColorError(f"{name}: {reason}")
            new = _resolve_color_tokens(
                value,
                palettes,
                roles,
                in_keyed_collection,
                single_series_palette,
                keep_self_tokens,
                in_annotations or name == _ANNOTATIONS_FIELD,
                inner_categorical,
            )
            if new is not value:
                updates[name] = new
        return node.model_copy(update=updates) if updates else node
    if isinstance(node, str):
        if keep_self_tokens and _is_kept_token(node, in_annotations):
            return node
        if is_color_token(node):
            return _resolve_one_color_token(
                node, palettes, roles, single_series_palette, categorical_palette
            )
        return node
    if isinstance(node, list):
        new_list = [
            _resolve_color_tokens(
                item,
                palettes,
                roles,
                in_keyed_collection,
                single_series_palette,
                keep_self_tokens,
                in_annotations,
                categorical_palette,
            )
            for item in node
        ]
        return (
            new_list
            if any(a is not b for a, b in zip(new_list, node, strict=True))
            else node
        )
    if isinstance(node, dict):
        # Values only, and unconditionally: a dict key here is not a field name
        # to filter on. `SparkConfig.thresholds` is `dict[int | float, str]` —
        # numeric keys, *color* values — so testing the key against the
        # color-field names would skip every threshold color and leak it into
        # the SVG as `fill="negative.text"`. The name-based guard belongs on the
        # model branch above, where a name is what the walk actually has.
        new_dict = {
            k: _resolve_color_tokens(
                v,
                palettes,
                roles,
                True,
                single_series_palette,
                keep_self_tokens,
                in_annotations,
                categorical_palette,
            )
            for k, v in node.items()
        }
        return new_dict if any(new_dict[k] is not v for k, v in node.items()) else node
    return node


_EMOJI_MODE_TO_FAMILY: dict[str, str] = {
    "monochrome": NOTO_EMOJI_FONT_FAMILY,
}


def insert_emoji_family(family: str, emoji_family: str) -> str:
    """Insert ``emoji_family`` after the primary font in a CSS font-family stack.

    Idempotent: no-op if ``emoji_family`` is already present. Public so callers in
    typography.py / sizing.py / render can append an emoji family to a raw
    family string without the full resolve_style() cascade walk.
    """
    if emoji_family in family:
        return family
    # Assumes commas are CSS font-family stack separators, not quoted name characters.
    first_comma = family.find(",")
    if first_comma == -1:
        return f"{family}, '{emoji_family}'"
    return f"{family[:first_comma]}, '{emoji_family}'{family[first_comma:]}"


def apply_emoji_to_family(
    raw: str,
    emoji_mode: str,
) -> str:
    """Conditionally insert the appropriate emoji family into a font-family stack.

    Maps ``emoji_mode`` to a bundled emoji font family name and inserts it.
    Returns ``raw`` unchanged for ``system-default`` and ``disabled``.
    """
    emoji_family = _EMOJI_MODE_TO_FAMILY.get(emoji_mode)
    if emoji_family is None:
        return raw
    return insert_emoji_family(raw, emoji_family)


def _append_emoji_family(node: Any, emoji_family: str) -> Any:
    """Walk a style subtree and append ``emoji_family`` to every non-None font family.

    Mirrors _resolve_color_tokens in structure: walks BaseModel trees, lists and
    dict values recursively (``style.fonts`` and a table's ``columns`` hold fonts
    in dicts), returning a patched copy only when a field actually changes.
    """
    if isinstance(node, FONT_SLOT_TYPES):
        if node.family is not None and node.family != AUTO:
            new_family = insert_emoji_family(node.family, emoji_family)
            if new_family != node.family:
                return node.model_copy(update={"family": new_family})
        return node
    if isinstance(node, BaseModel):
        updates: dict[str, Any] = {}
        for name, value in node:
            new = _append_emoji_family(value, emoji_family)
            if new is not value:
                updates[name] = new
        return node.model_copy(update=updates) if updates else node
    if isinstance(node, list):
        new_list = [_append_emoji_family(v, emoji_family) for v in node]
        return (
            new_list
            if any(a is not b for a, b in zip(new_list, node, strict=True))
            else node
        )
    if isinstance(node, dict):
        new_dict = {k: _append_emoji_family(v, emoji_family) for k, v in node.items()}
        return new_dict if any(new_dict[k] is not v for k, v in node.items()) else node
    return node


def _categorical_color_style_types() -> tuple[type[BaseModel], ...]:
    from dbt_charts.core.compile.models.factories import build_patch_model
    from dbt_charts.core.compile.models.primitives import CategoricalColorStyle

    # build_patch_model is @cache'd: a dict lookup, not a fresh synthesis.
    return (CategoricalColorStyle, build_patch_model(CategoricalColorStyle))


def _authored_categorical_stops(
    patch: Any,  # type-state: explicit_any — a StylePatch whose all-Optional chain is walked
    palettes: Mapping[str, str],
    roles: dict[str, str],
    single_series_palette: list[str] | None,
) -> list[str] | None:
    """The stops of the categorical palette ``patch`` authors, else ``None``.

    What a bare ``category[N]`` indexes: the board's own palette (a name or an
    inline list) beats the ``category`` role's, which is the board's palette
    only while none is authored. A list's items resolve as tokens against the
    role, never against itself; the canvas token stays for the board's canvas.
    """
    charts = patch.charts
    color = None if charts is None else charts.color
    categorical = None if color is None else color.categorical
    authored = None if categorical is None else categorical.palette
    if authored is None:
        return None
    if isinstance(authored, str):
        from dbt_charts.core.compile.errors import CompilationError

        # A name with no stops fails the palette's own validation, which names
        # the field; a token cannot index it either way.
        try:
            stops = _resolve_palette_leaf(
                authored, "style.charts.color.categorical.palette", palettes, False
            )
        except CompilationError:
            return None
        assert isinstance(stops, list)
        return stops
    return [
        _resolve_one_color_token(item, palettes, roles, single_series_palette)
        if is_color_token(item) and not _is_kept_token(item, False)
        else item
        for item in authored
    ]


def _resolve_tokens_on_patch(patch: Any, base: Style) -> Any:
    """Resolve color tokens and theme-self tokens within a patch object.

    Patches are all-Optional; only non-None fields carry authored values.
    Walks only the non-None fields so the cost is O(patch fields), not O(full
    Style tree).  Returns the patch unchanged when no tokens are present.

    ``base`` is the token-resolved Style coming from ``get_theme_style``; its
    ``palettes``, ``roles``, and ``background`` fields supply the resolution
    context.  Theme-self tokens (``theme.background``) stay in place for
    ``_resolve_self_tokens`` to substitute after the merge, except a patch's own
    root ``background``, which takes the base's value rather than creating a
    circular reference.
    ``single_series_palette`` comes off ``base.charts.color.categorical``,
    already resolved to hex at this point, for the ``single_series[N]`` form.
    """
    from dbt_charts.core.compile.errors import CompilationError
    from dbt_charts.core.compile.resolve.style.palette import UnknownColorError
    from dbt_charts.core.diagnostics.codes_compile import ERR_COLOR_TOKEN

    palettes = base.palettes
    # The patch's own roles override the theme's: a board that sets `roles.ink`
    # draws every `ink` leaf of its own style in it.
    roles = base.roles
    if patch.roles:
        assert roles is not None
        roles = {**roles, **patch.roles}
    authored_single_series = (
        base.charts.color.categorical.single_series_palette
        if base.charts.color.categorical is not None
        else None
    )
    # A list is the resolved ink list `single_series[N]` indexes; a bare string
    # names a palette, which the token does not read.
    single_series_palette = (
        authored_single_series if isinstance(authored_single_series, list) else None
    )
    # The theme seeds both maps (see `_with_rebinds`).
    assert palettes is not None and roles is not None
    categorical_palette = _authored_categorical_stops(
        patch, palettes, roles, single_series_palette
    )
    categorical_style_types = _categorical_color_style_types()

    def _walk(
        node: Any,  # type-state: explicit_any — any Style patch node: model, list, dict, or leaf
        path: str,
        in_keyed_collection: bool = False,
        in_annotations: bool = False,
        category: list[str] | None = categorical_palette,
    ) -> Any:  # type-state: explicit_any — returns the same node shape it was given
        if isinstance(node, CategoryColorBinding):
            return node.model_copy(
                update={
                    "values": {
                        value: _walk(
                            color, f"{path}.{value}", in_annotations=in_annotations
                        )
                        for value, color in node.values.items()
                    }
                }
            )
        if isinstance(node, BaseModel):
            updates: dict[str, Any] = {}
            for name, value in node:
                if value is None:
                    continue
                if node is patch and name in _RESOLUTION_CONTEXT_FIELDS:
                    continue
                inner_category = (
                    None
                    if isinstance(node, categorical_style_types)
                    and name in _PALETTE_FIELDS
                    else category
                )
                if (
                    in_keyed_collection
                    and isinstance(value, str)
                    and name not in _COLOR_FIELD_NAMES
                ):
                    continue
                # `palette`/`single_series_palette`'s *string* form names the
                # whole list (a family name or, now, a role + trailing
                # variant like `category.dark`) -- `expand_palette_refs`
                # resolves that once `style.palettes` is final, later. Left
                # unskipped, this generic walk sees a 2-segment dotted
                # string, `is_color_token` matches it (indistinguishable in
                # shape from a single-color `role.alias` token), and it
                # dispatches to `color_from_theme` -- wrong for this field,
                # and `ERR-INTERNAL` at render when the role has no `roles:`
                # shortcut of its own name. A *list* value (per-item scalar
                # tokens, e.g. `[category.blue, "#fff"]`) still walks below.
                if name in _PALETTE_FIELDS and isinstance(value, str):
                    continue
                if _is_role_color(node, name, value, roles):
                    updates[name] = _resolve_one_color_token(
                        value, palettes, roles, single_series_palette, category
                    )
                    continue
                if reason := _unknown_color_name(node, name, value):
                    raise CompilationError.from_code(
                        ERR_COLOR_TOKEN, scope=f"{path}.{name}", reason=reason
                    )
                new = _walk(
                    value,
                    f"{path}.{name}",
                    in_keyed_collection,
                    in_annotations or name == _ANNOTATIONS_FIELD,
                    inner_category,
                )
                if node is patch and name == "background" and new in _THEME_SELF_TOKENS:
                    new = _self_token_replacement(new, base.background)
                if new is not value:
                    updates[name] = new
            return node.model_copy(update=updates) if updates else node
        if isinstance(node, str):
            if _is_kept_token(node, in_annotations):
                return node
            if is_color_token(node):
                try:
                    return _resolve_one_color_token(
                        node, palettes, roles, single_series_palette, category
                    )
                except UnknownColorError as exc:
                    # No field_path: the patch may come from another file.
                    raise CompilationError.from_code(
                        ERR_COLOR_TOKEN, scope=f"{path} ({node})", reason=str(exc)
                    ) from exc
            return node
        if isinstance(node, list):
            new_list = [
                _walk(
                    item, f"{path}.{i}", in_keyed_collection, in_annotations, category
                )
                for i, item in enumerate(node)
            ]
            return (
                new_list
                if any(a is not b for a, b in zip(new_list, node, strict=True))
                else node
            )
        if isinstance(node, dict):
            return {
                key: _walk(value, f"{path}.{key}", True, in_annotations, category)
                for key, value in node.items()
            }
        return node

    return _walk(patch, "style")


__all__ = [
    "board_ink",
    "charts_draw_in_ink",
    "draws_in_ink",
    "expand_palette_refs",
    "apply_emoji_to_family",
    "insert_emoji_family",
    "_EMOJI_MODE_TO_FAMILY",
    "_append_emoji_family",
    "_resolve_color_tokens",
    "SERIES_COLOR_TOKEN",
    "_resolve_self_tokens",
    "substitute_tokens",
    "_resolve_tokens_on_patch",
]


# Field names holding an authored palette name. A theme may write a *role*
# (`category`) instead of a palette file name; the role map is not final until
# the extends chain has merged, so substitution happens here, right after it is.
_PALETTE_FIELDS = frozenset({"palette", "single_series_palette"})

# Subtrees whose palette name is baked downstream rather than expanded here, so
# the name has to survive: a gradient's stops are carved at resolve (against the
# consumer's surface and ink), and a chart channel scale's likewise.
_NAME_ONLY_FIELDS = frozenset({"gradient", "scale"})


def _unknown_palette(
    ref: str, authored: str, field: str, palettes: Mapping[str, str]
) -> Exception:
    """Build the ERR-PALETTE-UNKNOWN error for an unresolvable palette name.

    ``ref`` is the palette the lookup failed on; ``authored`` is what the author
    wrote, which differs when a role was substituted.
    """
    from dbt_charts.core.compile.errors import CompilationError
    from dbt_charts.core.compile.resolve.style.palette import list_palettes
    from dbt_charts.core.diagnostics.codes_compile import ERR_PALETTE_UNKNOWN

    return CompilationError.from_code(
        ERR_PALETTE_UNKNOWN,
        name=ref,
        authored=authored,
        field_path=field,
        available=sorted({*palettes, *list_palettes()}),
    )


def _unusable_palette(authored: str, field: str, reason: Exception) -> Exception:
    """Build the ERR-PALETTE-UNUSABLE error carrying the resolver's own message."""
    from dbt_charts.core.compile.errors import CompilationError
    from dbt_charts.core.diagnostics.codes_compile import ERR_PALETTE_UNUSABLE

    return CompilationError.from_code(
        ERR_PALETTE_UNUSABLE, authored=authored, field_path=field, reason=str(reason)
    )


def _stops(value: str, ref: str, field: str, palettes: Mapping[str, str]) -> list[str]:
    """Resolve ``ref`` to stops, reporting any resolver failure as a diagnostic."""
    from dbt_charts.core.compile.resolve.style.palette import (
        UnknownPaletteError,
        palette as resolve_palette,
    )

    try:
        return resolve_palette(ref)
    except UnknownPaletteError as e:
        raise _unknown_palette(ref, value, field, palettes) from e
    except ValueError as e:
        # Every other resolver failure subclasses ValueError — an over-request,
        # a tone, a surface it cannot carve. Letting one escape becomes
        # ERR-INTERNAL, which AGENTS.md classes as a defect tier.
        raise _unusable_palette(value, field, e) from e


def _check_resolvable(
    value: str, ref: str, field: str, palettes: Mapping[str, str]
) -> None:
    """Raise if ``ref`` names nothing, without expanding it."""
    _stops(value, ref, field, palettes)


def _resolve_palette_leaf(
    value: str, field: str, palettes: Mapping[str, str], name_only: bool
) -> str | list[str]:
    """Resolve one `palette`/`single_series_palette` leaf found by either
    walk branch below: substitute a role, then check or expand the result.

    Shared so the dict branch (a raw ``Any``-typed field — KPI
    ``background``'s ``{column, scale}`` channel spec — never becomes a
    pydantic model, so its ``palette`` key needs the same treatment a model
    field gets) does not duplicate the model branch's substitute/check/expand
    logic.
    """
    from dbt_charts.core.compile.models.schema_names import VEGA_SCHEME_NAMES
    from dbt_charts.core.compile.resolve.style.palette import resolve_palette_ref

    try:
        ref = resolve_palette_ref(value, palettes)
    except ValueError as e:  # malformed :N/_r shorthand
        raise _unusable_palette(value, field, e) from e
    # A gradient keeps its *name*: `bake_scale_target_stops` bakes it later,
    # and a Vega scheme is forwarded to Vega-Lite by name and has no stops at
    # all. Expanding either here would change what render receives — but the
    # name is still checked, or a typo in a gradient would sail past compile
    # and land as ERR-INTERNAL at render.
    # The scheme bypass belongs to name-only slots alone. A categorical field
    # can never carry a scheme: nothing expands it, so the literal reaches
    # the SVG as fill="viridis".
    if name_only:
        if ref not in VEGA_SCHEME_NAMES:
            _check_resolvable(value, ref, field, palettes)
        return ref if ref != value else value
    return _stops(value, ref, field, palettes)


def expand_palette_refs(
    node: Any,  # type-state: explicit_any — generic recursive walk over a heterogeneous Pydantic-model/dict/list/scalar style tree
    palettes: Mapping[str, str] | None = None,
    name_only: bool = False,
    path: str = "",
) -> Any:
    """Substitute theme palette roles and expand every palette name to stops.

    Runs immediately after the theme cascade, where ``style.palettes`` is final
    and every consumer downstream is still expecting the ``list[str]`` it has
    always received. That keeps role support to one pass: no resolve-stage seam
    has to know a name might be a role, and the model validator's own
    unknown-name error stays exactly where it was.

    A name that is neither a role nor a shipped palette raises
    ``ERR-PALETTE-UNKNOWN`` here — the first point at which the two can be told
    apart, and the reason the model validator defers an unresolvable name
    instead of rejecting it.

    ``path`` accumulates the authored field path as the walk descends (a
    caller seeds it with the root it started from, e.g. ``"style"`` or
    ``f"charts.{chart.id}.style"``), so a diagnostic raised deep in the tree
    names the real field an author could look up, not just the bare leaf
    name every recursive call shares (``"palette"``).
    """
    from dbt_charts.core.compile.models.style.theme import Style

    if isinstance(node, Style):
        palettes = node.palettes
    if palettes is None:
        return node
    if isinstance(node, BaseModel):
        updates: dict[str, Any] = {}
        for name, value in node:
            # `palettes`/`roles` are the resolver's own lookup tables, not
            # styled content (mirrors `_resolve_color_tokens`'s same guard).
            # No shipped theme binds a role named "palette" or
            # "single_series_palette" today, so this guards a shape nothing
            # currently exercises — without it, the key-aware dict branch
            # below would treat such a role as a leaf to resolve, corrupting
            # the table it is itself part of.
            if isinstance(node, Style) and name in _RESOLUTION_CONTEXT_FIELDS:
                continue
            # `style.pattern.palette` names a pattern palette, which
            # `resolve_pattern` resolves; it is no color source.
            if name == "pattern":
                continue
            child_path = f"{path}.{name}" if path else name
            if name in _PALETTE_FIELDS and isinstance(value, str):
                new_value = _resolve_palette_leaf(
                    value, child_path, palettes, name_only
                )
            else:
                new_value = expand_palette_refs(
                    value,
                    palettes,
                    name_only or name in _NAME_ONLY_FIELDS,
                    child_path,
                )
            if new_value is not value:
                updates[name] = new_value
        return node.model_copy(update=updates) if updates else node
    if isinstance(node, dict):
        # Table column scales live in a dict keyed by column name
        # (`charts.table.columns`), reached via the model branch above once
        # traversal hits the column's own typed model. A raw `Any`-typed dict
        # (KPI `background`'s `{column, scale}` channel spec) never becomes a
        # model, so this branch is key-aware too — the same `_PALETTE_FIELDS`
        # check the model branch runs on field names, run here on dict keys.
        new_map = {}
        changed = False
        for k, v in node.items():
            child_path = f"{path}.{k}" if path else k
            if k in _PALETTE_FIELDS and isinstance(v, str):
                new_v = _resolve_palette_leaf(v, child_path, palettes, name_only)
            else:
                new_v = expand_palette_refs(
                    v, palettes, name_only or k in _NAME_ONLY_FIELDS, child_path
                )
            new_map[k] = new_v
            changed = changed or new_v is not v
        return new_map if changed else node
    if isinstance(node, list):
        new_list = [
            expand_palette_refs(item, palettes, name_only, path) for item in node
        ]
        return (
            new_list
            if any(a is not b for a, b in zip(new_list, node, strict=True))
            else node
        )
    return node
