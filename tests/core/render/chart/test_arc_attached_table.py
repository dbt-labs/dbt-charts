"""Trigger logic + series extraction for donut-attached tables.

Three-mode decision rule (wheel-dominance; locked with RJ — see decision D-03
of the wheel-first-pie-donut-labeling initiative):

- Empty shares: "direct" (placeholder path handled elsewhere).
- No slice clears ``WEDGE_LABEL_MIN_SHARE`` (8%): "full_table"
  (nothing would render a direct label anyway).
- Dominance ratio below ``WHEEL_DOMINANCE_MIN_RATIO`` (0.6):
  "full_table" (labels would starve the wheel).
- Otherwise (dominant): "hybrid" when any slice is below
  ``INVISIBLE_SLICE_SHARE`` (2%) — the wheel keeps its direct
  labels and a table lists every unlabeled (<= 8%) slice; else "direct" — wheel
  labels only, no table.
"""

from __future__ import annotations

import re
import xml.etree.ElementTree as ET

import pytest

from dbt_charts.core.constants.pie import (
    ATTACHED_TABLE_GAP_PX,
    INVISIBLE_SLICE_SHARE,
    WEDGE_LABEL_MIN_SHARE,
)
from dbt_charts.core.engine.style_facts import theme_style

from ..._engine_render import render_chart_svg

_SVG_NS = "{http://www.w3.org/2000/svg}"
_PIE_GAP = ATTACHED_TABLE_GAP_PX


_PIE: dict[str, str] = {"type": "pie", "theta": "value", "color": "series"}
_SWATCH = re.compile(r'<rect[^>]*\brx="3"[^>]*\bfill="#[a-fA-F0-9]+"[^>]*/?>')


def _composed_groups(svg: str) -> tuple[ET.Element, ET.Element]:
    """The wheel's group and the attached table's group: the two siblings of the
    one parent that holds the arc marks in one child and the swatches in the other."""
    for parent in ET.fromstring(svg).iter():
        groups = [child for child in parent if child.tag == f"{_SVG_NS}g"]
        wheels = [
            g
            for g in groups
            if g.find(f".//{_SVG_NS}path[@aria-roledescription='arc mark']") is not None
        ]
        tables = [g for g in groups if g.find(f".//{_SVG_NS}rect[@rx='3']") is not None]
        if len(wheels) == 1 and len(tables) == 1 and wheels[0] is not tables[0]:
            return wheels[0], tables[0]
    raise AssertionError(f"no wheel and attached table groups in {svg}")


def _donut_and_table_texts(svg: str) -> tuple[str, str]:
    """The concatenated text content of the wheel's group and of the attached
    table's. Lets a test assert exactly which labels/title live on the wheel
    vs. in the attached table."""

    def _joined(group: ET.Element) -> str:
        return "".join(
            "".join(t.itertext()) for t in group.findall(f".//{_SVG_NS}text")
        )

    donut_group, table_group = _composed_groups(svg)
    return _joined(donut_group), _joined(table_group)


def _shares(*pcts: float) -> list[float]:
    """Build a shares list summing to 1.0 from percentage inputs."""
    total = sum(pcts)
    return [p / total for p in pcts]


_MARGIN = theme_style(None)["frame"]["margin"]


def _render_pie(
    data: list[dict[str, object]], card_width: float, **chart: object
) -> str:
    """A pie of `data` in a card `card_width` wide: the board is the card plus the
    board's outer margin on each side."""
    return render_chart_svg({**_PIE, **chart}, data, width=card_width + 2 * _MARGIN)


def _mode(pcts: list[float], names: list[str], card_width: float) -> str:
    """The mode the engine draws a pie of these slices in: ``hybrid`` when the
    unlabeled slices are tabled under a heading, ``full_table`` when the table is
    the whole key, else ``direct``."""
    rows = [{"series": n, "value": p} for n, p in zip(names, pcts, strict=True)]
    svg = _render_pie(rows, card_width)
    if "Too small to label" in svg:
        return "hybrid"
    return "full_table" if _SWATCH.search(svg) else "direct"


_EIGHT_NAMES = [
    "Enterprise",
    "Mid-Market",
    "SMB",
    "Self-serve",
    "Channel",
    "Partners",
    "Education",
    "Healthcare",
]


def test_all_slices_below_label_floor_offers_no_labels():
    """Every slice at or under the 8% floor: nothing would render a direct
    label, so only the full table is on offer."""
    assert _mode([1.0] * 13, [f"S{i}" for i in range(13)], 600.0) == "full_table"


def test_wheel_dominant_five_slice_is_direct():
    """A clean 5-slice pie at the 600px default keeps direct labels: the
    solved wheel keeps well over the dominance ratio of the label-free one."""
    names = ["North America", "Europe", "Asia Pacific", "Latin America", "Other"]
    assert _mode([35, 25, 20, 12, 8], names, 600.0) == "direct"


def test_starved_narrow_width_is_full_table():
    """8 equal long-named slices at 300px starve the wheel below T=0.6."""
    assert _mode([1.0] * 8, _EIGHT_NAMES, 300.0) == "full_table"


def test_wider_width_same_data_is_direct():
    """The same 8 equal long-named slices clear T=0.6 once the card is wide
    enough that the labels stop starving the wheel. The flip sits between 440px
    and 500px, where each side's own widest label leaves the wheel its share."""
    assert _mode([1.0] * 8, _EIGHT_NAMES, 440.0) == "full_table"
    assert _mode([1.0] * 8, _EIGHT_NAMES, 500.0) == "direct"


def test_each_side_reserves_only_its_own_widest_label():
    """The widest label sits on the left; the right side reserves only for its
    own, narrower one, so the wheel keeps its direct labels (Farmers' markets
    at 563px)."""
    names = ["Wholesale", "Grocers", "Juice and cider", "Farmers' markets", "Rest"]
    assert _mode([24587, 16801, 9115, 8702, 3880], names, 563.0) == "direct"


def test_a_starved_side_still_goes_to_the_table():
    """A single side whose labels consume the card still sends the chart to the
    table."""
    names = ["Wholesale", "Very long channel name " * 4]
    assert _mode([50, 50], names, 563.0) == "full_table"


def test_a_hybrid_wheel_squeezed_beside_its_table_still_goes_to_the_table():
    """The dominance floor reads the bare wheel in the whole card, so a hybrid
    wheel that only matches its own narrow wheel box does not stand (the
    legend-position-pie hybrid / narrow card). The names are too long to sit
    on their wedges, so the labels are callouts that squeeze the wheel."""
    names = [
        "Enterprise accounts",
        "Mid-Market accounts",
        "Small business",
        "Self-serve",
        "Partner",
        "Other",
    ]
    assert _mode([40, 30, 20, 8, 1.5, 0.5], names, 300.0) == "full_table"


def test_wedge_threshold_config_is_eight_percent() -> None:
    """Pin the config default so accidental edits to the threshold show up
    here. The number is a design call, not a theme value."""
    assert WEDGE_LABEL_MIN_SHARE == 0.08


def test_invisible_slice_threshold_config_is_two_percent() -> None:
    """Pin the physical-visibility fallback separately from label suppression."""
    assert INVISIBLE_SLICE_SHARE == 0.02


def test_threshold_boundary_is_strictly_greater():
    """Slices at exactly 8% are suppressed (count as NOT visible). The
    rule is "share > 8%", not "share >= 8%"."""
    # Only the 68% wedge qualifies as visible (>8%); the rest sit at exactly
    # 8% and are suppressed. A single dominant label leaves the wheel intact.
    assert _mode([68, 8, 8, 8, 8], ["Big", "A", "B", "C", "D"], 700.0) == "direct"


# --------------------------------------------------------------------------
# The three worked cases (RJ), locked in the task spec as regression tests
# --------------------------------------------------------------------------


def test_worked_case_single_six_percent_slice_is_direct():
    """One 6% slice, no sub-2% tail: stays direct — the 6% wedge renders
    unlabeled on the wheel (hover only), no table at all."""
    assert _mode([70, 24, 6], ["Big", "Rest", "Small"], 600.0) == "direct"


def test_worked_case_single_one_percent_slice_is_hybrid():
    """One 1% slice: hybrid — the >8% wedges keep their direct labels, the
    1% is listed in the attached table."""
    assert _mode([70, 29, 1], ["Big", "Rest", "Tiny"], 600.0) == "hybrid"


def test_worked_case_six_and_one_percent_slices_is_hybrid():
    """A 6% AND a 1% slice: hybrid — both are <= 8% so both land in the
    table; the >8% wedges stay labeled on the wheel."""
    assert _mode([63, 30, 6, 1], ["Big", "Rest", "Small", "Tiny"], 600.0) == "hybrid"


# --------------------------------------------------------------------------
# Wedge-suppression: per-wedge label filter (share > 8%)
# --------------------------------------------------------------------------


def test_arc_resolution_suppresses_label_rows_below_threshold() -> None:
    data = [
        {"series": "Big", "value": 50},
        {"series": "Med", "value": 30},
        {"series": "Small1", "value": 12},
        {"series": "Small2", "value": 5},
        {"series": "Small3", "value": 3},
    ]
    svg = _render_pie(
        data,
        415.0,
        style={"marks": {"slice": {"labels": {"template": "{{ series }}"}}}},
    )
    painted = re.findall(
        r'aria-roledescription="text mark"[^>]*><tspan[^>]*>([^<]*)</tspan>',
        svg,
    )
    assert painted == ["Big", "Med", "Small1"]


# --------------------------------------------------------------------------
# Composed render order: swatch table rows must match donut wedge order
# --------------------------------------------------------------------------


# --------------------------------------------------------------------------
# Composed render: donut SVG + attached table SVG in one chart slot
# --------------------------------------------------------------------------

# Shared hybrid fixture for the render-level cluster below: the wheel stays
# dominant (short names, plenty of width) but a sub-2% tail slice is present,
# so this exercises hybrid mode — direct labels on the >8% wedges (30, 20,
# 15, 12, 10) plus a table of the 3 unlabeled ones (7, 5, 1) — deterministically
# across the widths these tests use, so they can focus on the composed-render
# mechanics rather than re-proving the dominance calibration.
_HYBRID_TAIL_VALUES = [30.0, 20.0, 15.0, 12.0, 10.0, 7.0, 5.0, 1.0]

# Genuine-starvation fixture: 7 near-equal long-named slices (all > 8%, so
# nothing would naturally get tabled) plus one 1.5% tail, at a width narrow
# enough (300px) to starve the wheel below T=0.6 regardless of the tail slice.
# Exercises full_table's "starvation wins even with a sub-2% slice present"
# corner — the table must list every slice, not just the tail.
_GENUINE_STARVATION_NAMES = [
    "Enterprise",
    "Mid-Market",
    "SMB",
    "Self-serve",
    "Channel",
    "Partners",
    "Education",
    "Tail",
]
_GENUINE_STARVATION_VALUES = [14.0, 14.0, 14.0, 14.0, 14.0, 14.0, 14.5, 1.5]


def test_hybrid_render_emits_donut_and_table() -> None:
    """When hybrid mode fires (here: a sub-2% tail slice on an otherwise
    dominant wheel), render_chart returns a composed SVG containing both the
    donut (Vega marks) and the swatch-keyed table (with <rect rx=3> swatches)
    for just the 3 unlabeled (<= 8%) rows.
    """
    # Every wedge above 8% is big enough to hold its own label (a misfit would
    # join the table), so the table is exactly the three <= 8% rows.
    values = [30.0, 22.0, 18.0, 16.0, 8.0, 5.0, 1.0]
    data = [{"series": f"S{i}", "value": v} for i, v in enumerate(values)]

    svg = _render_pie(data, 1200.0)

    # Donut from Vega-Lite — class="marks" wrapper.
    assert 'class="marks"' in svg, "Composed output must include the VL donut SVG"
    # Attached table — swatch rects with rx=3 (the rounded-square swatch).
    swatch_rects = _SWATCH.findall(svg)
    assert len(swatch_rects) == 3, (
        f"Hybrid table must list only the 3 unlabeled (<= 8%) wedges (8, 5, "
        f"1). Got {len(swatch_rects)} swatch rects."
    )


def test_hybrid_render_keeps_wheel_labels_and_titles_the_table() -> None:
    """Hybrid mode keeps direct labels on the >8% wedges (visible on the
    wheel) and lists only the <=8% wedges in a table titled "Too small to
    label" — the clean partition + contextual title from decision D-03."""
    data = [
        {"series": "Big", "value": 63},
        {"series": "Rest", "value": 30},
        {"series": "Small", "value": 6},
        {"series": "Tiny", "value": 1},
    ]

    svg = _render_pie(data, 600.0)
    donut_text, table_text = _donut_and_table_texts(svg)

    assert "Big" in donut_text and "Rest" in donut_text, (
        f"Wheel must keep direct labels for the >8% wedges. Got: {donut_text!r}"
    )
    assert "Small" not in donut_text and "Tiny" not in donut_text, (
        f"Wheel must NOT label the <=8% wedges. Got: {donut_text!r}"
    )
    assert "Small" in table_text and "Tiny" in table_text, (
        f"Table must list both <=8% wedges. Got: {table_text!r}"
    )
    assert "too small to label" in table_text.lower(), (
        f'Hybrid table must carry the "Too small to label" title. Got: {table_text!r}'
    )


def test_full_table_render_has_no_labels_no_title_lists_every_slice() -> None:
    """Genuine starvation (ratio < T, here from 8 long-named near-equal
    slices) drops every wheel label and lists ALL slices in the table with
    NO title — even though one slice is also below the 2% invisible-slice
    floor. Starvation, not the sub-2% guard, decides this mode."""
    data = [
        {"series": n, "value": v}
        for n, v in zip(
            _GENUINE_STARVATION_NAMES, _GENUINE_STARVATION_VALUES, strict=True
        )
    ]

    svg = _render_pie(data, 300.0)
    donut_text, table_text = _donut_and_table_texts(svg)

    assert donut_text == "", (
        f"Full-table wheel must carry no labels. Got: {donut_text!r}"
    )
    assert "too small to label" not in table_text.lower(), (
        f"Full-table has no title — it IS the whole legend. Got: {table_text!r}"
    )
    for name in _GENUINE_STARVATION_NAMES:
        assert name in table_text, f"Full table must list every slice. Missing {name!r}"


def test_full_table_two_row_donut_has_no_stripe() -> None:
    """A 2-row full_table breakdown (two near-equal slices with long,
    two-line labels — the plan-mix-donut shape) must not zebra-stripe.

    The attached table is a wedge legend, not a dense data table: striping
    a 2-row key reads as if the second entry were selected or somehow
    different in kind from the first, not as row-tracking texture."""
    data = [
        {"series": "Enterprise Annual", "value": 52},
        {"series": "Mid-Market Annual", "value": 48},
    ]
    # Positive control. This fixture reaches full_table by the solved wheel
    # falling under the dominance ratio at this width, so a font-metric refresh
    # could flip it to `direct` -- no table drawn, no rects emitted, and the
    # stripe assertion below would pass green while checking nothing.
    svg = _render_pie(data, 500.0)
    assert _SWATCH.search(svg) and "Too small to label" not in svg, (
        "Fixture no longer reaches full_table mode -- the stripe assertion "
        "below would be vacuous. Re-tune the fixture, don't delete this."
    )
    row_h = theme_style(None)["charts"]["table"]["row"]["height"]
    stripe_like = [
        (x, y, w, h, fill)
        for x, y, w, h, fill in re.findall(
            r'<rect x="([\d.]+)" y="([\d.]+)" width="([\d.]+)" '
            r'height="([\d.]+)" fill="(#[0-9a-fA-F]{6,8})"',
            svg,
        )
        if abs(float(h) - row_h) < 1
    ]
    assert not stripe_like, (
        f"Donut attached table must not render row stripes; found {stripe_like}"
    )


def test_standalone_table_still_stripes() -> None:
    """The opt-out must be scoped to the attached table, not to striping.

    This is the contrast that proves the fix landed in the right place: the
    donut's wedge key stops striping while an ordinary `type: table` on the
    same theme keeps it. Without this, a future "simplification" that drops
    the theme's stripe entirely, or gates it inside the table engine, would leave the
    donut test green and silently flatten every real data table.
    """
    stripe = theme_style(None)["charts"]["table"]["row"]["stripe"]
    assert stripe is not None and stripe["color"] is not None, (
        "The default theme must still declare a table row stripe -- if this "
        "fails, striping was removed globally rather than opted out of."
    )


def test_render_attached_table_mode_keeps_standard_arc_height() -> None:
    """Composed SVG never balloons toward a huge square disk on a wide card.

    A full-width pie's label-free arc renders much shorter than its width.
    At 1200px the wheel region comfortably clears the right-placement
    thresholds, so the table sits beside the donut (not stacked below it) —
    the mechanism that keeps this composed card short in the first place.
    """
    data = [{"series": f"S{i}", "value": v} for i, v in enumerate(_HYBRID_TAIL_VALUES)]

    svg = _render_pie(data, 1200.0)
    m_w = re.search(r'<svg[^>]+\bwidth="([0-9.]+)"', svg)
    m_h = re.search(r'<svg[^>]+\bheight="([0-9.]+)"', svg)
    assert m_w and m_h, "SVG root must have width and height attributes"
    w, h = float(m_w.group(1)), float(m_h.group(1))
    assert h < w, (
        f"Composed height ({h}) should never balloon to a square disk "
        f"against the composed width ({w})."
    )


def test_direct_label_mode_omits_attached_table() -> None:
    """When trigger says direct labels (e.g. 3 wedges at narrow), the
    composed render path doesn't fire — output is a plain Vega donut SVG
    with NO attached-table rects.
    """
    data = [
        {"series": "Big", "value": 60},
        {"series": "Med", "value": 25},
        {"series": "Sml", "value": 15},
    ]

    svg = _render_pie(data, 415.0)
    # No swatch rects from the attached table.
    swatch_rects = _SWATCH.findall(svg)
    assert len(swatch_rects) == 0, (
        f"Direct-label mode must not emit attached-table swatch rects. "
        f"Got {len(swatch_rects)}: {swatch_rects[:2]}..."
    )


def test_high_cardinality_dominant_wheel_keeps_direct_labels() -> None:
    """8 equal short-named slices at 700px used to force a table under the
    old callout-count-ceiling rule (visible count 8 > medium max 4). Under
    wheel-dominance, short names don't starve the wheel — direct labels win.
    """
    data = [{"series": f"S{i}", "value": 100} for i in range(8)]

    svg = _render_pie(data, 700.0)

    swatch_rects = _SWATCH.findall(svg)
    assert len(swatch_rects) == 0, (
        f"High cardinality alone must not force the table when the wheel "
        f"stays dominant. Got {len(swatch_rects)} swatch rects."
    )


def test_attached_table_uses_chart_format_not_hardcoded_currency() -> None:
    """Value column reads its format from the chart, not a hardcoded ``$,.0f``.

    Regression: an earlier draft of the dispatcher always rendered values
    as ``$N`` — a donut over non-currency data (sessions, page views,
    ratings count) would silently paint a $ prefix. The format must come
    from the chart's declared format hint.
    """
    # The chart declares no format, so the values are plain numbers.
    data = [{"series": f"S{i}", "value": v} for i, v in enumerate(_HYBRID_TAIL_VALUES)]

    svg = _render_pie(data, 1200.0)
    # No $ sign should appear in the value column when chart has no format.
    dollar_texts = re.findall(r">[\s]*\$[\s]*<", svg)
    assert not dollar_texts, (
        "Attached table forced a $ prefix on a chart with no currency "
        f"format. Found {len(dollar_texts)} dollar text node(s)."
    )


def test_attached_table_preserves_format_config_prefix_suffix() -> None:
    """A FormatConfig with prefix/suffix flows through to the value
    column unchanged — same regression class as the hardcoded-``$`` bug,
    just one authoring shape deeper.

    The query's ``formats`` names a ``style.formats`` alias of
    ``{spec: ",.0f", prefix: "$", suffix: " USD"}``; the attached table's value
    column must print the suffix.
    """
    data = [{"series": f"S{i}", "value": v} for i, v in enumerate(_HYBRID_TAIL_VALUES)]

    svg = render_chart_svg(
        _PIE,
        data,
        width=1200.0 + 2 * _MARGIN,
        board={
            "queries": {
                "q": {"type": "values", "rows": data, "formats": {"value": "usd"}}
            }
        },
        style={"formats": {"usd": {"spec": ",.0f", "prefix": "$", "suffix": " USD"}}},
    )
    _, table_text = _donut_and_table_texts(svg)
    assert "USD" in table_text, f"the format's suffix was dropped: {table_text}"


def test_arc_layer_not_filtered_by_wedge_threshold() -> None:
    """The arc (slice) layer itself must NOT carry the share-based label
    filter — every wedge renders, only the labels are suppressed.
    """
    data = [
        {"series": "Big", "value": 50},
        {"series": "Small", "value": 3},
    ]
    svg = _render_pie(data, 415.0)
    # Small (~5.7%) is under the 8% label floor but still paints its wedge.
    assert svg.count('aria-roledescription="arc mark"') == 2


# --------------------------------------------------------------------------
# Placement: table RIGHT of the wheel (wide cards) vs BELOW (narrow cards)
# --------------------------------------------------------------------------


def _group_offsets(svg: str) -> list[tuple[float, float]]:
    """The (x, y) translate offsets of the composed chart's wheel group and attached
    table group, in that order."""
    offsets = []
    for g in _composed_groups(svg):
        m = re.match(r"translate\(([-\d.]+),([-\d.]+)\)", g.get("transform", ""))
        assert m, f"expected a translate(...) transform, got {g.get('transform')!r}"
        offsets.append((float(m.group(1)), float(m.group(2))))
    return offsets


def test_wide_tabled_pie_places_table_to_the_right() -> None:
    """A wide card (900px) with a table-triggering distribution places the
    table beside the wheel rather than stacking beneath it — the composed
    card stays short instead of ballooning tall.
    """
    data = [{"series": f"S{i}", "value": v} for i, v in enumerate(_HYBRID_TAIL_VALUES)]

    svg = _render_pie(data, 900.0)
    m_w = re.search(r'^<svg[^>]+\bwidth="([0-9.]+)"', svg)
    m_h = re.search(r'^<svg[^>]+\bheight="([0-9.]+)"', svg)
    assert m_w and m_h
    w, h = float(m_w.group(1)), float(m_h.group(1))

    (donut_x, _donut_y), (table_x, _table_y) = _group_offsets(svg)
    assert 0.0 < donut_x < table_x, f"donut_x={donut_x} table_x={table_x}"
    # Side-by-side keeps the card short — well under a stacked donut+table
    # height, and nowhere near square.
    assert h < 0.6 * w, f"expected a short, wide card; got h={h} at w={w}"


def test_narrow_tabled_pie_places_table_below() -> None:
    """The same table-triggering distribution at a narrow card (340px)
    keeps the table below the wheel, horizontally CENTERED beneath it
    (balanced margins, matching the plain direct-label pie) — there's no
    room for the wheel to survive a side-by-side split.
    """
    data = [{"series": f"S{i}", "value": v} for i, v in enumerate(_HYBRID_TAIL_VALUES)]

    svg = _render_pie(data, 340.0)

    (donut_x, _donut_y), (table_x, table_y) = _group_offsets(svg)
    assert donut_x == 0.0, (
        "the donut is the widest element, so it collapses to x=0 under the "
        f"max(donut_width, table_width) centering rule; donut_x={donut_x}"
    )
    assert table_x > 0.0, (
        "the narrower table must be centered (a positive left margin) "
        f"beneath the donut, not flushed left at x=0; table_x={table_x}"
    )
    assert table_y > 0, "table must sit beneath the donut, not overlapping it"


def test_attached_table_modes_suppress_builtin_color_legend() -> None:
    """A pie never draws the classic color legend: with ``key.type`` set to
    ``legend`` the attached table (or, with room, nothing but the labels) is
    the key in every mode."""

    def render(pairs: list[tuple[str, float]]) -> str:
        data = [{"series": n, "value": v} for n, v in pairs]
        return _render_pie(data, 760.0, style={"key": {"type": "legend"}})

    assert "role-legend" not in render([("A", 40), ("B", 35), ("C", 25)])
    assert "role-legend" not in render(
        [
            ("Direct", 45),
            ("Organic", 28),
            ("Paid", 22),
            ("Referral", 3.5),
            ("Other", 1.5),
        ]
    )
    assert "role-legend" not in render([(f"C{i}", 6.67) for i in range(15)])


# --------------------------------------------------------------------------
# Composition: where the engine places the table against the wheel
# --------------------------------------------------------------------------

_ALIGN_ROWS = [
    {"segment": "Enterprise", "sessions": 40},
    {"segment": "Mid-Market", "sessions": 30},
    {"segment": "SMB", "sessions": 20},
    {"segment": "Self-serve", "sessions": 8},
    {"segment": "Partner", "sessions": 1.5},
    {"segment": "Other", "sessions": 0.5},
]
_MANY_ROWS = [{"segment": f"C{i}", "sessions": 6.67} for i in range(15)]


def _composed(
    edge: str, align: str, rows: list[dict[str, float | str]] = _ALIGN_ROWS
) -> tuple[str, list[tuple[float, float]]]:
    """An attached-table pie whose table sits on ``edge``, aligned ``align``,
    in a 1000px card: the SVG and its [wheel, table] group offsets."""
    svg = render_chart_svg(
        {
            "type": "pie",
            "theta": "sessions",
            "color": "segment",
            "style": {"key": {"legend": {"position": {"edge": edge, "align": align}}}},
        },
        rows,
        width=1000.0 + 2 * _MARGIN,
    )
    return svg, _group_offsets(svg)


def _wheel_center_y(svg: str) -> float:
    match = re.search(
        r'<g transform="translate\([\d.]+,([\d.]+)\)"><(?:mask |g class="mark-arc)', svg
    )
    assert match is not None, svg
    return float(match.group(1))


def test_a_left_table_sits_before_the_wheel():
    _, [(wheel_x, _), (table_x, _)] = _composed("left", "start")
    assert table_x < wheel_x


def test_a_right_table_sits_after_the_centered_wheel():
    _, [(wheel_x, _), (table_x, _)] = _composed("right", "start")
    assert 0.0 < wheel_x < table_x


def test_a_top_table_sits_above_the_wheel():
    svg, [_, (_, table_y)] = _composed("top", "center")
    assert table_y < _wheel_center_y(svg)


def test_a_bottom_table_sits_below_the_wheel():
    svg, [_, (_, table_y)] = _composed("bottom", "center")
    assert table_y > _wheel_center_y(svg)


@pytest.mark.parametrize("edge", ["top", "bottom"])
def test_a_vertical_table_aligns_across_the_disk(edge: str) -> None:
    xs = [_composed(edge, align)[1][1][0] for align in ("start", "center", "end")]
    assert xs[0] < xs[1] < xs[2], xs


@pytest.mark.parametrize("edge", ["left", "right"])
def test_a_side_table_aligns_down_the_wheels_disk(edge: str) -> None:
    ys = [_composed(edge, align)[1][1][1] for align in ("start", "center", "end")]
    assert ys[0] < ys[1] < ys[2], ys


@pytest.mark.parametrize("align", ["center", "end"])
@pytest.mark.parametrize("edge", ["left", "right"])
def test_a_side_table_taller_than_the_disk_moves_the_wheel_down(
    edge: str, align: str
) -> None:
    [(wheel_x, wheel_y), (table_x, _)] = _composed(edge, align, _MANY_ROWS)[1]
    assert (table_x > wheel_x) == (edge == "right"), "the table must stay beside"
    assert wheel_y > 0.0


def test_a_hybrid_heading_heads_the_table():
    svg, _ = _composed("bottom", "center")
    _, table_text = _donut_and_table_texts(svg)
    assert table_text.startswith("Too small to label"), table_text
