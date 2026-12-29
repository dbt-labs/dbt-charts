"""Select URL-safe identity keys from factual column metadata."""

from __future__ import annotations

import re

_VALID_ID_RE = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")
_FIXED_POINT_BASES: frozenset[str] = frozenset({"NUMBER", "DECIMAL", "NUMERIC"})
_UUID_TYPES: frozenset[str] = frozenset({"UUID"})
_STRING_KEY_TYPES: frozenset[str] = frozenset(
    {
        "VARCHAR",
        "CHAR",
        "TEXT",
        "STRING",
        "CLOB",
        "NVARCHAR",
        "NCHAR",
        "NTEXT",
        "BPCHAR",
    }
)
_INTEGER_KEY_TYPES: frozenset[str] = frozenset(
    {
        "INT",
        "INTEGER",
        "BIGINT",
        "SMALLINT",
        "TINYINT",
        "MEDIUMINT",
        "INT2",
        "INT4",
        "INT8",
        "INT16",
        "INT32",
        "INT64",
        "HUGEINT",
        "UINTEGER",
        "UBIGINT",
        "USMALLINT",
        "UTINYINT",
        "SERIAL",
        "BIGSERIAL",
        "SMALLSERIAL",
    }
)
_COMPLEX_KEY_TYPES: frozenset[str] = frozenset(
    {
        "ARRAY",
        "STRUCT",
        "RECORD",
        "GEOGRAPHY",
        "GEOMETRY",
        "BYTES",
        "JSON",
        "VARIANT",
        "OBJECT",
        "MAP",
    }
)
_COMPLEX_KEY_PREFIXES: tuple[str, ...] = ("ARRAY<", "STRUCT<", "RECORD<", "MAP<")


def _extract_base_type(db_type: str) -> str:
    base = re.sub(r"\([^)]*\)", "", db_type.upper()).strip()
    for modifier in ("NOT NULL", "NULL", "PRIMARY KEY", "UNIQUE", "DEFAULT", "ARRAY"):
        base = base.replace(modifier, "").strip()
    return base.split()[0] if base else base


def is_complex_db_type(db_type: str) -> bool:
    upper = db_type.upper()
    if upper.startswith(_COMPLEX_KEY_PREFIXES):
        return True
    return _extract_base_type(db_type) in _COMPLEX_KEY_TYPES


def _fixed_point_scale(db_type: str) -> int:
    match = re.search(r"\(\s*\d+\s*,\s*(\d+)\s*\)", db_type)
    return int(match.group(1)) if match else 0


def is_identity_keyable(db_type: str) -> bool:
    """Whether a value round-trips exactly through a URL equality parameter."""
    if is_complex_db_type(db_type):
        return False
    base = _extract_base_type(db_type)
    if base in _STRING_KEY_TYPES or base in _INTEGER_KEY_TYPES or base in _UUID_TYPES:
        return True
    if base in _FIXED_POINT_BASES:
        return _fixed_point_scale(db_type) == 0
    return False


def identity_key_names(keyable: list[str]) -> list[str]:
    """The columns of *keyable* that name a row: ``id``, else every ``*_id``.

    The engine's ``auto_link::identity_keys`` picks a row link's params by the
    same rule.
    """
    if "id" in keyable:
        return ["id"]
    return [name for name in keyable if name.endswith("_id")]


def is_valid_column_identifier(name: str) -> bool:
    return bool(_VALID_ID_RE.match(name))
