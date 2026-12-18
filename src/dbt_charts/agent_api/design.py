"""Typed design verb — what is editable on the clickable board object at a path.

A path's type is a property of the document, not of the schema: `charts` is a
map over a many-member chart union, so the schema alone cannot say what sits
under it. The board as written can, because the chart's `type:` names its
model. This walks down the requested path through the board's own mapping and
reads that node's fields out of the engine's board schema
(`design_schema.model_fields`), so no consumer has to curate a path list and no
per-chart-type form ever gets written.

One target per request, described to its leaves. Building every target on the
board to answer one lookup is what forced the old surface to expand two style
groups and drop the other sixteen a chart carries — font size was unreachable
because of a cost the API's shape created, not anything about fonts.
"""

from __future__ import annotations

import re
from collections.abc import Mapping
from dataclasses import dataclass, replace
from datetime import UTC, datetime
from pathlib import Path
from typing import Any, Literal

import yaml
from pydantic import BaseModel, ConfigDict, Field

from dbt_charts import _engine
from dbt_charts.agent_api import design_schema as grammar
from dbt_charts.core.authoring.paths import join_path, split_path
from dbt_charts.core.diagnostics.execution import ExecutionError
from dbt_charts.core.engine.compile import engine_compile_standalone
from dbt_charts.core.engine.document import parse_document
from dbt_charts.core.errors import ParseError
from dbt_charts.core.execute.planned import plan_board
from dbt_charts.core.fonts import offered_font_families
from dbt_charts.core.migrations import prepare_board_mapping
from dbt_charts.core.parse.parser import compose_yaml, mapping_from_node
from dbt_charts.core.parse.source_map import build_source_index_from_node
from dbt_charts.core.project import Project
from dbt_charts.core.query.positional import CHANNELS, REQUIRED_CHANNELS
from dbt_charts.core.query.sql_analysis import sql_output_columns
from dbt_charts.core.render.variables_layout import traits_of
from dbt_charts.core.template.absent import variable_value_is_absent

Widget = Literal["text", "number", "checkbox", "select", "combo", "list"]

# A raw board node: the mapping as written, after migration.
Raw = Any  # type-state: explicit_any — raw board YAML of unknown depth

# ---------------------------------------------------------------------------
# The tables below hold rules this module did not invent, so each says how it is
# held to its source of truth. "There is a passing test beside the constant"
# means three different things here, and only one of them is a guarantee:
#
#   GATED     the property sweeps in `tests/agent_api/test_design.py` call the
#             real validator, so a table that drifts from it fails them.
#   AGREED    no sweep can reach the rule — it is about a key *pair* (the sweeps
#             set one key at a time), or a value the compiler silently discards
#             (nothing raises), or a control the render sweep skips (it is bound
#             to the `list` widget for cost). A named test asserts the
#             compiler's behavior beside the panel's instead.
#   POLICY    nothing in the compiler agrees or disagrees. There is no source of
#             truth to drift from; the entry is a scoping decision with a reason.
#   STRUCTURE not a rule at all — a fact about the schema's own shape.
#
# Spelling is gated separately for all of them, by
# `test_every_rule_table_names_a_field_that_still_exists`: a renamed field
# otherwise leaves an entry that stops matching rather than failing.
# ---------------------------------------------------------------------------

# The six fields that hold child *targets* rather than properties: the target
# walk descends them, so the property walk must not. That exclusion is what
# bounds the recursion — the nested-model graph has seven cycles reachable from
# `Board` and every one of them runs through a layout container.
# STRUCTURE — pinned by `test_the_group_graph_is_acyclic_so_the_ancestor_guard_never_fires`.
_CHILD_TARGETS = frozenset({"rows", "cols", "grid", "tabs", "charts", "variables"})

# Authoring surfaces that belong to a different editor. `query`/`queries` are
# the query editor's, while the rest are 0..n sub-forms rather than controls,
# and each needs its own affordance before it can be edited here.
# POLICY — several categories in one set, and whether to split them is an open
# design question; membership is a scoping decision, not a copy of anything the
# compiler enforces.
_NOT_DESIGN = frozenset(
    {
        "query",
        "queries",
        # The board's default warehouse connection — query-layer, not design
        # (root `AGENTS.md` non-negotiable #6). A string parses and nothing in
        # `normalize/` checks the name, so the write gate cannot see it; the
        # failure lands at execute, where `resolve_source_config` raises
        # ERR-SOURCE-NOT-FOUND for every query on the board. The panel commits
        # on blur, so one stray focus repoints the whole board's data.
        "source",
        # Serving behavior — whether links auto-resolve and how they open —
        # not an appearance. A design control that changes navigation is the
        # wrong affordance for it.
        "links",
        # Query-result cache TTL — the query layer's, on the same footing as
        # `source`. Invisible until the walk recursed fully, because a nested
        # model projected to no control at all.
        "cache",
        # An HTML-rendering security tier, and a deployment gets a ceiling it
        # can pin below the authored value (`html_policy_ceiling`). Security
        # posture is not appearance, and a select whose chosen value a host may
        # legitimately override is a control that misreports what is in force.
        "html_policy",
        # `type` is the chart union's discriminator — the object's identity, not
        # a property of it. Offering it as a select meant one click could turn a
        # bar into a histogram beside a `support_table` the family does not
        # support, or into a `bar` whose multi-metric `y` now needs an `x`;
        # every such pair is a compiler rule the panel would have to re-encode.
        # Changing a chart's type is a structural edit, and the code panel is
        # where structure is edited.
        "type",
        # Identity, not a property of the object — `type`'s sibling, and a
        # silent no-op on both shapes a design target can take. On a chart the
        # compiler overwrites it from the `charts:` map key. On a *nested*
        # board it is never read at all: the explicit `board_id=` callers are
        # the nested-layout paths, and the root short-circuits before consulting
        # it.
        "id",
        # Two `list[str]` fields the `list` widget made reachable — `aliases` on
        # the board, `warnings_ignore` on every chart. The board's third such
        # field, `tags`, keeps its control: free-text labels with no vocabulary
        # to violate. Neither of these two is design: `aliases` is routing (URLs
        # that redirect here) and `warnings_ignore` silences a render lint. Both
        # also validate their *items* against a vocabulary the type does not
        # state — an alias must be absolute, a code must be a known one — so a
        # free-text list control on either is an edit that mostly writes a board
        # that stops parsing.
        "aliases",
        "warnings_ignore",
        # A daterange's preset menu: each entry must be a name of the preset grammar
        # (`last_<N>_<unit>`, `this_quarter`, ...), which the schema cannot state,
        # so a free-text list control writes a board that stops compiling.
        "presets",
        # dct migrate-written only, informational (see the board's `_schema_version`
        # description) -- a design control would let a Cloud user hand-author a
        # value that lies about the file's actual grammar.
        "_schema_version",
        # Names a chart to show alone. A wrong name raises at normalize time
        # (past the parse gate), a right one collapses the board to one chart,
        # and on a nested board it is ignored entirely — every outcome is
        # structural rather than design.
        "chart_focus",
        "layers",
        # Authoring sugar for `extends:`: the panel's theme control is `extends`,
        # and a second control for the same choice would fight it -- `extends`
        # reconciles with a theme value one way only, and on a nested board
        # every write would be silently discarded (`extends` is withheld there
        # for the same reason `_ROOT_ONLY` names it, but this field isn't in
        # that set).
        "theme",
        # How the board reads data — number and time locale, currency, the time
        # zone daterange presets resolve on — not how it looks. The zone alone is
        # a menu of 598 names, and picking one moves every relative date on the
        # board; that is a settings surface with its own affordance.
        "regional",
    }
)

# Suppressed on every target, by dotted key rather than by field name — the
# names in `_NOT_DESIGN` mean what they say only at the target's own level.
# `style.charts` is the theme's per-family defaults block: twelve families of
# chart styling, 4,100 of a board's 4,700 leaves, and none of it is a property
# of the board object a user clicked. It is a theme editor's surface and wants
# its own one.
# `style.color.gradient` is out with `style.charts`: resolve requires its
# `palette` sibling (`ScaleTargetConfig`), which projects to no control here,
# and it raises without a bound `color:` channel — so any single gradient
# edit writes a board that parses and stops rendering, with no panel path
# back to validity (a table has no `color:` field at all). The group needs a
# form that writes the whole object at once.
# POLICY — a scoping decision about what the design surface is for.
_NOT_DESIGN_PATHS = ("style.charts", "style.color.gradient")

# `{model: ((key, guard), …)}` — the exclusion the two tables above cannot
# express, in the two ways it differs from them. `guard` names a dotted key that
# must be authored for `key` to be a control at all, and the model key means one
# target answers for its own fields rather than every target answering for a
# spelling.
#
# On a variable these are the query layer reached one level down, and the
# board's `model:`/`query:` are already out for that reason. Their failure is
# the worse kind: `normalize/variables.py:320` wants `table.column` dot
# notation, so the obvious bare column name parses, commits, and raises
# `ERR-VALIDATION-FIELD` at compile — nothing renders, from a control the panel
# offered. `options.query` names a query and lands later still, as `ERR-INTERNAL`
# at render.
#
# The guard is what the flat lists could not do. That rule has two branches: it
# fires only when the variable names no query of its own, and *with* one a bare
# column name is exactly what the field wants — a wrong one stops the render
# with an error naming the columns the query returns. So `options.column` is a hazard on
# one branch and a real control on the other, and a name that is simply in or
# out gets one of the two wrong.
# GATED — the render sweep walks every Variable control in full. `histogram`'s
# entry is a field one `type:` of a shared model refuses outright: `BarChart`
# declares `y_start`, `group`, `pattern`, `style.outliers` and `style.axis_x.type` for both
# tags, and the histogram rules refuse them, since its bars count from zero, bin
# rows and bin a numeric x, so no value a text box can produce compiles there. The key type is the exception: only `direct` is
# refused (a histogram has one series to name), but this table drops a key, not
# one value, so `legend` and `auto` go with it.
# GATED (histogram) — the parse sweep (`histogram-no-x`, `histogram-multi-metric`).
_NOT_DESIGN_ON: dict[str, tuple[tuple[str, str | None], ...]] = {
    # The engine draws a fill between series only over exactly two of them (a
    # `color:` column's values count, which no control can read) and refuses it
    # with a step curve or `multiples:`, so the panel cannot tell the boards it
    # renders on from the ones it stops. Its `color` list also takes colors,
    # never its keywords. Authored in the YAML.
    "LineChart": (("style.fill_between", None),),
    "Variable": (
        ("column", None),
        ("options.query", None),
        ("options.column", "options.query"),
        ("options.count_column", "options.query"),
    ),
    "histogram": (
        ("y_start", None),
        ("group", None),
        ("pattern", None),
        ("style.pattern.color", None),
        ("style.pattern.inverse", None),
        ("style.pattern.steps", None),
        ("style.pattern.palette", None),
        ("style.pattern.ground", None),
        ("style.pattern.edge_width", None),
        ("style.pattern.ramp_reaches_ink", None),
        ("style.outliers.median_multiplier", None),
        ("style.outliers.variant", None),
        ("style.outliers.reveal", None),
        ("style.outliers.cap.band", None),
        ("style.outliers.cap.length", None),
        ("style.key.type", None),
        ("style.axis_x.type", None),
    ),
}

# A layout container earns a design entry only once it carries content of its
# own. A bare row/col is a hit-testing waypoint, not something to style.
# POLICY — what makes a bare container worth styling.
_CONTENT_FIELDS = ("title", "text")

# STRUCTURE — the schema's own scalar spellings.
_NUMERIC_TYPES = frozenset({"int", "float"})
_SCALAR_TYPES = _NUMERIC_TYPES | {"str", "bool"}
# What a text control hands the schema when the author types a word.
_A_WORD = "x"

# A list-valued `y` and these siblings cannot both be authored. Forward: once
# `y` holds a list, the sibling is not a control. Mirror: once a sibling is
# authored, `y` is not a multi-value control.
# GATED — the parse sweep.
_LIST_CONFLICTS = {
    # A bar with y_start draws one start per bar, so it takes one y; a group
    # stacks one measure by color.
    "bar": ("y", ("y_start", "group")),
}

# What a list-valued `y` collides with that is neither a sibling field nor a
# whole field — a *value* under one. `{model: ((list_field, key, expected), …)}`,
# where `expected is None` means any truthy value.
#
# Line and area raise `ERR-INTERNAL` —
# "band-aware step curve is not supported for multi-metric (`y: [...]`) charts"
# — when the curve is authored `step`. *Band-aware* means the x column resolved
# to a categorical scale, which the engine reads off the data: the
# panel cannot know whether a given board is one of the broken ones, so it
# withholds the pair on every board that could be.
#
# Mirror raises `ERR-MIRROR-MULTI-SERIES` on all three
# cartesian families the moment `y` folds: a mirrored axis restates one shared
# y-scale, and folded measures have no single scale to restate. Truthiness
# rather than `== True`, because `mirror` is `bool | AxisMirrorStyle` and the
# object form (`mirror: {format: percent}`) breaks the board the same way.
#
# In both cases the board parses either way, so the save gate waves it through
# and the chart fails the next time anyone opens it.
#
# Both directions where both are reachable: `y` is not a multi-value control
# while the value is authored, and the value is no control at all while `y`
# holds a list. Only curve has both — for mirror the second half is inert, since
# `bool | AxisMirrorStyle | None` draws no widget and so appears in no control
# set to withhold from. The table carries it anyway rather than splitting the
# rule in two, and it starts working the day mirror earns a control.
#
# For curve the second half is over-strict — the four other curve values are
# legal on a multi-metric chart — and it is the honest shape available: the
# alternative is a select that offers every value but one, which no other
# control on this surface does and which nothing else needs.
#
# Both halves read the authored value off the chart alone. A board- or
# theme-level `style: charts: line: axis_y: mirror: true` reaches the same
# raise and is invisible here, so the multi-value control stays live on a chart
# whose default it is. Not a regression — the gap was total before — but it is a
# gap, and closing it means resolving the style cascade from the panel.
# GATED — the render sweep, via the stepped fixtures.
# `style.color.gradient` is the third: it upgrades an authored `color:` column
# to a gradient channel (`resolve/chart/channel.py`), and the wide fold takes
# only a plain series column to cross its measures with
# (`resolve_wide_measure_channels` raises `ERR-MULTI-Y-COLOR-CONFLICT` on any
# other mode). Parse no longer looks at color at all, so the save endpoint's
# re-parse waves a list `y` through and the chart dies at resolve.
# GATED — the render sweep, via the gradient fixtures.
_VALUE_CONFLICTS = {
    "bar": (
        ("y", "style.axis_y.mirror", None),
        ("y", "style.color.gradient", None),
    ),
    "LineChart": (
        ("y", "style.marks.line.curve", "step"),
        ("y", "style.axis_y.mirror", None),
        ("y", "style.color.gradient", None),
    ),
    "AreaChart": (
        ("y", "style.marks.area.curve", "step"),
        ("y", "style.axis_y.mirror", None),
        ("y", "style.color.gradient", None),
    ),
    "ScatterChart": (
        ("y", "style.axis_y.mirror", None),
        ("y", "style.color.gradient", None),
    ),
}

# The families that refuse a multi-value `y`.
# `SparkBarChart.y` accepts a list of exactly one column: a spark bar is one row
# of bars against one value column, so there is no second encoding for a second
# measure.
#
# `HeatmapChart.y` is the other, and the only one with no validator behind it at
# all. A wide fold spends the color channel on the measures, and a heatmap's
# color *is* its measure, so there is nothing left to spend. Heatmap refuses
# neither at parse nor from its own resolver, so `y: [region, revenue]` renders
# clean: a y band stacking two columns' values against each other, and a cell
# color that has stopped encoding magnitude. Neither gate can see a chart that
# is merely wrong, so this one is pinned by an explicit test.
# GATED for spark bar (both sweeps). The `HeatmapChart` row is
# POLICY: a heatmap renders a list `y` clean, so there is no rule to agree with
# — `test_a_heatmap_spends_its_color_channel_on_the_measure_and_takes_no_list`
# is the whole of it.
_NEVER_A_LIST = {
    "SparkBarChart": ("y",),
    "HeatmapChart": ("y",),
}

# The pivot's arity rule, and the only one that spans three fields.
# the engine's table family raises `ERR-TABLE-PIVOT-DIMENSIONS-AMBIGUOUS` —
# "declare at least one of `rows` or `values`" — for a table that sets
# `columns:` and neither of the pair: with both omitted the row and measure
# dimensions are ambiguous. The board parses, so the save endpoint's re-parse
# waves it through and the panel is left showing a chart that no longer
# renders.
#
# `{model: (pair, gated)}`. Two panel interactions reach the raise and each maps
# to one half of the rule: setting `columns` on a table that declares neither of
# the pair (so `gated` is no control while none of `pair` is authored), and
# clearing whichever of the pair is the last one standing on a table that is
# already pivoting (so that one is `required`, and the panel offers no clear).
# GATED — the render sweep.
_PIVOT_ARITY = {"TableChart": (("rows", "values"), ("columns",))}

# A table's `row_level` indents a flat table's stub, and a pivot nests its own
# row dimensions: `TableChart`'s constraint refuses the two together, so while
# any pivot channel holds a column `row_level` is no control, and while
# `row_level` stands no pivot channel is.
# GATED — the parse sweep (`table-pivot`).
_LEVEL_OR_PIVOT = {"TableChart": ("row_level", ("rows", "columns", "values"))}

# Groups that mean something only while a sibling holds a particular value.
# `ScaleContinuousStyle`'s constraints reject a per-type
# parameter block whose `type` does not name that type, and they fire on the
# *merged* result — so a chart-local `log.base` under a non-log type parses
# fine and then raises at style resolution. The parse gate
# cannot see it (the board parses), and the failure is a broken render rather
# than a silent no-op, so it is worse than `_NESTED_ONLY` and later than
# `card_gap`. Gating on the sibling is also the better control — the group
# appears exactly when it does something.
#
# Under-inclusive on purpose: `theme/axis.py` documents a theme setting
# `type: log` while a chart-local patch sets only `base`, and this reads the
# local patch's sibling, so it hides `log` in that case. No rule local to one
# patch can be both safe and complete here — asking the compiler is the fix,
# which is the hand-curated-lists task's whole argument.
# Keyed by the model's name.
# AGREED — `test_a_scale_parameter_block_is_refused_without_its_own_scale_type`.
# The raise is on the merged style and the control is a number, so the render
# sweep (bounded to `list`) cannot see it.
_CONDITIONAL_GROUPS = {
    "ScaleContinuousStyle": {
        "log": ("type", "log"),
        "pow": ("type", "pow"),
        "symlog": ("type", "symlog"),
    },
}

# A `y` list needs an `x` beside it (the binder refuses a `y` with no `x` at
# render, list or not), and a chart naming neither binds its query's columns by
# position — so this is an ordering constraint rather than an impossibility:
# set `x` and the list control comes back. The scalar `y` stays a text box
# meanwhile; the parse sweep walks it and the render sweep does not, which is
# the same half-step `_REQUIRED_WITH` below leaves open for every text channel.
# GATED — the render sweep (`line-bare`, `area-bare`).
_REQUIRED_WITH_LIST = {
    "bar": {"x": "y"},
    "LineChart": {"x": "y"},
    "AreaChart": {"x": "y"},
    "ScatterChart": {"x": "y"},
}

# A bar's own start and a stack are one or the other (`_validate_y_start`):
# a stack computes every start itself. While `y_start` stands, `style.stack` is
# not a control; while a stacking mode stands, `y_start` is not. `stack: none`
# stacks nothing and composes with a start.
# GATED — the parse sweep (`bar-with-y-start`).
_START_OR_STACK = {"bar": ("y_start", "style.stack", ("zero", "normalize", "center"))}

# A group sets one pile of color segments per value side by side
# (`BarChart`'s group constraints), so it needs a color and a stacking mode. `group` is a
# control only while both stand; while it stands, neither is.
# GATED — the parse sweep.
_GROUP_NEEDS = {"bar": ("group", "color", "style.stack")}

# Required once a sibling is authored: `{model: {field: (siblings, …)}}`,
# derived from the binder's tables (`core/query/positional.py`). A
# family's channels are named as a set: naming part of it fails at render
# (ERR-CHART-CHANNELS-INCOMPLETE), naming none binds the query's columns by
# position. So the panel withholds a channel's clear exactly while a sibling
# stands, and the whole set clears freely.
# GATED — the render sweep. AGREED — `test_a_bar_that_loses_its_y_stops_rendering`,
# `test_channels_bind_as_a_set_so_the_panel_withholds_the_clear`,
# `test_a_histogram_with_no_x_binds_its_one_column`.
_REQUIRED_WITH = {
    key: {
        slot: tuple(channel for channel in CHANNELS[family] if channel != slot)
        for slot in REQUIRED_CHANNELS[family]
    }
    for family, key in (
        ("bar", "bar"),
        ("line", "LineChart"),
        ("area", "AreaChart"),
        ("scatter", "ScatterChart"),
        ("heatmap", "HeatmapChart"),
        ("pie", "PieChart"),
    )
}

# The tables above are filed by model, and one model backs two `type:` values.
# `BarChart` covers `Literal["bar", "histogram"]` and `_validate_multi_series`
# returns early on a histogram — it bins `x` and derives its measure by counting,
# so it never reads `y` and none of bar's conflicts reach it. Filing bar's rules
# under the class would apply them to a chart the compiler exempts: a `y` control
# withheld from a board that renders, and a `color` hidden beside it. The panel
# erroring on valid input is the validate-and-error-fast rule inverted.
#
# So this one model's rules are filed under the authored `type:` instead, which
# makes the over-application unrepresentable rather than corrected after the
# fact. Only this model, because `type` is not a chart's alone: a table's spark
# column style is typed `line`/`area`/`bar` too, and keying every node on its
# `type` would hand line's rules to a sparkline.
# STRUCTURE — which key the tables above are filed under, not a rule.
_BY_DISCRIMINATOR = {"BarChart"}

# Fields the compiler honors on the root board and not on a nested one.
# `card_gap` raises there (`dispatch.normalize_board`: "card_gap can only be
# set on the root board") — a single click from a board that will not compile,
# and a checkbox commits on that first click. The `frame` group is the quiet
# half of the same rule (a nested board renders into the parent's grid and its
# `FrameStyle` is ignored): the
# save succeeds, the value is discarded, the board is unchanged, and the panel
# shows it as authored. Prefixes match a key and everything under it.
# `extends` joins them for the same reason and arrived by the same route as
# `card_gap`: it is a field of every board, and `merged_patch`
# folds the extends chain once, on the root document (`compiler.py:957`). A
# nested board's `extends:` is never merged — the save succeeds, the value is
# discarded, the board is unchanged, and the panel shows it as authored.
# AGREED — `test_card_gap_is_read_at_the_root_and_refused_on_a_nested_board` and
# `test_a_nested_boards_frame_changes_nothing_the_reader_can_see`. The frame half
# is discarded at *render* with no diagnostic, which neither sweep can observe.
_ROOT_ONLY = ("card_gap", "style.frame", "extends")

# The mirror: honored on a nested board and read nowhere at the root.
# `NestedBoard.height` is documented "Height when nested" and reached only
# from `normalize_layout`'s layout-item branch, so at the root a save succeeds,
# the value is discarded, the board is unchanged, and the panel renders it back
# as authored — the `card_gap` shape without the raise that caught it, which
# the parse gate is structurally unable to see. (`width` is not here: it is the
# root's own width and a nested board's placement, both honored.)
# AGREED — `test_height_is_read_on_a_nested_board_and_discarded_at_the_root`.
_NESTED_ONLY = ("height",)


class DesignProperty(BaseModel):
    """One editable property of one board object."""

    model_config = ConfigDict(extra="forbid", frozen=True)

    widget: Widget = Field(description="Control kind this property renders as.")
    arms: tuple[str, ...] = Field(
        description="The arms of the authored type's union, as the schema states them."
    )
    value: str | int | float | bool | list[str] | None = Field(
        description=(
            "The value authored in this file, or None when unset. A list where "
            "the field takes one — `y: [revenue, cost]` is two series, and "
            "flattening it to a scalar would render the control empty on the "
            "charts that most need it."
        )
    )
    authored_here: bool = Field(
        description=(
            "True when this file sets the value. False means it falls back to a "
            "meta.yml, an `extends:` template, or a theme default — which of "
            "those is not yet tracked."
        )
    )
    required: bool = Field(description="Whether the authored schema demands a value.")
    description: str = Field(default="", description="Field help from the schema.")
    enum_values: tuple[str | bool | int, ...] | None = Field(
        default=None,
        description=(
            "Values on offer: what the schema declares, plus — on a field the "
            "schema facets as a `format` — the aliases in force in the "
            "target's scope. Every value on a `select`; on a `combo`, the "
            "shortcuts. On a `list` control whose field also carries the "
            "`palette` facet, these name whole-value shortcuts only — write "
            "one as the field's entire value, never as one item of the list "
            "(see `Palette`'s own docstring: a palette name is not a color)."
        ),
    )
    default_repr: str | None = Field(
        default=None,
        description="Human-readable default, or None where there is no meaningful one.",
    )
    options_complete: bool = Field(
        default=False,
        description=(
            "Whether `enum_values` names every value this control can take "
            "here: a closed schema enum, or a column offer that names every "
            "output of the chart's query. False on shortcut offers (format "
            "aliases, font faces) and wherever inference could not name "
            "everything — a consumer must not render an incomplete offer as "
            "a closed choice."
        ),
    )
    facets: tuple[str, ...] = Field(
        default=(),
        description=(
            "Semantic facets the schema declares on this field, lowercased, "
            "naming what the value means where its type cannot. A consumer "
            "picks a control from these; the schema does not name controls, "
            "because what a color should look like is the editor's decision "
            "and not the model's."
        ),
    )
    list_only: bool = Field(
        default=False,
        description=(
            "True when every arm of the type is a list. A `list` control can be "
            "handed a single value, and on these fields that value has to be "
            "wrapped before it is written: a bar's `y` takes `revenue` or "
            "`[revenue, cost]`, but a table's `rows` takes only the list, and "
            "writing the bare string back leaves a board that stops parsing."
        ),
    )
    readonly: bool = Field(
        default=False,
        description=(
            "True when this property is shown for information but cannot be "
            "saved from this control: the authored value carries more than the "
            "widget can hold, and writing what the widget shows back would "
            "silently drop the rest: a `format:` authored as an object "
            "(`prefix`, `suffix`, `notation`) on the `combo` control that can "
            "only author a spec string, and `chart.support_table` with a "
            "`format:` or `aggregate:` entry, on the `list` control that can "
            "only author bare column names."
        ),
    )

    minimum: float | None = Field(
        default=None, description="Smallest value the field accepts."
    )
    exclusive_minimum: float | None = Field(
        default=None, description="Value the field must stay above."
    )
    maximum: float | None = Field(
        default=None, description="Largest value the field accepts."
    )
    exclusive_maximum: float | None = Field(
        default=None, description="Value the field must stay below."
    )


class DesignNode(BaseModel):
    """One authored model's own controls, and the groups nested under it.

    Structure the consumer can render directly, rather than dotted key names it
    would have to re-parse: `style.font.size` is `children["style"]
    .children["font"].properties["size"]`.
    """

    model_config = ConfigDict(extra="forbid", frozen=True)

    model: str = Field(
        description="Name of the model backing this node, as the schema knows it."
    )
    properties: dict[str, DesignProperty] = Field(
        description="This node's own scalar controls, keyed by field name."
    )
    children: dict[str, DesignNode] = Field(
        description="Nested groups, keyed by field name. Empty groups are not emitted."
    )
    description: str = Field(
        default="",
        description=(
            "Description of the field that introduced this node — a leaf's "
            "`data-hint` and a group's title should carry the same schema "
            "prose. Empty at the root, which no field introduces."
        ),
    )


class DesignTarget(DesignNode):
    """The one clickable object a request asked about, and everything on it."""

    path: str = Field(
        description=(
            "Absolute path of the object this resolved to, which is not always "
            "the path asked for: a click lands on whatever the renderer "
            "stamped, and a leaf or a bare container resolves to its owner."
        )
    )
    writes_at: str = Field(
        description=(
            "Absolute path a property of this object is written at, which is "
            "not always the path it is clicked at. A grid item is clicked at "
            "`grid.items.N` — the spelling the renderer stamps — while its "
            "content lives one segment deeper, under `.item`."
        )
    )


def _widget_for(field: grammar.Field) -> Widget | None:
    """The control this field projects to, or None when it does not project.

    A container or nested model is not a scalar control; rendering one anyway is
    how a lossy widget silently drops half a value.
    """
    # `list` is the one container with a control. A table's pivot channels are
    # `list[str] | None` — plain lists, not unions — and refusing every
    # container left the whole family with no data binding at all while its
    # fonts were editable.
    # A `format`-faceted field's `FormatConfig` arm is a value, not a sub-object.
    models = field.models
    if models == ("FormatConfig",) and "format" in field.facets:
        models = ()
    if (field.container is not None and field.container != "list") or models:
        return None
    # A union like `str | list[str] | None` has no container: the list is one
    # arm, not the whole field, so the guard above misses it. A text box there
    # shows an authored two-series `y` as empty and collapses it to a string on
    # write, which is why these were refused outright. The `list` widget is the
    # control that can hold one; a `dict[...]` arm still has none, and a list of
    # anything but scalars still has none.
    if any("dict[" in arm for arm in field.arms):
        return None
    # Per arm, and every arm must be a scalar the widget set can hold. A chart's
    # `height` is `int | float | None`, so matching the joined string against
    # bare names sent the two most obvious numeric controls to a text box; a
    # model arm the schema reports as nested leaves a text box showing an
    # authored object as empty, where one keystroke replaced it with a string.
    arms = set(field.arms)
    if field.str_pattern is not None and not re.search(field.str_pattern, _A_WORD):
        # A pattern that refuses an ordinary word is parse-time sugar, not free
        # text: a text box would take what the pattern rejects (`gap: "x"`). A
        # pattern that takes it only says what a column name, a color or a font
        # is, or refuses a blank, so the string stays free text. A list of such
        # strings (`features: [tnum]`) is no more free text than one is.
        arms -= {"str", "list[str]"}
    list_arms = {arm for arm in arms if arm.startswith("list[")}
    if list_arms:
        # Strings only, not every scalar: the control submits text and the
        # writer stores exactly what it submits, so a `list[float]` (`dash`,
        # `domain`) would save `["4", "2"]` and fail its own re-parse. A
        # control that cannot save is worse than no control.
        if not all(
            arm.removeprefix("list[").removesuffix("]") == "str" for arm in list_arms
        ):
            return None
        scalars = arms - list_arms
        if field.enum_values and "str" in scalars:
            # A closed vocabulary is a set of strings, so the box holds it as
            # well as it holds the `str` arm — `extends` and a categorical
            # `palette` are both `<enum> | str | list[str]`, and failing the
            # scalar check on the enum arm left the board's theme and its
            # palette with no control at all. The values ride along on
            # `enum_values` for whoever offers them. The `str` arm is the same
            # condition `combo` answers to below: without one, a free-text box
            # takes what no arm accepts.
            scalars = {arm for arm in scalars if not arm.startswith("one of: ")}
        return "list" if scalars <= _SCALAR_TYPES else None
    if field.enum_values:
        # `select` says these are the values; `combo` says these are the
        # shortcuts. A numeric arm is open the same way a `str` arm is:
        # `size: number | auto` takes any number beside its keyword. A format
        # field is `<alias Literal> | str` — the engine's names for that slot's
        # kind, plus any d3 spec — so a select there makes `,.0f` unauthorable.
        # Only a `str` arm earns the combo: `zero` is `bool | 'auto'` and
        # `title.level` is `int | 'auto'`, where "type anything else" is false,
        # and a text box would take what neither arm accepts. A `bool` arm is
        # closed, so those selects carry it in full (see the enum_values
        # assembly below).
        return "combo" if "str" in arms or arms & _NUMERIC_TYPES else "select"
    arms = {arm for arm in arms if not arm.startswith("one of: ")}
    if arms == {"str", "bool"}:
        # A name beside a switch (`incremental: <column> | false`): free text takes
        # the name and the switch's two values ride along as shortcuts, since a
        # text box would write `false` as a column called false.
        return "combo"
    if not arms or not arms <= _SCALAR_TYPES:
        return None
    if arms == {"bool"}:
        return "checkbox"
    if arms <= _NUMERIC_TYPES:
        return "number"
    # Text is the fallback only when a string is actually one of the arms.
    # `style.axis.labels.bound` is `bool | float | None`: a text box there takes
    # anything, and neither arm accepts what it takes.
    return "text" if "str" in arms else None


def _scalar(value: Raw) -> str | int | float | bool | list[str] | None:
    """The authored value, when the widget set can hold it.

    A list of scalars is held as a list rather than dropped: `y: [revenue, cost]`
    is the shape the `list` widget exists for, and returning None there is the
    empty-control-on-a-two-series-chart bug.
    """
    if isinstance(value, (str, int, float, bool)):
        return value
    # Strings only, matching the one list `_widget_for` hands out a control for:
    # a `list[float]` has no widget, so coercing its items to text here would
    # only fill a control that is never rendered.
    if isinstance(value, list) and all(isinstance(item, str) for item in value):
        return list(value)
    return None


def _format_config_display(value: Mapping[str, Raw]) -> str:
    """A read-only display string for an authored `format:` object: spec plus
    set affix fields, so the panel does not show the format as ``unset``."""
    parts = [f'"{value["spec"]}"'] if value.get("spec") else []
    for key in ("prefix", "suffix"):
        if value.get(key):
            parts.append(f'{key}="{value[key]}"')
    for key in ("notation", "sign_placement", "repeat"):
        if value.get(key):
            parts.append(f"{key}={value[key]}")
    return " ".join(parts) if parts else "(no spec or affix set)"


def _drills_into(field: grammar.Field) -> str | None:
    """The one model this field opens as a group, or None.

    Exactly one model or nothing: a union carrying a scalar arm as well
    (`visible: bool | str | SingleRowBoolProbe | None`) is two shapes at once
    and a group would show only half of it, and a container holds 0..n of them,
    which is a sub-form rather than a group. A model's own shorthand (`border:
    "1px solid red"`) is not a second shape: the schema leaves it out of `arms`.
    """
    if field.container is not None or len(field.models) != 1:
        return None
    return field.models[0] if field.arms == field.models else None


@dataclass(frozen=True)
class _Scope:
    """What one descent step knows that the model alone does not."""

    #: Absolute path a property of the target is written at.
    writes_at: str
    #: The dotted keys the file authors.
    authored: frozenset[str]
    #: Dotted keys this target does not offer, as exact matches or prefixes.
    drop: tuple[str, ...]
    #: The format aliases in force.
    aliases: tuple[str, ...]
    #: The named queries visible here.
    queries: Mapping[str, Raw]
    channel_options: tuple[str, ...]
    channel_options_complete: bool


def _suppressed(
    node: Raw, model: str, is_root: bool, queries: Mapping[str, Raw]
) -> tuple[str, ...]:
    """Dotted keys this target does not offer, as exact matches or prefixes.

    The two model-keyed tables are here rather than beside their mirror in
    `_takes_a_list` because they withhold controls the walk reaches four levels
    deeper, under models that have no idea which object they hang off.
    """
    rules = _rule_key(model, node)
    withheld = (
        *(
            key
            for key, guard in _NOT_DESIGN_ON.get(rules, ())
            # Truthiness, not presence: the validator this mirrors tests
            # `not var.options.query`, so an authored `query: ""` is no query.
            if guard is None or not _dotted(node, guard)
        ),
        *(
            key
            for field, key, _ in _VALUE_CONFLICTS.get(rules, ())
            if isinstance(node.get(field), list)
        ),
    )
    exclusive = _START_OR_STACK.get(rules)
    if exclusive is not None:
        start, stack, stacking = exclusive
        if node.get(start) is not None:
            withheld = (*withheld, stack)
        if _dotted(node, stack) in stacking:
            withheld = (*withheld, start)
    needs = _GROUP_NEEDS.get(rules)
    if needs is not None and exclusive is not None:
        group, color, stack = needs
        if getattr(node, group, None) is not None:
            withheld = (*withheld, color, stack)
        elif (
            getattr(node, color, None) is None
            or _dotted(node, stack) not in exclusive[2]
        ):
            withheld = (*withheld, group)
    # Not in the table above, because the table restates rules and this one asks
    # the renderer's. `required: true` on a variable with nothing to satisfy it
    # raises before a query runs, and `renderer.py` answers with a board error and
    # no variables strip — so the checkbox that did it stamps no path and has no
    # click target left to undo it from. Absent is `variable_value_is_absent`
    # rather than falsiness for the reason that predicate exists: `default: false`
    # on a checkbox is a value, and a guard keyed on truthiness would withhold a
    # control that works.
    level_or_pivot = _LEVEL_OR_PIVOT.get(rules)
    if level_or_pivot is not None:
        level, pivot = level_or_pivot
        if node.get(level) is not None:
            withheld = (*withheld, *pivot)
        if any(node.get(channel) for channel in pivot):
            withheld = (*withheld, level)
    if model == grammar.VARIABLE_MODEL:
        if variable_value_is_absent(node.get("default")):
            withheld = (*withheld, "required")
        # Where the renderer reads bounds, writing one can strand the default or promote the
        # variable to an input its default was never valid for, and either is
        # the edit the panel cannot take back.
        bounded = traits_of(_resolved_input(node, queries)).bounds != "none"
        withheld = (
            *withheld,
            *(
                f
                for f in ("min", "max", "step")
                if not bounded or not _variable_bound_is_safe(node, queries, f)
            ),
        )
    if not is_root:
        return (*_NOT_DESIGN_PATHS, *_ROOT_ONLY, *withheld)
    return (*_NOT_DESIGN_PATHS, *_NESTED_ONLY, *withheld)


def _probe(variable: Raw, queries: Mapping[str, Raw]) -> str:
    """A board holding only `variable`, as text.

    Every named query is there as a stub: the compiler checks that a variable's
    `query:` names one, never what it returns. The same goes for the source: a
    variable bound to a `table.column` compiles to an SQL options query that must
    have one, and whether it comes from the board or a folder's `meta.yml`, which
    this verb never sees, nothing here runs it.
    """
    board: dict[str, Raw] = {"title": "probe", "source": "probe"}
    if queries:
        board["queries"] = {
            name: {"type": "values", "rows": [{"stub": 1}]} for name in queries
        }
    board["variables"] = {"probe": variable}
    return yaml.safe_dump(board, sort_keys=False)


def _resolved_input(variable: Raw, queries: Mapping[str, Raw]) -> str:
    """The input the compiler settles on for `variable`: `auto` resolves from its other fields."""
    written = variable.get("input")
    if written not in (None, "auto"):
        return str(written)
    compiled = engine_compile_standalone(_probe(variable, queries))
    return parse_document(compiled.document_json())["variables"][0]["input"]


def _variable_accepts(variable: Raw, queries: Mapping[str, Raw], **edit: Raw) -> bool:
    """Whether the compiler still takes this variable after that edit.

    Asked rather than restated, and this is the one rule on the surface where
    asking is possible: the compile is the compiler, and the plan under no given
    values is the run's own check of every default against its input, so every
    branch they carry — the per-input type check, the daterange's arity, the
    option list against `data_type` — answers here at no cost and a copy of them
    could not drift. The tables above exist because their rules have no such
    entry point; where one does, a table would be the wrong shape.

    Both calls, because the engine validates a variable in that many steps and
    skipping either asks a different question than a run will: `input:` defaults
    to `auto` and resolves from the *other* authored fields, so setting `min:`
    does not bound a slider, it makes the variable a slider and then bounds it;
    and the default is judged against the resolved input only at plan time.
    """
    try:
        compiled = engine_compile_standalone(_probe({**variable, **edit}, queries))
        plan_board(
            compiled,
            None,
            builtins=None,
            now=datetime.now(UTC),
            strict=False,
            active_tab_only=False,
            only_charts=None,
        )
    except (_engine.CompileError, ExecutionError):
        return False
    return True


def _variable_bound_is_safe(
    variable: Raw, queries: Mapping[str, Raw], field: str
) -> bool:
    """Whether a numeric control can be written at all without breaking the board.

    `min:`/`max:`/`step:` and `default:` are one decision spelled as two fields,
    which is the shape `input:` has — but a bound is free numeric text rather
    than a finite enum, so there is nothing to narrow and the question becomes
    whether *any* value breaks. It is not a repairable break: Cloud renders the
    error with no SVG, and nothing stamps the path the panel would need for the
    undo.

    Two ways to break, and the field only tells you which probe answers:

    - *Type.* A bounded input's default must be a number. When it is not, one
      probe with an arbitrary value settles all three fields at once, and
      `step` is in the guard for this reason alone.
    - *Crossing.* Once the default is numeric, only `min`/`max` are compared
      against it, and a bound is monotone: if the value one step past the
      default is refused then every value past it is too, and the control is a
      trap for half its domain. `step` is compared against nothing, so a numeric
      default leaves it an ordinary control.

    A `bool` default takes the type probe, not the crossing one. `bool`
    subclasses `int`, so `isinstance` alone would call it numeric and hand
    `step` the early-out below — but numeric is exactly what a number input says
    it is not, and a slider puts it in front of that check.
    """
    default = variable.get("default")
    if not isinstance(default, (int, float)) or isinstance(default, bool):
        return _variable_accepts(variable, queries, **{field: 0})
    if field == "step":
        return True
    across = default + 1 if field == "min" else default - 1
    return _variable_accepts(variable, queries, **{field: across})


def _absolute(writes_at: str, key: str) -> str:
    if not writes_at or key.startswith("["):
        return writes_at + key
    return f"{writes_at}.{key}"


def _dotted(node: Raw, path: str) -> Raw:
    """The value at a dotted key on a board node, or None where it stops."""
    for segment in path.split("."):
        if not isinstance(node, dict):
            return None
        node = node.get(segment)
        if node is None:
            return None
    return node


def _rule_key(model: str, node: Raw) -> str:
    """The key this node's compiler rules are filed under.

    Its model, except where the model backs more than one `type:` and the
    validators branch on the discriminator rather than on the class — there, the
    authored type. One lookup, so every chart rule reads the same key, and a rule
    written for one of the two tags cannot reach the other.

    `_CONDITIONAL_GROUPS` is deliberately not a caller: it is keyed on style
    models, which this never renames.
    """
    if model in _BY_DISCRIMINATOR:
        return str(node.get("type", model))
    return model


def _takes_a_list(rules: str, name: str, node: Raw) -> bool:
    """Whether this chart, as authored, accepts a multi-value `name`.

    Four tables, one question. A control the compiler will not take is one whose
    every use fails, and the panel that broke the board cannot repair it; the
    save endpoint's re-parse only backstops that, and it cannot see the ones
    here that fire past parse.
    """
    if name in _NEVER_A_LIST.get(rules, ()):
        return False
    for field, key, expected in _VALUE_CONFLICTS.get(rules, ()):
        if name != field:
            continue
        authored = _dotted(node, key)
        if bool(authored) if expected is None else authored == expected:
            return False
    conflict = _LIST_CONFLICTS.get(rules)
    if conflict is not None and name == conflict[0]:
        # `is not None` mirrors the validator, which tests presence: an authored
        # `color: ""` collides there while passing a truthiness check here.
        if any(node.get(other) is not None for other in conflict[1]):
            return False
    return not any(
        gated == name and not node.get(needs)
        for needs, gated in _REQUIRED_WITH_LIST.get(rules, {}).items()
    )


def _describe(
    model: str,
    node: Raw,
    prefix: str,
    ancestors: frozenset[str],
    scope: _Scope,
    description: str = "",
) -> DesignNode:
    """One model's controls and groups, recursed to the leaves.

    Bounded by `_CHILD_TARGETS`, which the target walk descends instead; the
    `ancestors` guard is defense in depth for a self-referential style model.

    `description` is the description of the *field that introduced this call* —
    not a property of `model` itself — so the root call leaves it at the
    default "" and the one recursive call site (below) passes the introducing
    `Field.description` along.
    """
    if not grammar.is_model(model):
        return DesignNode(
            model=model, properties={}, children={}, description=description
        )

    properties: dict[str, DesignProperty] = {}
    children: dict[str, DesignNode] = {}
    node = node if isinstance(node, dict) else {}
    rules = _rule_key(model, node)
    extenders = grammar.keys_that_extend(model)
    for field in grammar.model_fields(model):
        # Both sets name *board and chart* fields, so they only mean what they
        # say at the target's own level. Deeper in the style graph the same bare
        # names belong to different models entirely — `Style.charts` is the
        # chart-style subtree, `LayoutStyle.rows` is a gap style,
        # `AxisXStyle.grid` is gridlines, `AxisXStyle.type` is a scale-type
        # select — and matching them by name amputated 23 real groups and
        # controls with nothing to say so. A genuine deeper suppression is
        # spelled as a dotted key, the way `_ROOT_ONLY` does it.
        # A channel is never one of those: `TableChart.rows` names query columns
        # for the pivot's row dimension and shares only its spelling with the
        # layout container, which is what a name list cannot tell apart.
        channel = "channel" in field.facets
        if (
            not prefix
            and not channel
            and (field.name in _NOT_DESIGN or field.name in _CHILD_TARGETS)
        ):
            continue
        key = f"{prefix}{field.name}"
        if any(key == one or key.startswith(f"{one}.") for one in scope.drop):
            continue
        value = node.get(field.name)
        if field.role == "extends":
            # `theme:` is authoring sugar for `extends:`, and the one control shows
            # whichever of the two the file wrote.
            value = next(
                (node[name] for name in extenders if name in node),
                None,
            )

        if field.name == "support_table" and not prefix:
            # `SupportTable` is a nested model, so the generic walk below would
            # drill into it as a group and offer its own `entries:` field — a
            # list of a many-shape union, which projects to no control. The
            # panel's actual affordance is the field itself, as a flat `list`
            # of column names, the same shape `y:` already has.
            prop = _support_table_property(node, model, field, key, scope)
            if prop is not None:
                properties["support_table"] = prop
            continue

        group = _drills_into(field)
        if group is not None:
            # A group the panel cannot bring into existence one control at a
            # time is not a group it can offer: writing `details.expanded_title`
            # on a board with no `details:` mints `{expanded_title: …}`, which
            # is missing the required `summary`, and the board stops parsing.
            # The schema's own answer covers a rule (`MultiplesConfig` wanting
            # `rows` or `columns`) the same as a required field. Offering these
            # needs a form that writes the whole object at once.
            if not grammar.empty_is_valid(group):
                continue
            conditional = _CONDITIONAL_GROUPS.get(model, {}).get(field.name)
            if conditional is not None:
                sibling_name, required_value = conditional
                if node.get(sibling_name) != required_value:
                    continue
            if group in ancestors:
                # Unreachable while the group graph stays acyclic, which
                # `test_the_group_graph_is_acyclic_so_the_ancestor_guard_never_fires`
                # pins. Raising rather than skipping keeps the walk finite the
                # same way, without the failure mode a skip would have: a
                # whole group vanishing from the panel with nothing to say so.
                raise ValueError(
                    f"design group {key!r} reaches its own ancestor {group!r}; "
                    "the nested-model graph is no longer acyclic"
                )
            child = _describe(
                group,
                value,
                f"{key}.",
                ancestors | {group},
                replace(scope, channel_options=(), channel_options_complete=False),
                description=field.description,
            )
            # An empty group is a drill-in that opens onto nothing.
            if child.properties or child.children:
                children[field.name] = child
            continue

        widget = _widget_for(field)
        if widget is None:
            continue
        conflict = _LIST_CONFLICTS.get(rules)
        if (
            conflict is not None
            and field.name in conflict[1]
            and isinstance(node.get(conflict[0]), list)
        ):
            continue
        pair, gated = _PIVOT_ARITY.get(rules, ((), ()))
        standing = [n for n in pair if node.get(n) is not None]
        # Offered when the file already holds one: the gate is there to stop the
        # panel *creating* the illegal shape, and a board hand-authored into it
        # was broken before any click — clearing this is the edit that fixes it.
        if field.name in gated and not standing and node.get(field.name) is None:
            continue
        required = (
            field.required
            or any(
                node.get(sibling) is not None
                for sibling in _REQUIRED_WITH.get(rules, {}).get(field.name, ())
            )
            # Only while the chart is actually pivoting: a flat table clears its
            # `rows:` freely, and the raise needs a `columns:` to fire at all.
            or (
                standing == [field.name] and any(node.get(n) is not None for n in gated)
            )
        )
        if widget == "list" and not _takes_a_list(rules, field.name, node):
            # The field admits a list in general, this chart will not take one,
            # and a text box holds a name rather than a list of them. One entry
            # *is* that name. More than one has no honest spelling in a text
            # box: `[revenue, cost]` invites an edit inside the brackets, and
            # the whole bracketed string then writes as one column name — legal
            # for the `str` arm, so the save endpoint's re-parse passes it.
            value = _scalar(value)
            if isinstance(value, list):
                if len(value) != 1:
                    continue
                value = value[0]
            widget = "text"
        enum_values = field.enum_values
        if enum_values is not None and "bool" in field.arms:
            # A `bool | <Literal> | None` slot is a real boolean that also
            # takes a named mode -- `axis_x.ticks.visible` is `bool | "auto"`.
            # Offering only the literal would strip the control down to its
            # mode and leave an authored true/false unreachable: the panel
            # could neither show it nor put it back. The bool arm is closed
            # (exactly two values), so unlike a `str` arm it can be offered in
            # full rather than left to a combo's free text.
            enum_values = (True, False) + tuple(
                v for v in enum_values if not isinstance(v, bool)
            )
        if enum_values is None and set(field.arms) == {"str", "bool"}:
            enum_values = (True, False)
        options_complete = enum_values is not None and widget == "select"
        if channel and scope.channel_options and enum_values is None:
            # The query's statically-inferred output columns, as suggestions:
            # `combo` keeps the input free-text because the offer can be
            # partial (a projection the skeleton cannot name), and
            # `options_complete` says which — a consumer may close a complete
            # offer into a choice, never a partial one. A `list` control
            # keeps its widget and gains the same suggestions.
            enum_values = scope.channel_options
            options_complete = scope.channel_options_complete
            if widget == "text":
                widget = "combo"
        if enum_values is None and widget == "text" and "font_family" in field.facets:
            # The wheel knows which faces it ships — offered as shortcuts, the
            # way a format field offers its aliases. Combo keeps free text:
            # any CSS family or stack stays authorable.
            enum_values = offered_font_families()
            widget = "combo"
        if enum_values and "format" in field.facets:
            # The field's Literal is the engine's own names, which is all a
            # wheel can know; the aliases this node's scope authors are legal
            # here too, and offering the snapshot alone tells an author the
            # alias they wrote themselves is not a value. The dedup keeps the
            # offer honest where a `style.formats` key spells a predefined
            # name, which redefines it rather than adding a second entry.
            enum_values += tuple(a for a in scope.aliases if a not in enum_values)
        if (
            enum_values
            and model == grammar.VARIABLE_MODEL
            and field.name in ("input", "data_type")
        ):
            # `input:` (and `data_type:`) and `default:` are one decision
            # spelled as two fields, and the panel writes one at a time. Eight
            # of the thirteen input types break a variable defaulting to a
            # string, past the save gate; `data_type: number` breaks one whose
            # options are words. The values the compiler takes are the values
            # on offer — the rest are a control that only fails, which is the
            # rule the tables above serve and this one can reach exactly.
            enum_values = tuple(
                value
                for value in enum_values
                if _variable_accepts(node, scope.queries, **{field.name: value})
            )
        # A writable combo would overwrite an authored format object and drop its
        # affix; `format: null` stays editable.
        shown = (
            _format_config_display(value)
            if "format" in field.facets and isinstance(value, dict)
            else _scalar(value)
        )
        properties[field.name] = DesignProperty(
            widget=widget,
            arms=field.arms,
            value=shown,
            authored_here=_absolute(scope.writes_at, key) in scope.authored,
            required=required,
            description=field.description,
            enum_values=enum_values,
            default_repr=field.default_repr,
            options_complete=options_complete,
            facets=field.facets,
            list_only=field.container == "list",
            readonly=isinstance(value, dict) and "format" in field.facets,
            minimum=field.bounds.get("ge"),
            exclusive_minimum=field.bounds.get("gt"),
            maximum=field.bounds.get("le"),
            exclusive_maximum=field.bounds.get("lt"),
        )
    return DesignNode(
        model=model,
        properties=properties,
        children=children,
        description=description,
    )


@dataclass(frozen=True)
class _Target:
    """The nearest design target at or above a path, and what its scope holds."""

    node: Raw
    model: str
    path: str
    writes_at: str
    aliases: tuple[str, ...]
    queries: Mapping[str, Raw]


def _model_of(node: Raw, hint: str | None, *, at_root: bool) -> str | None:
    """The model a board node is, or None where nothing on it is styled here.

    A bare string names a chart or a file, and a lone `ref:` is the definition
    in another file: the only control on either is `ref`, and every edit to it
    repoints rather than styles. The click resolves up, the way an unwalked
    path already does.
    """
    if not isinstance(node, dict) or set(node) == {"ref"}:
        return None
    if hint is not None:
        return hint
    if "type" in node:
        return grammar.chart_model(node["type"])
    return grammar.ROOT_MODEL if at_root else grammar.NESTED_BOARD_MODEL


def _is_target(
    node: Raw, model: str | None, *, at_root: bool, tab_pane: bool = False
) -> bool:
    """Whether this node is something a user can click and style.

    Every model is a target except a layout container that carries no content
    of its own — an empty row or col is scaffolding, and offering its
    board-level properties would bury the chart the user actually clicked. A
    tab pane always is: its tab is the handle the user clicked.
    """
    if model is None:
        return False
    if model != grammar.NESTED_BOARD_MODEL or at_root or tab_pane:
        # The root board is always a target — it owns the frame, and a
        # charts-only board (no title, no text) is valid, so gating it on
        # content would drop the whole board-level surface.
        return True
    return any(node.get(field) is not None for field in _CONTENT_FIELDS)


def _unwrap(node: Raw, writes_at: str) -> tuple[Raw, str]:
    """`- my_chart: {type: bar, …}` is a chart, not a mapping of one.

    A documented layout shape the compiler stamps `rows.N`, same as an inline
    chart, but it is a plain map of one entry whose key is no board key. Unwrapped,
    the walk never reached the chart and a click resolved up to the board — where
    a save wrote board-level keys. The name is a wrapper key, so the chart's own
    YAML sits one segment deeper, the same hop a grid item needs.
    """
    if isinstance(node, dict) and len(node) == 1:
        ((name, only),) = node.items()
        if isinstance(only, dict) and name not in grammar.board_keys():
            return only, _absolute(writes_at, join_path([name]))
    return node, writes_at


def _hop(node: Raw, segments: list[str]) -> tuple[Raw, int, str, str | None] | None:
    """Consume one child-target hop from the front of `segments`.

    Returns the child, how many segments it took, the suffix that hop adds to
    `writes_at` — which is the consumed segments except under a grid item, whose
    content lives one level deeper than the renderer stamps it — and the model
    the hop itself names, for a child whose own keys cannot.
    """
    if not isinstance(node, dict):
        return None
    head, rest = segments[0], segments[1:]
    if head in ("rows", "cols") and rest and rest[0].isdigit():
        items = node.get(head) or []
        index = int(rest[0])
        if index >= len(items):
            return None
        return items[index], 2, f"{head}.{index}", None
    if head == "tabs" and rest:
        tabs = node.get(head) or {}
        if rest[0] not in tabs:
            return None
        return tabs[rest[0]], 2, join_path(("tabs", rest[0])), None
    if head == "grid" and len(rest) >= 2 and rest[0] == "items":
        if not rest[1].isdigit():
            return None
        items = (node.get(head) or {}).get("items") or []
        index = int(rest[1])
        if index >= len(items):
            return None
        return items[index]["item"], 3, f"grid.items.{index}.item", None
    if head in ("charts", "variables") and rest:
        named = node.get(head) or {}
        if rest[0] not in named:
            return None
        hint = grammar.VARIABLE_MODEL if head == "variables" else None
        return named[rest[0]], 2, f"{head}.{rest[0]}", hint
    return None


def _scope_queries(
    node: Raw, model: str | None, inherited: Mapping[str, Raw]
) -> Mapping[str, Raw]:
    """The named queries visible inside `node`, given its parent's.

    Nested boards may declare their own `queries:`; a chart's bare name
    resolves innermost-first, which the descent accumulates the same way it
    does format aliases.
    """
    if model not in _BOARDS or not node.get("queries"):
        return inherited
    return {**inherited, **node["queries"]}


def _scope_aliases(
    node: Raw, model: str | None, inherited: tuple[str, ...]
) -> tuple[str, ...]:
    """The format alias names offered inside a scope.

    A nested board (a tab included) that authors its own `style:` scopes its
    `formats` onto the parent's key by key, as the cascade does; a scope that
    authors `style:` without touching `formats` inherits the parent's table
    unchanged. Aliases an `extends:` template defines are in no scope's table
    here — resolving one is a read, and this half of the verb performs no I/O.
    """
    style = node.get("style") if model in _BOARDS else None
    if not isinstance(style, dict) or "formats" not in style:
        return inherited
    return tuple(dict.fromkeys((*inherited, *style["formats"])))


_BOARDS = frozenset({grammar.ROOT_MODEL, grammar.NESTED_BOARD_MODEL})


def _resolve(board: Raw, path: str) -> _Target:
    """The nearest design target at or above `path`, and the aliases in force there.

    A click lands on whatever the renderer stamped — often a leaf (`title`) or a
    bare container (`rows.0`), neither of which is something to style. Walking
    *down* and remembering the last target is O(depth) and gives the same answer
    as popping segments off a whole-board map, without building one. The root
    board is always a target, so the walk always terminates on something.

    The format aliases come back with it because they are a property of the
    walk, not of the node: they are whatever is in force at the innermost
    enclosing scope — the parent's table merged with anything that scope
    authors of its own — which only the descent knows.
    """
    node, walked, writes_at = board, "", ""
    aliases = _scope_aliases(board, grammar.ROOT_MODEL, ())
    queries = _scope_queries(board, grammar.ROOT_MODEL, {})
    found = _Target(board, grammar.ROOT_MODEL, "", "", aliases, queries)
    segments = split_path(path) if path else []
    while segments:
        hop = _hop(node, segments)
        if hop is None:
            break
        child, taken, suffix, hint = hop
        walked = _absolute(walked, join_path(segments[:taken]))
        node, writes_at = _unwrap(child, _absolute(writes_at, suffix))
        model = _model_of(node, hint, at_root=False)
        aliases = _scope_aliases(node, model, aliases)
        queries = _scope_queries(node, model, queries)
        segments = segments[taken:]
        if model is not None and _is_target(
            node, model, at_root=False, tab_pane=suffix.startswith(("tabs.", "tabs["))
        ):
            found = _Target(node, model, walked, writes_at, aliases, queries)
    return found


def _query_columns(query: Raw) -> tuple[tuple[str, ...], bool]:
    """The output columns one authored query declares, where they are static.

    Schema queries answer only at execution time; a cross-file ref is
    authored elsewhere. Both degrade to no suggestions rather than a guess. The
    second return says whether the columns name every output — heterogeneous
    values rows and unnameable SQL projections make the offer partial.
    """
    if isinstance(query, str):
        return sql_output_columns(query)
    if not isinstance(query, dict):
        return (), False
    if "sql" in query:
        return sql_output_columns(query["sql"]) if query["sql"] else ((), False)
    if "columns" in query:
        return tuple(query["columns"]), True
    if query.get("rows"):
        first = tuple(query["rows"][0])
        return first, all(set(row) == set(first) for row in query["rows"])
    return (), False


def _entry_names(entries: Raw) -> list[str] | None:
    """The entries as the `list` widget's bare-string spelling would write
    them back, or None when that spelling would lose something.

    A mapping of anything beyond `source` carries what the bare name cannot —
    a `format`, a `label`, an aggregate — so a key added to an entry later is
    caught by construction instead of silently round-tripping through a check
    written for today's optional fields.
    """
    names: list[str] = []
    for entry in entries:
        if isinstance(entry, str):
            names.append(entry)
        elif isinstance(entry, dict) and set(entry) == {"source"}:
            names.append(entry["source"])
        else:
            return None
    return names


def _entry_column(entry: Raw) -> str:
    """The query column one entry reads."""
    if isinstance(entry, str):
        return entry
    return next(
        entry[key] for key in ("source", "per_series", "percent") if key in entry
    )


def _support_table_attach_blocked(node: Raw, model: str) -> bool:
    """Whether offering an *empty* support_table attach point would itself be
    the edit that breaks the board — every check here is decidable from the
    authored node alone, with no query run.

    - A chart type the schema refuses a `support_table` on, or a multi-metric
      `y:` list (`chart.support_table` accepts only `per_series:`/`by_measure:`
      entries there, which this control cannot author).
    - `multiples:` — the engine refuses `support_table` unconditionally once a
      chart facets into panels.
    - No `x:` — the engine's support-table strip requires an x-encoding to align
      its columns to.
    - `color:` — a color-encoded chart is long-format, and the correct entry
      there is `per_series:`, which this control cannot author; the engine's ambiguous-source
      check would also fire on it the moment a query returns more than one
      row per x, which this verb cannot see coming.

    A bar's orientation (vertical: rows above/below the plot; horizontal:
    value columns beside it) is not itself a blocker — both attach cleanly,
    and the empty attach point this offers authors no `position:`, so the
    chart's own default resolves it either way without this verb needing to
    know which orientation the query's actual rows will resolve to.

    - `style.axis_y.mirror` on a bar — a mirrored axis reserves its own
      chrome on both edges of the category axis, and if the query's actual
      rows resolve the bar horizontal that axis is the one the column block
      sits beside; the two reservations can together starve the plot below
      the width floor on an otherwise ordinary card. Line/area never resolve
      horizontal — their strip only ever costs height — so this is a bar-only
      risk.
    """
    chart_type = node.get("type")
    return (
        not grammar.accepts(model, {"type": chart_type, "support_table": ["x"]})
        or isinstance(node.get("y"), list)
        or node.get("multiples") is not None
        # The strip aligns to the chart's `x`; a chart naming no channel binds
        # one at render, but the control is offered once it is named here.
        or not node.get("x")
        or bool(node.get("color"))
        or (chart_type == "bar" and bool(_dotted(node, "style.axis_y.mirror")))
    )


def _support_table_property(
    node: Raw, model: str, field: grammar.Field, key: str, scope: _Scope
) -> DesignProperty | None:
    """The `support_table` control for a chart, or None where offering one would
    itself be the edit that breaks the board.

    Read-only whenever the authored block holds more than a source-name list
    can carry (see `_entry_names`) — shown so the panel does not pretend the
    strip is empty, saved from nowhere so it is never rewritten. An *unset*
    block only gets the editable, empty attach point past
    `_support_table_attach_blocked`.
    """
    table = node.get("support_table")
    if table is None:
        if _support_table_attach_blocked(node, model):
            return None
        value: list[str] | None = None
        readonly = False
    else:
        entries = table if isinstance(table, list) else table["entries"]
        bare = _entry_names(entries)
        value = bare if bare is not None else [_entry_column(e) for e in entries]
        readonly = bare is None
    return DesignProperty(
        widget="list",
        arms=field.arms,
        value=value,
        authored_here=_absolute(scope.writes_at, key) in scope.authored,
        required=False,
        description=field.description,
        enum_values=scope.channel_options or None,
        default_repr=field.default_repr,
        # A channel by decision, not by the schema's facet: `enum_values` here
        # are the query's column suggestions, a free-text offer rather than a
        # vocabulary the control restricts input to. Without the marker, a
        # consumer that treats `enum_values` as closed choices writes a bare
        # suggestion straight onto `support_table`, which is not a column name
        # at that position — it is the whole block. The block is a nested
        # spec, so the schema marks no facet on it; this control is the one
        # that has a column offer.
        facets=("channel",),
        list_only=True,
        readonly=readonly,
    )


def _channel_columns(
    node: Raw, queries: Mapping[str, Raw]
) -> tuple[tuple[str, ...], bool]:
    """Column suggestions for the target's channel controls, or none.

    A bare string is a named query where the scope defines one, and the SQL
    shorthand otherwise — the same call the normalizer makes. Anything that is
    not this chart's own statically-readable query (a dangling name, a
    cross-file ref) parses as neither and offers nothing.
    """
    query = node.get("query")
    if isinstance(query, str):
        # `queries.name` is legal chart-ref spelling; the normalizer strips
        # the prefix before its registry lookup, so this lookup does too.
        named = queries.get(query.removeprefix("queries."))
        return _query_columns(named) if named is not None else sql_output_columns(query)
    return _query_columns(query)


def design_target(board: Path, path: str, *, project: Project) -> DesignTarget:
    """The design target for `path` on the board at `board`, read through the store.

    Mirrors `describe_board`: project content is reached only through a
    `Project` handle, never a raw filesystem read, so a host with a different
    store (Cloud's git-blob project) works unchanged.
    """
    from dbt_charts.agent_api._paths import resolve_board_path

    resolved = resolve_board_path(board, project)
    return build_design_target(resolved.read_text(), path)


def build_design_target(yaml_text: str, path: str) -> DesignTarget:
    """The design target for `path`, from board YAML already in hand.

    The target-only public form of `build_design`: what `design_target` and
    every consumer that reads no mapping call. Split from `design_target`
    because a host that already holds the text (a Cloud editor buffer, an
    unsaved draft) has nothing to resolve, and forcing it through a path would
    mean writing the buffer to a store to read it back. No I/O at all.
    """
    return build_design(yaml_text, path)[0]


def build_design(yaml_text: str, path: str) -> tuple[DesignTarget, dict[str, Any]]:
    """`build_design_target` plus the mapping the board was read from.

    The mapping is the board as written, before migration — what a host reads
    when the target cannot answer for the text (the written `type:` behind a
    `histogram`, a variable's raw `input:`). It rides along because the target
    is built from it: the board is scanned once, and the mapping and the source
    map are two walks over that one tree.

    Raises:
        ParseError: The text is not YAML, or its board is not one the grammar describes.
    """
    node = compose_yaml(yaml_text)
    # The index first: construction flattens merge keys into the tree in
    # place (`<<: *anchor` becomes the anchor's own key nodes), and the map
    # has to read the board as written.
    authored = frozenset(
        build_source_index_from_node(node, yaml_text, "<design-target>").source_map
    )
    mapping = mapping_from_node(node, yaml_text)
    board = prepare_board_mapping(mapping)
    if (refusal := grammar.refusal(grammar.ROOT_MODEL, board)) is not None:
        raise ParseError(f"Board schema validation failed: {refusal}")
    if authored.intersection(grammar.keys_that_extend(grammar.ROOT_MODEL)):
        # `theme:` is authoring sugar for `extends:`, so the source map holds
        # the spelling the file used while the walk asks for the one the panel
        # offers. Read apart, a board plainly using a theme renders an empty
        # theme control.
        #
        # The top-level keys exactly, not any `*.theme`: `extends` is `_ROOT_ONLY`,
        # so a nested board's is withheld and there is no control for a nested
        # `rows.0.theme` to fill.
        authored |= {"extends"}
    target = _resolve(board, path)
    options, complete = _channel_columns(target.node, target.queries)
    scope = _Scope(
        writes_at=target.writes_at,
        authored=authored,
        drop=_suppressed(target.node, target.model, target.path == "", target.queries),
        aliases=target.aliases,
        queries=target.queries,
        channel_options=options,
        channel_options_complete=complete,
    )
    described = _describe(
        target.model, target.node, "", frozenset({target.model}), scope
    )
    return DesignTarget(
        model=target.model,
        properties=described.properties,
        children=described.children,
        path=target.path,
        writes_at=target.writes_at,
    ), mapping
