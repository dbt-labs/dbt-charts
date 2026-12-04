"""Whether a variable holds a value."""

from __future__ import annotations

from typing import Any


def variable_value_is_absent(
    value: Any,  # type-state: explicit_any — any value a variable can hold
) -> bool:
    """Whether a variable holds no value, by the rule `required:` is checked with.

    None, a blank string, and an empty collection all count: URL params arrive as
    strings, so `?region=` is as unscoped as no value at all. Falsiness is not the
    same test — `default: false` on a checkbox and `default: 0` on a slider are
    values, and reading them as absent is the difference between a control the
    panel withholds and one it offers.
    """
    if value is None:
        return True
    if isinstance(value, str):
        return not value.strip()
    if isinstance(value, (list, tuple, set)):
        return len(value) == 0
    return False
