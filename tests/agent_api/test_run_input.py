"""`recording_run_input`: a board's compile reads and the rows its render drew from."""

from __future__ import annotations

from collections.abc import Callable
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

import duckdb
import pytest

from dbt_charts.agent_api.cache import open_cache
from dbt_charts.agent_api.examples import get_example
from dbt_charts.agent_api.project_session import ProjectSession
from dbt_charts.agent_api.run_input import (
    BoardRunInput,
    RunUnavailable,
    assemble_run_input,
    assemble_run_wire,
    recording_run_input,
)
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.column_types import ColumnType
from dbt_charts.core.execute.cache_backend import QueryResultCache, ResultRows
from dbt_charts.core.project import InMemoryBoard

BOARD = """
title: T
queries:
  a:
    columns: [v]
    values:
      - [1]
  b:
    columns: [w]
    values:
      - [2]
charts:
  ca:
    query: a
    type: kpi
    value: v
  cb:
    query: b
    type: kpi
    value: w
rows:
  - ca
  - cb
"""

PATH = "charts/t.yml"


def _now() -> datetime:
    return datetime.now(UTC)


Projects = Callable[..., FilesystemProject]


def _record(
    tmp_path: Path,
    local_project: Projects,
    text: str,
    cache: QueryResultCache | None = None,
    variables: dict[str, Any] | None = None,
) -> BoardRunInput | None:
    """The bundle of rendering *text* as a live host does (`controls`, lenient variables)."""
    with (
        ProjectSession.from_project(
            local_project(tmp_path), cache=cache, read_only=False
        ) as session,
        recording_run_input() as recording,
    ):
        session.render_board(
            board=InMemoryBoard(text, path=session.project.path(PATH)),
            format="svg",
            controls=True,
            variables=variables,
            strict_variables=False,
            builtin_variables={},
        )
    return recording.bundle()


def _bundle(
    tmp_path: Path,
    local_project: Projects,
    text: str,
    cache: QueryResultCache | None = None,
    variables: dict[str, Any] | None = None,
) -> BoardRunInput:
    bundle = _record(tmp_path, local_project, text, cache, variables)
    assert bundle is not None
    return bundle


def _warehouse(tmp_path: Path) -> None:
    warehouse = tmp_path / "warehouse.duckdb"
    with duckdb.connect(str(warehouse)) as con:
        con.execute("CREATE TABLE t AS SELECT 1 AS n UNION ALL SELECT 2")
    (tmp_path / "dbt_charts.yml").write_text(
        f'sources:\n  mem:\n    type: duckdb\n    path: "{warehouse}"\n'
    )


def test_the_unsaved_board_text_and_every_other_read_are_recorded(
    tmp_path: Path, local_project: Projects
) -> None:
    bundle = _bundle(tmp_path, local_project, BOARD)

    assert bundle.files[PATH] == BOARD
    assert "charts/meta.yml" in bundle.absent
    assert set(bundle.files).isdisjoint(bundle.absent)


def test_the_meta_and_config_files_a_compile_reads_are_recorded(
    tmp_path: Path, local_project: Projects
) -> None:
    """A normal compile reads each `meta.yml` up the tree and the project config, whether
    or not they exist: a host serving the record must be able to answer for them."""
    (tmp_path / "dbt_charts.yml").write_text("")

    bundle = _bundle(tmp_path, local_project, BOARD)

    assert {"meta.yml", "meta.yaml", "dbt_charts.yml"} <= (
        bundle.files.keys() | set(bundle.absent)
    )


def test_a_board_the_engine_refuses_has_no_bundle(
    tmp_path: Path, local_project: Projects
) -> None:
    assert _record(tmp_path, local_project, "title: T\nrows:\n  - missing\n") is None


def test_every_query_the_engine_drew_from_is_a_dataset_of_the_bundle(
    tmp_path: Path, local_project: Projects
) -> None:
    bundle = _bundle(tmp_path, local_project, BOARD)

    assert bundle.datasets.keys() == {"a", "b"}
    assert "datasets" not in bundle.run
    assert bundle.run["variables"]["overridden"] == []


def test_the_compile_context_and_a_routing_key_come_with_the_run(
    tmp_path: Path, local_project: Projects
) -> None:
    bundle = _bundle(tmp_path, local_project, BOARD)

    assert bundle.context["boards_root"] == "."
    assert bundle.context["sql"] == []
    assert bundle.context["today"]
    assert "path" not in bundle.context
    assert bundle.routing_key


def test_the_routing_key_names_the_plan_the_run_was_made_for(
    tmp_path: Path, local_project: Projects
) -> None:
    first = _bundle(tmp_path, local_project, BOARD)
    same = _bundle(tmp_path, local_project, BOARD)
    other = _bundle(tmp_path, local_project, BOARD.replace("- [1]", "- [2]"))

    assert first.routing_key == same.routing_key
    assert first.routing_key != other.routing_key


@pytest.mark.parametrize(
    "slug", ["boards/kpi-overview", "boards/annotations-overview", "kpis/kpi-variants"]
)
def test_the_routing_key_survives_a_style_only_edit_and_not_a_chart_edit(
    slug: str, tmp_path: Path, local_project: Projects
) -> None:
    """A browser reuses a run when its own compile and plan give the same key: a `style:`
    edit changes nothing the host measured, a chart edit does."""
    original = get_example(slug).yaml
    restyled = 'style:\n  background: "#101010"\n' + original
    retitled = original.replace("title:", "title: Edited ", 1)

    key = _bundle(tmp_path, local_project, original).routing_key

    assert _bundle(tmp_path, local_project, restyled).routing_key == key
    assert _bundle(tmp_path, local_project, retitled).routing_key != key


def test_a_failed_query_is_its_error_and_the_other_queries_still_ship(
    tmp_path: Path, local_project: Projects
) -> None:
    _warehouse(tmp_path)
    board = """
title: T
queries:
  good:
    source: mem
    sql: select n from t
  bad:
    source: mem
    sql: select n from missing_table
charts:
  cg:
    query: good
    type: kpi
    value: n
  cb:
    query: bad
    type: kpi
    value: n
rows:
  - cg
  - cb
"""
    bundle = _bundle(tmp_path, local_project, board)

    assert list(bundle.datasets) == ["good"]
    assert bundle.run["query_errors"].keys() == {"bad"}
    assert bundle.run["query_errors"]["bad"]["code"].startswith("ERR-")
    assert bundle.run["chart_errors"].keys() == {"cb"}
    assert bundle.run["chart_errors"]["cb"]["code"].startswith("ERR-")


def test_a_query_read_only_through_a_cache_reference_is_a_dataset_too(
    tmp_path: Path, local_project: Projects
) -> None:
    """The composing query runs over its upstream's cached rows, so the upstream is in the
    run's results though no chart and no plan read lists it."""
    _warehouse(tmp_path)
    board = """
title: T
queries:
  base:
    source: mem
    sql: select n from t
  top:
    source: mem
    sql: select n * 2 as m from {{ queries.base.cache }}
charts:
  c:
    query: top
    type: kpi
    value: m
rows:
  - c
"""
    cache = open_cache(None)
    bundle = _bundle(tmp_path, local_project, board, cache)

    assert bundle.datasets.keys() == {"base", "top"}
    assert all(ref is not None for ref in bundle.datasets.values())
    run = assemble_run_input(bundle, cache, max_bytes=10**6, now=_now()).run
    assert run["datasets"].keys() == {"base", "top"}


def test_the_default_views_rows_are_recorded_when_the_run_is_filtered(
    tmp_path: Path, local_project: Projects
) -> None:
    _warehouse(tmp_path)
    board = """
title: T
variables:
  lo:
    input: text
    default: "0"
queries:
  q:
    source: mem
    sql: select n from t where n >= {{ lo }}
charts:
  c:
    query: q
    type: bar
    x: n
    y: n
rows:
  - c
"""
    cache = open_cache(None)
    bundle = _bundle(tmp_path, local_project, board, cache, {"lo": "2"})

    assert bundle.default_datasets is not None
    run = assemble_run_input(bundle, cache, max_bytes=10**6, now=_now()).run
    assert run["default_view"]["kind"] == "rows"
    assert run["default_view"]["datasets"]
    # Under the defaults the run needs no second view.
    plain = _bundle(tmp_path, local_project, board, cache)
    assert plain.default_datasets is None


def test_a_linked_legends_answer_travels_inline_in_the_bundle(
    tmp_path: Path, local_project: Projects
) -> None:
    _warehouse(tmp_path)
    board = """
title: T
variables:
  pick:
    input: select
    options:
      static: ["1", "2", "3"]
queries:
  q:
    source: mem
    sql: select n from t {% if pick %}where n = {{ pick }}{% endif %}
charts:
  c:
    query: q
    type: bar
    x: n
    y: n
    color: n
    link: "?pick={{ color }}"
rows:
  - c
"""
    bundle = _bundle(tmp_path, local_project, board, variables={"pick": "1"})

    answer = bundle.run["linked_legends"]["c"]
    assert answer["kind"] == "rows"
    assert sorted(row["n"] for row in answer["rows"]["rows"]) == [1, 2]


def test_the_rows_are_read_back_from_the_result_cache_the_render_stored_them_in(
    tmp_path: Path, local_project: Projects
) -> None:
    cache = open_cache(None)
    bundle = _bundle(tmp_path, local_project, BOARD, cache)

    run = assemble_run_input(bundle, cache, max_bytes=10**6, now=_now()).run

    assert run["datasets"].keys() == {"a", "b"}
    assert run["datasets"]["a"]["rows"] == [{"v": 1}]
    assert run["default_view"] == {"kind": "same_as_run"}


def _with_ttls(bundle: BoardRunInput, ttls: dict[str, float | None]) -> BoardRunInput:
    """*bundle* as if each query had been read under the age bound in *ttls* (seconds)."""
    return bundle.model_copy(
        update={
            "datasets": {
                key: ref.model_copy(update={"ttl_seconds": ttls[key]})
                for key, ref in bundle.datasets.items()
                if ref is not None
            }
        }
    )


def test_a_run_says_how_long_its_rows_stay_fresh(
    tmp_path: Path, local_project: Projects
) -> None:
    cache = open_cache(None)
    bundle = _with_ttls(
        _bundle(tmp_path, local_project, BOARD, cache), {"a": 3600.0, "b": 7200.0}
    )

    assembled = assemble_run_input(
        bundle, cache, max_bytes=10**6, now=_now() + timedelta(minutes=10)
    )

    # The sooner a query's rows pass their bound is the run's: a's, an hour less ten minutes.
    assert assembled.fresh_for_seconds is not None
    assert 2990 < assembled.fresh_for_seconds <= 3000


def test_rows_with_no_age_bound_never_go_stale(
    tmp_path: Path, local_project: Projects
) -> None:
    cache = open_cache(None)
    bundle = _with_ttls(
        _bundle(tmp_path, local_project, BOARD, cache), {"a": None, "b": None}
    )

    assembled = assemble_run_input(bundle, cache, max_bytes=10**6, now=_now())

    assert assembled.fresh_for_seconds is None


def test_one_bounded_query_bounds_a_run_the_others_do_not(
    tmp_path: Path, local_project: Projects
) -> None:
    cache = open_cache(None)
    bundle = _with_ttls(
        _bundle(tmp_path, local_project, BOARD, cache), {"a": None, "b": 600.0}
    )

    assembled = assemble_run_input(bundle, cache, max_bytes=10**6, now=_now())

    assert assembled.fresh_for_seconds is not None
    assert 590 < assembled.fresh_for_seconds <= 600


def test_the_default_views_rows_bound_the_run_too(
    tmp_path: Path, local_project: Projects
) -> None:
    cache = open_cache(None)
    bundle = _with_ttls(
        _bundle(tmp_path, local_project, BOARD, cache), {"a": None, "b": None}
    )
    bounded = bundle.model_copy(
        update={
            "default_datasets": {
                key: ref.model_copy(update={"ttl_seconds": 300.0})
                for key, ref in bundle.datasets.items()
                if ref is not None
            }
        }
    )

    assembled = assemble_run_input(bounded, cache, max_bytes=10**6, now=_now())

    assert assembled.fresh_for_seconds is not None
    assert 290 < assembled.fresh_for_seconds <= 300


def test_rows_the_cache_no_longer_holds_make_the_run_unavailable(
    tmp_path: Path, local_project: Projects
) -> None:
    bundle = _bundle(tmp_path, local_project, BOARD, open_cache(None))

    with pytest.raises(RunUnavailable) as unavailable:
        assemble_run_input(bundle, open_cache(None), max_bytes=10**6, now=_now())

    assert unavailable.value.reason == "cache_expired"


def test_rows_rewritten_since_the_run_make_it_unavailable(
    tmp_path: Path, local_project: Projects
) -> None:
    """Another render may rewrite the shared entry: the facts the bundle holds were
    measured over the rows it drew, not these."""
    cache = open_cache(None)
    bundle = _bundle(tmp_path, local_project, BOARD, cache)
    ref = bundle.datasets["a"]
    assert ref is not None
    cache.put(
        *ref.cache_key,
        ResultRows([{"v": 99}], {"v": ColumnType(kind="integer")}),
        board_slug="t",
        query_name="a",
    )

    with pytest.raises(RunUnavailable) as unavailable:
        assemble_run_input(bundle, cache, max_bytes=10**6, now=_now())

    assert unavailable.value.reason == "cache_expired"


def test_rows_past_the_byte_budget_make_the_run_unavailable(
    tmp_path: Path, local_project: Projects
) -> None:
    cache = open_cache(None)
    bundle = _bundle(tmp_path, local_project, BOARD, cache)

    with pytest.raises(RunUnavailable) as unavailable:
        assemble_run_input(bundle, cache, max_bytes=10, now=_now())

    assert unavailable.value.reason == "too_large"


def test_a_query_the_cache_never_stores_has_no_rows_to_read_back(
    tmp_path: Path, local_project: Projects
) -> None:
    _warehouse(tmp_path)
    live = """
title: T
queries:
  live:
    source: mem
    cache: false
    sql: select n from t
charts:
  c:
    query: live
    type: kpi
    value: n
rows:
  - c
"""
    cache = open_cache(None)
    bundle = _bundle(tmp_path, local_project, live, cache)

    with pytest.raises(RunUnavailable) as unavailable:
        assemble_run_input(bundle, cache, max_bytes=10**6, now=_now())

    assert bundle.datasets == {"live": None}
    assert unavailable.value.reason == "uncached"


@pytest.mark.parametrize(
    "slug", ["boards/kpi-overview", "boards/annotations-overview", "kpis/kpi-variants"]
)
def test_a_style_only_edit_leaves_the_hosts_facts_unchanged(
    slug: str, tmp_path: Path, local_project: Projects
) -> None:
    """A browser reuses a run when its board differs only in resolved style, so no fact
    the host measures may read style beyond `style.variables`."""
    original = get_example(slug).yaml
    restyled = 'extends: neon\nstyle:\n  background: "#101010"\n' + original

    def facts(text: str) -> dict[str, Any]:
        run = _bundle(tmp_path, local_project, text).run
        return {name: fact for name, fact in run.items() if name != "clock"}

    assert facts(restyled) == facts(original)


def test_the_wire_document_is_the_bundle_beside_its_assembled_run(
    tmp_path: Path, local_project: Projects
) -> None:
    cache = open_cache(None)
    bundle = _bundle(tmp_path, local_project, BOARD, cache)
    now = _now()

    wire = assemble_run_wire(bundle, cache, max_bytes=10**6, now=now)

    assembled = assemble_run_input(bundle, cache, max_bytes=10**6, now=now)
    assert wire == {
        "files": bundle.files,
        "absent": bundle.absent,
        "lists": bundle.lists,
        "exists": bundle.exists,
        "context": bundle.context,
        "routing_key": bundle.routing_key,
        "run": assembled.run,
        "fresh_for_seconds": assembled.fresh_for_seconds,
    }
