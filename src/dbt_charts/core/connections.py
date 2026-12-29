"""Public dbt_charts.core connection API.

Exports test_connection(source_config) -> tuple[bool, WarehouseProbeError | None],
probe_relation_readability, bulk_schema_for_config, plus the BigQuery discovery
helpers hosts use to fill a connection form: build_bigquery_client,
list_datasets, dataset_location, and Databricks' list_catalogs — these return
real values on success, so they keep raising on failure rather than a tuple.

All DB connection machinery lives in execute/backends/dbt_adapter_factory.py.
Cloud and other consumers call this, not dbt.adapters directly — Cloud in
particular must never import google.cloud itself.

BigQuery discovery deliberately bypasses build_adapter: dbt's Credentials base requires
`schema` (the BigQuery dataset) as a str, which is the very thing discovery is
looking for, so routing through an adapter would mean inventing a sentinel
dataset just to construct one. The BigQuery client needs no dataset at all.

test_connection, list_datasets, and dataset_location share one classification
boundary: every warehouse-outcome exception they can produce is turned into a
WarehouseProbeError (or a classified subclass), mirroring
apps.cloud.apps.projects.git.errors.GitRemoteError — test_connection
returns it, the discovery pair raises it. Each function carves out an
authored setup/environment error that propagates unclassified instead of
being genericized into warehouse-probe copy it doesn't describe:
test_connection's build_adapter can raise a missing-driver-package
ImportError or an unsupported-adapter-type ValueError; list_datasets and
dataset_location carve out only a missing-optional-dependency ImportError —
a ValueError from the google SDK (e.g. a malformed PEM file) is a real
warehouse outcome there and is classified like any other. See
WarehouseProbeError's docstring for the str(exc)/.detail contract.
"""

from __future__ import annotations

import re
from collections.abc import Callable, Collection, Mapping, Sequence
from dataclasses import replace
from typing import TYPE_CHECKING, Any

from dbt_charts._install_hint import install_hint

if TYPE_CHECKING:
    import nanoarrow as na

    from dbt_charts.core.dialects.base import SQLDialect
    from dbt_charts.core.execute.query_result import RowFetchLimit
    from dbt_charts.core.inspect.agents_schema import AgentsSchemaDocs
    from dbt_charts.core.inspect.bulk_schema import SchemaTree
    from dbt_charts.core.inspect.relations import Relation
    from dbt_charts.core.sources.models import (
        BigQuerySourceConfig,
        ResolvedSourceConfig,
        SourceConfig,
    )


class WarehouseProbeError(Exception):
    """A classified failure from a live warehouse probe (test_connection,
    list_datasets, dataset_location).

    ``str(exc)`` is always authored display copy: safe to show a user,
    persist to a database row, or return from an API. The raw driver/SDK
    text — which can carry internal hostnames, service-account emails, or
    project ids — travels only in ``.detail``, for logs. Also the fallback
    bucket when an exception can't be placed in a more specific subclass
    below.

    The safety guarantee covers ``str(exc)`` only, not the whole object: the
    discovery pair raises via ``raise ... from e``, so ``exc.__cause__`` (and
    a traceback of it) still carries the raw text. Log ``.detail``
    explicitly; never format or render this exception's traceback.
    """

    def __init__(self, display: str, *, detail: str = "") -> None:
        self.detail = detail
        super().__init__(display)


class WarehouseAuthError(WarehouseProbeError):
    """The warehouse rejected the credentials."""


class WarehouseUnreachableError(WarehouseProbeError):
    """The warehouse could not be reached at all: refused, unresolvable, or
    timed out. Never split further — for every family whose driver reports
    it, the three causes arrive in the same, undifferentiated text."""


class WarehouseDatabaseNotFoundError(WarehouseProbeError):
    """The named database, dataset, project, or file does not exist."""


class WarehousePermissionError(WarehouseProbeError):
    """The credential is valid but lacks a specific grant. Display names the
    missing permission — a public API constant, never the principal that is
    missing it."""


_GENERIC_PROBE_MESSAGE = (
    "Could not connect to the warehouse. Check your connection details and try again."
)
# What to check when no rule placed the failure, by family. A family absent here
# keeps the generic sentence.
_CHECK_FIELDS: dict[str, str] = {
    "postgres": "`host`, `port`, `dbname`, `user` and `password`",
    "redshift": "`host`, `port`, `dbname`, `user` and `password`",
    "snowflake": (
        "`account`, `user`, and `password`, `private_key_path` or `authenticator`"
    ),
    "databricks": "`host`, `http_path` and `token`",
    "trino": "`host`, `port`, `user` and `method`",
    "duckdb": "`path`",
}
_BIGQUERY_GENERIC_MESSAGE = (
    "Could not connect to the warehouse. Authenticate with `gcloud auth "
    "application-default login`, or set `keyfile:` to a service-account key file, "
    "then check `project`."
)


def _unplaced_probe_error(source_type: str, text: str) -> WarehouseProbeError:
    """The bucket for a failure no rule placed, naming the fields to check."""
    if source_type == "bigquery":
        return WarehouseProbeError(_BIGQUERY_GENERIC_MESSAGE, detail=text)
    if source_type in _CHECK_FIELDS:
        return WarehouseProbeError(
            "Could not connect to the warehouse. Check the source's "
            f"{_CHECK_FIELDS[source_type]}.",
            detail=text,
        )
    return WarehouseProbeError(_GENERIC_PROBE_MESSAGE, detail=text)


# Shared by both classifiers below — each buckets a family-specific text or
# type onto the same authored sentence, so one copy avoids the two ever
# drifting apart.
_UNREACHABLE_MESSAGE = "Could not reach the warehouse host."
_BIGQUERY_AUTH_MESSAGE = "The service account credentials could not be used."
_NOT_FOUND_MESSAGE = "The named project or dataset does not exist."
# invalid_grant also fires for a key that is genuinely fine but was minted
# seconds ago -- IAM/key propagation lags the key's own creation.
_BIGQUERY_INVALID_GRANT_MESSAGE = (
    "The warehouse rejected these credentials. If this service account key "
    "was created in the last minute, it may not have propagated yet. Wait a "
    "moment and try again."
)
# A local copy, not execute.query_result.BIGQUERY_UNKNOWN_REF_SUBSTRINGS: that
# tuple also matches a query's own column/table references, so importing it
# here would let a binder-motivated edit silently change this classification.
_BIGQUERY_NOT_FOUND_SUBSTRING = "Not found: Dataset"


def classify_connection_error(source_type: str, exc: Exception) -> WarehouseProbeError:
    """Classify a test_connection driver failure into a WarehouseProbeError.

    Every dbt-adapter family this project supports flattens its driver
    exception to a bare string before it reaches here: dbt-core's
    ``retry_connection`` re-raises ``FailedToConnectError(str(e))`` with no
    ``from e``, so no driver exception *type* survives — classification is
    per-family substring matching against the server's own emitted text,
    gated on ``source_type`` because the same substring can mean different
    things in a different family's grammar.

    Ship only the rules the evidence supports for a family; anything else —
    including a whole family with no live-verified rules (Redshift's
    auth/not-found rows) — falls to the generic bucket rather than risk a
    confidently wrong classification.
    """
    text = str(exc) or type(exc).__name__

    if source_type == "postgres":
        if "password authentication failed for user" in text:
            return WarehouseAuthError(
                "The warehouse rejected the username or password.", detail=text
            )
        if "does not exist" in text and 'database "' in text:
            return WarehouseDatabaseNotFoundError(
                "The named database does not exist.", detail=text
            )
        if "permission denied for database" in text:
            return WarehousePermissionError(
                "The credential does not have permission to connect to this database.",
                detail=text,
            )
        if (
            "Connection refused" in text
            or "could not translate host name" in text
            or "timeout expired" in text
        ):
            return WarehouseUnreachableError(_UNREACHABLE_MESSAGE, detail=text)
    elif source_type == "redshift":
        # Auth / database-not-found rules are deliberately absent: the
        # evidence for them is LOW confidence (no live Redshift cluster to
        # verify wording against) and a wrong bucket is worse than the
        # generic one.
        if "communication error" in text or "connection time out" in text:
            return WarehouseUnreachableError(_UNREACHABLE_MESSAGE, detail=text)
    elif source_type == "fabric":
        # Fabric sends one message for a missing database and missing permission.
        if "database was not found or you have insufficient permissions" in text:
            return WarehouseDatabaseNotFoundError(
                "The named database does not exist, or the credential lacks "
                "permission to connect to it.",
                detail=text,
            )
    elif source_type == "snowflake":
        if "Incorrect username or password" in text:
            return WarehouseAuthError(
                "The warehouse rejected the username or password.", detail=text
            )
        if "/session/v1/login-request" in text and "404 Not Found" in text:
            # Fires before credentials are even checked, so it doesn't fit
            # any of the five buckets — a dedicated authored sentence keyed
            # on the account identifier the user themselves typed.
            return WarehouseProbeError(
                "The Snowflake account identifier was not recognized. Check"
                " your account identifier and try again.",
                detail=text,
            )
        if "Could not connect to Snowflake backend after" in text:
            return WarehouseUnreachableError(_UNREACHABLE_MESSAGE, detail=text)
    elif source_type == "databricks":
        if "NO_SUCH_CATALOG_EXCEPTION" in text:
            return WarehouseDatabaseNotFoundError(
                "The catalog does not exist, or this token cannot see it.",
                detail=text,
            )
    elif source_type == "duckdb":
        if "No such file or directory" in text:
            return WarehouseDatabaseNotFoundError(
                "The database file's directory does not exist.", detail=text
            )
        if "Permission denied" in text:
            return WarehousePermissionError(
                "The database file could not be opened: permission denied.",
                detail=text,
            )
        if "Is a directory" in text:
            return WarehouseProbeError(
                "The database path points at a directory, not a file.",
                detail=text,
            )
        if (
            "is not a valid DuckDB database file" in text
            or "Could not read enough bytes" in text
            or "Corrupt database file" in text
        ):
            return WarehouseProbeError(
                "The database path is not a valid DuckDB database file.",
                detail=text,
            )
        if "Could not set lock on file" in text:
            # The raw text embeds the OS username and PID of the other
            # process — never surface it.
            return WarehouseProbeError(
                "The database file is locked by another process.", detail=text
            )
        if "File name too long" in text:
            return WarehouseProbeError("The database path is too long.", detail=text)
        if "Unable to determine target database name" in text:
            # An empty or trailing-slash path (see test_connection's docstring
            # on this arrival shape).
            return WarehouseProbeError(
                "The database path is empty or invalid.", detail=text
            )
    elif source_type == "bigquery":
        if (
            "Unable to load PEM file" in text
            or "Service account info was not in the expected format" in text
        ):
            return WarehouseAuthError(_BIGQUERY_AUTH_MESSAGE, detail=text)
        if "Unable to generate access token" in text or "invalid_grant" in text:
            return WarehouseAuthError(_BIGQUERY_INVALID_GRANT_MESSAGE, detail=text)
        if "Access denied while running query" in text:
            return WarehousePermissionError(
                "The credential does not have permission to run this query.",
                detail=text,
            )
        if _BIGQUERY_NOT_FOUND_SUBSTRING in text:
            return WarehouseDatabaseNotFoundError(_NOT_FOUND_MESSAGE, detail=text)

    return _unplaced_probe_error(source_type, text)


def _classify_bigquery_discovery_error(
    exc: Exception, *, permission: str
) -> WarehouseProbeError:
    """Classify a list_datasets / dataset_location failure.

    Unlike the test_connection path, this boundary calls the google SDK
    directly, so real google.auth / google.api_core exception types survive
    the round-trip — isinstance is the discriminator here, with one
    substring split on ``Forbidden``, which google also raises for quota
    exhaustion, not only a missing permission.

    ``permission`` is the IAM permission this call actually needs
    (``bigquery.datasets.list`` for ``list_datasets``, ``.get`` for
    ``dataset_location``) — the two calls fail on different grants, so a
    shared classifier must not hard-code either one's name into the other's
    display.
    """
    text = str(exc) or type(exc).__name__
    if isinstance(exc, ValueError) and "Unable to load PEM file" in text:
        return WarehouseAuthError(_BIGQUERY_AUTH_MESSAGE, detail=text)

    from google.api_core.exceptions import Forbidden, NotFound
    from google.auth.exceptions import MalformedError, RefreshError, TransportError

    if isinstance(exc, (MalformedError, RefreshError)):
        return WarehouseAuthError(_BIGQUERY_AUTH_MESSAGE, detail=text)
    if isinstance(exc, TransportError):
        return WarehouseUnreachableError(_UNREACHABLE_MESSAGE, detail=text)
    if isinstance(exc, Forbidden):
        if "quota exceeded" in text.lower():
            return WarehouseProbeError(
                "The warehouse's request quota was exhausted. Try again later.",
                detail=text,
            )
        return WarehousePermissionError(
            f"The credential does not have the {permission} permission needed"
            " for this project.",
            detail=text,
        )
    if isinstance(exc, NotFound):
        return WarehouseDatabaseNotFoundError(_NOT_FOUND_MESSAGE, detail=text)
    return _unplaced_probe_error("bigquery", text)


def import_bigquery(module_name: str) -> Any:
    """Import an optional google-cloud-bigquery module, naming the extra if absent.

    google-cloud-bigquery ships in the `bigquery` extra, not the runtime deps,
    so a plain ImportError here would read as a bug rather than a missing
    install.
    """
    import importlib

    try:
        return importlib.import_module(module_name)
    except ImportError as err:
        raise ImportError(
            f"{module_name} is required for BigQuery connections. "
            f"Install the bigquery extra: {install_hint('bigquery')}"
        ) from err


def build_bigquery_client(
    project: str,
    keyfile_json: dict[str, Any] | None = None,
    keyfile: str | None = None,
) -> Any:
    """Construct a google.cloud.bigquery.Client.

    Takes the three credential inputs rather than a SourceConfig so callers
    holding a raw source-config dict (dbt-charts-super-schema) and callers
    holding a typed model share one implementation.

    Mirrors dbt-bigquery's credential resolution order:
      1. keyfile_json dict → service account credentials
      2. keyfile path     → service account credentials from file
      3. neither          → Application Default Credentials (ADC / metadata server)
    """
    bigquery = import_bigquery("google.cloud.bigquery")
    if keyfile_json is not None:
        service_account = import_bigquery("google.oauth2.service_account")
        creds = service_account.Credentials.from_service_account_info(keyfile_json)
    elif keyfile is not None:
        service_account = import_bigquery("google.oauth2.service_account")
        creds = service_account.Credentials.from_service_account_file(keyfile)
    else:
        creds = None  # ADC / metadata server
    return bigquery.Client(project=project, credentials=creds)


def _client_for(source_config: BigQuerySourceConfig) -> Any:
    return build_bigquery_client(
        source_config.project, source_config.keyfile_json, source_config.keyfile
    )


def list_datasets(source_config: SourceConfig) -> list[str]:
    """Dataset names reachable with these credentials.

    The source_config's own `dataset` is irrelevant here and may be empty —
    this is what the connection form calls before the user can know which
    datasets exist.
    """
    from dbt_charts.core.sources.models import BigQuerySourceConfig

    if not isinstance(source_config, BigQuerySourceConfig):
        raise ValueError(
            f"list_datasets is BigQuery-only, got {source_config.type!r}. "
            "Other warehouses list schemas through the dbt adapter."
        )
    try:
        client = _client_for(source_config)
        return [ds.dataset_id for ds in client.list_datasets()]
    except ImportError:
        # A missing optional dep is an environment/setup problem for the
        # operator to fix, not a warehouse outcome to classify.
        raise
    except Exception as e:  # noqa: BLE001 — classify at the SDK boundary
        raise _classify_bigquery_discovery_error(
            e, permission="bigquery.datasets.list"
        ) from e


def _adapter_credentials(
    source_config: ResolvedSourceConfig,
) -> dict[str, Any]:  # type-state: explicit_any — raw source_config
    """The credentials ``build_adapter`` gets: schema defaults included, then the
    dialect's own connect bounds, exactly as a render's connection pool builds them."""
    from dbt_charts.core.config import resolve_max_query_duration_seconds
    from dbt_charts.core.dialects import get_dialect

    dialect = get_dialect(source_config.type)
    raw_config = source_config.model_dump(by_alias=True)
    return dialect.connect_credentials(
        raw_config,
        dialect.resolve_timeout_seconds(
            raw_config, resolve_max_query_duration_seconds(raw_config)
        ),
    )


def list_catalogs(source_config: SourceConfig) -> list[str]:
    """Catalogs these credentials can see; ``source_config.catalog`` is ignored."""
    from dbt_charts.core.execute.backends.dbt_adapter_factory import (
        build_adapter,
        open_connection,
    )
    from dbt_charts.core.sources.models import DatabricksSourceConfig

    if not isinstance(source_config, DatabricksSourceConfig):
        raise ValueError(
            f"list_catalogs is Databricks-only, got {source_config.type!r}."
        )
    creds = _adapter_credentials(source_config)
    # None is chosen yet; the warehouse doesn't validate dbt's hive_metastore default.
    del creds["catalog"]
    adapter = build_adapter(creds)
    try:
        with open_connection(adapter, "list_catalogs"):
            _, table = adapter.execute("SHOW CATALOGS", auto_begin=False, fetch=True)
    except Exception as e:  # noqa: BLE001 — classify at the driver boundary
        raise classify_connection_error("databricks", e) from e
    return [row[0] for row in table.rows]


def dataset_location(source_config: SourceConfig) -> str:
    """Location of the dataset named in source_config.

    BigQuery-only, like list_datasets — no other warehouse has a dataset-level
    location, so a non-BigQuery config is a caller bug rather than a None.

    Resolved one dataset at a time on purpose: list_datasets() returns partial
    resources without a location, so filling it for every listed dataset would
    be an N+1 across potentially hundreds of them.
    """
    from dbt_charts.core.sources.models import BigQuerySourceConfig

    if not isinstance(source_config, BigQuerySourceConfig):
        raise ValueError(
            f"dataset_location is BigQuery-only, got {source_config.type!r}."
        )
    if not source_config.dataset:
        raise ValueError("dataset_location requires a dataset to look up.")
    try:
        location: str = (
            _client_for(source_config).get_dataset(source_config.dataset).location
        )
    except ImportError:
        raise
    except Exception as e:  # noqa: BLE001 — classify at the SDK boundary
        raise _classify_bigquery_discovery_error(
            e, permission="bigquery.datasets.get"
        ) from e
    return location


def _send_one_statement(source_config: ResolvedSourceConfig, sql: str) -> na.Array:
    """Open a driver source, run *sql*, return its rows, and close the session.

    No query cap is applied here, so the driver's own default governs. The
    session is released whether or not the statement was accepted.
    """
    from dbt_charts.core.execute.drivers import open_driver
    from dbt_charts.core.execute.query_result import resolve_effective_row_limit

    connection = open_driver(source_config, None, "UTC")
    try:
        return connection.execute(sql, resolve_effective_row_limit(1))
    finally:
        connection.close()


def test_connection(
    source_config: ResolvedSourceConfig,
) -> tuple[bool, WarehouseProbeError | None]:
    """Verify that source_config can reach the database.

    Constructs a fresh adapter, opens the connection, pings with SELECT 1, and
    lets GC clean up when the local reference drops at function exit. The temp
    target dir is removed by the weakref.finalize registered in build_adapter.

    A connect failure is classified into a WarehouseProbeError rather than
    left as a bare driver string:
    ``open_connection`` raises it typed (``ConnectionSetupFailed``), before
    any SQL, and ahead of whatever the release raises on the way out. Not
    every failure arrives that way, though — some adapters (DuckDB on an
    empty path) raise before ``open_connection`` even runs, and a query-phase
    failure during the ``SELECT 1`` itself lands in the broad except below —
    so both branches classify.

    Args:
        source_config: Typed SourceConfig instance (DuckDBSourceConfig,
            PostgresSourceConfig, etc.), or the DbtTargetSourceConfig a
            ``dbt_profile`` source expands to.

    Returns:
        (True, None) on success.
        (False, <classified WarehouseProbeError>) on any warehouse-probe
        failure — bad creds, network unreachable, etc. See the class
        docstring for the str(exc)/.detail contract.

    Raises:
        ImportError: The dbt adapter package for this warehouse is not
            installed — an environment/setup problem for the operator to fix,
            not a warehouse outcome, so it propagates unclassified (same
            authored message ``build_adapter`` raises).
        ValueError: ``source_config`` naming an unsupported adapter type.
            Both carve-outs are scoped to ``build_adapter``; a ``ValueError``
            raised deeper in the probe is classified like any other escape,
            since it can carry driver internals.
    """
    from dbt_charts.core.diagnostics.base import DbtChartsError
    from dbt_charts.core.dialects import get_dialect
    from dbt_charts.core.execute.backends.dbt_adapter_factory import (
        ConnectionSetupFailed,
        build_adapter,
        open_connection,
    )
    from dbt_charts.core.execute.drivers import is_driver_source

    if is_driver_source(source_config):
        try:
            _send_one_statement(source_config, "SELECT 1")
        except (ImportError, DbtChartsError):
            # A missing extra or a driver download that failed verification: an
            # environment problem for the operator, not a warehouse outcome.
            raise
        except Exception as e:  # noqa: BLE001 — classify every driver-level escape
            return False, classify_connection_error(source_config.type, e)
        return True, None

    dialect = get_dialect(source_config.type)
    creds = _adapter_credentials(source_config)
    try:
        adapter = build_adapter(creds)
    except (ImportError, ValueError):
        # Scoped to build_adapter — a ValueError raised deeper (mashumaro's
        # InvalidFieldValue reprs the offending value) classifies like any
        # other escape rather than propagating its text.
        raise
    except Exception as e:  # noqa: BLE001 — e.g. DuckDB's empty-path DbtRuntimeError
        return False, classify_connection_error(source_config.type, e)

    try:
        probe_sql = dialect.namespace_probe_sql(creds)
    except ValueError as e:
        return False, WarehouseProbeError(
            "The catalog name contains characters that are not allowed.",
            detail=str(e),
        )

    try:
        with open_connection(adapter, "test"):
            adapter.execute("SELECT 1", auto_begin=False, fetch=True)
            if probe_sql is not None:
                adapter.execute(probe_sql, auto_begin=False, fetch=True)
    except ConnectionSetupFailed as e:
        return False, classify_connection_error(source_config.type, e.cause)
    except Exception as e:  # noqa: BLE001 — classify every driver-level escape
        return False, classify_connection_error(source_config.type, e)
    return True, None


def bulk_schema_for_config(source_config: ResolvedSourceConfig) -> SchemaTree:
    """Return source_config's whole schema tree from a single warehouse query.

    Connection-scoped sibling of ``bulk_schema`` — same SQL builder and
    row→tree parser, but keyed by a bare ``SourceConfig`` (via ``build_adapter``,
    the ``test_connection`` pattern) instead of an ``ExecEnv``. For
    hosts holding a connection's credentials with no project/registry, such
    as Cloud's per-connection schema profile.

    Fails only through the same narrow contract as ``bulk_schema``:

      * ``NotImplementedError`` — the dialect has no bulk-introspection form
        (e.g. BigQuery without a region qualifier).
      * ``RuntimeError`` — the query returned or raised an error (any driver
        exception is normalized into this), or the result was truncated by the
        ``execution.max_rows``/``DCT_MAX_ROWS_CEILING`` ceiling — a partial
        tree would silently under-count, so it raises instead.
    """
    from dbt_charts.core.inspect.bulk_schema import parse_bulk_schema_rows

    def build_sql(dialect: SQLDialect, scope: str) -> str:
        return dialect.bulk_schema_sql(scope)

    (rows,) = _bulk_rows_for_config(
        source_config, [("column", build_sql)], label="bulk_schema_for_config"
    )
    return parse_bulk_schema_rows(rows)


def agents_schema_docs_for_config(
    source_config: ResolvedSourceConfig, tree: SchemaTree
) -> AgentsSchemaDocs:
    """Return table and column descriptions from the warehouse's Agents Schema.

    ``tree`` is :func:`bulk_schema_for_config`'s result for the same source, so
    a warehouse without ``AGENTS.DBT_MODEL`` is known with no query and returns
    ``{}``. ``DBT_COLUMN`` is read when the tree has it, over the same
    connection, so a host that checks the address before this call covers both
    reads. Same failure contract as :func:`bulk_schema_for_config`.
    """
    from dbt_charts.core.inspect.agents_schema import match_agents_schema_docs

    # Spelled as the warehouse has them: destinations differ in case folding.
    schema = next((name for name in tree if name.lower() == "agents"), None)
    if schema is None:
        return {}
    tables = {name.lower(): name for name in tree[schema]}
    if "dbt_model" not in tables:
        return {}

    def read(
        table: str, fields: Mapping[str, str], where: str, unit: str
    ) -> tuple[str, Callable[[SQLDialect, str], str]]:
        columns = {name.lower(): name for name in tree[schema][tables[table]]}
        if missing := [column for column in fields if column not in columns]:
            raise RuntimeError(
                f"{schema}.{tables[table]} has no column {', '.join(missing)}"
            )

        def build_sql(dialect: SQLDialect, scope: str) -> str:
            selected = ", ".join(
                f"{dialect.quote(columns[column])} AS {alias}"
                for column, alias in fields.items()
            )
            relation = f"{dialect.quote(schema)}.{dialect.quote(tables[table])}"
            condition = f" WHERE {dialect.quote(columns[where])} <> ''" if where else ""
            return f"SELECT {selected} FROM {relation}{condition}"

        return unit, build_sql

    reads = [
        read(
            "dbt_model",
            {
                "unique_id": "unique_id",
                "database_name": "database_name",
                "schema_name": "schema_name",
                "name": "model_name",
                "description": "description",
                "file_path": "file_path",
            },
            where="",
            unit="model",
        )
    ]
    if "dbt_column" in tables:
        reads.append(
            read(
                "dbt_column",
                {
                    "model_id": "model_id",
                    "column_name": "column_name",
                    "description": "description",
                },
                where="description",
                unit="column",
            )
        )
    model_rows, *column_rows = _bulk_rows_for_config(
        source_config, reads, label="agents_schema_docs_for_config"
    )
    databases = _database_names(source_config)
    return match_agents_schema_docs(
        tree, databases, model_rows, column_rows[0] if column_rows else []
    )


def _database_names(source_config: ResolvedSourceConfig) -> set[str]:
    """What the warehouse calls the database *source_config* opens, lowercased.

    Postgres and Redshift spell it ``dbname``, Databricks ``catalog``, BigQuery
    ``project``. DuckDB has no such key: it names the catalog after the file
    name up to its first dot, a MotherDuck ``md:`` path after its database, and
    an in-memory database ``memory``.
    """
    creds = _adapter_credentials(source_config)
    names = [creds.get(key) for key in ("database", "dbname", "catalog", "project")]
    if source_config.type == "duckdb":
        # A dbt profile may name no path; dbt-duckdb then opens ``:memory:``.
        path = str(creds["path"]) if "path" in creds else ":memory:"
        location = re.sub(r"^(md|motherduck):", "", path.split("?")[0])
        file_name = re.split(r"[/\\]", location)[-1]
        names.append("memory" if path == ":memory:" else file_name.split(".")[0])
    return {str(name).lower() for name in names if name}


def bulk_tables_for_config(
    source_config: SourceConfig, schemas: Collection[str]
) -> dict[str, list[str]]:
    """Return source_config's table names by schema.

    The tables-only sibling of :func:`bulk_schema_for_config`: it reads the
    ``TABLES`` metadata view instead of ``COLUMNS``, so a warehouse with
    millions of columns still lists within the row ceiling. BigQuery instead
    lists each requested dataset through the API, which needs only dataset-level
    access, and skips one absent from ``list_datasets``: without project-level
    access BigQuery answers a missing dataset with 403, not 404. Only
    ``schemas`` are listed (compared case-insensitively on a dialect that folds
    identifier case); an empty collection lists nothing and runs no query. Same
    failure contract (``NotImplementedError`` for a dialect without a bulk form,
    ``RuntimeError`` for a driver error or a truncated result).
    """
    from dbt_charts.core.inspect.bulk_schema import parse_bulk_table_rows
    from dbt_charts.core.sources.models import BigQuerySourceConfig

    if not schemas:
        return {}
    names = sorted(schemas)

    if isinstance(source_config, BigQuerySourceConfig):
        return _bigquery_tables(source_config, names)

    def build_sql(dialect: SQLDialect, scope: str) -> str:
        return dialect.bulk_tables_sql(scope, names)

    (rows,) = _bulk_rows_for_config(
        source_config, [("table", build_sql)], label="bulk_tables_for_config"
    )
    return parse_bulk_table_rows(rows)


def _bigquery_tables(
    source_config: BigQuerySourceConfig, datasets: list[str]
) -> dict[str, list[str]]:
    tables: dict[str, list[str]] = {}
    try:
        client = _client_for(source_config)
        existing = {ds.dataset_id for ds in client.list_datasets()}
        for dataset in datasets:
            if dataset not in existing:
                continue
            names = sorted(t.table_id for t in client.list_tables(dataset))
            if names:
                tables[dataset] = names
    except ImportError:
        raise
    except Exception as e:  # noqa: BLE001 — normalize SDK errors to RuntimeError
        raise RuntimeError(f"bulk_tables_for_config query failed: {e}") from e
    return tables


def _bulk_rows_for_config(
    source_config: ResolvedSourceConfig,
    reads: Sequence[tuple[str, Callable[[SQLDialect, str], str]]],
    *,
    label: str,
) -> list[
    list[dict[str, Any]]  # type-state: explicit_any — warehouse row values
]:
    """Run whole-source metadata queries over one connection to *source_config*.

    Each read is ``(unit, build_sql)``; ``unit`` names one row in the truncation
    error. Returns each read's rows, in order.
    """
    # Function-local like every other dbt_charts import in this module: keeping
    # the module itself leaf-light is what lets `dbt_charts.cli.main` import
    # without eagerly loading the engine config (pinned by test_lazy_imports).
    from dbt_charts.core.column_types import reject_duplicate_columns
    from dbt_charts.core.dialects import get_dialect
    from dbt_charts.core.execute.backends.dbt_adapter_factory import (
        build_adapter,
        open_connection,
    )
    from dbt_charts.core.execute.drivers import is_driver_source
    from dbt_charts.core.execute.query_result import (
        resolve_effective_row_limit,
        take,
    )
    from dbt_charts.core.inspect.bulk_schema import bulk_schema_scope

    creds = _adapter_credentials(source_config)
    source_type = str(creds.get("type"))
    dialect = get_dialect(source_type)
    scope = bulk_schema_scope(source_type, creds)
    queries = [(unit, build_sql(dialect, scope)) for unit, build_sql in reads]

    row_limit = resolve_effective_row_limit(None)
    driver_limit = (
        row_limit.fetch_limit if dialect.cursor_supports_driver_limit else None
    )

    if is_driver_source(source_config):
        return _bulk_rows_via_driver(
            source_config, queries, source_type, row_limit, label
        )

    fetched = []
    try:
        # No macro context: this runs plain metadata SQL on every connection
        # save in a long-lived worker, and register_macros' bootstrap closure
        # keeps the adapter (and its warehouse session) alive until a gen-GC
        # sweep.
        adapter = build_adapter(creds, register_macros=False)
        with open_connection(adapter, label):
            for unit, sql in queries:
                _response, table = adapter.execute(
                    sql, auto_begin=False, fetch=True, limit=driver_limit
                )
                reject_duplicate_columns(table.column_names)
                rows, truncated_reason = take(
                    [tuple(row) for row in table.rows],
                    list(table.column_names),
                    row_limit,
                )
                records = [
                    dict(zip(table.column_names, row, strict=True)) for row in rows
                ]
                fetched.append((unit, records, truncated_reason))
    except (
        Exception  # noqa: BLE001 — normalize driver errors to RuntimeError
    ) as e:
        raise RuntimeError(f"{label} query failed: {e}") from e
    for unit, records, truncated_reason in fetched:
        if truncated_reason is not None:
            raise _truncated(label, source_type, len(records), truncated_reason, unit)
    return [records for _unit, records, _reason in fetched]


def _bulk_rows_via_driver(
    source_config: ResolvedSourceConfig,
    queries: Sequence[tuple[str, str]],
    source_type: str,
    row_limit: RowFetchLimit,
    label: str,
) -> list[
    list[dict[str, Any]]  # type-state: explicit_any — warehouse row values
]:
    """The driver-source arm of :func:`_bulk_rows_for_config`, with its contract."""
    from dbt_charts.core.diagnostics.base import DbtChartsError
    from dbt_charts.core.execute.drivers import open_driver
    from dbt_charts.core.execute.result import arrow_to_query_result

    try:
        connection = open_driver(source_config, None, "UTC")
        try:
            tables = [connection.execute(sql, row_limit) for _unit, sql in queries]
        finally:
            connection.close()
        results = [arrow_to_query_result(table, row_limit) for table in tables]
    except DbtChartsError:
        raise
    except (
        Exception  # noqa: BLE001 — normalize driver errors to RuntimeError
    ) as e:
        raise RuntimeError(f"{label} query failed: {e}") from e
    for (unit, _sql), result in zip(queries, results, strict=True):
        if result.truncated_reason is not None:
            raise _truncated(
                label, source_type, len(result.data), result.truncated_reason, unit
            )
    return [list(result.data) for result in results]


def _truncated(
    label: str, source_type: str, row_count: int, reason: str, unit: str
) -> RuntimeError:
    return RuntimeError(
        f"{label} query for {source_type!r} was truncated to {row_count} rows by "
        f"the execution.{reason} limit, so the result is incomplete. Raise "
        f"execution.{reason} in dbt_charts.yml so every {unit} fits."
    )


def probe_relation_readability(
    source_config: SourceConfig, relation: Relation
) -> tuple[bool, str]:
    """Verify *relation* is readable with *source_config*'s credential.

    ``SELECT 1 FROM <relation> LIMIT 0`` — a live probe. Portable across every
    supported dialect and truthful regardless of how the grant was applied (dbt,
    Terraform, or by hand), since it asks the warehouse directly rather than
    reading declared config. Zero rows are ever fetched or returned; only
    whether the statement itself was accepted. Names no column on purpose:
    ``SELECT *`` fails under column-level grants.

    Args:
        source_config: The connection's own credential.
        relation: One relation from ``inspect.relations.relations_read_by_facts`` —
            ``database``/``schema`` may be None when the query didn't qualify it.

    Returns:
        (True, "") when the relation is readable.
        (False, "<error message>") on any failure — missing grant, missing
        relation, unreachable warehouse. Never raises: a caller probes many
        relations in a loop and one failure must not abort the rest.
    """
    from dbt_charts.core.execute.backends.dbt_adapter_factory import (
        build_adapter,
        open_connection,
    )
    from dbt_charts.core.execute.drivers import is_driver_source
    from dbt_charts.core.sources.models import BigQuerySourceConfig

    # Board queries run with the source's dataset as BigQuery's default, so a
    # bare name is readable there and has to be spelled out here.
    if isinstance(source_config, BigQuerySourceConfig) and relation.schema is None:
        relation = replace(
            relation, database=source_config.project, schema=source_config.dataset
        )

    if is_driver_source(source_config):
        from dbt_charts.core.dialects import get_dialect

        # The dialect spells the relation: a driver has no adapter to ask.
        dialect = get_dialect(source_config.type)
        qualified = ".".join(
            dialect.quote(part)
            for part in (relation.database, relation.schema, relation.name)
            if part
        )
        try:
            _send_one_statement(source_config, f"SELECT 1 FROM {qualified} LIMIT 0")
        except (
            Exception  # noqa: BLE001
        ) as e:  # broad on purpose — surfaces driver-level errors as messages
            return False, str(e) or type(e).__name__
        return True, ""

    try:
        adapter = build_adapter(_adapter_credentials(source_config))
        qualified = ".".join(
            adapter.quote(part)
            for part in (relation.database, relation.schema, relation.name)
            if part
        )
        with open_connection(adapter, "probe_relation_readability"):
            adapter.execute(
                f"SELECT 1 FROM {qualified} LIMIT 0", auto_begin=False, fetch=True
            )
        return True, ""
    except (
        Exception  # noqa: BLE001
    ) as e:  # broad on purpose — surfaces driver-level errors as messages
        return False, str(e) or type(e).__name__
