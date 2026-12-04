"""Patch merge engine.

Provides the generic ``merge_patches`` binary merge and the list of files a compile reads. Public functions:

    merge_marker(field)              -> Merge | None
    strategy(field)                  -> Strategy
    merge_patches(lower, upper)      -> P
    fragment_files(board_path, board_mapping, boards_root) -> list[ProjectPath]
    get_theme_names() / is_path_ref(entry)

No field is named in merge_patches; strategy flows from the ``Merge``
annotation, with type-inference as the fallback.

For extends resolution:
  - Theme names (built-in) load the matching theme YAML from the built-in
    themes directory so style data flows through the standard engine path.
  - Relative paths (contain ``/`` or end with ``.yaml``/``.yml``) are
    resolved from the authoring file's own directory — anchored at load
    time before merge (cross-dir anchoring).
  - Named boards (simple identifiers) are looked up in ``boards_root``.
  - Cycle detection raises ``CompilationError`` naming the offending relpath.

File identity is the POSIX project-relative string (``ProjectPath.relpath``).
Project-content reads go through the ``Project`` seam — no direct
``Path.read_text``/``Path.exists`` on project files. Built-in theme YAML is
immutable package data (not project content) and is read via
``importlib.resources``, not the ``Project`` seam.
"""

from __future__ import annotations

import dataclasses
import types
import typing
from collections.abc import Callable, Mapping
from functools import cache
from typing import TYPE_CHECKING, Annotated, Any, TypeVar

from pydantic import BaseModel
from pydantic.fields import FieldInfo

from dbt_charts.core.diagnostics.codes_compile import (
    ERR_EXTENDS_UNRESOLVED,
)
from dbt_charts.core.errors import CompilationError
from dbt_charts.core.file_refs import resolve_ref
from dbt_charts.core.models.cache import (
    CachePatch,
    reject_prefetch_without_cache,
)
from dbt_charts.core.models.markers import (
    Exclusive,
    Merge,
    ResetOnSet,
    Strategy,
)

if TYPE_CHECKING:
    from dbt_charts.core.project import ProjectDirectory, ProjectPath

P = TypeVar("P", bound=BaseModel)


def merge_marker(field: FieldInfo) -> Merge | None:
    """Return the Merge annotation on *field*, or None if absent."""
    for m in field.metadata:
        if isinstance(m, Merge):
            return m
    return None


def _unwrap_type(field: FieldInfo) -> type:
    """Strip Optional / Annotated wrappers and return the base type.

    For ``str | None`` returns ``str``.
    For ``Annotated[dict[str, X] | None, ...]`` returns ``dict``.
    For ``Annotated[list[X] | None, ...]`` where the constraint sits on an
    *inner* Annotated
    (``Annotated[Annotated[list[X], Field(min_length=2)] | None, ...]``) also
    returns ``list``: Annotated and Union can alternate at any depth, so both
    are peeled in a loop rather than once each.
    Returns ``type(None)`` when the annotation cannot be resolved.
    """
    ann = field.annotation
    while True:
        if typing.get_origin(ann) is Annotated:
            ann = typing.get_args(ann)[0]
            continue
        # Peel Union / X | None — covers both typing.Union and types.UnionType
        origin = typing.get_origin(ann)
        if origin is typing.Union or isinstance(ann, types.UnionType):
            non_none = [a for a in typing.get_args(ann) if a is not type(None)]
            if non_none:
                ann = non_none[0]
                continue
        break
    # Unwrap generic aliases (dict[str, X] → dict, list[str] → list)
    base = typing.get_origin(ann) or ann
    return base  # type: ignore[return-value]  # type-state: type_ignore — typing.get_origin yields a runtime class, which the annotation `type` accepts


def _is_model(t: type) -> bool:
    # t may be a generic alias (e.g. dict from typing.get_origin) which causes
    # TypeError in issubclass — catch it rather than guard with isinstance.
    try:
        return issubclass(t, BaseModel)
    except TypeError:
        return False


def _is_dict(t: type) -> bool:
    return t is dict


def strategy(field: FieldInfo) -> Strategy:
    """Return the effective merge strategy for *field*.

    Precedence:
    1. Explicit ``Merge(file=...)`` when marker is set.
    2. Type-inferred: BaseModel→deep, dict→by_key, else→override (lists included).
    """
    m = merge_marker(field)
    if m is not None:
        return m.file
    t = _unwrap_type(field)
    if _is_model(t):
        return Strategy.DEEP
    if _is_dict(t):
        return Strategy.BY_KEY
    return Strategy.OVERRIDE


@cache
def _exclusive_groups(model: type[BaseModel]) -> tuple[tuple[str, ...], ...]:
    """The field names of each ``Exclusive`` group declared on *model*."""
    groups: dict[str, list[str]] = {}
    for name, field in model.model_fields.items():
        for marker in field.metadata:
            if isinstance(marker, Exclusive):
                groups.setdefault(marker.group, []).append(name)
    return tuple(tuple(members) for members in groups.values())


def _clear_exclusive_groups(
    upper: BaseModel,
    out: dict[str, Any],  # type-state: explicit_any — merged field values of any model
) -> None:
    """Zero every member of each exclusive group that *upper* sets, in *out*."""
    for members in _exclusive_groups(type(upper)):
        if any(
            name in upper.model_fields_set and getattr(upper, name) is not None
            for name in members
        ):
            for name in members:
                out[name] = None


def _reset_on_set(lower: P, upper: BaseModel) -> P:
    """``lower`` stripped of the fields *upper*'s type declares reset on set.

    Reads the ``merge_reset`` declaration (``ResetOnSet``): when upper sets the
    declared field, the layer replaces what lower put there, so lower's reset
    fields drop and the rest survive.
    """
    reset: ResetOnSet | None = getattr(  # type-state: silent_fallback — opt-in
        type(upper), "merge_reset", None
    )
    if reset is None or getattr(upper, reset.field) is None:
        return lower
    return type(lower).model_construct(
        _fields_set=lower.model_fields_set - reset.resets,
        **{
            name: None if name in reset.resets else getattr(lower, name)
            for name in type(lower).model_fields
        },
    )


def merge_patches(lower: P, upper: P) -> P:
    """Binary merge of two patch models of the same type.

    Semantics per field:
    - unset in upper (name not in model_fields_set): keep lower
    - upper is None (explicit null): clear to None
    - lower is None: take upper
    - else: apply strategy (override / by_key / deep)

    A ``ResetOnSet`` declaration is applied first, then ``Exclusive`` groups
    (when upper sets any member of a group, lower's members are zeroed), then
    the field loop.

    The returned model is constructed with an accurate ``model_fields_set``
    that reflects only fields genuinely authored in this merge, so subsequent
    merges do not mistake default-None values for explicit nulls.
    """
    if isinstance(lower, CachePatch) and isinstance(upper, CachePatch):
        reject_prefetch_without_cache(lower, upper)
    lower = _reset_on_set(lower, upper)
    out: dict[
        str,
        Any,  # type-state: explicit_any — field values of any model type
    ] = {}
    # Pre-populate with lower values so exclusive groups can clear them.
    for name in type(upper).model_fields:
        out[name] = getattr(lower, name)

    _clear_exclusive_groups(upper, out)

    result_fields_set: set[str] = set()

    for name, field in type(upper).model_fields.items():
        lo = out[name]
        hi = getattr(upper, name)

        if name not in upper.model_fields_set:
            # Field not written in upper → keep whatever lo is (may be cleared
            # by an exclusive group, or the original lower value).
            out[name] = lo
            if name in lower.model_fields_set:
                result_fields_set.add(name)
        elif hi is None:
            # Explicit null in upper → clear the inherited value.
            out[name] = None
            result_fields_set.add(name)
        elif lo is None:
            # Lower has nothing; upper provides the first value.
            out[name] = hi
            result_fields_set.add(name)
        else:
            # Both lo and hi are set and non-None: resolve the strategy now.
            out[name] = _combine_field(
                lo,
                hi,
                recurse=merge_patches,
                strat=strategy(field),
            )
            result_fields_set.add(name)

    return type(upper).model_construct(_fields_set=result_fields_set, **out)


# ---------------------------------------------------------------------------
# Field combination
# ---------------------------------------------------------------------------


_FieldMerge = Callable[
    [
        Any,  # type-state: explicit_any — the lower value of a model field, any type
        Any,  # type-state: explicit_any — the upper value of a model field, any type
    ],
    Any,  # type-state: explicit_any — the combined value
]


def _combine_field(
    lo: Any,  # type-state: explicit_any — a model field's value, any type
    hi: Any,  # type-state: explicit_any — a model field's value, any type
    *,
    recurse: _FieldMerge,
    strat: str = "",
) -> Any:  # type-state: explicit_any — the combined field value
    """Combine two present, non-None field values — the ONE shared dispatch ladder.

    Owns the only place in the engine that decides recurse vs dict-union vs
    override.

    Args:
        lo:      Lower / base value (present and non-None).
        hi:      Upper / patch value (present and non-None).
        recurse: Callable for nested BaseModel merges.
        strat:   Resolved strategy string (from ``strategy()``).
                 ``"override"`` → return hi; every other value falls through
                 to isinstance dispatch.
    """
    if strat == "override":
        return hi
    if isinstance(lo, BaseModel) and isinstance(hi, BaseModel):
        return recurse(lo, hi)
    if isinstance(lo, dict) and isinstance(hi, dict):
        if strat == "deep":
            # Entries present on both sides merge as models, so a theme layer
            # can add one field to an entry a lower layer declared. Entries of
            # different models (a ref over an inline definition) replace.
            return {
                **lo,
                **{
                    key: recurse(lo[key], value)
                    if isinstance(value, BaseModel) and type(lo.get(key)) is type(value)
                    else value
                    for key, value in hi.items()
                },
            }
        return {**lo, **hi}
    return hi


# ---------------------------------------------------------------------------
# Extends / metas resolution layer
# ---------------------------------------------------------------------------


@cache
def get_theme_names() -> frozenset[str]:
    """Cached frozenset of the authorable built-in theme names.

    Public because the extends vocabulary is shared: normalization reads it to
    pick the effective theme, validation to reject a name nothing resolves.
    """
    from dbt_charts.core.config import list_built_in_themes

    return frozenset(list_built_in_themes())


def is_path_ref(entry: str) -> bool:
    """True when entry looks like a file path rather than a plain name.

    A path ref contains ``/`` or ends with ``.yaml`` / ``.yml``. Public for the
    same reason as :func:`get_theme_names` — it is the rule that separates a
    board reference from a theme name, and validation applies it too.
    """
    return "/" in entry or entry.endswith((".yaml", ".yml"))


@dataclasses.dataclass(frozen=True)
class _ExtendCtx:
    """Internal threading context for extends resolution."""

    board_dir: ProjectDirectory | None  # None for theme-only resolution (no project)
    boards_root: ProjectDirectory | None  # project root for named-board lookup
    theme_names: frozenset[str]  # built-in theme stems


def _named_board_path(entry: str, ctx: _ExtendCtx) -> ProjectPath | None:
    """Project board file a plain (non-path, non-theme) ``extends:`` entry
    names, if one exists at the project root — ``None`` otherwise.

    The one lookup both a named-board resolution and the retired-theme
    redirect need, so they can never drift into disagreeing about whether a
    project board shadows a name.
    """
    if ctx.boards_root is None:
        return None
    for ext in (".yaml", ".yml"):
        candidate = ctx.boards_root / f"{entry}{ext}"
        if candidate.exists():
            return candidate
    return None


def _resolve_fragment_file(entry: str, ctx: _ExtendCtx) -> ProjectPath:
    """Resolve an extends entry to a ProjectPath handle.

    Raises:
        CompilationError: Entry is not a known theme, relative path, or named board.
    """
    if is_path_ref(entry):
        return resolve_ref(entry, ctx.board_dir, "file")

    from dbt_charts.core.config import user_facing_theme_names

    if ctx.boards_root is not None:
        # Named board — look up in the project root.
        candidate = _named_board_path(entry, ctx)
        if candidate is not None:
            return candidate
        # The caller already ruled out every theme name, and the board lookup
        # just failed too — the one site that can offer the board arm as a fix.
        raise CompilationError.from_code(
            ERR_EXTENDS_UNRESOLVED,
            entry=entry,
            available=user_facing_theme_names(),
        )

    # Theme-build lane only (no project): a shipped theme YAML extends
    # something that isn't a theme, which is broken package data, not authoring.
    raise CompilationError(
        f"extends: {entry!r} is not a known theme name or a relative path. "
        f"Known themes: {sorted(ctx.theme_names)}"
    )


def _retired_theme_redirect(entry: str, ctx: _ExtendCtx) -> str | None:
    """Return the migrated theme name for a retired ``extends:`` entry, or
    ``None`` if *entry* is not retired or a same-named project board shadows it.

    ``extends:``'s authored type (``ThemeName | str | list[str]``) accepts
    theme names, board names, and paths alike, so a retired builtin name is
    ambiguous with a real project board of the same name in a way ``theme:``
    never is — unlike ``theme:``'s identity-path Move in the migration engine,
    which runs unconditionally
    on the raw mapping before any board lookup is even possible. This redirect
    is asked first in ``_resolve_entry``, before ``_resolve_fragment_file``
    ever runs, so it re-checks the same named-board condition itself (via
    ``_named_board_path``, shared with ``_resolve_fragment_file``) rather
    than relying on order — a real project board must win either way.
    """
    from dbt_charts.core.migrations.migrations import retired_theme_renames

    replacement = retired_theme_renames().get(entry)
    if replacement is None:
        return None
    if _named_board_path(entry, ctx) is not None:
        return None
    return replacement


def fragment_files(
    board_path: ProjectPath,
    board_mapping: Mapping[str, Any],  # type-state: explicit_any — raw board YAML
    boards_root: ProjectDirectory,
) -> list[ProjectPath]:
    """Every meta.yml and ``extends:`` file a compile of *board_path* reads.

    Raw-mapping walk of ``extends:`` entries, run before any
    compile: a file that cannot be read or resolved is skipped here because
    the compile reports it.
    """
    from dbt_charts.core.parse.meta import find_meta_files
    from dbt_charts.core.parse.parser import load_yaml_text

    theme_names = get_theme_names()
    found: dict[str, ProjectPath] = {}

    def visit(
        mapping: Mapping[str, Any],  # type-state: explicit_any — raw authored YAML
        anchor: ProjectDirectory,
    ) -> None:
        raw = mapping.get("extends")
        entries = (
            [raw] if isinstance(raw, str) else raw if isinstance(raw, list) else []
        )
        ctx = _ExtendCtx(
            board_dir=anchor, boards_root=boards_root, theme_names=theme_names
        )
        for entry in entries:
            if not isinstance(entry, str):
                continue
            if not is_path_ref(entry) and (
                entry in theme_names or _retired_theme_redirect(entry, ctx) is not None
            ):
                continue
            try:
                fragment = _resolve_fragment_file(entry, ctx)
            except CompilationError:
                continue
            if fragment.relpath not in found:
                found[fragment.relpath] = fragment
                visit_file(fragment)

    def visit_file(file: ProjectPath) -> None:
        try:
            loaded = load_yaml_text(file.read_text(), source=file.relpath)
        except (OSError, CompilationError):
            return
        if isinstance(loaded, dict):
            visit(loaded, file.parent)

    visit(board_mapping, board_path.parent)
    for meta in find_meta_files(board_path, boards_root):
        found[meta.relpath] = meta
        visit_file(meta)
    return list(found.values())
