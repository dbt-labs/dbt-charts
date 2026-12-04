from __future__ import annotations

from dbt_charts.agent_api.design import build_design_target
from dbt_charts.agent_api.design_schema import empty_is_valid, model_fields
from dbt_charts.agent_api.warmup import warm_process
from dbt_charts.core.board_grammar import (
    board_design_schema,
    board_grammar,
    board_json_schema,
)
from dbt_charts.core.migrations.migrations import package_schemas

# `description:` was renamed to `notes:`, so this board fails the current-schema
# check and takes the migration path.
OLD_GRAMMAR_BOARD = "title: Old\ndescription: authored before the rename\nrows: []\n"


def test_warm_process_builds_the_catalog_and_the_schema() -> None:
    package_schemas.cache_clear()
    model_fields.cache_clear()
    board_json_schema.cache_clear()
    board_design_schema.cache_clear()
    board_grammar.cache_clear()

    warm_process()

    assert package_schemas.cache_info().currsize == 1
    assert model_fields.cache_info().currsize > 1
    assert board_json_schema.cache_info().currsize == 1
    assert board_design_schema.cache_info().currsize == 1
    assert board_grammar.cache_info().currsize == 1


def test_an_old_grammar_board_after_warm_process_builds_nothing() -> None:
    package_schemas.cache_clear()
    model_fields.cache_clear()
    empty_is_valid.cache_clear()
    board_json_schema.cache_clear()
    board_grammar.cache_clear()
    warm_process()
    catalog_misses = package_schemas.cache_info().misses
    fields_misses = model_fields.cache_info().misses
    empty_misses = empty_is_valid.cache_info().misses
    grammar_misses = board_grammar.cache_info().misses

    build_design_target(OLD_GRAMMAR_BOARD, "")

    assert package_schemas.cache_info().misses == catalog_misses
    assert model_fields.cache_info().misses == fields_misses
    assert empty_is_valid.cache_info().misses == empty_misses
    assert board_grammar.cache_info().misses == grammar_misses
