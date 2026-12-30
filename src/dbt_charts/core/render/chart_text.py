"""The words the engine's `text` document carries for a placed chart (`item["text"]`): the reader of
`libs/chart-svg/tests/fixtures/wire/chart_text.schema.json`, which `tests/test_wire_contracts.py` holds equal."""

from __future__ import annotations

from typing import Any, TypedDict


class _KpiValue(TypedDict):
    value: str


class KpiText(_KpiValue, total=False):
    support: str


class TableColumnText(TypedDict):
    key: str
    format: str | None


class _TableRows(TypedDict):
    columns: list[TableColumnText]
    rows: list[dict[str, str]]


class TableText(_TableRows, total=False):
    last: dict[str, str]


class ErrorText(TypedDict):
    code: str
    message: str
    fields: Any  # type-state: explicit_any — the diagnostic's fields, any JSON


class ChannelsText(TypedDict, total=False):
    x: Any  # type-state: explicit_any — a spelled channel
    y: Any  # type-state: explicit_any — a spelled channel
    color: Any  # type-state: explicit_any — a spelled channel


class ChartText(TypedDict, total=False):
    title: str
    kpi: KpiText
    message: str
    table: TableText
    y_range: str
    error: ErrorText
    channels: ChannelsText
    layers: Any  # type-state: explicit_any — authored JSON
    columns: Any  # type-state: explicit_any — authored JSON
    kinds: dict[str, str]
    layer_kinds: dict[str, dict[str, str]]
    chart_type: str
    drawn: str
    placed: str
