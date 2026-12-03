"""Process-wide timezone pin for local query execution.

DuckDB reads ``os.environ["TZ"]`` once, at ``import duckdb``, and keeps that
zone as every connection's session ``TimeZone``: it has no per-connection
default, and mutating ``TZ`` afterwards changes nothing. That zone decides ``current_date``,
``now()`` and every ``timestamptz`` cast in a local source's SQL, so a
composition root that never pins it makes a board's rows depend on whatever
zone its host sits in -- a golden regenerated on a non-UTC developer machine
would silently differ from one approved elsewhere with no code change.

This lives outside ``dbt_charts.core``: ``core`` does not read or write
``os.environ`` (see ``core/ruff.toml``'s ``TID251`` banned-api) -- and
unlike a deployment knob (``DCT_MAX_WORKERS``, ``DCT_HTML_POLICY_CEILING``),
this is a process-wide write with no per-host variation today, so there is
nothing for core to accept as an injected value. A composition root (the
``dct`` CLI, the test suite, ...) calls ``pin_process_tz_utc()`` once at
its own startup, before anything imports ``duckdb``.

The zone is unconditionally UTC today; making it configurable via project
config and a ``DCT_`` env override is tracked separately.
"""

from __future__ import annotations

import os


def pin_process_tz_utc() -> None:
    """Set ``TZ=UTC`` for this process.

    Call once, at composition-root startup, before anything imports
    ``duckdb``. The write itself is a plain, idempotent ``os.environ``
    assignment -- safe to call more than once -- but it only matters if it
    runs before that import; after it, DuckDB's zone is fixed.
    """
    os.environ["TZ"] = "UTC"
