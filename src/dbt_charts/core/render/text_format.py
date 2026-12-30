"""Text render output format for AI agents.

Lays the engine's board document out as compact markdown text.
"""

from __future__ import annotations

import json
from collections.abc import Mapping, Sequence
from typing import Any

from dbt_charts.core.diagnostics import ERR_INTERNAL, Diagnostic
from dbt_charts.core.render.chart_text import ChartText, TableColumnText
from dbt_charts.core.render.errors import RenderError
from dbt_charts.core.render.rows_cap import (
    MAX_TABLE_COLUMNS_SHOWN,
    kept_rows_phrase,
    query_rows,
)
from dbt_charts.core.text.row_table import row_table

Json = dict[str, Any]  # type-state: explicit_any — a parsed JSON document, read by key
Layers = Sequence[Json]

#: Longest board text block the summary quotes verbatim; a longer one is cut
#: with an explicit note, because the summary is agent context, not a document.
TEXT_EXCERPT_CHARS = 2000


def board_text(
    document: str,
    *,
    include_data: bool,
    table_text_lines: Mapping[str, list[str]],
) -> str:
    """The engine's text document as compact markdown text for AI agents.

    ``include_data`` appends a ``## Data`` section: every query's rows,
    grouped by query name (not per chart, so a query shared by several
    charts is dumped once), capped the same way every other row-embedding
    format is (head + tail, never silent).

    ``table_text_lines`` is what the draw recorded per chart id: finished lines
    (a paginated table's row and page counts) placed verbatim under the chart.
    """
    d = json.loads(document)
    lines: list[str] = []
    _render_board(d, lines, 1, table_text_lines)
    if include_data:
        data_lines = _render_include_data(d)
        if data_lines:
            lines.append("")
            lines.extend(data_lines)
    return "\n".join(lines)


#: (rows, rows_truncated) pair _collect_query_rows accumulates per query.
_Rows = tuple[list[dict[str, Any]], dict[str, int]]  # type-state: explicit_any — rows


def _part(node: Json, key: str) -> Json:
    """`node[key]`, or an empty node: the document leaves out what a chart, a column or a board has none of."""
    return node.get(
        key, {}
    )  # type-state: silent_fallback — the document omits an empty part


def _chart_text(item: Json) -> ChartText:
    """A chart item's derived words; a failed chart carries none."""
    if "text" not in item:
        return {}
    return item["text"]


def text_chart_errors(document: str) -> list[tuple[str, str, Json]]:
    """The charts the text could not word, as (chart id, code, fields): an error the engine found
    wording one of its values, which the text shows in place of the chart."""
    found: list[tuple[str, str, Json]] = []

    def walk(board: Json) -> None:
        for item in board["items"]:
            if item["type"] == "board":
                walk(item["board"])
            elif err := _chart_text(item).get("error"):
                found.append((item["id"], err["code"], err["fields"]))

    walk(json.loads(document))
    return found


def _collect_query_rows(
    board: dict[str, Any],  # type-state: explicit_any — wire dict
    out: dict[str, _Rows],
) -> None:
    """Walk the board tree, collecting each query name's rows exactly once.

    A query shared by several charts or layers is recorded on first sight and
    skipped thereafter, so the appended data section never repeats a row set.
    Carries the query's own ``rows_truncated`` record alongside its rows —
    those rows are already head+tail-capped by ``max_rows_per_query``
    by the engine.
    """
    for item in board.get("items", []):
        if item["type"] == "board":
            _collect_query_rows(item["board"], out)
            continue
        if "error" in item:
            continue
        for name, rows, truncated in query_rows(item):
            out.setdefault(name, (rows, truncated))


def _render_include_data(
    board: dict[str, Any],  # type-state: explicit_any — wire dict
) -> list[str]:
    """Build the ``## Data`` section: one compact markdown table per query,
    with an explicit truncation note and a gap marker between the kept head
    and tail whenever the query's rows were capped — never a silent cut.
    """
    queries: dict[str, _Rows] = {}
    _collect_query_rows(board, queries)
    if not queries:
        return []
    lines = ["## Data"]
    for name, (rows, truncated) in queries.items():
        lines.append("")
        lines.append(f"### {name}")
        if truncated:
            lines.append(f"showing {kept_rows_phrase(truncated)}")
            gap_after = truncated["head"] if truncated["tail"] else None
            lines.extend(_markdown_table(rows, gap_after=gap_after))
        else:
            lines.extend(_markdown_table(rows))
    return lines


def _render_board(
    board: dict[str, Any],  # type-state: explicit_any — wire dict
    lines: list[str],
    depth: int,
    table_text_lines: Mapping[str, list[str]],
) -> bool:
    """Render a board dict to markdown lines at the given heading depth.

    Returns whether anything was appended. Only an authored title makes a
    heading: a titleless container is a row/col grouping with a synthetic id,
    so it renders its text and children in place under its parent's heading.
    """
    items = board["items"]
    title = board.get("title")
    start_len = len(lines)
    if title:
        lines.append(f"{'#' * depth} {title}")
    # A titleless container takes no heading level, so its children sit at
    # its own depth rather than skipping one.
    child_depth = depth + 1 if title else depth
    if text := board.get("text"):
        if title:
            lines.append("")
        lines.extend(_text_excerpt(text))
    for item in items:
        if item["type"] == "chart":
            _render_chart(item, lines, child_depth, table_text_lines)
        elif item["type"] == "board":
            child_lines: list[str] = []
            if _render_board(item["board"], child_lines, child_depth, table_text_lines):
                # A chart block opens with its own blank line.
                if child_lines[0]:
                    lines.append("")
                lines.extend(child_lines)
    return len(lines) > start_len


def _text_excerpt(text: str) -> list[str]:
    """Authored prose (board text, a callout's message), cut to
    ``TEXT_EXCERPT_CHARS`` with a note saying so."""
    body = text.strip()
    if len(body) <= TEXT_EXCERPT_CHARS:
        return body.split("\n")
    return [
        *body[:TEXT_EXCERPT_CHARS].split("\n"),
        f"[text cut: showing the first {TEXT_EXCERPT_CHARS} of {len(body)} characters]",
    ]


def _render_chart(
    item: dict[str, Any],  # type-state: explicit_any — wire dict
    lines: list[str],
    depth: int,
    table_text_lines: Mapping[str, list[str]],
) -> None:
    """Render a chart item to markdown lines."""
    # A chart whose query failed carries its error and no words.
    words = _chart_text(item)
    # Chart error: emit a compact error line instead of data. A chart whose
    # query failed carries its error beside no chart; one the text could not
    # format carries it among its derived words.
    err = item.get("error") or words.get("error")
    if err:
        lines.append(
            f"\n[chart error: {err['code']} {err['message']} (chart: {item['id']})]"
        )
        return

    # The channels a chart left to its result's shape are named as the engine bound them.
    chart = {
        **item["chart"],
        **words.get(
            "channels", {}
        ),  # type-state: silent_fallback — the document omits channels a chart does not name
    }
    # A map's color paints its marks; it is not a field the text names.
    if chart["type"] in ("map", "geoshape", "bubble_map", "point_map"):
        chart.pop("color", None)
    # A chart with no query (a callout) carries no rows.
    data = item.get(
        "data", []
    )  # type-state: silent_fallback — a chart with no query has no rows

    if "chart_type" not in words:
        raise RenderError.from_code(
            ERR_INTERNAL,
            message=f"the text document has no chart_type for {item['id']}",
        )
    chart_type = words["chart_type"]
    title = words.get("title") or chart.get("title") or chart.get("label") or item["id"]
    lines.append("")
    lines.append(f"{'#' * depth} {title} ({chart_type})")

    # KPI: show the value as it will be drawn (formatted), plus its support
    # line when authored. No field mappings / data summary below — a KPI has
    # neither.
    if chart_type == "kpi":
        _render_kpi_value(words, lines)
        _drawn_lines(words, lines)
        return

    # A callout's message is its whole content, often the board's headline.
    if chart_type == "callout":
        lines.append("")
        if "message" not in words:
            raise RenderError.from_code(
                ERR_INTERNAL,
                message=f"the text document has no message for {item['id']}",
            )
        lines.extend(_text_excerpt(words["message"]))
        _drawn_lines(words, lines)
        return

    # Table: each column's label and format as authored on the chart's
    # style.columns, then the preview rows as the columns paint them.
    if chart_type == "table":
        if "table" not in words:
            raise RenderError.from_code(
                ERR_INTERNAL, message=f"the text document has no table for {item['id']}"
            )
        authored_columns = words.get(
            "columns", {}
        )  # type-state: silent_fallback — a table authors no column styles by default
        columns_line = (
            _table_columns_summary(words["table"]["columns"], authored_columns)
            if data
            else ""
        )
        if columns_line:
            lines.append(f"- {columns_line}")
        if item["id"] in table_text_lines:
            lines.extend(f"- {line}" for line in table_text_lines[item["id"]])
        if data:
            lines.extend(_table_row_preview(item, data))

    # Field mappings
    layers = words.get(
        "layers", []
    )  # type-state: silent_fallback — a chart authors no overlay layers by default
    layer_queries = [q for q in query_rows(item) if q[0] != chart.get("query")]
    layer_names = {name for name, _, _ in layer_queries}
    # A custom chart's template reads its own channels: none is a field mapping.
    fields = [] if chart_type == "custom" else _field_mappings(chart, layers)
    if fields:
        lines.append(f"- {', '.join(fields)}")

    # Data summary (a table's row count is in its preview, above)
    if data and chart_type != "table":
        if "kinds" not in words:
            raise RenderError.from_code(
                ERR_INTERNAL, message=f"the text document has no kinds for {item['id']}"
            )
        # A layer's columns are summarized from the rows it draws: a query of its own
        # may hold the same column with other values.
        summary = _data_summary(
            {} if chart_type == "custom" else chart,
            data,
            item.get(
                "rows_truncated", {}
            ),  # type-state: silent_fallback — the wire dict omits this key when untruncated; {} is the documented "not truncated" sentinel
            words.get("y_range"),
            [layer for layer in layers if layer.get("query") not in layer_names],
            words["kinds"],
        )
        if summary:
            lines.append(f"- {summary}")
    for name, rows, truncated in layer_queries:
        if "layer_kinds" not in words:
            raise RenderError.from_code(
                ERR_INTERNAL,
                message=f"the text document has no layer_kinds for {item['id']}",
            )
        # A layer that names no x or y of its own reads the chart's.
        reading = [
            {**{key: chart[key] for key in ("x", "y") if key in chart}, **layer}
            for layer in layers
            if layer.get("query") == name
        ]
        summary = _data_summary(
            {},
            rows,
            truncated,
            None,
            reading,
            words["layer_kinds"][name],
        )
        lines.append(f"- {name}: {summary}")

    _drawn_lines(words, lines)


def _drawn_lines(words: ChartText, lines: list[str]) -> None:
    """The engine's ``drawn`` and ``placed`` words, as it wrote them."""
    if "drawn" in words:
        lines.append(f"- drawn: {words['drawn']}")
    if "placed" in words:
        lines.append(f"- layout: {words['placed']}")


def _render_kpi_value(
    words: ChartText,
    lines: list[str],
) -> None:
    """Append the KPI's formatted value and, when authored, its support line,
    as the engine wrote them."""
    if "kpi" not in words:
        raise RenderError.from_code(
            ERR_INTERNAL, message="the text document has no kpi words"
        )
    kpi_text = words["kpi"]
    if kpi_text.get("value"):
        lines.append(f"- value: {kpi_text['value']}")
    if "support" in kpi_text:
        lines.append(f"- support: {kpi_text['support']}")


def _table_columns_summary(
    columns: list[TableColumnText],
    authored: Json,
) -> str:
    """Build the columns line: each column's label and format name.

    The columns are the engine's bound ones, in the order they paint (a column
    authored ``visible: false`` is not among them), each with the format its
    style or the table's column defaults name; its label is the authored
    ``style.columns`` label, else the column's name.
    """
    parts = []
    for column in columns:
        name = column["key"]
        label = _part(_part(authored, name), "label") or name
        parts.append(f"{label} ({column['format']})" if column["format"] else label)
    if not parts:
        return ""
    if len(parts) > MAX_TABLE_COLUMNS_SHOWN:
        shown = parts[:MAX_TABLE_COLUMNS_SHOWN]
        more = len(parts) - MAX_TABLE_COLUMNS_SHOWN
        return f"columns: {', '.join(shown)}, +{more} more"
    return f"columns: {', '.join(parts)}"


def _markdown_table(
    rows: list[dict[str, Any]],  # type-state: explicit_any — wire rows
    *,
    gap_after: int | None = None,
) -> list[str]:
    """Render rows as a markdown table, columns taken from the first row.

    No rows means no table: the columns are unknown.
    """
    if not rows:
        return []
    return row_table(rows, list(rows[0].keys()), gap_after=gap_after).split("\n")


def _table_row_preview(
    item: dict[str, Any],  # type-state: explicit_any — wire dict
    data: list[dict[str, Any]],  # type-state: explicit_any — wire rows
) -> list[str]:
    """Build the table chart's unconditional row preview: the table's one row
    count, then the first few rows, each cell as the column's format paints it
    (the engine's ``text.table``), with an explicit note when more rows exist —
    never a silent truncation.
    """
    # ``data`` is already capped by ``max_rows_per_query``; the total is the
    # query's, so every count on a table agrees with the pagination line.
    total = item["rows_truncated"]["total"] if "rows_truncated" in item else len(data)
    preview = item["text"]["table"]["rows"]
    lines = [
        f"- showing first {len(preview)} of {total} rows"
        if total > len(preview)
        else f"- {total} rows"
    ]
    lines.extend(_markdown_table(preview))
    if "last" in item["text"]["table"]:
        cells = " | ".join(item["text"]["table"]["last"].values())
        lines.append(f"- last row ({total} of {total}): | {cells} |")
    return lines


def render_warnings_section(warnings: list[Diagnostic]) -> str:
    """Render render-time warnings as a compact markdown section.

    One line per warning: code, chart (or "board" when board-level), message.
    """
    if not warnings:
        return ""
    lines = ["", "## Warnings"]
    for warning in warnings:
        label = warning.chart or "board"  # type-state: silent_fallback — board default
        lines.append(f"- {warning.code} ({label}): {warning.message}")
    return "\n".join(lines)


def _field_display(
    node: dict[str, Any],  # type-state: explicit_any — wire dict
    key: str,
) -> str | None:
    """A wire channel's columns, comma-joined; a wide ``y`` names its authored measures."""
    return ", ".join(_data_columns(node, key)) or None


def _data_columns(
    node: dict[str, Any],  # type-state: explicit_any — wire dict
    key: str,
) -> list[str]:
    """The result-row columns a wire channel reads: a wide ``y`` reads one
    column per authored measure."""
    value = node.get(key)
    if isinstance(value, list):
        return [str(v) for v in value]
    return [str(value)] if value else []


def _field_mappings(
    chart: dict[str, Any],  # type-state: explicit_any — wire dict
    layers: Layers,
) -> list[str]:
    """Extract field mapping strings like 'x: month, y: revenue'.

    Walks the overlay ``layers`` too — a cartesian chart's overlay layers
    (bar/line/area/scatter) each carry their own ``y`` (and occasionally
    ``x``/``color``), which the base chart's fields alone would drop for a
    multi-series/overlay chart like a "created vs. solved" combo.
    """
    mappings = []
    for key in ("x", "y", "color", "size", "theta"):
        val = _field_display(chart, key)
        if val:
            mappings.append(f"{key}: {val}")
    for layer in layers:
        for key in ("x", "y", "color"):
            val = _field_display(layer, key)
            if val:
                mappings.append(f"{key}: {val}")
    return mappings


def _data_summary(
    chart: Json,
    data: list[Json],
    rows_truncated: dict[str, int],
    y_range_display: str | None,
    layers: Layers,
    kinds: Json,
) -> str:
    """Build a compact data summary string.

    ``y_range_display`` is the y-role range, pre-formatted by the engine in the
    axis's own format, e.g. "$80–$120" instead of the raw "80–120"; None where the
    chart has none, and the range then reads plain numbers. ``kinds`` says what
    each column holds (`number`, `text` or `other`): the rows are JSON, where a
    date is text.
    """
    if rows_truncated:
        parts = [f"showing {kept_rows_phrase(rows_truncated)}"]
    else:
        parts = [f"{len(data)} rows"]

    # Collect chart field names by role — base chart first, then overlay
    # layers (setdefault: a layer sharing the base's column keeps that
    # column's original role rather than being reassigned).
    field_roles: dict[str, str] = {}
    for key in ("x", "y", "color", "size", "theta"):
        for val in _data_columns(chart, key):
            field_roles[val] = key
    for layer in layers:
        for key in ("x", "y", "color"):
            for val in _data_columns(layer, key):
                field_roles.setdefault(val, key)

    base_y = chart.get("y")
    for col, role in field_roles.items():
        values: list[Any] = [row[col] for row in data if row.get(col) is not None]
        if not values:
            continue
        kind = kinds.get(col)
        if kind == "number" and role in ("y", "size", "theta", "x", "color"):
            if role == "y" and col == base_y and y_range_display:
                parts.append(f"{col}: {y_range_display}")
            else:
                # A Decimal (or NaN) cell arrives as the text it was written with.
                parts.append(
                    f"{col}: {min(values, key=float)}–{max(values, key=float)}"
                )
        elif kind == "text" and role in ("x", "color"):
            distinct = sorted(set(values))
            if len(distinct) <= 5:
                parts.append(f"{col}: {', '.join(distinct)}")
            else:
                parts.append(f"{col}: {len(distinct)} distinct")

    return " | ".join(parts)
