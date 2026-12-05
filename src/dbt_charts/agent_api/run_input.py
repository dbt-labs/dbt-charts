"""What only the server can give a browser engine that draws a board itself: the project
files and host arguments the board's compile reads, and the query rows.

A host records them from the render it already does: inside `recording_run_input()` it
renders the board as always, and `bundle()` then reads off what the render compiled, ran and
drew from."""

from __future__ import annotations

import hashlib
import json
from collections.abc import Generator, Mapping
from contextlib import contextmanager
from dataclasses import dataclass
from datetime import datetime, timedelta
from typing import Literal

from pydantic import BaseModel, ConfigDict

from dbt_charts.core.engine.compile import CompileRecord, recording_compile
from dbt_charts.core.execute.cache_backend import CacheHit, QueryResultCache
from dbt_charts.core.execute.query_result import resolve_effective_row_limit, take
from dbt_charts.core.execute.result_refs import ResultRef
from dbt_charts.core.execute.rows_wire import JsonDict, dumps_rows
from dbt_charts.core.render.engine_router import (
    CapturedRows,
    RunInputCapture,
    capturing_run_input,
)

RUN_BUNDLE_VERSION = 2
"""The shape of a stored `BoardRunInput`: a reader of a different version has no bundle."""

RUN_BUNDLE_MAX_BYTES = 10 * 1024 * 1024
"""The most row bytes a browser engine's run is assembled from: a board with more is drawn
by the server."""


class RowsRef(BaseModel):
    """Where the result cache holds one query's rows and what they were when the run drew
    them: the key they are stored under, the age bound (seconds; None for none) the render
    read them under, the limit that cut them when the engine drew a table from them, and the
    digest of their rows document."""

    model_config = ConfigDict(extra="forbid", frozen=True)

    cache_key: tuple[str, str, str]
    ttl_seconds: float | None
    truncation: str | None
    sha256: str


class BoardRunInput(BaseModel):
    """A board's run for a browser engine, rows by reference.

    `files`, `absent`, `lists` and `exists` are the answers the board's compile got from
    its project reader, which a browser engine serves back to compile the same board
    offline: `files` maps each path read to its text (the board's own path to the text
    rendered), `absent` lists the paths a read found missing, `lists` maps each directory
    listed (the project root is `""`) to the paths it held, in order, and `exists` maps each
    probed path to the answer. `context` is what else the compile was given, as the engine's
    `CompileContext` document (the host arguments of `_engine.compile`, and `sql`, each
    exchange with the SQL analyzer as `{request, outcome}`).

    `run` holds the engine's run facts but for the rows: the host's facts about the run,
    built by the same code the server's own render uses. A query whose run failed has its
    text in `query_errors` and the chart reading it carries its error in `chart_errors`, as
    the render writes them. The rows are `datasets`, a `RowsRef` for each query the engine
    drew from (None for one the result cache never stores), and `default_datasets` the same
    for the default view's rows (None when the run is under the variables' defaults).
    `assemble_run_input` reads them back into the engine's `RunInput`.

    `routing_key` names the plan the run was made for: a browser uses the run only when
    its own plan gives the same key.
    """

    model_config = ConfigDict(extra="forbid")

    version: int = RUN_BUNDLE_VERSION
    files: dict[str, str]
    absent: list[str]
    lists: dict[str, list[str]]
    exists: dict[str, bool]
    context: JsonDict
    run: JsonDict
    datasets: dict[str, RowsRef | None]
    default_datasets: dict[str, RowsRef | None] | None
    routing_key: str


@dataclass(frozen=True)
class RunInputRecording:
    """What a render inside `recording_run_input` compiled, ran and drew from."""

    record: CompileRecord
    capture: RunInputCapture

    def bundle(self) -> BoardRunInput | None:
        """The run as a `BoardRunInput`, or None when the render never reached the engine's
        draw (the board did not compile, or the render stopped before drawing)."""
        capture = self.capture
        if capture.facts is None or capture.routing_key is None:
            return None
        record = self.record
        return BoardRunInput(
            files=record.files,
            absent=sorted(record.absent),
            lists=record.lists,
            exists=record.exists,
            context={**record.args, "sql": record.sql},
            run=_run_facts(capture),
            datasets=_refs(capture.datasets, capture.refs),
            default_datasets=None
            if capture.default_datasets is None
            else _refs(capture.default_datasets, capture.default_refs),
            routing_key=capture.routing_key,
        )


@contextmanager
def recording_run_input() -> Generator[RunInputRecording]:
    """Renders inside the block are recorded: read the run off with `bundle()` once the block
    exits. The render is the host's own and draws as ever."""
    with recording_compile() as record, capturing_run_input() as capture:
        yield RunInputRecording(record, capture)


class RunUnavailable(Exception):
    """A run's rows cannot be assembled from the result cache. `reason` is `cache_expired`
    (an entry is gone, older than its age bound, or no longer the rows the run drew),
    `uncached` (a query the cache never stores) or `too_large` (the rows pass the byte
    budget)."""

    def __init__(
        self, reason: Literal["cache_expired", "uncached", "too_large"]
    ) -> None:
        super().__init__(reason)
        self.reason = reason


def _run_facts(capture: RunInputCapture) -> JsonDict:
    """The captured facts as the engine's `RunInput` document keys, but for the rows: an
    absent clock reading, link context or focused item is a missing key, never null."""
    facts = capture.facts
    assert facts is not None  # noqa: S101 — `bundle` checked for facts
    clock = facts["clock"]
    wire: JsonDict = {
        **facts,
        "geo": json.loads(facts["geo"]),
        "clock": {
            "rendered_at": clock["rendered_at"],
            **(
                {}
                if clock["data_as_of"] is None
                else {"data_as_of": clock["data_as_of"]}
            ),
        },
    }
    for optional in ("focused_item", "link_context"):
        if wire[optional] is None:
            del wire[optional]
    return wire


def _refs(
    drawn: Mapping[str, CapturedRows], refs: Mapping[str, ResultRef | None]
) -> dict[str, RowsRef | None]:
    return {
        key: None
        if (ref := refs[key]) is None
        else RowsRef(
            cache_key=ref.cache_key,
            ttl_seconds=None if ref.ttl is None else ref.ttl.total_seconds(),
            truncation=rows.cut,
            sha256=rows.digest,
        )
        for key, rows in drawn.items()
    }


@dataclass(frozen=True)
class AssembledRun:
    """A run ready for the engine, and how long its rows may be drawn from.

    `fresh_for_seconds` is the time left before the first of the rows passes the age bound
    the render read it under (`CachePolicy.ttl`): a browser that keeps the run draws from
    it only that long, then asks the server again, as the server re-queries a query whose
    cached rows are past their ttl. `None` when no query has an age bound.
    """

    run: JsonDict
    fresh_for_seconds: float | None


def assemble_run_input(
    bundle: BoardRunInput, cache: QueryResultCache, *, max_bytes: int, now: datetime
) -> AssembledRun:
    """*bundle*'s run as the engine's `RunInput` document, its rows read back from *cache*,
    with how long they stay fresh at *now*. Reads only: nothing executes. Rows are served
    only if they are the rows the run drew.

    Raises:
        RunUnavailable: An entry is gone, past its age bound or changed since the run
            (`cache_expired`), a query is never stored (`uncached`), or the rows pass
            *max_bytes* (`too_large`).
    """
    budget = max_bytes
    fresh_for: list[float] = []

    def rows(refs: Mapping[str, RowsRef | None]) -> dict[str, JsonDict]:
        nonlocal budget
        documents: dict[str, JsonDict] = {}
        for key, ref in refs.items():
            if ref is None:
                raise RunUnavailable("uncached")
            ttl = (
                None if ref.ttl_seconds is None else timedelta(seconds=ref.ttl_seconds)
            )
            outcome = cache.get(*ref.cache_key, ttl=ttl)
            if not isinstance(outcome, CacheHit):
                raise RunUnavailable("cache_expired")
            if ttl is not None:
                fresh_for.append(
                    max(0.0, (outcome.written_at + ttl - now).total_seconds())
                )
            # A ceiling lowered since the write must not serve the old, larger set: the
            # render's own lookup applies it to every hit.
            kept, _ = take(
                outcome.rows, list(outcome.schema), resolve_effective_row_limit(None)
            )
            text = dumps_rows(kept, outcome.schema, ref.truncation)
            if hashlib.sha256(text.encode()).hexdigest() != ref.sha256:
                raise RunUnavailable("cache_expired")
            budget -= len(text)
            if budget < 0:
                raise RunUnavailable("too_large")
            documents[key] = json.loads(text)
        return documents

    run: JsonDict = {
        **bundle.run,
        "datasets": rows(bundle.datasets),
        "default_view": {"kind": "same_as_run"}
        if bundle.default_datasets is None
        else {"kind": "rows", "datasets": rows(bundle.default_datasets)},
    }
    return AssembledRun(run, min(fresh_for, default=None))


def assemble_run_wire(
    bundle: BoardRunInput, cache: QueryResultCache, *, max_bytes: int, now: datetime
) -> JsonDict:
    """*bundle* with its assembled `run` (rows read from *cache*) and `fresh_for_seconds`
    (None: no age bound), the wire a browser engine draws from.

    Raises:
        RunUnavailable: As `assemble_run_input`.
    """
    assembled = assemble_run_input(bundle, cache, max_bytes=max_bytes, now=now)
    return {
        **bundle.model_dump(
            mode="json", exclude={"version", "run", "datasets", "default_datasets"}
        ),
        "run": assembled.run,
        "fresh_for_seconds": assembled.fresh_for_seconds,
    }
