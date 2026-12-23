"""Regenerate the packaged skill pages (`dct skills chart|styling|theme`).

Each page is `skill_pages/<name>.md.j2` (orientation, the Finish loop, a few
one-line rules, section order) plus tables pulled from the engine at generation
time: the board JSON Schema, the Typer CLI, the diagnostics registry, the
format and palette registries, the Jinja helpers. `skill_pages/allowlist.yml`
names which keys and sections to show in full; it carries no descriptions,
types or values, and a name the engine no longer has fails generation.

Run via: uv run python dbt-charts/scripts/gen_skill_pages.py
Writes:  dbt-charts/src/dbt_charts/ai/skills/<name>/SKILL.md
See skill_pages/README.md for the allowlist grammar.
"""

from __future__ import annotations

import functools
import re
import sys
from pathlib import Path
from typing import Any, NamedTuple

import typer
import typer.core
import yaml
from jinja2 import Environment, FileSystemLoader, StrictUndefined

from dbt_charts import _engine
from dbt_charts.core.board_grammar import board_grammar, board_json_schema
from dbt_charts.core.text.predefined_formats import (
    GRAIN_NAMES,
    PREDEFINED_NATIVE,
    PREDEFINED_SPECS,
    PREDEFINED_TIME_SPECS,
)

_DBT_CHARTS_DIR = Path(__file__).resolve().parents[1]
SOURCE_DIR = Path(__file__).resolve().parent / "skill_pages"
SKILLS_DIR = _DBT_CHARTS_DIR / "src" / "dbt_charts" / "ai" / "skills"
PAGES = ("chart", "styling", "chart-recipes")

# Generated spans are wrapped in these so the byte share can be measured.
_OPEN, _CLOSE = "\x02", "\x03"
_SUMMARY_MAX_WORDS = 12
_ALSO_MAX_WORDS = 32
PROBLEMS: list[str] = []


def _load() -> dict[str, Any]:
    with (SOURCE_DIR / "allowlist.yml").open() as f:
        return yaml.safe_load(f)


_Command = Any  # type-state: explicit_any — typer vendors its own click Command
_Json = dict[str, Any]  # a JSON Schema node: the engine's schema is untyped here


class _Field(NamedTuple):
    name: str
    prop: _Json
    required: bool

    @property
    def description(self) -> str:
        return str(self.prop.get("description", ""))

    @property
    def enum_values(self) -> list[Any] | None:
        arms = [self.prop, *self.prop.get("anyOf", [])]
        values = [v for arm in arms for v in arm.get("enum", [])]
        return values or None


class _Model(NamedTuple):
    name: str
    doc: str
    fields: list[_Field]


def _without_expressions(node: Any) -> Any:
    """*node* without the expression a style value may hold instead: no model, documented once
    in prose. A model's copy under `style:` reads as the model."""
    if isinstance(node, list):
        return [_without_expressions(v) for v in node]
    if not isinstance(node, dict):
        return node
    out = {k: _without_expressions(v) for k, v in node.items()}
    if "$ref" in out:
        out["$ref"] = out["$ref"].removesuffix("InStyle")
    arms = [a for a in out.get("anyOf", []) if a != {"$ref": "#/$defs/Expression"}]
    if "anyOf" in out and len(arms) == 1:
        del out["anyOf"]
        out = {**arms[0], **out}
    elif "anyOf" in out:
        out["anyOf"] = arms
    return out


@functools.cache
def _defs() -> dict[str, Any]:
    schema = _without_expressions(board_json_schema())
    defs = schema["$defs"]
    assert isinstance(defs, dict)
    return {"Board": schema, **defs}


def _model(name: str) -> _Model:
    d = _defs()[name]
    required = set(d.get("required", []))
    return _Model(
        name,
        d.get("description", ""),
        [_Field(k, p, k in required) for k, p in d.get("properties", {}).items()],
    )


def _refs(node: Any) -> list[str]:
    """The `$defs` names a property reaches, at any depth of list, map or union."""
    if isinstance(node, dict):
        own = [node["$ref"].rsplit("/", 1)[1]] if "$ref" in node else []
        return own + [r for v in node.values() for r in _refs(v)]
    if isinstance(node, list):
        return [r for v in node for r in _refs(v)]
    return []


def _variants(name: str) -> list[str]:
    """The models a tagged union selects between; a plain model is itself."""
    d = _defs()[name]
    picked = [r for arm in d.get("allOf", []) for r in _refs(arm.get("then", {}))]
    if not picked and "properties" not in d and "anyOf" in d:
        picked = _refs(d["anyOf"])
    return list(dict.fromkeys(picked)) or [name]


def _names(names: list[str]) -> str:
    return ", ".join(f"`{n}`" for n in names)


def _first_sentence(text: str) -> str:
    text = " ".join(text.split())
    for m in re.finditer(r"[.!?](?=\s+[A-Z`'\"(])", text):
        head = text[: m.end()]
        if not re.search(r"\b(e\.g|i\.e|vs|etc)\.$", head):
            return head
    return text


def _summary(text: str, where: str, *, max_words: int = _SUMMARY_MAX_WORDS) -> str:
    first = _first_sentence(text).rstrip(".")
    if len(first.split()) > max_words:
        head = re.split(r"[;:] ", first)[0]
        if 3 <= len(head.split()) <= max_words:
            return head
    if len(first.split()) > max_words:
        PROBLEMS.append(
            f"{where}: first sentence is {len(first.split())} words "
            f"(max {max_words}); shorten it in the model: {first!r}"
        )
    return first


# --- model walking -------------------------------------------------------------


def _nested_models(field: _Field) -> list[str]:
    """The models a field holds, a discriminated union read as its variants."""
    return [
        variant for n in _nested_names(field) for variant in dict.fromkeys(_variants(n))
    ]


def _nested_names(field: _Field) -> list[str]:
    """The models a field names, a union itself and not yet its variants."""
    return list(dict.fromkeys(n for n in _refs(field.prop) if not n.endswith("Ref")))


def _resolve(path: str) -> tuple[_Model, str]:
    """Walk `Root.field.field` or `chart:bar.field` to a model; return it and its YAML path."""
    root, *steps = path.split(".")
    if root.startswith("chart:"):
        tag = root.removeprefix("chart:")
        chart_models = board_grammar()["chart_models"]
        if tag not in chart_models:
            raise KeyError(
                f"{path}: no chart type {tag!r}; have {sorted(chart_models)}"
            )
        model, shown = _model(chart_models[tag]), []
    else:
        if root not in _defs():
            raise KeyError(f"{path}: no model {root!r}")
        model, shown = _model(root), []
    for step in steps:
        step, _, pick = step.partition("=")
        field = next((f for f in model.fields if f.name == step), None)
        if field is None:
            raise KeyError(f"{path}: {model.name} has no field {step!r}")
        nested = _nested_models(field)
        if pick:
            nested = [n for n in nested if n == pick]
        if len(nested) != 1:
            raise KeyError(
                f"{path}: {model.name}.{step} reaches {nested}; "
                "the allowlist path must reach exactly one model"
            )
        model = _model(nested[0])
        shown.append(step)
    return model, ".".join(shown)


def _object_model(path: str, nested: str | None) -> tuple[_Model, str, set[str]]:
    """An allowlist object's model, its YAML path, and the fields only its `nested`
    model adds (appended to the model's own)."""
    model, shown = _resolve(path)
    if nested is None:
        return model, shown, set()
    have = {f.name for f in model.fields}
    extra = [f for f in _model(nested).fields if f.name not in have]
    return (
        model._replace(fields=[*model.fields, *extra]),
        shown,
        {f.name for f in extra},
    )


def _only_tag(model: _Model) -> str:
    """The one `type:` spelling a variant model is selected by."""
    values = _field(model, "type", model.name).enum_values
    if values is None or len(values) != 1:
        raise ValueError(f"{model.name}.type is not a single tag: {values}")
    return str(values[0])


def _field(model: _Model, key: str, where: str) -> _Field:
    field = next((f for f in model.fields if f.name == key), None)
    if field is None:
        raise KeyError(
            f"{where}: {model.name} has no field {key!r} "
            f"(renamed or removed? have {[f.name for f in model.fields]})"
        )
    return field


_SCALARS = {
    "string": "text",
    "integer": "int",
    "number": "number",
    "boolean": "bool",
}
_MAX_ENUM = 16


def _arm_label(arm: _Json) -> str:
    """One arm of a type: a scalar, `mapping`, `list of X`, `map of X` or `name` (a long enum)."""
    if "$ref" in arm:
        return "mapping"
    if "enum" in arm:
        return "name"
    match arm.get("type"):
        case "array":
            return f"list of {_label(arm.get('items', {}))}"
        case "object" if isinstance(arm.get("additionalProperties"), dict):
            return f"map of {_label(arm['additionalProperties'])}"
        case "object":
            return "mapping"
        case str(scalar):
            return _SCALARS[scalar]
        case _:
            return "any"


def _label(prop: _Json) -> str:
    arms = prop.get("anyOf") or [prop]
    names = (_arm_label(a) for a in arms if a.get("type") != "null")
    return "|".join(dict.fromkeys(names))


def _type_label(field: _Field) -> str:
    """Compact type: enum members, scalar names, `mapping`, `list of X`, `map of X`."""
    values = field.enum_values
    if values is None or len(values) > _MAX_ENUM:
        return _label(field.prop)
    arms = field.prop.get("anyOf", [])
    scalars = [_SCALARS[a["type"]] for a in arms if a.get("type") in _SCALARS]
    members = [str(v).lower() if isinstance(v, bool) else str(v) for v in values]
    return "|".join([*scalars, *members])


def _default(field: _Field) -> str:
    d = field.prop.get("default")
    if isinstance(d, bool):
        return str(d).lower()
    return "" if d in (None, {}, []) else str(d)


_MAX_SHAPE_KEYS = 8


def _opens(field: _Field) -> bool:
    return field.name != "font" and not any(
        n.endswith("ChartMarksStyle") for n in _nested_names(field)
    )


def _shape(field: _Field, depth: int) -> str | None:
    """A mapping field's keys as `{a, b: {c, d}}`, a nested mapping opened `depth` more levels.

    None when the field is not a mapping, its models differ in keys, or they have
    more than `_MAX_SHAPE_KEYS` keys: their own allowlisted section lists them. A
    `font` stays `{}`: the same typography keys repeat in every slot. One chart
    type's nested marks stay `{}`: an entry such as `layers[]` stands for every type.
    """
    nested = _nested_names(field)
    if not nested or "mapping" not in _type_label(field).split("|"):
        return None
    fields = _model(nested[0]).fields
    keys = [f.name for f in fields]
    if any([f.name for f in _model(name).fields] != keys for name in nested[1:]):
        return None
    if len(fields) > _MAX_SHAPE_KEYS:
        return None
    inner = [
        f"{f.name}: {(depth and _opens(f) and _shape(f, depth - 1)) or '{}'}"
        if _type_label(f) == "mapping"
        else f.name
        for f in fields
    ]
    return "{" + ", ".join(inner) + "}"


def _line(field: _Field, where: str, *, full: bool, tag: str = "") -> str:
    typ = _type_label(field)
    if shape := _shape(field, 1):
        typ = typ.replace("mapping", shape)
    default = _default(field)
    meta = ", ".join(
        x
        for x in (
            tag,
            typ if typ != "text" else "",
            f"default {default}" if default else "",
        )
        if x
    )
    text = (
        " ".join(field.description.split()).rstrip(".")
        if full
        else _summary(field.description, f"{where}.{field.name}")
    )
    return f"- `{field.name}`{f' ({meta})' if meta else ''}: {text}"


# --- generated blocks ----------------------------------------------------------


# Chart shapes the world names that dbt Charts draws by composing existing fields
# rather than by a `type:` tag. The value spells the recipe out: an author who
# looked for the noun and did not find it gets no help from a bare pointer to the
# docs. No noun here may be a `type:` tag
# (tests/ai/skills/test_gen_skill_pages.py).
_CHART_SHAPE_RECIPES = {
    "streamgraph": "type: area with color: and style.stack: center",
    "stacked_area": "type: area with color: and style.stack: zero",
    "stacked_bar": "type: bar with color: and style.stack: zero",
    "grouped_bar": "type: bar with color: and style.stack: none",
    "clustered_bar": "type: bar with color: and style.stack: none",
    "horizontal_bar": "type: bar with style.orientation: horizontal",
    "column": "type: bar with style.orientation: vertical",
    "100% stacked": "type: bar or type: area with color: and style.stack: normalize",
    "percent_stacked_bar": "type: bar with color: and style.stack: normalize",
    "normalized_bar": "type: bar with color: and style.stack: normalize",
    "small_multiples": "multiples.rows: <column> (or multiples.columns:) on a cartesian chart",
    "trellis": "multiples.rows: <column> (or multiples.columns:) on a cartesian chart",
    "faceted": "multiples.rows: <column> (or multiples.columns:) on a cartesian chart",
    "dual_axis": (
        "layers: on a cartesian chart, with axis_y.position: right on the "
        "added layer for its own y-axis"
    ),
    "combo": (
        "layers: on a cartesian chart, with axis_y.position: right on the "
        "added layer for its own y-axis"
    ),
    "bar_and_line": (
        "layers: on a cartesian chart, with axis_y.position: right on the "
        "added layer for its own y-axis"
    ),
    # The _column nouns promise a vertical layout, which orientation inference
    # doesn't guarantee for a categorical x — style.orientation: vertical is
    # explicit here, unlike the plain _bar recipes above.
    "stacked_column": "type: bar with style.orientation: vertical, color:, and style.stack: zero",
    "grouped_column": "type: bar with style.orientation: vertical, color:, and style.stack: none",
    "clustered_column": "type: bar with style.orientation: vertical, color:, and style.stack: none",
    "row_chart": "type: bar with style.orientation: horizontal",
    "vertical_bar": "type: bar with style.orientation: vertical",
    "stream_chart": "type: area with color: and style.stack: center",
    # Shapes composed from a base plus a `layers:` entry, or from one family
    # pointed at an unusual column. Measured by rendering each recipe and
    # looking at it, not by reasoning about whether it ought to work.
    "lollipop": (
        "type: bar with style.marks.bar.band_width thinned to a stem, plus a "
        "layers: scatter on the same y (style.marks.bar.size, a fixed pixel width, "
        "thins the bar too and wins over band_width)"
    ),
    "bullet": (
        "type: bar with style.stack: zero, style.series_order: data and color: "
        "on the qualitative range column — one row per (category, band) — plus "
        "a layers: bar on the value and a layers: line on the target, both "
        "reading their own one-row-per-category source via layers[].query "
        "(sharing the ranges' rows multiplies each by the band count). Thin "
        "the value bar with style.marks.bar.band_width so the ranges stay "
        "visible, give the target style.marks.line.curve: step with "
        "connect: false for the goal tick, and set style.orientation: vertical"
    ),
    "slope": (
        "type: line with a two-category x and color: on the series column "
        "(year-shaped x values resolve to a continuous temporal scale, which "
        "fills in the span between the pair)"
    ),
    "bump": (
        "type: line on a rank column with color: on the series column (the data "
        "is entity x period x rank, so without it the rows collide on the "
        "period key) and a descending style.axis_y.scale.continuous.domain "
        "(e.g. [6, 1]) so rank 1 is on top"
    ),
    "dot_plot": (
        "type: scatter with a categorical x and a measure y; for several dots "
        "per category use long-format rows with color: on the series column "
        "rather than layers:, which keeps the shape rotatable"
    ),
    "cleveland_dot_plot": (
        "type: scatter with a categorical x and a measure y; for several dots "
        "per category use long-format rows with color: on the series column "
        "rather than layers:, which keeps the shape rotatable"
    ),
    "dumbbell": (
        "type: bar with y_start for one end and y for the other, thinned to a "
        "stem with style.marks.bar.band_width (0.03), plus a layers: scatter "
        "on each end. The y dot wears the stem's legend color, so paint only "
        "the y_start dot, with layers[].style.marks.point.color"
    ),
    "barbell": (
        "type: bar with y_start for one end and y for the other, thinned to a "
        "stem with style.marks.bar.band_width (0.03), plus a layers: scatter "
        "on each end. The y dot wears the stem's legend color, so paint only "
        "the y_start dot, with layers[].style.marks.point.color"
    ),
    "connected_dot_plot": (
        "type: bar with y_start for one end and y for the other, thinned to a "
        "stem with style.marks.bar.band_width (0.03), plus a layers: scatter "
        "on each end. The y dot wears the stem's legend color, so paint only "
        "the y_start dot, with layers[].style.marks.point.color"
    ),
    "ranged_dot": (
        "type: bar with y_start for the low end, drawn as a pale interval "
        "(color: from style.color.categorical.palette), plus a layers: "
        "scatter on the point estimate"
    ),
    "floating_bar": "type: bar with y_start, so the bar runs from y_start to y instead of from zero",
    "range_bar": "type: bar with y_start, so the bar runs from y_start to y instead of from zero",
    "waterfall": (
        "type: bar with y_start and y from a running total the query "
        "computes over one row per step (SUM(delta) OVER (ORDER BY ord) - "
        "delta and SUM(delta) OVER (ORDER BY ord), ord unique per step; the "
        "opening and closing totals are rows starting at 0), color: on the "
        "query's own direction column pinned with board category_colors, "
        "style.overlap: full so each step's bar fills its band instead of "
        "splitting into a grouped slot, and style.orientation: vertical"
    ),
    "bridge_chart": (
        "type: bar with y_start and y from a running total the query "
        "computes over one row per step (SUM(delta) OVER (ORDER BY ord) - "
        "delta and SUM(delta) OVER (ORDER BY ord), ord unique per step; the "
        "opening and closing totals are rows starting at 0), color: on the "
        "query's own direction column pinned with board category_colors, "
        "style.overlap: full so each step's bar fills its band instead of "
        "splitting into a grouped slot, and style.orientation: vertical"
    ),
    "candlestick": (
        "type: bar with y_start: low and y: high as a thin wick, plus a "
        "layers: bar with y_start: open and y: close as the body. Same-color "
        "convention: color: on the query's session column on both the base "
        "bar and the body layer, with style.marks.bar.border.width: 0 to drop "
        "the knockout outline and border.radius: 0 for square candles. "
        "Ink-outline convention: no color: on the base "
        "bar (an ink palette slot), color: on the body layer alone, and "
        "style.marks.bar.border in ink"
    ),
    "ohlc": (
        "type: bar with y_start: low and y: high as a thin wick, plus a "
        "layers: bar with y_start: open and y: close as the body. Same-color "
        "convention: color: on the query's session column on both the base "
        "bar and the body layer, with style.marks.bar.border.width: 0 to drop "
        "the knockout outline and border.radius: 0 for square candles. "
        "Ink-outline convention: no color: on the base "
        "bar (an ink palette slot), color: on the body layer alone, and "
        "style.marks.bar.border in ink"
    ),
    "stock_chart": (
        "type: bar with y_start: low and y: high as a thin wick, plus a "
        "layers: bar with y_start: open and y: close as the body. Same-color "
        "convention: color: on the query's session column on both the base "
        "bar and the body layer, with style.marks.bar.border.width: 0 to drop "
        "the knockout outline and border.radius: 0 for square candles. "
        "Ink-outline convention: no color: on the base "
        "bar (an ink palette slot), color: on the body layer alone, and "
        "style.marks.bar.border in ink"
    ),
    "gantt": (
        "type: bar with a date y and a date y_start, style.orientation: "
        "horizontal so time runs left to right, keeping the query's row "
        "order rather than the usual value-descending default"
    ),
}


class Generator:
    def __init__(self, mark: bool) -> None:
        self.cfg = _load()
        self.mark = mark

    def _wrap(self, text: str) -> str:
        return f"{_OPEN}{text}{_CLOSE}" if self.mark else text

    def s(self, key: str) -> str:
        """A surface macro, left for `agent_api.skill_render` to expand per surface."""
        return f"{{{{ s_{key} }}}}"

    def cli(self, text: str) -> str:
        """Text that only the CLI surface sees."""
        return f"{{{{#if_surface cli}}}}{text}{{{{/if_surface}}}}"

    def tool(self, text: str) -> str:
        """Text that only the tool surface sees."""
        return f"{{{{#if_surface tool}}}}{text}{{{{/if_surface}}}}"

    def tool_files(self, text: str) -> str:
        """Tool-surface text for a host that also has file tools."""
        return self.tool(f"{{{{#if_tool write_file}}}}{text}{{{{/if_tool}}}}")

    def tool_commands(self) -> str:
        """The tool-surface counterpart of `commands()`: the same loop as tool calls."""
        return (
            "{{#if_surface tool}}"
            "| Tool | What it does |\n|---|---|\n"
            "| `execute_sql(source=SOURCE, sql=SQL)` | Run SQL on a source; "
            "CSV under a byte budget, so use LIMIT. |\n"
            "| `render_board(yaml_content=YAML)` | Run the board's queries and return what "
            "each chart draws (values, ranges, value labels), any problems, and the "
            "board's preview URL. |\n"
            '{{#if_tool search_files}}| `search_files(text="")` | List the project\'s boards; a keyword '
            "searches them; each hit's `board_path` is what `render_board` takes "
            "as `path`. |\n{{/if_tool}}"
            "{{#if_tool find_queries}}| `find_queries(text)` | First for a data question: "
            "boards, queries, cached rows (age); `execute_sql(board=PATH, "
            'sql="… FROM {{ queries.NAME.cache }}")` reads them free. |\n'
            "{{/if_tool}}"
            "{{#if_tool write_file}}"
            "| Your host's file tools | Read, write and change board files; "
            "`render_board(path=BOARD)` then checks the saved file. |\n"
            "{{/if_tool}}"
            "| `get_skill(name)` | Read another skill page. |"
            "{{/if_surface}}"
        )

    def keys(self, name: str) -> str:
        """Key list for one allowlisted object, then its unlisted keys by name."""
        spec = self.cfg["objects"][name]
        model, shown, nested_only = _object_model(spec["path"], spec.get("nested"))
        where = f"objects.{name}"
        detail = set(spec.get("detail", []))

        def tag(f: _Field) -> str:
            return "nested only" if f.name in nested_only else ""

        lines = [
            _line(f, where, full=k in detail, tag=tag(f))
            for k in spec["keys"]
            if (f := _field(model, k, where))
        ]
        rest = [
            f
            for f in model.fields
            if f.name not in [*spec["keys"], *spec.get("hide", [])]
            and not f.name.startswith("_")
        ]
        label = f"`{spec.get('label', shown or model.name)}`"
        if not lines:
            return self._wrap(f"{label}: {_names([f.name for f in rest])}.")
        out = [f"{label}:", *lines]
        if rest and spec.get("also", True) is not False:
            out.append("Also exist:")
            out.extend(
                f"- `{f.name}`{f' ({tag(f)})' if tag(f) else ''}: "
                + _summary(
                    f.description, f"{where}.{f.name}", max_words=_ALSO_MAX_WORDS
                )
                for f in rest
            )
        return self._wrap("\n".join(out))

    def rules(self, name: str) -> str:
        """Cross-field rules a model declares, as the engine states them."""
        spec = self.cfg["rules"][name]
        stated = board_grammar()["rules"][spec["model"]]
        for part in spec["only"]:
            if not any(part in rule for rule in stated):
                raise KeyError(
                    f"rules.{name}: no {spec['model']} rule contains {part!r}"
                )
        picked = [r for r in stated if any(part in r for part in spec["only"])]
        return self._wrap("\n".join(f"- {rule.rstrip('.')}." for rule in picked))

    def key(self, path: str) -> str:
        """One key named in prose (`chart:bar.style.axis_y.title.visible`), as its
        YAML path; its last step must be a field of the model the rest reaches."""
        parent, _, name = path.rpartition(".")
        model, shown = _resolve(parent)
        _field(model, name, f"key {path}")
        return self._wrap(f"`{'.'.join(p for p in (shown, name) if p)}`")

    def key_names(self, name: str) -> str:
        """Every key of an object as a bare comma list (closed objects, e.g. style root)."""
        model, _ = _resolve(self.cfg["objects"][name]["path"])
        return self._wrap(", ".join(f"`{f.name}`" for f in model.fields))

    def enum(self, path: str, key: str) -> str:
        model, _ = _resolve(path)
        field = _field(model, key, path)
        if field.enum_values is None:
            raise ValueError(f"{path}.{key} is not an enum")
        return self._wrap(", ".join(f"`{v}`" for v in field.enum_values))

    def chart_types(self) -> str:
        """Per chart type: the shared keys it takes, then its own keys in full."""
        variants = board_grammar()["chart_models"]
        shared = set(self.cfg["objects"]["chart_common"]["keys"])
        out = []
        for entry in self.cfg["chart_types"]:
            tag, keys = entry["type"], entry.get("keys", [])
            if tag not in variants:
                raise KeyError(f"chart_types: no chart type {tag!r}")
            model = _model(variants[tag])
            where = f"chart_types.{tag}"
            for k in keys:
                _field(model, k, where)
            required = [f.name for f in model.fields if f.required and f.name != "type"]
            takes = [k for k in keys if k in shared]
            have = {f.name for f in model.fields}
            lacks = [
                k for k in self.cfg["objects"]["chart_common"]["keys"] if k not in have
            ]
            parts = [f"requires {_names(required)}"] if required else []
            if takes:
                parts.append(f"takes {_names(takes)}")
            if lacks:
                parts.append(f"rejects {_names(lacks)}")
            out.append(f"- `{tag}`" + (": " + "; ".join(parts) if parts else ""))
            out.extend(
                "  " + _line(_field(model, k, where), where, full=False)
                for k in keys
                if k not in shared
            )
        listed = {e["type"] for e in self.cfg["chart_types"]}
        rest = [t for t in variants if t not in listed]
        out.append("Also exist: " + _names(rest) + ".")
        return self._wrap("\n".join(out))

    def positional(self) -> str:
        """The channels a chart naming none binds its query's columns to, per family and
        column count, from the binder's own table."""
        from dbt_charts.core.query.positional import POSITIONAL_CHANNELS

        groups: dict[tuple[tuple[int, tuple[str, ...]], ...], list[str]] = {}
        for family, by_count in POSITIONAL_CHANNELS.items():
            groups.setdefault(tuple(sorted(by_count.items())), []).append(family)
        out = [
            ", ".join(f"`{family}`" for family in families)
            + ": "
            + " or ".join(f"`{', '.join(channels)}`" for _, channels in orders)
            for orders, families in groups.items()
        ]
        return self._wrap("; ".join(out))

    def query_types(self) -> str:
        """Query kinds beyond SQL: each variant's `type` and its model's own summary."""
        kinds: dict[str, list[str]] = {}
        for cls in _variants("Query"):
            model = _model(cls)
            tag = _only_tag(model)
            if tag != "sql":
                kinds.setdefault(tag, []).append(
                    _first_sentence(model.doc).rstrip(".").lower()
                )
        out = [f"`{t}` ({', or '.join(dict.fromkeys(d))})" for t, d in kinds.items()]
        return self._wrap(", ".join(out))

    def layer_types(self) -> str:
        """The mark types a chart `layers:` entry can take, from its layer models."""
        field = _field(_model("BarChart"), "layers", "layer_types")
        tags = [_only_tag(_model(n)) for n in _nested_models(field)]
        return self._wrap(_names(tags))

    def _recipes(self) -> dict[str, list[str]]:
        """Allowlisted recipe text to every noun that names it, in allowlist order."""
        nouns: dict[str, list[str]] = {}
        for noun, recipe in _CHART_SHAPE_RECIPES.items():
            nouns.setdefault(recipe, []).append(noun.replace("_", " "))
        unknown = [n for n in self.cfg["recipes"] if n not in _CHART_SHAPE_RECIPES]
        if unknown:
            raise KeyError(
                f"recipes: no recipe named {unknown}; have {list(_CHART_SHAPE_RECIPES)}"
            )
        return {
            _CHART_SHAPE_RECIPES[n]: nouns[_CHART_SHAPE_RECIPES[n]]
            for n in self.cfg["recipes"]
        }

    def recipe_names(self) -> str:
        """The allowlisted noun of each named-shape recipe."""
        self._recipes()
        return self._wrap(_names([n.replace("_", " ") for n in self.cfg["recipes"]]))

    def recipes(self) -> str:
        """Every named-shape recipe, its nouns joined, as the chart-type error spells it."""
        lines = [
            f"- {', '.join(nouns)}: {recipe}"
            for recipe, nouns in self._recipes().items()
        ]
        return self._wrap("\n".join(lines))

    def commands(self) -> str:
        cmds = _cli_commands()
        rows = ["| Command | What it does |", "|---|---|"]
        for row in self.cfg["commands"]:
            cmd = cmds[row["cmd"]]
            if cmd.help is None:
                raise ValueError(f"`dct {row['cmd']}` has no help text")
            paras = _paragraphs(cmd.help)
            if "line" in row:
                if row["line"] not in cmd.help:
                    raise KeyError(
                        f"commands: {row['line']!r} is not in `dct {row['cmd']}` help"
                    )
                form = row["line"]
            else:
                form = _form(cmd, row)
            if "option" in row:
                option = next(
                    p
                    for p in cmd.params
                    if isinstance(p, typer.core.TyperOption) and row["option"] in p.opts
                )
                if option.help is None:
                    raise ValueError(f"`dct {row['cmd']} {row['option']}` has no help")
                text = option.help
            else:
                text = " ".join(_sentences(paras[a])[b] for a, b in row["pick"])
            rows.append(f"| {self._wrap(f'`{form}`')} | {self._wrap(text)} |")
        return "\n".join(rows)

    def helper(self, name: str) -> str:
        """A Jinja query helper: signature, summary and the docs of the listed args."""
        import inspect

        from dbt_charts.core.template import parameterized as p

        maker = {
            "filter": p.make_filter_helper,
            "filter_date_range": p.make_filter_date_range_helper,
        }
        fn = (
            p.make_identifier_helper({}, p.get_dialect("duckdb"))
            if name == "identifier"
            else maker[name](_placeholder, None)
        )
        full = inspect.signature(fn, eval_str=True)
        shown = full.replace(
            parameters=[
                p for p in full.parameters.values() if p.kind is not p.VAR_KEYWORD
            ]
        )
        sig = re.sub(r" -> .*", "", str(shown).replace("*, ", ""))
        if any(q.kind is q.VAR_POSITIONAL for q in shown.parameters.values()):
            # The helper checks its own arity, to raise a coded error: show what it takes.
            sig = f"({', '.join(self.cfg['helpers'][name])})"
        doc = inspect.getdoc(fn) or ""
        summary = doc.splitlines()[0].rstrip(".")
        args = dict(re.findall(r"^\s{4}(\w+): (.+(?:\n\s{8}.+)*)", doc, re.M))
        extra = [
            f"`{a}`: {' '.join(args[a].split())}"
            for a in self.cfg["helpers"][name]
            if args[a]
        ]
        text = f"- `{name}{sig}`: {summary}." + ("".join(f" {e}" for e in extra))
        return self._wrap(text)

    def formats(self) -> str:
        """Each format name beside what the engine prints for a sample value."""
        specs = PREDEFINED_SPECS
        out = []
        for group in self.cfg["formats"]:
            out.extend(
                f"`{name}` "
                + _engine.format_number(
                    _engine.number_locale("en-US"), specs[name]["d3"], group["sample"]
                )
                + specs[name]["suffix"]
                for name in group["names"]
            )
        shown = {n for g in self.cfg["formats"] for n in g["names"]}
        rest = [*PREDEFINED_NATIVE, *(n for n in specs if n not in shown)]
        return self._wrap(", ".join(out) + ". Also exist: " + _names(rest))

    def time_format_names(self) -> str:
        return self._wrap(_names([*PREDEFINED_TIME_SPECS, *GRAIN_NAMES]))

    def themes(self) -> str:
        """One row per built-in theme: canvas, heading type, palette, and its note."""
        from importlib_resources import files

        root = files("dbt_charts.core") / "defaults" / "themes"
        rows = [
            "| Theme | Canvas | Headings | Colors | Note |",
            "|---|---|---|---|---|",
        ]
        for name in self.cfg["themes"]:
            canvas = _theme_value(root, name, ("style", "background"))
            palette = _theme_value(root, name, ("style", "palettes", "category"))
            chrome = _theme_value(root, name, ("style", "palettes", "chrome"))
            family = _theme_value(root, name, ("style", "fonts", "heading", "family"))
            heading = "serif" if family.endswith(", serif") else "sans-serif"
            notes = _theme_value(root, name, ("notes",))
            rows.append(
                f"| `{name}` | {_canvas_word(canvas, chrome)} | {heading} | `{palette}` "
                f"| {notes} |"
            )
        return self._wrap("\n".join(rows))

    def palettes(self, family: str) -> str:
        """Palette names of one family; a `-dark` twin is folded into its base name."""
        from dbt_charts.core.models.palette import (
            PALETTE_WARN_RECOMMENDATIONS,
            build_palette_index,
        )
        from dbt_charts.core.models.schema_names import _DEFAULTS_DIR, _role_stops

        index = build_palette_index(_DEFAULTS_DIR / "palettes")
        # Warned palettes draw but are never recommended, and a role-stop palette is no `palette:` name,
        # so agents aren't offered either.
        names = [
            n
            for n, e in index.items()
            if e["family"] == family
            and n not in PALETTE_WARN_RECOMMENDATIONS
            and n not in _role_stops
        ]
        dark = [n for n in names if n.endswith("-dark")]
        bases = [n for n in names if n not in dark]
        text = _names(bases)
        if family == "categorical":
            text = ", ".join(
                f"`{n}` ({len(_palette(n)['colors'])})" for n in sorted(bases)
            )
        if dark:
            lone = [b for b in bases if f"{b}-dark" not in dark]
            if lone or len(dark) != len(bases):
                raise ValueError(
                    f"palettes({family}): not every palette has a -dark fork"
                )
            text += " (each also as `<name>-dark`)"
        return self._wrap(text)

    def stops(self, scaffold: str) -> str:
        """A scaffold's addressable stops: declared numeric endpoints around `1-N`."""
        data = _palette(scaffold)
        declared = sorted(int(a) for a in data["aliases"] if str(a).isdigit())
        parts = [
            *(str(n) for n in declared if n < 1),
            f"1-{len(data['colors'])}",
            *(str(n) for n in declared if n > len(data["colors"])),
        ]
        return ", ".join(f"`{part}`" for part in parts)

    def data_extensions(self) -> str:
        from dbt_charts.core.file_refs import INLINE_FILE_SOURCE_SUFFIXES

        return self._wrap(", ".join(f"`{e}`" for e in INLINE_FILE_SOURCE_SUFFIXES))

    def source_types(self) -> str:
        from typing import get_args

        from dbt_charts.core.sources.models import SourceConfig

        wanted = self.cfg["source_types"]
        have = {
            t
            for m in get_args(SourceConfig)
            for t in get_args(m.model_fields["type"].annotation)
        }
        missing = [t for t in wanted if t not in have]
        if missing:
            raise KeyError(
                f"source_types: {missing} are not source types; have {sorted(have)}"
            )
        return self._wrap(", ".join(f"`{t}`" for t in wanted))


def _theme_value(root: Any, name: str, path: tuple[str, ...]) -> str:
    """A theme's value at `path`, following `extends` up the built-in chain."""
    data = yaml.safe_load((root / f"{name}.yaml").read_text())
    node: Any = data
    for key in path:
        node = node.get(key) if isinstance(node, dict) else None
    if node is not None:
        return str(node)
    parent = data.get("extends")
    if parent is None:
        raise KeyError(f"theme {name}: no {'.'.join(path)} in its extends chain")
    return _theme_value(root, parent, path)


def _palette(name: str) -> dict[str, Any]:
    """A palette file with its `extends` parent's colors and aliases merged underneath."""
    from dbt_charts.core.models.palette import build_palette_index
    from dbt_charts.core.models.schema_names import _DEFAULTS_DIR

    entry = build_palette_index(_DEFAULTS_DIR / "palettes")[name]
    data = yaml.safe_load(entry["path"].read_text())
    if data.get("extends"):
        parent = _palette(data["extends"])
        data = {
            "colors": data.get("colors") or parent["colors"],
            "aliases": {**parent["aliases"], **data.get("aliases", {})},
        }
    return data


def _scaffold_hex(token: str, chrome: str) -> str:
    """A theme color token (`dbt-grays.white`, `chrome[12]`, `#FEFCF9`) as hex."""
    if token.startswith("#"):
        return token
    step = re.fullmatch(r"([\w-]+)\[(\d+)\]", token)
    name, key = step.groups() if step else token.split(".")
    data = _palette(chrome if name == "chrome" else name)
    aliases = data.get("aliases") or {}
    value = aliases[key] if key in aliases else data["colors"][int(key) - 1]
    while not value.startswith("#"):
        value = aliases[value]
    return value


def _canvas_word(token: str, chrome: str) -> str:
    """`dark`, `cream` or `white` for a theme's canvas color token.

    ``chrome`` is the scaffold palette the theme binds to the ``chrome`` role.
    """
    resolved = _scaffold_hex(token, chrome)
    hexcolor = resolved.lstrip("#")
    r, g, b = (int(hexcolor[k : k + 2], 16) / 255 for k in (0, 2, 4))
    if 0.2126 * r + 0.7152 * g + 0.0722 * b < 0.5:
        return "dark"
    return "cream" if r - b > 0.01 else "white"


@functools.cache
def _cli_app() -> typer.Typer:
    from dbt_charts.cli.main import app

    return app


def _cli_commands() -> dict[str, _Command]:
    group = typer.main.get_command(_cli_app())
    assert isinstance(group, typer.core.TyperGroup)
    return dict(group.commands)


def _placeholder(*_: Any) -> str:
    return "?"


def _paragraphs(help_text: str) -> list[str]:
    """Help paragraphs, minus the `\\b` example blocks and the Examples list."""
    paras = [" ".join(p.split()) for p in re.split(r"\n\s*\n", help_text.strip())]
    return [p for p in paras if not p.startswith(("\x08", "Examples:"))]


def _sentences(text: str) -> list[str]:
    parts = re.split(r"(?<=[.!?])\s+(?=[A-Z`-])", text.strip())
    return [p for p in parts if p]


def _form(cmd: _Command, row: dict[str, Any]) -> str:
    """`dct <cmd> <ARGS> --flag value` from the command's real arguments and options."""
    flags = row.get("flags", [])
    known = {o for p in cmd.params for o in getattr(p, "opts", [])}
    for flag in flags:
        if flag.split()[0] not in known:
            raise KeyError(
                f"commands: `dct {row['cmd']}` has no option {flag.split()[0]!r}"
            )
    args = [
        str(p.name).upper()
        for p in cmd.params
        if p.param_type_name == "argument" and p.name in row.get("args", [])
    ]
    missing = [a for a in row.get("args", []) if a.upper() not in args]
    if missing:
        raise KeyError(f"commands: `dct {row['cmd']}` has no argument {missing}")
    return " ".join(["dct", row["cmd"], *args, *flags])


def render_pages(
    *, mark: bool = False, names: tuple[str, ...] = PAGES, strict: bool = True
) -> dict[str, str]:
    gen = Generator(mark)
    env = Environment(
        loader=FileSystemLoader(SOURCE_DIR),
        undefined=StrictUndefined,
        keep_trailing_newline=True,
        trim_blocks=True,
        lstrip_blocks=True,
        autoescape=False,
    )
    env.globals.update(
        {
            n: getattr(gen, n)
            for n in dir(gen)
            if not n.startswith("_")
            and callable(getattr(gen, n))
            and n not in ("mark",)
        }
    )
    PROBLEMS.clear()
    pages = {p: env.get_template(f"{p}.md.j2").render() for p in names}
    if PROBLEMS and strict:
        raise ValueError("\n".join(dict.fromkeys(PROBLEMS)))
    return pages


def generated_share(pages: dict[str, str]) -> dict[str, tuple[int, int]]:
    """(generated bytes, total bytes) per page, from a `mark=True` render."""
    out = {}
    for name, text in pages.items():
        generated = sum(
            len(s.encode()) for s in re.findall(f"{_OPEN}(.*?){_CLOSE}", text, re.S)
        )
        clean = text.replace(_OPEN, "").replace(_CLOSE, "")
        out[name] = (generated, len(clean.encode()))
    return out


def main() -> None:
    for name, text in render_pages().items():
        path = SKILLS_DIR / name / "SKILL.md"
        path.write_text(text)
        print(f"wrote {path.relative_to(_DBT_CHARTS_DIR)} ({len(text.encode())} bytes)")


if __name__ == "__main__":
    sys.exit(main())
