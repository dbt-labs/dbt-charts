"""A plan-only look at a query that timed out, for the error that reports it.

Stage: EXECUTE
Purpose: A statement the warehouse cancelled at its time limit says nothing about
    why it was slow. The plan does: what it scans. Asked only after a timeout,
    through the query's own backend (Snowflake's ``EXPLAIN``) or BigQuery's dry
    run, and best-effort: the timeout error stands whether or not it answers.
"""

from __future__ import annotations

import json
import logging
import re
from concurrent.futures import ThreadPoolExecutor
from contextvars import copy_context
from typing import TYPE_CHECKING, Any

from dbt_charts.core.attribution import attribution_payload
from dbt_charts.core.dialects import get_dialect
from dbt_charts.core.execute.compose import ResolvedQuery
from dbt_charts.core.execute.result import rows_to_query_result
from dbt_charts.core.text.humanize import format_gigabytes

if TYPE_CHECKING:
    from dbt_charts.core.execute.backends.base import Backend
    from dbt_charts.core.sources.models import ResolvedSourceConfig

_logger = logging.getLogger(__name__)

# A plan is compiled, not run, so it answers in moments; past this the warehouse
# is not answering, and the timeout error goes out without it.
PLAN_SECONDS = 15


# A dry run gets no session to hold setup_sql across two statements, so the two
# are joined into one script with an explicit `;\n` separator. A trailing `;` (or
# a `;` before a closing comment) on setup_sql would double or swallow it, so every
# trailing run is stripped. A loop, not one regex: the regex form backtracks
# quadratically on long `;`/space runs.
_SEMICOLON_COMMENT_RE = re.compile(r";[ \t]*--[^\n]*\Z")


def _strip_trailing_semicolon_for_script_join(sql: str) -> str:
    text = sql.rstrip()
    end = len(text)
    while True:
        last = end
        while last and text[last - 1].isspace():
            last -= 1
        if last and text[last - 1] == ";":
            end = last - 1
            continue
        line_start = text.rfind("\n", 0, last) + 1
        comment = _SEMICOLON_COMMENT_RE.search(text, line_start, last)
        if comment is None:
            return text[:end]
        end = comment.start()


def bigquery_dry_run_job(
    config: dict[str, Any],  # type-state: explicit_any — raw source fields
    composed: ResolvedQuery,
) -> Any:  # type-state: explicit_any — optional google import
    """Dry-run *composed* through the native BigQuery client: unbilled, nothing runs.

    BigQuery has no SQL-level plan (no EXPLAIN, and an outer ``WHERE FALSE`` still
    scans), so a dry run cannot ride the execute path.
    """
    from dbt_charts.core.connections import build_bigquery_client, import_bigquery
    from dbt_charts.core.execute.backends.dbt_core import bigquery_default_dataset

    bigquery = import_bigquery("google.cloud.bigquery")
    # A dry run gets no session to hold `setup_sql` across two statements, but
    # it does validate a whole multi-statement script in one call — so send both
    # together rather than dropping the definitions the query calls into.
    sql = composed.inline("bigquery")
    wire_sql = (
        f"{_strip_trailing_semicolon_for_script_join(composed.setup_sql[0])};\n{sql}"
        if composed.setup_sql
        else sql
    )
    client = build_bigquery_client(
        project=config["project"],
        keyfile_json=config.get("keyfile_json"),
        keyfile=config.get("keyfile"),
    )
    return client.query(
        wire_sql,
        job_config=bigquery.QueryJobConfig(
            dry_run=True,
            labels=json.loads(attribution_payload()),
            use_query_cache=False,
            # Execution binds this to the connection, so without it a bare
            # `FROM orders` — the normal spelling once the source names the
            # dataset — dry-runs as "missing dataset" on a healthy board.
            default_dataset=bigquery_default_dataset(config),
            connection_properties=[
                bigquery.ConnectionProperty("time_zone", composed.time_zone)
            ],
        ),
        # A dataset outside the default region is invisible without it.
        location=config.get("location"),
    )


def plan_summary(
    backend: Backend, source: ResolvedSourceConfig, resolved: ResolvedQuery
) -> str | None:
    """One line on what *resolved* would scan, or None when the plan cannot say.

    None covers every way the answer is missing: a dialect with no plan
    statement, a refused or malformed plan, one that outlasts ``PLAN_SECONDS``.
    The caller is already reporting a timeout; this only adds to it.
    """
    dialect = get_dialect(source.type)
    if source.type == "bigquery":

        def ask() -> str | None:
            job = bigquery_dry_run_job(source.model_dump(), resolved)
            # A dry run of a script (setup_sql joined in) can estimate nothing; 0 bytes
            # there is no answer, not a cheap query.
            if not job.total_bytes_processed:
                return None
            return f"The plan reads {format_gigabytes(job.total_bytes_processed)}."

    elif (plan_sql := dialect.plan_sql(resolved.sql)) is not None:

        def ask() -> str | None:
            plan = ResolvedQuery(
                sql=plan_sql,
                params=resolved.params,
                setup_sql=resolved.setup_sql,
                limit=resolved.limit,
                time_zone=resolved.time_zone,
            )
            rows = backend.execute(source, plan)
            result = rows_to_query_result(rows, resolved.limit)
            scan = dialect.parse_plan(str(next(iter(result.data[0].values()))))
            summary = (
                f"The plan scans {scan.partitions_assigned:,} of "
                f"{scan.partitions_total:,} partitions "
                f"({format_gigabytes(scan.bytes_assigned)})"
            )
            if scan.largest_table is None:
                return f"{summary}."
            return f"{summary}; the largest scan is {scan.largest_table}."

    else:
        return None
    pool = ThreadPoolExecutor(max_workers=1, thread_name_prefix="dct-plan")
    try:
        return pool.submit(copy_context().run, ask).result(timeout=PLAN_SECONDS)
    except Exception:  # noqa: BLE001 — best-effort: the timeout error stands without a plan
        _logger.debug("No plan for the timed-out query", exc_info=True)
        return None
    finally:
        pool.shutdown(wait=False, cancel_futures=True)
