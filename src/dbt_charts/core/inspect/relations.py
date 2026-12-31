"""The warehouse relations a board reads.

Answers "which tables must a credential be able to `SELECT` from for this board to
render?" — from the board's own queries, without touching a warehouse. A caller
with no access at all still gets the full list.

Deliberately *not* derived from dbt's manifest: the question is what the board
reads, which the board itself knows, and a manifest dependency would tie this to
`dbt parse` having run.
"""

from __future__ import annotations

import re
from collections.abc import Callable, Collection, Mapping
from dataclasses import dataclass
from typing import Literal

import sqlglot
from sqlglot import exp
from sqlglot.errors import SqlglotError

from dbt_charts.core.engine.host_facts import HostQuery
from dbt_charts.core.execute.plan_reader import local_name
from dbt_charts.core.query.refs import QUERY_EMBED_RE
from dbt_charts.core.query.sql_guard import (
    SKELETON_PLACEHOLDER_PREFIX,
    UnparseableSqlError,
    as_expression,
    build_skeleton,
    source_dialect,
    sqlglot_dialect,
)
from dbt_charts.core.template.jinja import dependencies_first, query_dependencies

# A relation part carrying the skeleton's placeholder prefix is Jinja in a
# position that decides which relation is read — the one place this module
# must not guess.
_JINJA_PREFIX = SKELETON_PLACEHOLDER_PREFIX

# The table name `{{ queries.x }}` is read as while one query's own text is
# parsed. The embedded query's reads come from its own entry.
_EMBED_PREFIX = "__dct_embed_"


_Part = Literal["name", "schema", "database"]
_PLAIN_IDENTIFIER = re.compile(r"[A-Za-z_][A-Za-z0-9_$]*")


@dataclass(frozen=True)
class Relation:
    """A warehouse relation named by a query.

    ``database`` and ``schema`` are None when the query did not qualify the name.
    They are kept as written rather than defaulted from the connection: what the
    board asked for is the honest answer, and resolving defaults belongs to
    whoever runs the query.
    """

    name: str
    schema: str | None = None
    database: str | None = None
    # The parts the warehouse must match exactly as written, folding no case.
    quoted: frozenset[_Part] = frozenset()

    def spelled(self, quote: Callable[[str], str]) -> str:
        """The name as SQL. A plain identifier the board left unquoted goes bare,
        so the warehouse folds its case as in the board's own query; every other
        part is quoted."""
        parts: dict[_Part, str | None] = {
            "database": self.database,
            "schema": self.schema,
            "name": self.name,
        }
        return ".".join(
            part
            if field not in self.quoted and _PLAIN_IDENTIFIER.fullmatch(part)
            else quote(part)
            for field, part in parts.items()
            if part
        )


@dataclass(frozen=True)
class BoardRelations:
    """Relations a board reads, plus the queries that could not be determined.

    ``undetermined`` is not an error state and not an empty set — it is the
    honest middle answer. A caller probing readability must report those queries
    as unchecked rather than counting them as clean.
    """

    relations: frozenset[Relation]
    undetermined: tuple[str, ...]


def relations_read_by_facts(
    queries: Mapping[str, HostQuery],
    source_type: str | None,
    only: Collection[str] | None = None,
) -> BoardRelations:
    """The relations the engine's host facts show the board reads.

    *queries* is the board's queries as the host facts key them, and *only* the
    keys to report on (None for all): the rest are there for a
    ``{{ queries.x }}`` to resolve against. Undetermined queries are named by
    key. *source_type* is the ``type`` of the source the reported queries run
    on: SQL is read in its dialect, so that BigQuery's backticked
    ``project.dataset.table`` parses.

    A query that embeds another runs the embedded SQL itself, so it reads what
    the embedded query reads. It is undetermined when the embedded query is, or
    when the facts lack it.
    """
    dialect = sqlglot_dialect(source_dialect(source_type))
    # A query embeds the queries of its own file, by the names its SQL spells.
    files: dict[str, dict[str, HostQuery]] = {}
    for key, query in queries.items():
        files.setdefault(key.removesuffix(local_name(key)), {})[local_name(key)] = query
    embeds = {
        file + name: [file + embedded for embedded in names]
        for file, registry in files.items()
        for name, names in query_dependencies(registry).items()
    }

    found: set[Relation] = set()
    undetermined: list[str] = []
    reads: dict[str, _ChainRead | None] = {}
    reported = queries if only is None else only
    # Leaves first, so a query's embeds are read before it. A query in a cycle,
    # or one embedding a name the facts lack, finds an embed unread.
    for key in dependencies_first(embeds, reported):
        query = queries[key]
        if query["type"] == "sql":
            own = _sql_query_relations(query["setup_sql"], query["sql"], dialect)
            reads[key] = (
                None
                if own is None
                else _chain_read(own, [reads.get(e) for e in embeds[key]])
            )
    for key in reported:
        query = queries[key]
        if query["type"] == "schema":
            found.update(schema_relations(query["schema"], query["table"]))
        elif query["type"] == "sql":
            read = reads[key]
            if read is None:
                undetermined.append(key)
            else:
                found.update(read.relations)
    return BoardRelations(frozenset(found), tuple(sorted(undetermined)))


def _chain_read(own: _OwnRead, embedded: list[_ChainRead | None]) -> _ChainRead | None:
    """*own* with what each query it embeds reads, or None when one is unread."""
    relations = set(own.relations)
    created = set(own.created)
    for read in embedded:
        # Inside this query's statement, a bare name the embedded SQL reads
        # could be this query's CTE of that name or the table.
        if read is None or any(
            _is_bare(r) and r.name.casefold() in own.ctes for r in read.relations
        ):
            return None
        relations |= read.relations
        created |= read.created
    # A temp created by setup_sql is not a warehouse relation. Every
    # `setup_sql` down the chain runs on the one connection first, so a temp
    # any of them creates is a temp to all of them — subtract at the end so
    # order of appearance cannot matter. By bare name only, like the CTE
    # gate: a qualified `analytics.orders` is a real relation even when a
    # temp happens to share its name.
    return _ChainRead(
        frozenset(
            r for r in relations if not (_is_bare(r) and r.name.casefold() in created)
        ),
        frozenset(created),
    )


def schema_relations(schema: str | None, table: str | None) -> set[Relation]:
    """A schema query names its target in literal fields — no parsing involved.

    Without a `table` it is an introspection listing (every table in a schema, or
    every schema), which lists the schema rather than reading a relation.
    """
    if not table:
        return set()
    # The board looks these up exactly as written, folding no case.
    return {Relation(name=table, schema=schema, quoted=frozenset({"name", "schema"}))}


@dataclass(frozen=True)
class _OwnRead:
    """What one query's own text reads: its relations, temps included, and the
    names it defines itself, casefolded: the temps its `setup_sql` creates and
    its CTEs."""

    relations: frozenset[Relation]
    created: frozenset[str]
    ctes: frozenset[str]


@dataclass(frozen=True)
class _ChainRead:
    """What a query reads with every query it embeds, and the temps their
    `setup_sql` creates between them."""

    relations: frozenset[Relation]
    created: frozenset[str]


def _is_bare(relation: Relation) -> bool:
    return relation.schema is None and relation.database is None


def _sql_query_relations(
    setup_sql: str | None, sql: str, dialect: str | None
) -> _OwnRead | None:
    """What the query's own text reads, or None when it cannot be determined.

    `setup_sql` runs on the same connection immediately before `sql`, and may
    create temporary views over real relations (`validate_setup_sql` accepts
    `CREATE TEMP VIEW`). Reading `sql` alone would miss those relations — the
    only warehouse reads in the query — while emitting the temp name itself as a
    relation no credential can ever be granted.
    """
    created: set[str] = set()
    ctes: set[str] = set()
    relations: set[Relation] = set()

    for statement_sql in (setup_sql, sql):
        if not statement_sql:
            continue
        parsed = _sql_relations(
            QUERY_EMBED_RE.sub(rf"{_EMBED_PREFIX}\1 AS \1", statement_sql),
            created,
            ctes,
            dialect,
        )
        if parsed is None:
            return None
        relations.update(parsed)

    # An embed is read only where `sql` names it and it parsed as a bare table.
    # Anywhere else the query was not understood.
    embed_tables = {r for r in relations if r.name.startswith(_EMBED_PREFIX)}
    if {
        (r.name.removeprefix(_EMBED_PREFIX), r.schema, r.database) for r in embed_tables
    } != {(name, None, None) for name in QUERY_EMBED_RE.findall(sql)}:
        return None
    relations -= embed_tables

    return _OwnRead(
        relations=frozenset(relations),
        created=frozenset(created),
        ctes=frozenset(ctes),
    )


def _placeholder_decides_a_read(tree: exp.Expression) -> bool:
    """True when a Jinja placeholder survived somewhere that decides a relation.

    Two shapes are safe, and between them they cover how boards actually use
    variables: a placeholder parsed as a column reference (`WHERE {{ filter() }}`)
    and one parsed as a value literal (`WHERE region = '{{ region }}'`, the
    dominant spelling since dates, plans, and ids are quoted). A value cannot
    change which relation is read.

    Everything else is the template supplying structure, and is refused:

    - an identifier that is not a column reference — a table name, a table alias
      (`FROM t {{ join_macro() }}`), a select alias (`SELECT count(*) {{ from_() }}`,
      where the macro brings the whole FROM clause and no table node exists to
      inspect), or an interior part of a dotted name;
    - any placeholder under a table node, however spelled — `IDENTIFIER('{{ t }}')`
      resolves a *string* to an object, so the value carve-out above must not
      extend into relation position.
    """
    for node in tree.walk():
        node_expr = as_expression(node)
        if node_expr is None:
            # RuntimeError, not assert: every node Expression.walk() can
            # yield multiply-inherits Expression — an invariant of
            # sqlglot's own class hierarchy, not something this query's SQL
            # can violate — but an assert here would compile away under
            # `python -O` and quietly under-scan a tree this gate has to
            # trust.
            raise RuntimeError(
                f"sqlglot returned {type(node).__name__!r}, which has no Expression base"
            )
        if not any(
            isinstance(value, str) and _JINJA_PREFIX in value
            for value in node_expr.args.values()
        ):
            continue
        if _under_a_table(node_expr):
            return True
        if isinstance(node_expr, exp.Identifier) and not isinstance(
            node_expr.parent, exp.Column
        ):
            return True
    return False


def _under_a_table(node: exp.Expression) -> bool:
    """True when *node* sits inside a table reference, whatever its own type."""
    parent = node.parent
    while parent is not None:
        if isinstance(parent, exp.Table):
            return True
        parent = parent.parent
    return False


def _sql_relations(
    sql: str, created: set[str], ctes: set[str], dialect: str | None
) -> set[Relation] | None:
    """Relations read by *sql*, or None when it cannot be determined.

    Records any relation *sql* creates into *created*, so a caller can subtract
    session-local temporaries the same way CTE aliases are subtracted, and its
    CTE aliases into *ctes*.

    None means "this query was not understood" and must not be conflated with an
    empty set: an empty set reads as "nothing to check", which would pass a
    credential that can read nothing at all.
    """
    try:
        # The shared skeletonizer walks the jinja2 AST and default-denies node
        # types it does not model, so SQL cannot hide inside one.
        skeleton = build_skeleton(sql)
    except UnparseableSqlError:
        return None
    try:
        # `parse`, not `parse_one`: a query may carry several statements, and
        # parse_one silently keeps the first — dropping the rest as if they read
        # nothing, which reports a partially-checked query as fully checked.
        statements = sqlglot.parse(skeleton, dialect=dialect)
    except SqlglotError:
        return None

    relations: set[Relation] = set()
    for tree in statements:
        if tree is None:
            continue
        # Anything that is neither a query nor DDL was not understood, and
        # `find_all` over it finds nothing — which reads as "reads nothing,
        # fully checked". Two shapes reach here: a statement sqlglot does not
        # model degrades to `exp.Command` with its SQL held as an opaque string
        # (`EXPLAIN …`), and a `{% if %}…{% else %}` in table position leaves the
        # `else` branch as a bare `exp.Column` once the skeletonizer splits the
        # branches on `;`. Both must be undetermined, not empty.
        if isinstance(tree, exp.Semicolon):
            # A trailing comment after `;` parses as a bare separator. The
            # sibling guard in sql_guard skips it for the same reason.
            continue
        if not isinstance(tree, exp.Query | exp.DDL):
            return None
        tree_expr = as_expression(tree)
        if tree_expr is None:
            # Query/DDL are typed against a broader base than Expression in
            # newer sqlglot releases, but every concrete node either can
            # produce still multiply-inherits it — a non-Expression tree
            # here means this query is genuinely undetermined, the same
            # channel a Semicolon/Command/bare-Column shape above already
            # routes through, not a safe-to-proceed shape.
            return None
        if _placeholder_decides_a_read(tree_expr):
            return None
        for target in tree_expr.find_all(exp.Create):
            # The created name may sit under a column list (`exp.Schema`) or a
            # function signature (`exp.UserDefinedFunction`), not directly on the
            # target. Reaching for the table under it covers all three spellings;
            # requiring it to *be* the target leaked the temp's own name as a
            # relation no grant can ever cover.
            created_table = target.this.find(exp.Table) if target.this else None
            if created_table is not None:
                created.add(created_table.name.casefold())
        # A CTE reference is an exp.Table like any other. Left in, every
        # CTE-bearing board reports a phantom relation whose probe fails against
        # a name that was never in the warehouse.
        cte_aliases = {cte.alias.casefold() for cte in tree_expr.find_all(exp.CTE)}
        ctes.update(cte_aliases)
        for table in tree_expr.find_all(exp.Table):
            # sqlglot fills the two qualifier slots from the first two dots and
            # folds every remaining part into `this` as a Dot, whose `name` is
            # only the rightmost. A 4-part `srv.db.dbo.orders` would therefore
            # report each part one position out with `dbo` dropped entirely — a
            # relation that does not exist, reported as determined. More parts
            # than the model holds means the read is not determinable.
            if isinstance(table.this, exp.Dot):
                return None
            name = table.name
            schema = table.text("db") or None
            database = table.text("catalog") or None
            # `Table.name` is "" for a table *function* — `lookback_days(7)`,
            # `flatten(...)` — which names no relation. Reading the name parts
            # directly would recover the function's own name and send a probe
            # chasing it.
            if not name:
                continue
            # Only an *unqualified* name can be a CTE reference. Subtracting by
            # bare name would also drop `analytics.orders` from a query whose CTE
            # happens to be called `orders`.
            parts: tuple[tuple[_Part, exp.Expression | None], ...] = (
                ("name", table.this),
                ("schema", table.args.get("db")),
                ("database", table.args.get("catalog")),
            )
            quoted: frozenset[_Part] = frozenset(
                field
                for field, part in parts
                if isinstance(part, exp.Identifier) and part.quoted
            )
            relation = Relation(
                name=name, schema=schema, database=database, quoted=quoted
            )
            if _is_bare(relation) and name.casefold() in cte_aliases:
                continue
            relations.add(relation)
    return relations
