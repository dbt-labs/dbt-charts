"""Board grammar migrations: one engine, in Rust.

The `migrate` crate (``libs/chart-svg/migrate``) recognizes which retained
grammar a document was authored against and rewrites it to the current one;
its declarations live in ``libs/chart-svg/migrate/src/v*.rs``. This module is
the Python glue: the in-memory call every board load goes through
(``prepare_board_mapping``), the notice plumbing, the retired-key report, and
``dct migrate``'s text writer, which is the engine's too.
"""

from __future__ import annotations

import dataclasses
import warnings
from collections.abc import Callable, Generator, Mapping
from contextlib import contextmanager
from contextvars import ContextVar
from datetime import date
from functools import cache
from typing import Any, ParamSpec, TypeVar

from dbt_charts.core.schema_catalog import (
    JsonObject,
    JsonValue,
    YamlSchemaCatalog,
    load_yaml_schema_catalog,
)

_NOTICE_SINK: ContextVar[list[MigrationNotice] | None] = ContextVar(
    "migration_notice_sink", default=None
)
_NOTICE_FILE: ContextVar[str | None] = ContextVar("migration_notice_file", default=None)


P = ParamSpec("P")
T = TypeVar("T")


def _engine_call(call: Callable[P, T], *args: P.args, **kwargs: P.kwargs) -> T:
    """Run an engine call, raising its refusal as the coded ``ParseError``."""
    from dbt_charts import _engine
    from dbt_charts.core.diagnostics import ERR_INTERNAL
    from dbt_charts.core.diagnostics.codes_compile import ERR_YAML_VALUE_UNSUPPORTED
    from dbt_charts.core.errors import ParseError

    try:
        return call(*args, **kwargs)
    except _engine.RenderDiagnosticError as refusal:
        code = {c.code: c for c in (ERR_INTERNAL, ERR_YAML_VALUE_UNSUPPORTED)}[
            refusal.code
        ]
        raise ParseError.from_code(code, **refusal.params) from refusal


@cache
def package_schemas() -> YamlSchemaCatalog:
    """The package's frozen schemas and the live one; package data, built once."""
    return load_yaml_schema_catalog()


class MigrationError(ValueError):
    """A raw YAML migration cannot be safely applied."""


class MigrationConflictError(MigrationError):
    """A move would overwrite an authored destination value."""


class UnsupportedSchemaError(MigrationError):
    """The mapping matches none of the retained grammars."""


class IncompleteMigrationError(MigrationError):
    """A recognized grammar's transitions ran but did not reach the current one.

    A sibling of ``UnsupportedSchemaError`` rather than a subclass: to a caller
    willing to fall back on the parser the two mean opposite things. An
    unsupported mapping was never old and has no skipped migration to report;
    this one demonstrably was old and is being handed on unmodernized.
    """


class SchemaMigrationWarning(UserWarning):
    """A board was migrated in memory and should be rewritten with ``dct migrate``."""


@dataclasses.dataclass(frozen=True)
class MigrationNotice:
    message: str
    file: str | None


@dataclasses.dataclass(frozen=True)
class TextMigration:
    """What ``dct migrate`` writes to one file: the rewritten text, and each
    change as an author reads it (``old.key → new.key``), in applied order."""

    text: str
    changes: list[str]


# ContextVars, not `warnings.catch_warnings`: the latter swaps process-global
# state and races across Cloud's request threads.


@contextmanager
def collect_migration_notices() -> Generator[list[MigrationNotice]]:
    """Route migration notices raised in this context into the yielded list.

    Outside a collector a notice is a ``SchemaMigrationWarning``.
    """
    sink: list[MigrationNotice] = []
    token = _NOTICE_SINK.set(sink)
    try:
        yield sink
    finally:
        _NOTICE_SINK.reset(token)


@contextmanager
def migration_notice_file(file: str | None) -> Generator[None]:
    """Attribute notices raised in this context to *file*, the YAML being migrated."""
    token = _NOTICE_FILE.set(file)
    try:
        yield
    finally:
        _NOTICE_FILE.reset(token)


def warn_migration(message: str, *, stacklevel: int) -> None:
    sink = _NOTICE_SINK.get()
    if sink is None:
        warnings.warn(message, SchemaMigrationWarning, stacklevel=stacklevel + 1)
    else:
        sink.append(MigrationNotice(message=message, file=_NOTICE_FILE.get()))


@dataclasses.dataclass(frozen=True)
class RetiredKey:
    """A key the grammar retired, as found in one document.

    ``successor`` is the concrete document path the declaration moves it to, or
    ``None`` for a removal; ``retired_in`` is the grammar version that dropped it.
    """

    path: tuple[str, ...]
    retired_in: str
    successor: tuple[str, ...] | None
    reason: str | None


def retired_keys(mapping: Mapping[str, JsonValue]) -> dict[tuple[str, ...], RetiredKey]:
    """Every key in *mapping* a declaration would fire on, by concrete document path.

    "Retired" means exactly "the migration would act here": the engine's own
    recognition gates. It reads only, so it works on files migration declined
    to touch (mixed old/new keys, a grammar past the support window).
    """
    from dbt_charts import _engine

    found = _engine_call(_engine.retired_keys, mapping, "retired_keys")
    return {
        tuple(path): RetiredKey(
            tuple(path),
            retired_in,
            None if successor is None else tuple(successor),
            reason,
        )
        for path, retired_in, successor, reason in found
    }


def retired_theme_renames() -> dict[str, str]:
    """Retired theme names and the theme each now means; they keep resolving forever."""
    from dbt_charts import _engine

    return dict(_engine.retired_theme_renames())


def prepare_board_mapping(
    mapping: Mapping[str, JsonValue], *, today: date | None = None
) -> JsonObject:
    """Recognize and migrate a raw board-shaped mapping before model validation.

    One engine call: the Rust ``migrate`` crate reads the document's shape,
    applies every declared move and deletion, and returns the migrated mapping.
    A document it finds current comes back as the same object. Migrates **in
    memory**, never touches a file. A document the engine cannot finish
    migrating comes back unchanged with a notice, for the parser to report
    against the current grammar. ``today`` is the clock the six-month
    transparent-migration window reads; it defaults to the process date.
    """
    import sys

    from dbt_charts import _engine

    frame = sys._getframe(1)  # noqa: SLF001 — names the caller in the engine's ERR-INTERNAL
    caller = f"{frame.f_globals['__name__']}.{frame.f_code.co_name}"
    clock = (
        today if today is not None else date.today()
    )  # type-state: silent_fallback — documented clock seam, the process date
    prepared, notices, _outcome = _engine_call(
        _engine.migrate_mapping, mapping, clock.isoformat(), caller
    )
    for message in notices:
        warn_migration(message, stacklevel=2)
    return prepared


def migrate_board_yaml_text(
    yaml_text: str, *, locked_schema_version: str | None = None, meta: bool = False
) -> TextMigration:
    """Rewrite one retained board grammar to the project's target grammar.

    The target is the project's ``locked_schema_version``, else the latest
    frozen (released) grammar -- never the live schema: this is the on-disk
    rewrite path (``dct migrate``), so it must never write syntax no released
    dbt charts recognizes yet. A board already newer than the target is left
    unchanged. See ``migrate_yaml_text``'s ``stop_target`` docstring.

    ``meta`` says the text is a ``meta.yml`` fragment: it may be empty, and its ``lint:`` block is kept as written.
    """
    from dbt_charts.core.parse.parser import load_yaml_text

    if meta and load_yaml_text(yaml_text, source="meta.yml") is None:
        return TextMigration(text=yaml_text, changes=[])
    target = (
        package_schemas().latest_released.version
        if locked_schema_version is None
        else locked_schema_version
    )
    return _rewrite_yaml_text(yaml_text, target, meta)


def migrate_mapping_to(
    mapping: dict[str, Any],  # type-state: explicit_any — a raw board mapping
    stop_target: str,
) -> dict[str, Any]:  # type-state: explicit_any — a raw board mapping
    """*mapping* migrated up to frozen version *stop_target*; unchanged when
    already current or newer. ``migrate_yaml_text``'s plan, without writing text."""
    plan = _plan_migration(mapping, stop_target, "migrate_mapping_to")
    return mapping if plan is None else plan[0]


def _plan_migration(
    raw: dict[str, Any],  # type-state: explicit_any — a raw board mapping
    stop_target: str | None,
    caller: str,
) -> tuple[Any, ...] | None:  # type-state: explicit_any — the engine's plan
    """The engine's ``(staged, edits, notices)`` plan; ``None`` when current."""
    from dbt_charts import _engine

    plan = _engine_call(_engine.plan_text_migration, raw, stop_target, caller)
    if plan[0] == "current":
        return None
    if plan[0] != "planned":
        raise _refusal(*plan)
    return plan[1:]


def _refusal(kind: str, message: str) -> ValueError:
    """The error for a refusal the engine named by *kind*."""
    return {
        "unsupported": UnsupportedSchemaError,
        "incomplete": IncompleteMigrationError,
        "conflict": MigrationConflictError,
        "migration": MigrationError,
        "value": ValueError,
    }[kind](message)


def migrate_yaml_text(yaml_text: str, *, stop_target: str | None = None) -> str:
    """Rewrite declared moves while preserving unrelated YAML text.

    See ``_rewrite_yaml_text``; this returns its text alone.
    """
    return _rewrite_yaml_text(yaml_text, stop_target, False).text


def _rewrite_yaml_text(
    yaml_text: str, stop_target: str | None, meta: bool
) -> TextMigration:
    """Rewrite declared moves while preserving unrelated YAML text.

    The Rust engine plans the migration and writes it (``migrate_yaml_text``:
    recognition, the declared moves, deletions and map-key deletions up to
    ``stop_target``, never a ``ConditionalMove`` the writer cannot express,
    replayed on the text through line edits that keep comments and layout). A
    rewrite the writer cannot make, or whose result does not parse to the
    engine's own, is refused naming what to migrate by hand; an edit that
    touches a YAML anchor or alias is refused naming the file and line of each
    such key.

    ``stop_target``, when given, stops the walk at that frozen version instead
    of the current one, and returns a document already recognized as newer
    than it unchanged. This is how ``dct migrate`` avoids writing syntax no
    released dbt charts recognizes yet. It also gates the ``_schema_version``
    stamp: a file is only ever stamped with a frozen, real version number, and
    only alongside a real structural change, never as the sole reason to
    rewrite an otherwise-untouched file. A written or corrected stamp lands on
    the file's first line with a trailing comment naming ``dct migrate``.

    Reports a migration notice per ``Deletion.reason`` whose tail fired.
    """
    from dbt_charts import _engine
    from dbt_charts.core.parse.parser import load_yaml_mapping

    # The syntax error an author reads, with its line context.
    load_yaml_mapping(yaml_text)
    outcome = _engine_call(
        _engine.migrate_yaml_text, yaml_text, stop_target, _NOTICE_FILE.get(), meta
    )
    if outcome[0] == "current":
        return TextMigration(text=yaml_text, changes=[])
    if outcome[0] != "written":
        raise _refusal(*outcome)
    _, text, changes, notices = outcome
    # Held until here: the file is only actually written by this text once the
    # caller sees a clean return, so a reason attached to a rewrite that raised
    # would describe damage that was never committed to disk.
    for msg in notices:
        warn_migration(msg, stacklevel=3)
    return TextMigration(text=text, changes=changes)
