"""Base error type shared by every dbt charts error hierarchy.

Lives in core (below compile/execute/render) so all three stages can raise
a common ``DbtChartsError`` without any of them depending on another.
"""

from __future__ import annotations

import logging
import traceback
from collections.abc import Mapping, Sequence
from enum import StrEnum
from typing import TYPE_CHECKING, Any, Self

from dbt_charts.core.diagnostics.codes_unknown import ERR_INTERNAL

if TYPE_CHECKING:
    from dbt_charts.core.diagnostics.diagnostic import Diagnostic
    from dbt_charts.core.diagnostics.registry import ErrorCode

_log = logging.getLogger(__name__)


class Operation(StrEnum):
    """The host step a failed query ran through, whose wording leads the warehouse's text
    on the error card (`operation_lead`, the engine's, is the one copy of the wording)."""

    FILE_SOURCE = "file_source"


FieldValues = Mapping[
    str,
    Any,  # type-state: explicit_any — registered-code fields are runtime-heterogeneous
]


def displayed_fields(
    fields: FieldValues,
) -> dict[str, Any]:  # type-state: explicit_any — the same values, lists of text joined
    """`fields` as a message template prints them: a list of text is one comma-joined
    string (an empty one reads "none configured"), the engine's rule for an error."""
    return {
        key: (
            (", ".join(value) if value else "none configured")
            if (
                isinstance(value, Sequence)
                and not isinstance(value, str)
                and all(isinstance(item, str) for item in value)
            )
            else value
        )
        for key, value in fields.items()
    }


class DbtChartsError(Exception):
    """Base error for all dbt charts errors."""

    code: ErrorCode | None = None
    fields: dict[str, Any]
    # Class-level defaults so every subclass (CompilationError, RenderError,
    # ExecutionError, ...) satisfies `e.line` / `e.column` / `e.field_path`
    # access without crashing, whether constructed via `__init__` or
    # `from_code` (which bypasses `__init__` entirely). This lets
    # build_diagnostic() read them as plain attributes across the whole
    # heterogeneous error hierarchy instead of duck-typing with getattr.
    # `field_path` is only ever set by the compile family, but the default
    # belongs here for the same reason: "" means "no path resolved".
    line: int | None = None
    column: int | None = None
    field_path: str = ""
    # Foreign text (driver/subprocess output, an internal error's traceback),
    # never put in the authored message. Only local surfaces show it (`dct`
    # error panels, `dct serve`'s error page); anything served to a browser or
    # stored drops it. See from_code's detail param.
    detail: str | None = None
    # Set when the message is this step's lead over the warehouse's own text, under the
    # classified `code`; the engine words such a card from the pair.
    operation: Operation | None = None
    # A note the host appended to the message past the code's words (a dialect's notes); the
    # engine draws the card from the code's words and shows the note as its hint.
    note: str | None = None

    @classmethod
    def from_code(
        cls,
        ec: ErrorCode,
        *,
        detail: str | None = None,
        **fields: Any,  # type-state: explicit_any — registered-code fields are runtime-heterogeneous by construction, per this method's own docstring
    ) -> Self:
        """Construct an instance carrying a registry ErrorCode + structured fields.

        Bypasses the subclass __init__ (and its `_format_message` decoration);
        the rendered message is exactly `ec.message_template.format(**fields)`,
        except that a `Sequence[str]` value (a raise site writes
        `available=sorted(...)`, not a joined string — `hint_generator` needs
        the raw candidates) is joined with ", " for display, and an empty one
        renders "none configured" rather than a bare "". Inlined as a
        comprehension rather than a helper function deliberately: `fields`
        holds runtime-heterogeneous values already covered by `**fields: Any`
        above, and a separate function would need its own `Any` parameter
        annotation to type-check — the core type-state gate blocks growing
        that count, so this stays inline where the type is already inferred
        from `fields` rather than newly spelled out.
        Reserved field names (`code`, `message`, `fields`) are skipped so the
        registry-set values can't be clobbered by a caller-supplied field.

        `detail` is foreign text, kept out of `.fields` so a host that
        persists or displays `.fields` (Cloud's chart_errors) never carries it
        along — it's stored only on `.detail`. It is still visible to
        `ec.message_template` under the same `{detail}` key, for a code whose
        authored template embeds it directly.
        """
        display_fields = displayed_fields(fields)
        if detail is not None:
            display_fields["detail"] = detail
        message = ec.message_template.format(**display_fields)
        inst: Self = cls.__new__(cls)
        Exception.__init__(inst, message)
        inst.message = message  # type: ignore[attr-defined]
        inst.code = ec
        inst.fields = dict(fields)
        inst.detail = detail
        # Mirror fields onto typed subclass attributes so callers reading
        # e.chart_id / e.chart_type / e.format / e.element get the same value
        # whether the error was raised via legacy __init__ or from_code.
        # Class-level None defaults on every subclass attr make setattr safe.
        _reserved = {"code", "message", "fields"}
        for key, value in fields.items():
            if key in _reserved:
                continue
            setattr(inst, key, value)
        return inst

    @classmethod
    def from_unexpected(cls, exc: Exception) -> Self:
        """ERR-INTERNAL for an exception no registered code classifies.

        An internal error is a bug, and a report needs what ``str(exc)`` drops:
        the exception's type and its traceback.
        """
        _log.error("Internal error: %s", exc, exc_info=exc)
        return cls.from_code(
            ERR_INTERNAL,
            message=f"{type(exc).__name__}: {exc}",
            detail="".join(traceback.format_exception(exc)),
        )

    def to_diagnostic(self, file: str | None = None) -> Diagnostic:
        from dbt_charts.core.diagnostics.diagnostic import build_diagnostic

        return build_diagnostic(self, file=file)
