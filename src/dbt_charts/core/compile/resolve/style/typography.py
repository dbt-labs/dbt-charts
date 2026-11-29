"""dbt charts typographic system: title size, weight, and family resolution.

Two title roles, two ramps
--------------------------

``style.fonts.heading.sizes`` is the canonical H1-H6 ramp;
``style.fonts.section.sizes`` (H2 first) sizes section titles only.

  1. **Semantic headings** — board titles, section titles, Markdown headings.
     They are sized by **semantic level** (``board.level`` or the authored
     Markdown level): a section title (level >= 2, no authored
     ``style.title.level``) reads the section ramp, every other one the H
     ramp. ``board_title_spec`` and the mdsvg path own this role.

  2. **Object labels** — chart, table, and spark titles. They pick an H slot
     by **outer card width tier alone**. Board nesting does not affect the
     result. ``chart_title_spec`` owns this role.

Object titles use this fixed mapping (preserving the existing tier ladder):

  tiny    (< 352.5px):              H5  / theme compact weight
  narrow  (352.5px to < 540.5px):   H3  / weight from config
  medium  (540.5px to < 1104.5px):  H2  / weight from config
  wide    (>= 1104.5px):            H2  / weight from config

Internally the mapping uses theme YAML's ``style.title.width_offsets.*``
added to a fixed object-title anchor of 2, so a theme can shift the ladder
without changing engine code.

Font family rules (theme-driven; values below are per-theme):
- Tiny + narrow object titles resolve to ``style.font.family`` (the body
  family). On every shipped theme that's a sans family.
- Medium + wide object titles resolve to ``style.title.font.family`` (the
  title-slot family) - sans on ``stark``, ``vivid`` and ``neon``, serif on
  ``clarity`` and ``paper``.
- ``use_title_family=True`` forces the theme's title stack at any width
  (used for prose-tagged titles, whatever width tier they land in).

Board/section titles are **purely semantic**: their size depends only on
``board.level`` (or an explicit ``style.title.level`` override). Width tiers
never apply — a board title in a narrow column stays the same pixel size as
the same-level board title in a wide column.

Chart labels (axis, legend, tick) are separately themed - not controlled here.

Usage::

    from dbt_charts.core.compile.resolve.style.typography import chart_title_spec, board_title_spec

    # Object title (chart/table/spark) - width-only, no board level input
    font_size, weight, family = chart_title_spec(
        width, resolved_chart_style=resolved_style.charts
    )

    # Semantic board title - level-only, no width input
    font_size, weight = board_title_spec(level=board_level)
"""

from __future__ import annotations

from typing import TYPE_CHECKING

from dbt_charts.core.compile.models.markers import AUTO
from dbt_charts.core.compile.models.primitives import WidthTier
from dbt_charts.core.compile.models.style.theme.board import TitleStyle
from dbt_charts.core.compile.resolve.style.inherit_resolver import settled
from dbt_charts.core.diagnostics.base import DbtChartsError

if TYPE_CHECKING:
    from dbt_charts.core.compile.models.chart.normalized import Chart
    from dbt_charts.core.compile.models.primitives import ResolvedFontStyle
    from dbt_charts.core.compile.models.style.context import ChartStyleContext
    from dbt_charts.core.compile.models.style.resolved import ResolvedStyle

# ---------------------------------------------------------------------------
# Pixel-width thresholds that separate the four width tiers.
#
# These are column-grid geometry, not user preference. They are also absolute:
# a card of a given pixel width gets the same label treatment on every board,
# because an object's label belongs to the object, not to the board's outline.
# The grid below is a single REFERENCE — the shipped default board — used to
# derive the thresholds once. It is never recomputed per board; doing so would
# give two same-sized cards different labels on differently-sized boards.
#
# Each boundary sits half a column below a design line:
#
#   tiny   — narrower than a third of the board   (line:  8 of 24 cols)
#   narrow — narrower than half the board         (line: 12 of 24 cols)
#   wide   — essentially the full board           (line: 24 of 24 cols)
#
# The half-column offset is gap tolerance, not slack: a card spanning exactly
# half the grid measures a few px under half once card_gap is deducted, and has
# to still count as sitting on the line.
#
# Keep the exact products. With an odd-pixel column unit, half-column boundaries
# land on .5px, matching the fractional widths the layout engine can emit.
#
# If the default board's geometry changes, re-derive from the new column unit —
# do not hand-pick pixel values. Rationale, the two title roles, and the
# procedure: docs/guides/typographic-tiers.md
#
# Level offsets for each tier live in theme YAML under style.title.width_offsets.*.
# ---------------------------------------------------------------------------

_REFERENCE_CONTENT_WIDTH: float = 1128.0  # 1200px board − 2 × 36px margin
_GRID_COLUMNS: int = 24
_COLUMN_UNIT: float = _REFERENCE_CONTENT_WIDTH / _GRID_COLUMNS  # 47.0px

_TINY_MAX: float = 7.5 * _COLUMN_UNIT  # 352.5px — below a third
_NARROW_MAX: float = 11.5 * _COLUMN_UNIT  # 540.5px — below a half
_WIDE_MIN: float = 23.5 * _COLUMN_UNIT  # 1104.5px — essentially full width
# 540.5px to < 1104.5px → medium


def _coerce_weight(raw: str | float | int) -> int | str:
    """Return a CSS-valid font-weight value from FontStyle.weight.

    FontStyle.weight is ``str | float | None``.  SVG and CSS both accept
    numeric weights (int) and keyword weights (``"bold"``, ``"normal"``).
    Cast numeric values to int so SVG emits ``font-weight="500"`` not
    ``font-weight="500.0"``; leave string keywords unchanged.
    """
    if isinstance(raw, str):
        return raw
    return int(raw)


def width_tier(width: float) -> WidthTier:
    """Classify a card's pixel width in the shared four-tier ladder."""
    if width >= _WIDE_MIN:
        return "wide"
    if width >= _NARROW_MAX:
        return "medium"
    if width >= _TINY_MAX:
        return "narrow"
    return "tiny"


def _width_offset(width: float, chart_style_context: ChartStyleContext) -> int:
    """Return the additive level offset for a card at the given pixel width.

    Reads ``title.width_offsets`` from the active resolved style so board-local
    theme overrides flow through. Width breakpoints are engine constants
    (``_TINY_MAX``, ``_NARROW_MAX``, ``_WIDE_MIN``).

    Args:
        width: Pixel width of the card/chart.
        resolved_chart_style: Active ``ChartStyleContext`` for the board.

    Returns:
        Integer offset to add to the base heading level before indexing ``sizes``.
    """
    wo = chart_style_context.title.width_offsets
    tier = width_tier(width)
    if tier == "wide":
        return wo.wide
    if tier == "medium":
        return wo.medium
    if tier == "narrow":
        return wo.narrow
    return wo.tiny


# Anchor level for object titles before adding the width-tier offset.
# Combined with the theme's default width_offsets (tiny:+3, narrow:+1,
# medium:0, wide:0) this yields tiny->H5, narrow->H3, medium->H2, wide->H2.
# Object titles do NOT incorporate board.level - that is the whole point of
# the chart/table/spark vs board-title split.
_OBJECT_TITLE_ANCHOR_LEVEL: int = 2


def chart_title_spec(
    width: float,
    *,
    chart_style_context: ChartStyleContext,
    use_title_family: bool | None = None,
) -> tuple[int, int | str, str]:
    """Return ``(font_size, font_weight, font_family)`` for an object title.

    Used by chart, table, and spark renderers. The title picks an H-slot
    from ``style.fonts.heading.sizes`` by outer card width tier alone - board nesting
    does not affect the result.

    Reads from the *active* resolved style passed in - not from the global
    theme default, so board-local and chart-local style patches flow through.
    The resolved style has emoji families already baked into every
    ``FontStyle.family`` by ``resolve_style``'s ``_append_emoji_family`` pass.

    H-slot mapping (with default theme width_offsets): see the tier table in the
    module docstring. Deliberately not repeated here — the boundaries are derived
    from the board's column grid and move whenever it does, so a second copy of
    the pixel values is a copy that goes stale.

    Family resolution by width tier:
    - tiny + narrow -> ``resolved_chart_style.font_family`` (body family - sans
      on every shipped theme)
    - medium + wide -> ``resolved_chart_style.title.font.family`` (title-slot
      family - sans on ``stark``, ``vivid`` and ``neon``, serif on ``clarity``
      and ``paper``), falling back
      to the body family when the title slot is unset.

    An authored ``title.font.weight`` wins at every tier; an ``auto`` one is
    ``resolved_chart_style.title.compact_weight`` at tiny width and the board
    title's weight at every other tier.

    Args:
        width:  Outer pixel width of the chart card. Must be the same width
            basis at every call site (chart/table/spark) - otherwise adjacent
            objects can land in different tiers and disagree on title size.
        resolved_chart_style:  Active ``ChartStyleContext`` for the board.
            Produced upstream by ``resolve_style(board_style).charts``.
        use_title_family:  ``True`` forces the title-slot family even on
            narrow/tiny cards (so prose-tagged titles use the theme's title
            family at every width). ``False`` forces the body family at every
            width. ``None`` uses the width default (title-slot family at
            medium/wide, body family at narrow/tiny).

    Returns:
        ``(font_size_px, css_font_weight, css_font_family_string)``
    """
    font = chart_style_context.title.font
    board_font = chart_style_context.cascaded.title.font
    tier = width_tier(width)

    if font.size == AUTO:
        sizes = chart_style_context.heading_sizes
        offset = _width_offset(width, chart_style_context)
        effective_level = max(1, min(_OBJECT_TITLE_ANCHOR_LEVEL + offset, len(sizes)))
        font_size = int(sizes[effective_level - 1])
    else:
        font_size = int(settled(font.size))

    if font.weight == AUTO:
        weight = _coerce_weight(
            chart_style_context.title.compact_weight
            if tier == "tiny"
            else settled(board_font.weight)
        )
    else:
        weight = _coerce_weight(settled(font.weight))

    body = settled(chart_style_context.font_family)
    if font.family == AUTO:
        pick_title = (
            (tier in ("medium", "wide"))
            if use_title_family is None
            else use_title_family
        )
        family = (board_font.family or body) if pick_title else body
    else:
        family = settled(font.family)
    return font_size, weight, family


def title_fonts_by_tier(
    chart_style_context: ChartStyleContext,
) -> dict[WidthTier, ResolvedFontStyle]:
    """The chart title font of every card-width tier, for a title drawn with no chart.

    A tier's font does not depend on the width inside it, so one width per tier
    (its lower bound) stands for all of them.
    """
    lower_bounds: dict[WidthTier, float] = {
        "tiny": 0.0,
        "narrow": _TINY_MAX,
        "medium": _NARROW_MAX,
        "wide": _WIDE_MIN,
    }
    return {
        tier: resolve_title_font(chart_style_context, width)
        for tier, width in lower_bounds.items()
    }


def own_title_fonts(
    chart_style_context: ChartStyleContext, chart: Chart
) -> dict[WidthTier, ResolvedFontStyle]:
    """The tier fonts a chart's title takes, its own ``style.title.font`` merged.

    A callout or KPI has no chart title: its ``style.title`` is its own text
    element, which does not merge into the chart title cascade, so it takes the
    board's tier fonts. A chart whose own style does not merge is the failure
    being reported and takes them too.
    """
    if chart.type in ("callout", "kpi"):
        return title_fonts_by_tier(chart_style_context)
    from dbt_charts.core.compile.resolve.style.chart_context import (  # noqa: PLC0415
        build_chart_style_context,
    )
    from dbt_charts.core.compile.resolve.style.fonts import (  # noqa: PLC0415
        expand_chart_fonts,
    )

    try:
        local = build_chart_style_context(
            chart_style_context,
            expand_chart_fonts(chart, chart.id, chart_style_context),
        )
    except (DbtChartsError, ValueError):
        local = chart_style_context
    return title_fonts_by_tier(local)


def concrete_title_style(chart_style_context: ChartStyleContext) -> TitleStyle:
    """The chart's title style as a plain ``TitleStyle``, each ``auto`` font
    leaf replaced by the board title's value, for consumers that read a single
    concrete font. ``size`` has no board value (the painted size is
    ``resolve_title_font``'s), so it is left out."""
    title = chart_style_context.title
    board_font = chart_style_context.cascaded.title.font
    leaves = {
        name: getattr(board_font, name)
        for name in ("weight", "family")
        if getattr(title.font, name) == AUTO
    }
    font = title.font.model_dump(exclude={"size"})
    return TitleStyle.model_validate({**title.model_dump(), "font": {**font, **leaves}})


def resolve_title_font(
    chart_style_context: ChartStyleContext,
    width: float,
) -> ResolvedFontStyle:
    """Return a fully-resolved ResolvedFontStyle for an object title at the given width.

    Delegates size/weight/family to chart_title_spec; reads the remaining font
    fields (color, style, decoration, case, line_height) from the cascade-populated
    charts.title.font slot. ``chart_style_context`` must be the chart-local one so
    a chart's own ``style.title.font`` is already merged in.
    """
    from dbt_charts.core.compile.models.primitives import ResolvedFontStyle
    from dbt_charts.core.fonts import font_is_tabular

    font_size, weight, family = chart_title_spec(
        width, chart_style_context=chart_style_context
    )
    tf = chart_style_context.title.font
    return ResolvedFontStyle(
        family=family,
        color=settled(tf.color),
        size=font_size,
        weight=weight,
        style=settled(tf.style),
        decoration=settled(tf.decoration),
        case=settled(tf.case),
        line_height=settled(tf.line_height),
        tabular_figures=font_is_tabular(family),
    )


def board_title_spec(
    *,
    level: int,
    resolved_style: ResolvedStyle | None = None,
) -> tuple[int, int | str]:
    """Return ``(font_size, font_weight)`` for a board/page title.

    Board titles are **semantic headings**: the rendered size depends only
    on ``board.level`` (or an authored ``style.title.level`` override).
    Width tiers do not apply — a narrow column does not shrink a board title.
    See ``chart_title_spec`` for the width-responsive object-title path.

    The root title (level 1) and any title with an authored
    ``style.title.level`` index ``style.fonts.heading.sizes``; every other
    nested (section) title indexes ``style.fonts.section.sizes`` (H2 first).

    Args:
        level: Heading level for this board title (``board.level``).
        resolved_style: Optional resolved board style whose title typography
            should override global config.

    Returns:
        ``(font_size_px, css_font_weight)``
    """
    from dbt_charts.core.compile.config import get_theme_style
    from dbt_charts.core.compile.resolve.style.board import resolve_style

    if resolved_style is None:
        resolved_style = resolve_style(get_theme_style())
    title_style = resolved_style.title
    defaults = resolved_style.chart_defaults
    if level >= 2 and not isinstance(title_style.level, int):
        sections = defaults.section_sizes
        font_size = int(sections[min(level, len(sections) + 1) - 2])
    else:
        sizes = defaults.heading_sizes
        effective_level = max(1, min(level, len(sizes)))
        font_size = int(sizes[effective_level - 1])

    weight = _coerce_weight(settled(title_style.font.weight))
    return font_size, weight


def board_title_markdown(
    title: str,
    *,
    level: int = 1,
    resolved_style: ResolvedStyle | None = None,
) -> tuple[str, float, int | str]:
    """Return ``(markdown, h1_size, font_weight)`` for a board title.

    Formats the title as an h1 heading (``# title``). Callers pass ``h1_size``
    to ``get_compact_style(h1_size=…)`` so the h1 renders at the exact pixel
    size, and ``font_weight`` to ``heading_font_weight`` so the dbt charts weight tier
    is applied. The pixel size comes from ``board_title_spec``, by semantic level;
    width does not enter.

    Args:
        title: Title text (Jinja already resolved by the caller).
        level: Heading level for this board's title (``board.level``; default 1
               for root boards).

    Returns:
        ``(markdown_string, h1_size, font_weight)`` — pass to
        ``get_compact_style(h1_size=…, heading_font_weight=…)``.
    """
    font_size, weight = board_title_spec(level=level, resolved_style=resolved_style)
    return f"# {title}", float(font_size), weight
