"""The SQL cards of a keyword board search, their ranking, the hit caps and the
model files a search also returns."""

from collections.abc import Callable
from pathlib import Path

import pytest

from dbt_charts.agent_api import search as search_module
from dbt_charts.agent_api.board_units import (
    BoardReads,
    Card,
    CardKey,
    Unit,
    Units,
)
from dbt_charts.agent_api.search import (
    MAX_KEYWORD_HITS,
    BoardMatch,
    phrase_patterns,
    search_boards_hits,
    search_files,
)
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.project import ProjectFileQueries

# Lines: title 1, notes 2, `queries:` 3, churn_by_plan 4-9, other 10-11, `charts:` 12,
# churn_chart 13-17, plain 18-20, `variables:` 21, plan 22-23, rows 24-25.
BOARD = """\
title: Churn
notes: Churn by plan
queries:
  churn_by_plan:
    sql: |
      select plan, count(*) as churned
      from subs
      where churned_at is not null
      group by plan
  other:
    sql: select 1 as x
charts:
  churn_chart:
    title: Churn by plan
    notes: Watch enterprise
    query: churn_by_plan
    type: bar
  plain:
    title: Plain
    query: other
variables:
  plan:
    type: select
rows:
  - churn_chart
"""


@pytest.fixture
def project(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> FilesystemProject:
    _write(tmp_path, "churn.yml", BOARD)
    _write(tmp_path, "broken.yml", "title: Churn broken\nq: [oops\n")
    return local_project(tmp_path)


def _write(root: Path, name: str, text: str) -> None:
    (root / "charts").mkdir(exist_ok=True)
    (root / "charts" / name).write_text(text)


def _sql_board(root: Path, name: str, sql: str, title: str = "T") -> None:
    _write(
        root,
        name,
        f"title: {title}\nqueries:\n  q:\n    sql: {sql}\ncharts:\n  c:\n    query: q\n",
    )


def _hits(
    project: FilesystemProject, text: str = "churn", limit: int | None = None
) -> list[BoardMatch]:
    result = search_files(project, text=text, limit=limit, with_sources=False)
    return [hit for hit in result.results if isinstance(hit, BoardMatch)]


def _paths(hits: list[BoardMatch]) -> list[str]:
    return [h.board_path for h in hits]


def test_a_card_carries_chart_query_and_sql_as_written(
    project: FilesystemProject,
) -> None:
    (hit,) = (h for h in _hits(project) if h.board_path == "churn.yml")
    assert hit.lines is None
    (card,) = hit.cards or []
    assert (card.chart, card.title, card.notes, card.query) == (
        "churn_chart",
        "Churn by plan",
        "Watch enterprise",
        "churn_by_plan",
    )
    assert card.sql == (
        "select plan, count(*) as churned\n"
        "from subs\n"
        "where churned_at is not null\n"
        "group by plan\n"
    )
    assert [line.line for line in card.lines] == [4, 6]


def test_a_board_that_does_not_parse_has_lines_and_no_cards(
    project: FilesystemProject,
) -> None:
    (hit,) = (h for h in _hits(project) if h.board_path == "broken.yml")
    assert hit.cards is None and len(hit.lines or []) == 1


def test_a_matched_query_brings_the_chart_that_reads_it(
    project: FilesystemProject,
) -> None:
    (hit,) = (h for h in _hits(project, "churned_at") if h.board_path == "churn.yml")
    (card,) = hit.cards or []
    assert (card.chart, card.query) == ("churn_chart", "churn_by_plan")


def test_a_matched_query_nobody_reads_is_a_card_without_a_chart(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    _write(tmp_path, "q.yml", "title: Q\nqueries:\n  lonely:\n    sql: select churn\n")
    (hit,) = _hits(local_project(tmp_path))
    (card,) = hit.cards or []
    assert (card.chart, card.query, card.sql) == (None, "lonely", "select churn")


def test_only_a_unit_with_sql_makes_a_card(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    _write(
        tmp_path,
        "a.yml",
        "title: A\nqueries:\n  fixed:\n    type: values\n    rows:\n      - churn: 1\n"
        "  live:\n    sql: select churn from t\n"
        "charts:\n  c_fixed:\n    query: fixed\n  c_live:\n    query: live\n"
        "  c_none:\n    title: churn\n",
    )
    (hit,) = _hits(local_project(tmp_path))
    assert [(c.chart, c.query) for c in hit.cards or []] == [("c_live", "live")]


def test_a_hit_has_two_cards_at_most(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    queries = "".join(f"  q{i}:\n    sql: select churn\n" for i in range(4))
    charts = "".join(f"  c{i}:\n    query: q{i}\n" for i in range(4))
    _write(tmp_path, "m.yml", f"title: M\nqueries:\n{queries}charts:\n{charts}")
    (hit,) = _hits(local_project(tmp_path))
    assert len(hit.cards or []) == 2


def test_the_card_goes_to_the_unit_matching_most_distinct_words(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    _write(
        tmp_path,
        "c.yml",
        "title: C\nqueries:\n"
        "  many:\n    sql: |\n      select churn\n      -- churn\n      -- churn\n"
        "  both:\n    sql: select churn, plan\n"
        "charts:\n  one:\n    query: many\n  two:\n    query: both\n",
    )
    (hit,) = _hits(local_project(tmp_path), "churn plan")
    assert [c.chart for c in hit.cards or []] == ["two", "one"]


def test_a_unit_with_a_phrase_line_goes_first(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    _write(
        tmp_path,
        "a.yml",
        "title: A\nqueries:\n"
        "  words:\n    sql: |\n      select churn, plan\n      -- plan churn\n"
        "      -- plan and churn\n"
        "  phrase:\n    sql: select 1 -- churn plan\n"
        "charts:\n  c_words:\n    query: words\n  c_phrase:\n    query: phrase\n",
    )
    (hit,) = _hits(local_project(tmp_path), "churn plan")
    assert [c.query for c in hit.cards or []] == ["phrase", "words"]


def test_a_card_shows_up_to_two_matching_lines_inside_its_unit(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    _write(
        tmp_path,
        "a.yml",
        "title: A\nqueries:\n  q:\n    sql: |\n      select churn\n      -- churn\n"
        "      -- churn\n  other:\n    sql: select churn\ncharts:\n  c:\n    query: q\n",
    )
    (hit,) = _hits(local_project(tmp_path))
    card = next(c for c in hit.cards or [] if c.query == "q")
    assert [line.line for line in card.lines] == [5, 6]


def test_a_card_carries_what_it_builds_on_within_the_budget(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    _write(
        tmp_path,
        "a.yml",
        "title: A\nqueries:\n"
        "  base:\n    sql: select 1 as base_churn\n"
        f"  big:\n    sql: select '{'x' * 4000}' as churn\n"
        "  mid:\n    sql: select * from {{ queries.base }}\n"
        "  top:\n    sql: select churn from {{ queries.mid }} join {{ queries.big }}\n"
        "charts:\n  c:\n    query: top\n",
    )
    (hit,) = _hits(local_project(tmp_path), "top")
    (card,) = hit.cards or []
    assert [b.name for b in card.builds_on or []] == ["mid", "base", "big"]
    built = {b.name: b.sql for b in card.builds_on or []}
    assert built["mid"] == "select * from {{ queries.base }}"
    assert built["base"] == "select 1 as base_churn"
    assert built["big"] is not None and built["big"].endswith("…")
    shown = len(card.sql) + sum(len(b.sql or "") for b in card.builds_on or [])
    assert shown <= 1500
    assert card.sql_chars is not None and card.sql_chars > 4000
    assert card.note is not None and "describe_board(query='top')" in card.note


def test_a_long_query_is_cut_at_the_budget_and_says_so(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    _sql_board(tmp_path, "a.yml", f"select churn -- {'x' * 4000}")
    (card,) = _hits(local_project(tmp_path))[0].cards or []
    assert len(card.sql) == 1500 and card.sql.endswith("…")
    assert card.sql_chars == len(f"select churn -- {'x' * 4000}")
    assert card.note is not None and "describe_board(query='q')" in card.note


def test_a_card_without_dependencies_stays_plain(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    _sql_board(tmp_path, "a.yml", "select churn")
    (card,) = _hits(local_project(tmp_path))[0].cards or []
    assert card.builds_on is None and card.sql_chars is None and card.note is None


def test_boards_with_sql_rank_first_and_a_board_without_flags_its_imports(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    _write(tmp_path, "a.yml", "title: Churn churn\nextends: ./base.yml\nnotes: churn\n")
    _write(
        tmp_path,
        "m.yml",
        "title: Churn slide\nqueries:\n  q: other.queries.x\ncharts:\n  c:\n    query: q\n",
    )
    _write(tmp_path, "plain.yml", "title: Churn plain\nrows: []\n")
    _sql_board(tmp_path, "z.yml", "select churn")
    hits = _hits(local_project(tmp_path), limit=8)
    assert hits[0].board_path == "z.yml"
    by_path = {h.board_path: h for h in hits}
    assert by_path["a.yml"].cards is None and by_path["a.yml"].imports_queries is True
    assert by_path["m.yml"].imports_queries is True
    assert by_path["plain.yml"].imports_queries is None
    assert len(by_path["a.yml"].lines or []) == 2


def test_a_board_whose_cards_repeat_a_better_hits_is_folded_into_it(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    for name in ("a.yml", "b.yml", "c.yml"):
        _sql_board(tmp_path, name, "select churn from t")
    _sql_board(tmp_path, "d.yml", "select churn from other")
    hits = _hits(local_project(tmp_path))
    assert _paths(hits) == ["a.yml", "d.yml"]
    assert hits[0].also_in == ["b.yml", "c.yml"] and hits[1].also_in is None


def test_adjacent_query_word_pairs_rank_before_distinct_words(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    _write(
        tmp_path,
        "q.yml",
        "title: Q\nqueries:\n  q:\n    sql: |\n      select churn\n      -- churn\n"
        "      -- plan\n      -- plan\n",
    )
    _write(
        tmp_path,
        "p.yml",
        "title: P\nqueries:\n  q:\n    sql: |\n      select 1\n      -- churn-plan\n",
    )
    assert _paths(_hits(local_project(tmp_path), "churn plan")) == ["p.yml", "q.yml"]


def test_a_pair_with_a_stopword_is_not_a_phrase(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    assert phrase_patterns("churn by plan") == []
    (pair,) = phrase_patterns("monthly churn by plan")
    assert pair.search("monthly_churn") and not pair.search("churn plan")
    _write(
        tmp_path,
        "q.yml",
        "title: Q\nqueries:\n  q:\n    sql: |\n      select churn\n      -- churn\n"
        "      -- plan\n      -- plan\n",
    )
    _write(
        tmp_path,
        "p.yml",
        "title: P\nqueries:\n  q:\n    sql: |\n      select 1\n      -- by plan\n",
    )
    assert _paths(_hits(local_project(tmp_path), "churn by plan")) == [
        "q.yml",
        "p.yml",
    ]


def test_more_distinct_words_rank_before_a_word_in_the_title(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    _write(tmp_path, "a.yml", "title: Churn\nnotes: x\n")
    _write(tmp_path, "b.yml", "title: B\nnotes: churn plan\n")
    assert _paths(_hits(local_project(tmp_path), "churn plan")) == ["b.yml", "a.yml"]


def test_a_keyword_search_returns_three_hits_by_default(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    for i in range(12):
        _sql_board(tmp_path, f"b{i:02d}.yml", f"select churn from t{i}")
    project = local_project(tmp_path)
    assert len(_hits(project)) == 3
    assert len(_hits(project, limit=5)) == 5


def test_a_keyword_search_returns_eight_hits_at_most(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    for i in range(12):
        _sql_board(tmp_path, f"b{i:02d}.yml", f"select churn from t{i}")
    assert len(_hits(local_project(tmp_path), limit=50)) == MAX_KEYWORD_HITS


def test_the_eight_hit_cap_is_only_for_keyword_board_searches(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    (tmp_path / "models").mkdir()
    (tmp_path / "models" / "m.sql").write_text("select churn\n" * 30)
    for i in range(12):
        _sql_board(tmp_path, f"b{i:02d}.yml", f"select churn from t{i}")
    project = local_project(tmp_path)

    models = search_files(project, kind="models", text="churn", with_sources=False)
    assert len(models.results) == 30
    assert len(search_files(project, with_sources=False).results) == 12


def test_a_page_is_the_same_whether_or_not_other_cards_are_built(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    for i in range(30):
        _sql_board(tmp_path, f"b{i:02d}.yml", f"select churn from t{i}", f"Churn {i}")
    project = local_project(tmp_path)
    everything = search_boards_hits("churn", project)
    built: list[int] = []
    real = search_module.build_cards

    def counting(reads: BoardReads, keys: list[CardKey]) -> list[Card]:
        built.append(1)
        return real(reads, keys)

    monkeypatch.setattr(search_module, "build_cards", counting)
    first = search_files(project, text="churn", with_sources=False)
    assert len(built) == 3
    assert [h.model_dump() for h in first.results] == [
        h.model_dump() for h in everything[:3]
    ]
    built.clear()
    second = search_files(project, text="churn", cursor=first.next, with_sources=False)
    assert len(built) == 6
    assert [h.model_dump() for h in second.results] == [
        h.model_dump() for h in everything[3:6]
    ]


def test_a_board_without_sql_maps_no_units(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    _write(
        tmp_path, "slide.yml", "title: Churn slide\nqueries:\n  q: other.queries.x\n"
    )
    _sql_board(tmp_path, "sql.yml", "select churn")
    mapped: list[str] = []
    real = search_module.board_units

    def counting(reads: BoardReads, text: str) -> Units:
        mapped.append(text)
        return real(reads, text)

    monkeypatch.setattr(search_module, "board_units", counting)
    hits = _hits(local_project(tmp_path))
    assert _paths(hits) == ["sql.yml", "slide.yml"]
    assert len(mapped) == 1 and "select churn" in mapped[0]


def test_units_find_the_enclosing_entry_by_line() -> None:
    units = Units([Unit("chart", "c", 10, 12), Unit("query", "q", 3, 8)])
    assert units.at(1) is None
    unit = units.at(3)
    assert unit is not None and unit.name == "q"
    assert units.at(9) is None
    unit = units.at(12)
    assert unit is not None and unit.name == "c" and units.at(13) is None


def _model_files(root: Path) -> None:
    models = root / "models"
    models.mkdir()
    (models / "subs.sql").write_text("select plan from subs\n-- churn flag\n")
    (models / "plans.yml").write_text("models:\n  - name: plans\n")
    (models / "churn_plan.sql").write_text("select churn, plan\nfrom x -- churn\n")


def test_a_keyword_search_returns_ranked_model_files(
    project: FilesystemProject, tmp_path: Path
) -> None:
    _model_files(tmp_path)
    result = search_files(project, text="churn plan", with_sources=False)
    assert result.models is not None
    assert [m.file_path for m in result.models] == [
        "models/churn_plan.sql",
        "models/subs.sql",
        "models/plans.yml",
    ]
    first = result.models[0]
    assert first.matched_words == ["churn", "plan"]
    assert [(line.line, line.text) for line in first.lines] == [
        (1, "select churn, plan"),
        (2, "from x -- churn"),
    ]


def test_model_files_are_five_at_most_with_three_lines_each(
    project: FilesystemProject, tmp_path: Path
) -> None:
    (tmp_path / "models").mkdir()
    for i in range(7):
        (tmp_path / "models" / f"m{i}.sql").write_text("churn\n" * 5)
    result = search_files(project, text="churn", with_sources=False)
    assert result.models is not None and len(result.models) == 5
    assert all(len(m.lines) == 3 for m in result.models)


def test_only_a_keyword_board_search_returns_models(
    project: FilesystemProject, tmp_path: Path
) -> None:
    _model_files(tmp_path)
    assert search_files(project, with_sources=False).models is None
    assert (
        search_files(project, kind="models", text="churn", with_sources=False).models
        is None
    )


def test_grep_terms_reads_each_file_once_and_matches_the_per_term_loop(
    project: FilesystemProject, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    _model_files(tmp_path)
    (tmp_path / "models" / "binary.sql").write_bytes(b"\xff\xfe churn")
    terms = ["churn", "Plan", "subs", "churn"]
    per_term = list(
        ProjectFileQueries.grep_terms(project.files, terms, ignore_case=True)
    )

    reads: list[str] = []
    real_read = project.read_bytes

    def counting(relpath: str) -> bytes:
        reads.append(relpath)
        return real_read(relpath)

    monkeypatch.setattr(project, "read_bytes", counting)
    once = list(project.files.grep_terms(terms, ignore_case=True))

    assert once == per_term and once
    assert len(reads) == len(set(reads))
    assert {h.terms for h in once} >= {("churn",), ("churn", "Plan"), ("Plan",)}
    assert all(h.relpath != "models/binary.sql" for h in once)


def test_grep_terms_is_case_sensitive_unless_asked(project: FilesystemProject) -> None:
    assert list(project.files.grep_terms(["CHURN"])) == []
    assert list(project.files.grep_terms(["CHURN"], ignore_case=True))


def test_a_search_writes_no_file(project: FilesystemProject, tmp_path: Path) -> None:
    before = set(tmp_path.rglob("*"))
    search_files(project, text="churn", with_sources=False)
    assert set(tmp_path.rglob("*")) == before


def test_a_board_whose_sql_matches_only_through_its_file_name_still_has_cards(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    _write(
        tmp_path,
        "churn.yml",
        "queries:\n  q:\n    sql: select 1 as x\n  r:\n    sql: select 2 as y\n"
        "charts:\n  c:\n    query: q\n",
    )
    (hit,) = _hits(local_project(tmp_path))
    assert hit.match_count == 0 and hit.matched_words == ["churn"]
    assert [(c.chart, c.query, c.lines) for c in hit.cards or []] == [
        ("c", "q", []),
        (None, "r", []),
    ]


def test_a_board_whose_words_are_only_in_its_header_has_lines_and_no_cards(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    _write(
        tmp_path,
        "a.yml",
        "title: Churn\nqueries:\n  q:\n    sql: select 1 as x\ncharts:\n  c:\n"
        "    query: q\n",
    )
    (hit,) = _hits(local_project(tmp_path))
    assert hit.cards is None and [line.line for line in hit.lines or []] == [1]


def _chart_board(query: str) -> str:
    return (
        "title: T\nqueries:\n  q:\n    sql: select churn from t\n"
        f"charts:\n  c:\n    query: {query}\n"
    )


@pytest.mark.parametrize(
    ("query", "name"),
    [
        ("q", "q"),
        ("queries.q", "q"),
        (
            "\n      sql: select churn from inline_t\n      source: wh",
            "_inline_query_c",
        ),
        ("SELECT churn FROM sql_text", "_inline_query_c"),
    ],
    ids=["name", "queries-prefix", "inline-mapping", "sql-text"],
)
def test_a_chart_reading_its_boards_query_makes_a_card_in_every_form(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    query: str,
    name: str,
) -> None:
    _write(tmp_path, "a.yml", _chart_board(query))
    (hit,) = _hits(local_project(tmp_path))
    card = next(c for c in hit.cards or [] if c.chart == "c")
    assert card.query == name
    assert "churn" in card.sql


@pytest.mark.parametrize(
    "query",
    [
        "other.yml#q",
        "other.queries.q",
        "\n      ref: other.yml#q",
    ],
    ids=["file-hash-name", "file-dot-queries", "ref-mapping"],
)
def test_a_chart_reading_another_files_query_is_imported_with_no_card(
    tmp_path: Path, local_project: Callable[..., FilesystemProject], query: str
) -> None:
    _write(
        tmp_path,
        "a.yml",
        f"title: Churn\ncharts:\n  c:\n    title: churn\n    query: {query}\n",
    )
    (hit,) = _hits(local_project(tmp_path))
    assert hit.cards is None and hit.imports_queries is True


def test_a_cache_read_is_not_something_a_card_builds_on(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    _write(
        tmp_path,
        "a.yml",
        "title: A\nqueries:\n  base:\n    sql: select 1 as base_churn\n"
        "  top:\n    sql: select churn from {{ queries.base.cache }}\n"
        "charts:\n  c:\n    query: top\n",
    )
    cards = _hits(local_project(tmp_path))[0].cards or []
    card = next(c for c in cards if c.query == "top")
    assert card.builds_on is None


def test_a_query_built_on_one_the_board_does_not_define_is_skipped(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    _write(
        tmp_path,
        "a.yml",
        "title: A\nextends: ./base.yml\nqueries:\n  top:\n"
        "    sql: select churn from {{ queries.inherited }}\n"
        "charts:\n  c:\n    query: top\n",
    )
    (card,) = _hits(local_project(tmp_path))[0].cards or []
    assert card.builds_on is None


@pytest.mark.parametrize("word_in_text", [True, False], ids=["line-match", "path-only"])
def test_a_chart_reading_an_inherited_query_makes_no_card_and_no_crash(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    word_in_text: bool,
) -> None:
    title = "    title: churn\n" if word_in_text else ""
    _write(
        tmp_path,
        "churn.yml",
        "extends: ./base.yml\nqueries:\n  own:\n    sql: select 1 as x\n"
        f"charts:\n  c:\n{title}    query: inherited\n  d:\n    query: own\n",
    )
    (hit,) = _hits(local_project(tmp_path))
    cards = [(c.chart, c.query) for c in hit.cards or []]
    assert cards == ([] if word_in_text else [("d", "own")])
    assert hit.imports_queries is (True if word_in_text else None)


def test_a_theme_alone_is_not_an_import_of_queries(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    _write(tmp_path, "a.yml", "title: Churn\ntheme: dark\nrows: []\n")
    (hit,) = _hits(local_project(tmp_path))
    assert hit.imports_queries is None


def test_a_query_with_no_searchable_word_says_so(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    result = search_files(local_project(tmp_path), text="日本語", with_sources=False)
    assert result.results == []
    assert [e.message for e in result.errors] and "searchable" in result.errors[
        0
    ].message


def test_a_parsed_board_is_read_once(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    _sql_board(tmp_path, "a.yml", "select churn")
    project = local_project(tmp_path)
    project.board_labels()
    reads: list[str] = []
    real = project.read_text

    def counting(relpath: str) -> str:
        reads.append(relpath)
        return real(relpath)

    monkeypatch.setattr(project, "read_text", counting)
    _hits(project)
    assert reads == ["charts/a.yml"]
