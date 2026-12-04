"""Build the caches that are a pure function of the installed package.

A long-lived host calls ``warm_process`` once per process, before it serves.
Each cache below is built lazily on first use otherwise, and the first use is a
request. Only a board on an older grammar makes the migration engine build its
declarations, so a current board never reveals the cost and an older one pays
it on somebody's click.
"""

from __future__ import annotations

from dbt_charts.agent_api import design_schema
from dbt_charts.core.board_grammar import (
    board_design_schema,
    board_grammar,
    board_json_schema,
)
from dbt_charts.core.migrations.migrations import (
    collect_migration_notices,
    package_schemas,
    prepare_board_mapping,
)

# `description:` was renamed to `notes:`, so this document leaves the current
# grammar and takes the path that builds the engine's declarations.
_RETIRED_BOARD = {"title": "warm", "description": "warm", "rows": []}


def warm_process() -> None:
    """Build the frozen-schema set, the migration engine's declarations and the
    engine's board schemas and grammar, and what the Design verb reads off them. Idempotent; a process-constant cache that
    belongs here is one keyed on nothing a request supplies."""
    package_schemas()
    with collect_migration_notices():
        prepare_board_mapping(dict(_RETIRED_BOARD))
    board_json_schema()
    board_design_schema()
    board_grammar()
    for model in design_schema.model_names():
        design_schema.model_fields(model)
        design_schema.empty_is_valid(model)
