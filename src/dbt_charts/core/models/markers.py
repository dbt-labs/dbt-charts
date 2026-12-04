"""Field markers for dbt charts model annotations.

Markers are attached to Pydantic fields via Annotated[T, Marker()].
"""

from __future__ import annotations

import dataclasses
from enum import StrEnum
from typing import Annotated


class Strategy(StrEnum):
    """Valid merge strategies for the Merge marker."""

    OVERRIDE = "override"
    DEEP = "deep"
    BY_KEY = "by_key"


@dataclasses.dataclass(frozen=True)
class Merge:
    """Merge strategy marker for the board-resolution engine.

    Declares how a field is combined when two board fragments are merged.
    Attached via ``Annotated[T, Merge(Strategy.X)]``; a field without one
    infers its strategy from its type.

    - ``override`` — upper's explicitly-set non-None value replaces lower's.
                     When upper has not set the field, lower is preserved.
    - ``deep``     — recurse into the nested patch model.
    - ``by_key``   — dict union; upper wins per key.
    """

    file: Strategy


@dataclasses.dataclass(frozen=True)
class ResetOnSet:
    """Setting ``field`` on an upper layer discards the lower layer's ``resets``.

    Declared as a class-level ``merge_reset`` on a model whose ``field`` names
    a base that the layer replaces outright, so fields the upper layer leaves
    unset fall back to that base and not to the lower layer.
    """

    field: str
    resets: frozenset[str]


@dataclasses.dataclass(frozen=True)
class Exclusive:
    """Fields sharing a *group* are alternatives: setting one drops the others.

    When an upper layer sets any member of the group to a non-None value, every
    member of the lower layer is cleared first, so the upper layer's members
    replace the lower layer's wholesale.

    Attached via ``Annotated[T, Exclusive("layout")]``.
    """

    group: str


@dataclasses.dataclass(frozen=True)
class ResultColumn:
    """The string names a column of a query result, matched ignoring case.

    Before a chart resolves, ``match_column_refs`` rewrites every string so
    marked to the result's own spelling (``column_match.match_column``), so
    everything downstream compares names exactly. It walks types, not field
    names: a field holding a column name carries this marker or is missed.
    ``template``: the string is a link template whose ``{{ name }}``
    placeholders name columns, rather than a column name itself.
    ``channels``: placeholder names that read a chart channel, never a column.
    """

    template: bool = False
    channels: frozenset[str] = frozenset()


ColumnRef = Annotated[str, ResultColumn()]
