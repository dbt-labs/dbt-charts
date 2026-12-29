"""Table and column descriptions from a warehouse's Agents Schema.

Agents Schema (github.com/dbt-labs/agents_schema) is a standard that keeps
metadata in the warehouse, in a schema named ``AGENTS``. Its dbt provider
writes ``DBT_MODEL`` and ``DBT_COLUMN``; this module matches their rows to the
tables of a scanned schema tree.
"""

from __future__ import annotations

from collections import Counter, defaultdict
from collections.abc import Iterable, Mapping, Set
from dataclasses import dataclass
from typing import Any

from dbt_charts.core.inspect.bulk_schema import SchemaTree


@dataclass(frozen=True)
class TableDocs:
    """What Agents Schema says about one scanned table; ``columns`` is keyed by
    the scanned column name and holds only non-empty descriptions."""

    description: str
    file_path: str
    columns: dict[str, str]


# Keyed by (schema, table) as the scan spells them.
AgentsSchemaDocs = dict[tuple[str, str], TableDocs]

_Row = Mapping[str, Any]  # type-state: explicit_any — warehouse row values


def _lower(row: _Row) -> _Row:
    # Result column names vary in case across warehouses.
    return {str(key).lower(): value for key, value in row.items()}


def _text(value: object) -> str:  # type-state: object_annotation — row scalar
    return "" if value is None else str(value)


def match_agents_schema_docs(
    tree: SchemaTree,
    databases: Set[str],
    model_rows: Iterable[_Row],
    column_rows: Iterable[_Row],
) -> AgentsSchemaDocs:
    """Match model rows to scanned tables on schema and name, case-insensitively.

    A row naming a database outside *databases* (lowercase) describes some other
    warehouse's table. Where one row's name matches two scanned tables or
    columns, or two rows match one table, nothing is attached.
    """
    models: defaultdict[tuple[str, str], list[_Row]] = defaultdict(list)
    for row in map(_lower, model_rows):
        database = _text(row["database_name"]).lower()
        if database and database not in databases:
            continue
        key = (str(row["schema_name"]).lower(), str(row["model_name"]).lower())
        models[key].append(row)

    column_docs: defaultdict[str, dict[str, str]] = defaultdict(dict)
    for row in map(_lower, column_rows):
        column_docs[str(row["model_id"])][str(row["column_name"]).lower()] = str(
            row["description"]
        )

    scanned = Counter(
        (schema.lower(), table.lower())
        for schema, tables in tree.items()
        for table in tables
    )
    docs: AgentsSchemaDocs = {}
    for schema, tables in tree.items():
        for table, columns in tables.items():
            key = (schema.lower(), table.lower())
            matches = models[key]
            if len(matches) != 1 or scanned[key] != 1:
                continue
            spellings = Counter(column.lower() for column in columns)
            described = column_docs[str(matches[0]["unique_id"])]
            docs[(schema, table)] = TableDocs(
                description=_text(matches[0]["description"]),
                file_path=_text(matches[0]["file_path"]),
                columns={
                    column: described[column.lower()]
                    for column in columns
                    if column.lower() in described and spellings[column.lower()] == 1
                },
            )
    return docs
