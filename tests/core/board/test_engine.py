"""`engine_compile` reads a project and calls the Rust compile with the live analyzer."""

import json
from collections.abc import Callable, Iterator
from pathlib import Path
from typing import Any

import pytest

from dbt_charts import _engine
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.diagnostics import ERR_INTERNAL, Diagnostic, SourceRange
from dbt_charts.core.diagnostics.diagnostic import RelatedLocation
from dbt_charts.core.engine.compile import (
    _Files,
    engine_compile,
    engine_index,
    locate_diagnostics,
)
from dbt_charts.core.query import sql_analysis

from ..._paths import DBT_CHARTS_DIR

BOARD = """\
title: Sales
extends: base
queries:
  q:
    source: wh
    sql: select a from t
charts:
  t:
    type: table
    query: q
    columns:
      - a
rows:
  - t
"""


def project(tmp_path: Path, files: dict[str, str]) -> FilesystemProject:
    files = {
        "dbt_charts.yml": "sources:\n  wh:\n    type: duckdb\n    path: wh.duckdb\n",
        **files,
    }
    for name, text in files.items():
        target = tmp_path / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8")
    return FilesystemProject(tmp_path)


def test_a_board_compiles_through_the_project_and_its_sql_is_analyzed(
    tmp_path: Path,
) -> None:
    proj = project(tmp_path, {"charts/a.yml": BOARD, "base.yml": "title: Base"})
    board = engine_compile(proj.path("charts/a.yml"))
    assert json.loads(board.index_json())["public_ids"] == {"t": "t"}
    assert board.diagnostics() == []


def test_a_content_override_stands_in_for_the_boards_file_alone(
    tmp_path: Path,
) -> None:
    proj = project(tmp_path, {"charts/a.yml": BOARD, "base.yml": "title: Base"})
    buffer = BOARD.replace("title: Sales", "title: Unsaved")
    board = engine_compile(proj.path("charts/a.yml"), content=buffer)
    assert json.loads(board.index_json())["title"] == "Unsaved"
    # Without one, the file on disk is read, and the `extends` still reads `base.yml`.
    assert (
        json.loads(engine_compile(proj.path("charts/a.yml")).index_json())["title"]
        == "Sales"
    )


def test_a_board_with_no_path_inherits_no_meta_and_reads_no_relative_ref(
    tmp_path: Path,
) -> None:
    meta = "regional:\n  time_zone: Asia/Tokyo\n"
    proj = project(
        tmp_path,
        {"meta.yml": meta, "a.yml": BOARD, "base.yml": "title: Base"},
    )
    zone = lambda board: json.loads(  # noqa: E731
        _engine.plan(board, "{}", "{}", 1_770_000_000, False, False, True, None)
    )["time_zone"]
    assert zone(engine_compile(proj.path("a.yml"))) == "Asia/Tokyo"
    pathless = engine_compile(
        None, content=BOARD.replace("extends: base\n", ""), project=proj
    )
    assert zone(pathless) == "UTC"
    with pytest.raises(_engine.CompileError, match="no project location"):
        engine_compile(None, content=BOARD, project=proj)  # `extends: base` is a ref
    with pytest.raises(ValueError, match="needs its text"):
        engine_compile(None, project=proj)


def test_a_board_with_no_path_reads_its_template_from_the_project_root(
    tmp_path: Path,
) -> None:
    proj = project(tmp_path, {"templates/x.svg.j2": "<svg/>"})
    text = (
        "source: wh\ncharts:\n  c:\n    type: custom\n    template: x\n"
        "    query:\n      sql: select 1 as a\nrows:\n  - c\n"
    )
    assert engine_compile(None, content=text, project=proj).diagnostics() == []
    with pytest.raises(_engine.CompileError, match="templates/y.svg.j2 not found"):
        engine_compile(None, content=text.replace("x\n", "y\n"), project=proj)


def test_a_refused_board_raises_with_its_codes(tmp_path: Path) -> None:
    proj = project(tmp_path, {"charts/a.yml": "bogus_key: 1\n"})
    with pytest.raises(_engine.CompileError) as raised:
        engine_compile(proj.path("charts/a.yml"))
    assert [d["code"] for d in raised.value.diagnostics] == ["ERR-EXTRA-FIELD"]


def test_a_refusal_hint_links_the_docs_site_the_environment_names(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    from dbt_charts.core.engine.compile import wire_diagnostic

    monkeypatch.setenv("DCT_DOCS_URL", "https://docs.example.test/")
    proj = project(tmp_path, {"charts/a.yml": "bogus_key: 1\n"})
    with pytest.raises(_engine.CompileError) as raised:
        engine_compile(proj.path("charts/a.yml"))
    [diagnostic] = [wire_diagnostic(d) for d in raised.value.diagnostics]
    assert diagnostic.hint is not None
    assert diagnostic.hint.endswith(
        "See: https://docs.example.test/reference/yaml-reference/"
    )


def test_a_wire_warning_is_worded_by_the_registry_template(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from dbt_charts.core.diagnostics import REGISTRY
    from dbt_charts.core.engine.compile import wire_diagnostic

    wire: Any = {
        "code": "WARN-UNREFERENCED-CHART",
        "params": {"chart_id": "orphan"},
        "related": [],
        "chart": "orphan",
    }
    default = wire_diagnostic(wire)
    assert "'orphan'" in default.message
    assert wire_diagnostic({**wire, "params": {"chart_id": "placed"}}).message != (
        default.message
    )

    monkeypatch.setattr(
        REGISTRY.get("WARN-UNREFERENCED-CHART"),
        "message_template",
        "Chart {chart_id!r} never appears.",
    )
    assert wire_diagnostic(wire).message == "Chart 'orphan' never appears."


class _Denied(FilesystemProject):
    """A project whose reads of one file fail as a permission error does."""

    denied = ""

    def read_text(self, relpath: str) -> str:
        if relpath == self.denied:
            raise PermissionError(13, "Permission denied", relpath)
        return super().read_text(relpath)


@pytest.mark.parametrize("denied", ["charts/a.yml", "base.yml"])
def test_a_project_read_that_raises_is_a_registered_refusal_not_a_panic(
    tmp_path: Path, denied: str
) -> None:
    proj = project(tmp_path, {"charts/a.yml": BOARD, "base.yml": "title: Base"})
    host = _Denied(proj.root)
    host.denied = denied
    with pytest.raises(_engine.CompileError) as raised:
        engine_compile(host.path("charts/a.yml"))
    [d] = raised.value.diagnostics
    assert d["code"] == "ERR-PROJECT-FILE-UNREADABLE"
    assert denied in d["params"]["path"]
    assert "Permission denied" in d["params"]["reason"]


def test_a_keyboard_interrupt_from_the_project_reaches_the_caller(
    tmp_path: Path,
) -> None:
    class Interrupting(FilesystemProject):
        def read_text(self, relpath: str) -> str:
            if relpath == "base.yml":
                raise KeyboardInterrupt
            return super().read_text(relpath)

    proj = project(tmp_path, {"charts/a.yml": BOARD, "base.yml": "title: Base"})
    with pytest.raises(KeyboardInterrupt):
        engine_compile(Interrupting(proj.root).path("charts/a.yml"))


def test_a_keyboard_interrupt_from_the_analyzer_reaches_the_caller(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    def interrupted(*_: object) -> None:
        raise KeyboardInterrupt

    monkeypatch.setattr(sql_analysis, "analyze_all", interrupted)
    proj = project(tmp_path, {"charts/a.yml": BOARD, "base.yml": "title: Base"})
    with pytest.raises(KeyboardInterrupt):
        engine_compile(proj.path("charts/a.yml"))


def test_a_folder_that_cannot_be_listed_raises_instead_of_listing_short(
    tmp_path: Path,
) -> None:
    class Locked(FilesystemProject):
        def iter_files(
            self,
            under: str,
            *,
            recursive: bool,
            onerror: Callable[[str, OSError], None] | None = None,
        ) -> Iterator[str]:
            assert onerror is not None
            onerror("templates/locked", PermissionError(13, "Permission denied"))
            yield from ()

    with pytest.raises(PermissionError):
        _Files(Locked(tmp_path), {}).list("templates")


def test_an_analyzer_that_raises_refuses_the_board_not_panics(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    def broken(*_: object) -> None:
        raise RuntimeError("analyzer exploded")

    monkeypatch.setattr(sql_analysis, "analyze_all", broken)
    proj = project(tmp_path, {"charts/a.yml": BOARD, "base.yml": "title: Base"})
    with pytest.raises(_engine.CompileError) as raised:
        engine_compile(proj.path("charts/a.yml"))
    [d] = raised.value.diagnostics
    assert "analyzer exploded" in json.dumps(d)


def test_a_missing_file_is_still_missing_not_unreadable(tmp_path: Path) -> None:
    proj = project(tmp_path, {})
    with pytest.raises(_engine.CompileError) as raised:
        engine_compile(proj.path("charts/gone.yml"))
    assert [d["code"] for d in raised.value.diagnostics] == ["ERR-FILE-NOT-FOUND"]


RETIRED_KEY_BOARD = """\
titel: Revenue
queries:
  revenue:
    sql: SELECT month, SUM(revenue) AS revenue FROM orders GROUP BY 1
    source: wh
charts:
  revenue_trend:
    query: revenue
    type: bar
    x: month
    y: revenue
    style:
      axis_y:
        grid:
          zero:
            color: red
rows:
  - revenue_trend
"""


def test_a_refusal_names_the_successor_of_a_retired_key_and_keeps_the_migration_warning(
    tmp_path: Path,
) -> None:
    from dbt_charts.core.engine.compile import refusal_diagnostics

    proj = project(tmp_path, {"charts/a.yml": RETIRED_KEY_BOARD})
    with pytest.raises(_engine.CompileError) as raised:
        engine_compile(proj.path("charts/a.yml"))

    errors = refusal_diagnostics(raised.value)
    zero = next(e for e in errors if e.code == "ERR-RETIRED-FIELD")
    assert (
        "'zero' at charts.revenue_trend.style.axis_y.grid was renamed" in zero.message
    )
    assert "in 0.7.0" in zero.message
    assert (
        zero.fields["successor"] == "charts.revenue_trend.style.axis_y.grid.threshold"
    )
    wire = {d["code"]: d for d in raised.value.diagnostics}
    assert wire["ERR-RETIRED-FIELD"]["range"] is not None
    assert "Did you mean 'title'?" in wire["ERR-EXTRA-FIELD"]["hint"]
    assert [w["code"] for w in raised.value.warnings] == ["WARN-SCHEMA-MIGRATED"]


def test_the_compile_reads_the_projects_own_html_ceiling(tmp_path: Path) -> None:
    proj = project(
        tmp_path,
        {
            "dbt_charts.yml": "html_policy_ceiling: nope\n",
            "charts/a.yml": "rows:\n  - text: hi\n",
        },
    )
    with pytest.raises(_engine.CompileError, match="html_policy_ceiling"):
        engine_compile(proj.path("charts/a.yml"))


def test_the_plan_resolves_the_cache_through_the_project_root_and_the_sources_layer(
    tmp_path: Path,
) -> None:
    config = (
        "cache: 4h\nsources:\n  wh:\n    type: duckdb\n    path: wh.duckdb\n"
        "    cache: false\n"
    )
    proj = project(
        tmp_path,
        {"dbt_charts.yml": config, "charts/a.yml": BOARD, "base.yml": "title: Base"},
    )
    board = engine_compile(proj.path("charts/a.yml"))
    plan = json.loads(
        _engine.plan(board, "{}", "{}", 1_770_000_000, False, False, True, None)
    )
    # The root's 4h reaches the query; the source's `cache: false` switches it off.
    assert plan["queries"]["q"]["cache"] == {
        "enabled": False,
        "ttl": "4h",
        "prefetch": False,
    }


def test_a_dbt_projects_implicit_source_serves_a_query_naming_none(
    tmp_path: Path,
) -> None:
    (tmp_path / "dbt_project.yml").write_text("name: shop\nprofile: shop\n")
    (tmp_path / "charts").mkdir()
    (tmp_path / "charts" / "a.yml").write_text(
        "queries:\n  q:\n    sql: select 1 as a\n"
        "charts:\n  c:\n    type: table\n    query: q\n    columns:\n      - a\n"
        "rows:\n  - c\n"
    )
    board = engine_compile(FilesystemProject(tmp_path).path("charts/a.yml"))
    assert json.loads(board.index_json())["public_ids"] == {"c": "c"}


def test_a_fragment_that_raises_on_read_reads_as_absent(tmp_path: Path) -> None:
    from dbt_charts.core.diagnostics.execution import ExecutionError

    class Oversized(FilesystemProject):
        def read_text(self, relpath: str) -> str:
            if relpath == "charts/_base.yml":
                raise ExecutionError("too large")
            return super().read_text(relpath)

    project(tmp_path, {"charts/a.yml": "extends: ./_base.yml\nrows:\n  - text: hi\n"})
    (tmp_path / "charts" / "_base.yml").write_text("title: Base\n")
    # The board names a file that reads as absent: refused, not a panic.
    assert engine_index(Oversized(tmp_path).path("charts/a.yml")) is None


def test_a_board_whose_sql_will_not_parse_is_indexed_not_refused(
    tmp_path: Path,
) -> None:
    proj = project(
        tmp_path,
        {
            "charts/a.yml": "source: wh\nqueries:\n  q:\n    sql: drop table t\n"
            "charts:\n  c:\n    type: table\n    query: q\nrows:\n  - c\n"
        },
    )
    path = proj.path("charts/a.yml")
    with pytest.raises(_engine.CompileError):
        engine_compile(path)
    index = engine_index(path)
    assert index is not None
    assert [q["name"] for q in index["queries"]] == ["q"]


PLAYGROUND = DBT_CHARTS_DIR / "examples" / "playground"


@pytest.mark.parametrize(
    "board", ["charts/reference/styling.yml", "charts/reference/color-palettes.yml"]
)
def test_the_engine_compiles_the_playground_boards_with_px_gaps(board: str) -> None:
    engine_compile(FilesystemProject(PLAYGROUND).path(board))


_CARTESIAN_JOIN = """\
queries:
  revenue:
    source: wh
    sql: |
      {comment}
      SELECT SUM(o.amount), SUM(oi.qty)
      FROM orders o, order_items oi
      GROUP BY o.id
charts:
  revenue_trend:
    query: revenue
    type: bar
    x: o.id
    y: revenue
rows:
  - revenue_trend
"""


@pytest.mark.parametrize(
    ("comment", "expected"),
    [
        ("-- a note", ["WARN-MISSING-JOIN-PREDICATE"]),
        ("-- dct:ignore WARN-MISSING-JOIN-PREDICATE WARN-REAGGREGATION", []),
        ("-- dct:ignore", []),
        ("-- dct:ignore WARN-REAGGREGATION", ["WARN-MISSING-JOIN-PREDICATE"]),
    ],
)
def test_a_dct_ignore_comment_suppresses_the_engine_query_lints(
    tmp_path: Path, comment: str, expected: list[str]
) -> None:
    proj = project(tmp_path, {"a.yml": _CARTESIAN_JOIN.format(comment=comment)})
    codes = [d["code"] for d in engine_compile(proj.path("a.yml")).diagnostics()]
    assert [c for c in codes if c.startswith("WARN-MISSING")] == expected


def test_a_finding_raised_after_compile_is_located_in_the_board_file(
    tmp_path: Path,
) -> None:
    proj = project(tmp_path, {"charts/a.yml": BOARD, "base.yml": "title: Base"})
    board = engine_compile(proj.path("charts/a.yml"))

    def diagnostic(**located: Any) -> Diagnostic:
        return Diagnostic.from_code(ERR_INTERNAL, message="m", **located)

    # the chart type tag is no YAML key
    tagged = diagnostic(path="charts.t.table.query")
    # a query failure naming only its chart lands on the query's SQL, and a related place is located
    failure = diagnostic(
        path="charts.t",
        query="q",
        related=(RelatedLocation(path="charts.t.columns", message="here"),),
    )
    unlocatable = diagnostic(path="charts.gone")
    placed = diagnostic(
        path="title", range=SourceRange(file="x", start_line=1, end_line=1)
    )

    locate_diagnostics(board, [tagged, failure, unlocatable, placed])

    assert tagged.range is not None and tagged.range.start_line == 10
    assert failure.range is not None and failure.range.start_line == 6
    assert failure.related[0].range is not None
    assert failure.related[0].range.start_line == 11
    assert unlocatable.range is None
    assert placed.range is not None and placed.range.file == "x"


def test_a_malformed_path_is_refused_not_skipped(tmp_path: Path) -> None:
    proj = project(tmp_path, {"charts/a.yml": BOARD, "base.yml": "title: Base"})
    board = engine_compile(proj.path("charts/a.yml"))
    with pytest.raises(ValueError, match="Invalid path"):
        board.locate("charts..t", None, {})
