from __future__ import annotations

import os
import secrets
import shutil
import subprocess
import tempfile
import time
import zipfile
from collections.abc import Callable, Iterator
from datetime import datetime, timedelta
from functools import cached_property
from pathlib import Path
from typing import IO, TYPE_CHECKING, Any
from unittest.mock import Mock

import pytest
from pydantic import BaseModel
from pytest_postgresql import factories

from dbt_charts._render_tz import pin_vl_convert_tz_utc
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile.config import ProjectSourcesConfig
from dbt_charts.core.compile.models.board.normalized import Board, VariableValues
from dbt_charts.core.compile.models.chart.normalized import (
    AreaChart,
    BarChart,
    CalloutChart,
    GeoshapeChart,
    HeatmapChart,
    KpiChart,
    LineChart,
    PieChart,
    PointMapChart,
    ScatterChart,
    SparkBarChart,
    TableChart,
)
from dbt_charts.core.compile.models.query.normalized import AnyQuery, SqlQuery
from dbt_charts.core.compile.models.source import ResolvedSourceConfig
from dbt_charts.core.diagnostics.execution import ExecutionError
from dbt_charts.core.diagnostics.registry import DiagnosticCode
from dbt_charts.core.execute import run as run_stage
from dbt_charts.core.execute.env import ExecEnv
from dbt_charts.core.execute.query_plan import QueryPlan
from dbt_charts.core.execute.query_result import QueryParams, QueryResult
from dbt_charts.core.execute.run import Route
from dbt_charts.core.project import (
    ALL_FILES_GLOB,
    SKIP_SCAN_DIRS,
    GrepHit,
    Project,
    ProjectDirectory,
    ProjectFileQueries,
    ProjectPath,
    ascii_lower,
    assert_relpath,
    glob_literal_prefix,
    glob_to_regex,
    iter_dir_from_relpaths,
)
from dbt_charts.core.render.engine_router import EngineMode, set_engine_mode

from ._paths import DBT_CHARTS_DIR

_CHART_CLS = {
    "bar": BarChart,
    "histogram": BarChart,
    "line": LineChart,
    "area": AreaChart,
    "scatter": ScatterChart,
    "heatmap": HeatmapChart,
    "pie": PieChart,
    "donut": PieChart,
    "arc": PieChart,
    "kpi": KpiChart,
    "table": TableChart,
    "geoshape": GeoshapeChart,
    "map": GeoshapeChart,
    "point_map": PointMapChart,
    "bubble_map": PointMapChart,
    "spark_bar": SparkBarChart,
    "callout": CalloutChart,
}

# Maps chart_type → the style family key the old nested ChartStylePatch used.
# `layered` is intentionally absent: its style keeps nested per-family sub-patches.
_CHART_FAMILY_KEY = {
    "bar": "bar",
    "histogram": "bar",
    "line": "line",
    "area": "area",
    "scatter": "scatter",
    "heatmap": "heatmap",
    "pie": "pie",
    "donut": "pie",
    "arc": "pie",
    "kpi": "kpi",
    "table": "table",
    "geoshape": "geoshape",
    "map": "geoshape",
    "point_map": "point_map",
    "bubble_map": "point_map",
    "spark_bar": "spark_bar",
    "callout": "callout",
}

if TYPE_CHECKING:
    from dbt_charts.core.compile.models.style.theme import Style

_DBT_CHARTS_DIR = DBT_CHARTS_DIR


@pytest.fixture(scope="session", autouse=True)
def pin_render_tz_utc() -> None:
    """Pin the test session to vl-convert's TZ=UTC before any test renders.

    The test harness (``tests/visual/discovery.py`` in particular, which
    powers golden regeneration) calls into ``core.render`` directly, not
    through a `dct` composition root, so it needs its own pin. Without this,
    a golden approved on one contributor's machine can silently differ from
    one regenerated on another's -- see ``dbt_charts._render_tz`` for why.

    Setting the env var alone only pins vl-convert's *next* fresh process --
    within this one, vl-convert's own TZ cache still seeds off whatever the
    first call observes. Force that first observation to happen right here,
    so no fixture-ordering accident (some other autouse fixture, or a test
    that imports vl-convert before this one runs) can seed it from the
    ambient host zone instead.
    """
    import vl_convert as vlc

    pin_vl_convert_tz_utc()
    vlc.get_local_tz()


@pytest.fixture(scope="session", autouse=True)
def use_empty_git_template_dir(
    tmp_path_factory: pytest.TempPathFactory,
) -> Iterator[None]:
    """Stop disposable git repos from writing default hook sample scripts.

    This package's own ``pyproject.toml`` makes it a separate pytest rootdir,
    so the repo-root conftest's copy of this fixture never applies here.
    """
    with pytest.MonkeyPatch.context() as patch:
        patch.setenv(
            "GIT_TEMPLATE_DIR", str(tmp_path_factory.mktemp("empty-git-template"))
        )
        yield


# Under /tmp, not $TMPDIR: macOS's per-user $TMPDIR alone nearly exhausts
# AF_UNIX's ~104-byte sun_path.
_PG_SOCKET_DIR = tempfile.mkdtemp(
    prefix="dct-pg-", dir="/tmp" if os.name == "posix" else None
)

# A real password: without one pytest-postgresql runs `initdb --auth=trust`,
# and its TCP listener would then admit any local user as superuser.
# Tests using it must share xdist_group("postgres_cluster").
pg_cluster = factories.postgresql_proc(
    password=secrets.token_urlsafe(24), unixsocketdir=_PG_SOCKET_DIR
)


def pytest_collection_modifyitems(items: list[pytest.Item]) -> None:
    for item in items:
        if isinstance(item, pytest.Function) and "pg_cluster" in item.fixturenames:
            item.add_marker(pytest.mark.postgres)


def pytest_addoption(parser: pytest.Parser) -> None:
    parser.addoption(
        "--snapshot-update",
        action="store_true",
        default=False,
        help="Rewrite golden snapshot files (visual SVGs, execute output matrix)",
    )


def pytest_sessionfinish() -> None:
    shutil.rmtree(_PG_SOCKET_DIR, ignore_errors=True)


@pytest.fixture
def non_utc_tz(monkeypatch):
    """Run the test with a local clock that is NOT UTC.

    Timestamp-frame bugs are invisible on a UTC machine — naive-local and
    naive-UTC are the same value there, so a test that only ever runs in UTC
    (CI does) would pass against a local-clock write. Forcing a real offset is
    what gives these assertions teeth.
    """
    if not hasattr(time, "tzset"):  # pragma: no cover — Windows has no tzset
        pytest.skip("tzset is Unix-only; the offset cannot be forced here")
    # West of Greenwich and DST-free: a local-clock timestamp then reads as
    # *older* than it is, which is the direction a ttl or retry-window
    # assertion can actually see (east makes an entry look newer, and
    # "newer than it is" still returns a hit).
    monkeypatch.setenv("TZ", "America/Phoenix")  # UTC-7, no DST
    time.tzset()
    if datetime.now().astimezone().utcoffset() == timedelta(0):
        # No tzdata (the default in python:*-slim), so libc silently fell back
        # to UTC and tzset() still succeeded. Every assertion that depends on a
        # real offset would then pass without being able to fail — skip rather
        # than report green on a test that checked nothing.
        monkeypatch.undo()
        time.tzset()
        pytest.skip("no tzdata installed; a non-UTC offset cannot be forced here")
    yield
    monkeypatch.undo()
    time.tzset()


@pytest.fixture
def register_temporarily() -> Iterator[Callable[[DiagnosticCode], None]]:
    """Register a throwaway DiagnosticCode into the module-global REGISTRY for
    one test, then remove it on teardown.

    Exists so a test can prove a code-agnostic pass (e.g. diagnostic source-map
    stamping) works for *any* code without wiring — a local ``DiagnosticRegistry()``
    doesn't work for this: ``Diagnostic._known_code`` validates against the
    module-global REGISTRY, so a code that lives only in a local registry
    can't be used to construct a Diagnostic at all.
    """
    from dbt_charts.core.diagnostics.registry import REGISTRY

    registered: list[str] = []

    def _register(dc: DiagnosticCode) -> None:
        REGISTRY.register(dc)
        registered.append(dc.code)

    yield _register

    for code in registered:
        REGISTRY.unregister(code)


@pytest.fixture(autouse=True)
def unset_dbt_target_path(monkeypatch: pytest.MonkeyPatch) -> None:
    """DBT_TARGET_PATH moves where manifests are read from; a developer's shell
    value must not reach a test that expects dbt's default location."""
    monkeypatch.delenv("DBT_TARGET_PATH", raising=False)


@pytest.fixture
def placement_scope() -> Iterator[None]:
    """The layout walk a test that calls a layout helper outside ``render`` places its
    charts in. No engine board is in scope, so a KPI drawn through it raises."""
    from dbt_charts.core.render.engine_cell import placements

    with placements():
        yield


@pytest.fixture
def routes(monkeypatch: pytest.MonkeyPatch) -> Mock:
    """Stands in for the run stage: a test that names this fixture scripts what every
    route returns. Configure ``return_value`` or ``side_effect`` with ``QueryResult``s
    (or an exception to raise); the mock is called with the run's query: a plan entry for
    a planned query, the query model for an ad hoc one."""
    answer = Mock()

    def run_route(
        _env: ExecEnv,
        _route: Route,
        query: AnyQuery,
        _variables: VariableValues | None,
        _params: QueryParams,
        _board: Board | None,
        _query_name: str,
        _source: ResolvedSourceConfig | None,
    ) -> QueryResult:
        return answer(query)

    def run_planned(
        _env: ExecEnv, plan: QueryPlan, name: str, **_options: Any
    ) -> QueryResult:
        return answer(plan["queries"][name])

    monkeypatch.setattr(run_stage, "run_route", run_route)
    monkeypatch.setattr(run_stage, "run_planned", run_planned)
    return answer


@pytest.fixture(autouse=True)
def legacy_render_engine(request: pytest.FixtureRequest) -> Iterator[None]:
    """Tests run the production routing (`auto`), unless `DCT_RENDER_ENGINE` names a mode
    for the whole run; `test_engine_router.py` selects the routing it tests.
    A `legacy_render(reason)` test observes what only the current renderer produces, so
    it runs it alone whatever the run names."""
    pinned = request.node.get_closest_marker("legacy_render")
    if pinned is not None and not (pinned.args or pinned.kwargs.get("reason")):
        raise ValueError(f"{request.node.nodeid}: legacy_render needs a reason")
    name = "legacy" if pinned else os.environ.get("DCT_RENDER_ENGINE", "auto")
    try:
        set_engine_mode(EngineMode(name))
    except ValueError:
        raise ValueError(
            f"DCT_RENDER_ENGINE is {name!r}; expected auto, legacy or engine"
        ) from None
    yield
    set_engine_mode(EngineMode.AUTO)


@pytest.fixture(autouse=True)
def isolate_user_cache_dir(
    monkeypatch: pytest.MonkeyPatch, tmp_path_factory: pytest.TempPathFactory
) -> None:
    """Keep the default query-result cache out of the real per-user cache directory.

    `dct render` and `dct serve` persist results there unless told otherwise, so
    a test that renders would leave warehouse-shaped data in the developer's
    home and read back whatever an earlier run left. Each test gets its own
    directory, created only if something asks for it. A `dct` child process
    does not see this patch and needs `--no-cache` or `DCT_CACHE_PATH`.
    """
    created: list[Path] = []

    def _user_cache_dir() -> str:
        if not created:
            created.append(tmp_path_factory.mktemp("user-cache"))
        return str(created[0])

    monkeypatch.setattr(
        "dbt_charts.core.compile.config.user_cache_dir", _user_cache_dir
    )


@pytest.fixture(autouse=True)
def isolate_user_state_dir(
    monkeypatch: pytest.MonkeyPatch, tmp_path_factory: pytest.TempPathFactory
) -> None:
    """Keep `dct serve --detach` records out of the real per-user state directory,
    where a leftover one would answer a developer's own `dct serve --stop`."""
    created: list[Path] = []

    def _user_state_dir() -> str:
        if not created:
            created.append(tmp_path_factory.mktemp("user-state"))
        return str(created[0])

    monkeypatch.setattr("dbt_charts.agent_api.serve.user_state_dir", _user_state_dir)


@pytest.fixture(autouse=True)
def geometry_fetches() -> Iterator[list[str]]:
    """Serve every non-bundled geo source from a stub and record the URLs asked for.

    Bundled maps never reach the fetcher; a test that renders a map from a URL
    gets an empty topology (the `features` object a raw URL source reads) instead of
    the network.
    """
    from dbt_charts.core.render.geo.loader import geometry_fetcher_scope

    fetched: list[str] = []

    def fetch(url: str) -> bytes:
        fetched.append(url)
        return (
            b'{"type": "Topology", "arcs": [], "objects":'
            b' {"features": {"type": "GeometryCollection", "geometries": []}}}'
        )

    with geometry_fetcher_scope(fetch):
        yield fetched


@pytest.fixture(autouse=True)
def disable_usage_telemetry(monkeypatch: pytest.MonkeyPatch) -> None:
    """Suppress CLI usage telemetry for every test, subprocesses included.

    ``monkeypatch.setenv`` writes ``os.environ``, which real ``dct``
    subprocesses inherit. ``tests/telemetry/`` unsets it to test emission.
    """
    monkeypatch.setenv("DO_NOT_TRACK", "1")
    monkeypatch.setenv("DBT_SEND_ANONYMOUS_USAGE_STATS", "false")
    monkeypatch.setenv("DBT_ENGINE_SEND_ANONYMOUS_USAGE_STATS", "false")


@pytest.fixture(autouse=True)
def isolate_semantic_layer_cache(monkeypatch: pytest.MonkeyPatch) -> None:
    """Give every test an empty MetricFlow layer cache.

    Layers are shared process-wide by bundle content, and tests copy the same
    fixture bundles into fresh directories. A layer one test cached would answer
    for the next, hiding a missing library or a patched registry build.
    """
    from collections import OrderedDict

    from dbt_charts.core.execute import metricflow

    monkeypatch.setattr(metricflow, "_LAYERS", OrderedDict())


@pytest.fixture(autouse=True)
def isolate_resolve_style_cache() -> Iterator[None]:
    """Clear the resolve_style cache around every test.

    resolve_style returns shared frozen ResolvedStyle instances. Tests that
    mutate nested pydantic sub-fields (e.g. ``es.table.symbol_mode = "all"``)
    would otherwise poison the cache for any later test on the same xdist
    worker. The cache is cheap to rebuild — a single _finalize_style
    pass per unique base — so isolating per-test is the simple, correct fix.
    """
    from dbt_charts.core.compile.resolve.style.board import clear_resolve_style_cache

    clear_resolve_style_cache()
    yield
    clear_resolve_style_cache()


def dbt_charts_wheel(out_dir: Path) -> Path:
    """The wheel under test: `DCT_PREBUILT_WHEEL` (CI's engine job builds it
    once per run), else a fresh `uv build --wheel` into ``out_dir``."""
    if prebuilt := os.environ.get("DCT_PREBUILT_WHEEL"):
        wheel = Path(prebuilt)
        if not wheel.is_file():
            raise FileNotFoundError(f"DCT_PREBUILT_WHEEL names no file: {wheel}")
        return wheel
    subprocess.run(
        ["uv", "build", "--wheel", "--out-dir", str(out_dir)],
        cwd=_DBT_CHARTS_DIR,
        check=True,
    )
    wheels = list(out_dir.glob("dbt_charts-*.whl"))
    assert len(wheels) == 1, f"expected exactly one wheel, found {wheels}"
    return wheels[0]


@pytest.fixture(scope="session")
def built_dbt_charts_wheel(tmp_path_factory: pytest.TempPathFactory) -> Path:
    return dbt_charts_wheel(tmp_path_factory.mktemp("dbt-charts-wheel"))


@pytest.fixture(scope="session")
def dbt_charts_wheel_entries(built_dbt_charts_wheel: Path) -> set[str]:
    with zipfile.ZipFile(built_dbt_charts_wheel) as wheel:
        return set(wheel.namelist())


@pytest.fixture(scope="session")
def compiled_themes() -> dict[str, Style]:
    """All production (non-diagnostics) built-in themes, compiled once per worker.

    Tests that iterate every theme should consume this dict directly instead of
    calling get_theme_style() in a loop. The value is stored in the fixture
    (not in the module-level cache), so reset_config() calls made by other tests
    cannot invalidate it. Compile errors surface immediately — a failed compile
    raises rather than silently producing a wrong value.
    """
    from dbt_charts.core.compile.config import get_theme_style, list_built_in_themes
    from dbt_charts.core.compile.models.style.theme import Style

    out: dict[str, Style] = {}
    for name in list_built_in_themes():
        if name.startswith("diagnostics-") or name.startswith("_"):
            continue
        theme = get_theme_style(name)
        assert isinstance(theme, Style), (
            f"Theme {name!r}: expected Style, got {type(theme)}"
        )
        out[name] = theme
    return out


@pytest.fixture
def model_copy_at():
    """Return a function that builds a modified copy of a frozen pydantic model.

    Compiled style models carry ``frozen=True``, so direct attribute assignment
    raises ``ValidationError``. Tests that need a custom style value call
    ``model_copy_at(model, "dotted.path", value)`` to rebuild the model tree immutably
    via ``model_copy(update=...)``.

    Raises ``ValueError`` when an intermediate field on the path is ``None``.
    """

    def _model_copy_at(model: BaseModel, dotted_path: str, value: Any) -> BaseModel:
        head, _, rest = dotted_path.partition(".")
        if not rest:
            return model.model_copy(update={head: value})
        child = getattr(model, head)
        if child is None:
            raise ValueError(
                f"Cannot traverse '{head}' in {type(model).__name__}: field is None. "
                f"Remaining path: '{rest}'"
            )
        return model.model_copy(update={head: _model_copy_at(child, rest, value)})

    return _model_copy_at


@pytest.fixture
def make_chart():
    """Factory fixture for creating Chart objects with sensible defaults."""

    def _make(chart_type="bar", x="x_field", y="y_field", **kwargs):
        chart_id = kwargs.get("id", f"test_{chart_type}")
        defaults: dict[str, Any] = {
            "id": chart_id,
            # The normalizer gives every `charts:` entry its authoring path, so
            # a chart built without one is a shape production never produces —
            # and a test that relies on that hole passes for the wrong reason.
            "source_path": f"charts.{chart_id}",
            "query": SqlQuery(sql="SELECT 1", source="test_profile"),
            "query_name": "q",
            "type": chart_type,
        }
        if chart_type in ("arc", "pie", "donut"):
            defaults.update(theta=y, color=x)
        elif chart_type not in ("kpi", "callout"):
            defaults.update(x=x, y=y)
        defaults.update(kwargs)

        # For V2 family models, style dicts must match the per-family patch shape.
        # V1 used ChartStylePatch(bar=BarChartStylePatch(...)); V2 uses
        # BarChartStylePatch(...) directly. Unwrap the legacy nested family key
        # that matches this chart's family (layered keeps its nested families).
        if "style" in defaults and isinstance(defaults["style"], dict):
            family_key = _CHART_FAMILY_KEY.get(chart_type)
            style = defaults["style"]
            if (
                family_key is not None
                and family_key in style
                and isinstance(style[family_key], dict)
            ):
                inner = style.pop(family_key)
                defaults["style"] = {**style, **inner}

        cls = _CHART_CLS[chart_type]
        # Filter out keys the family model doesn't declare (extra="forbid")
        valid = set(cls.model_fields)
        return cls(**{k: v for k, v in defaults.items() if k in valid})

    return _make


class InMemoryFileQueries(ProjectFileQueries):
    """glob + grep reference implementation for dict-backed test doubles.

    Every non-filesystem ``Project`` double in ``dbt-charts/tests`` wires this in
    for ``.files`` — it is the cross-host contract ``FilesystemFileQueries``'s
    bytes-scan grep must match, exercised in ``TestProjectFileQueriesContract``.
    ``glob`` enumerates via ``iter_files`` bounded by the pattern's literal
    prefix; ``grep`` reads each matched file's text and skips one that cannot
    be read (binary, vanished, over a host size cap) rather than raising.

    Defined once here (not an importable module) for the same reason as
    ``InMemoryProject`` below: pytest delivers it to every test package under
    ``dbt-charts/tests`` without an import, sidestepping the ``dbt-charts``
    namespace collision a top-level conftest hits when importing a submodule.
    """

    def __init__(self, project: Project) -> None:
        self._project = project

    def glob(self, pattern: str) -> Iterator[ProjectPath]:
        assert_relpath(pattern)
        under = glob_literal_prefix(pattern)
        if under != "." and SKIP_SCAN_DIRS.intersection(under.split("/")):
            return
        regex = glob_to_regex(pattern)
        for relpath in self._project.iter_files(under, recursive=True):
            if regex.match(relpath):
                yield ProjectPath(self._project, relpath)

    def grep(
        self, term: str, glob: str = ALL_FILES_GLOB, ignore_case: bool = False
    ) -> Iterator[GrepHit]:
        if ignore_case:
            term = ascii_lower(term)
        for pf in self.glob(glob):
            try:
                text = pf.read_text()
            except (ExecutionError, OSError, UnicodeDecodeError):
                continue  # skip binary / unreadable / vanished / oversized files
            for i, line in enumerate(text.splitlines(), start=1):
                if term in (ascii_lower(line) if ignore_case else line):
                    yield GrepHit(pf.relpath, i, line)


class InMemoryProject(Project):
    """A Project whose reads come from an in-memory dict, never touching disk.

    Overrides Project's five file-access methods — the same seam Cloud's
    ``CloudManagedProject`` uses for its git-blob store. Exists as a subclass
    (not a bare factory) so it stays usable as a type annotation in tests.

    Shared from this top-level conftest rather than an importable module: pytest
    delivers it to every test package under ``dbt-charts/tests`` (including a
    single-file inner-loop run) without an import, sidestepping the ``dbt-charts``
    namespace collision that made the old same-package copies necessary.
    """

    def __init__(
        self, root: Path, files: dict[str, str], *, name: str | None = None
    ) -> None:
        # Not exposed as `.root` — the base holds no filesystem Path. Kept only
        # to derive a display `name` when the caller doesn't supply one; nothing
        # here ever reads or writes disk under it.
        self._root = root
        self._files = files
        self._name = name

    @cached_property
    def sources(self) -> ProjectSourcesConfig:
        return ProjectSourcesConfig(sources={})

    @cached_property
    def files(self) -> ProjectFileQueries:
        return InMemoryFileQueries(self)

    @cached_property
    def name(self) -> str:
        return self._name if self._name is not None else self._root.name

    def exists(self, relpath: str) -> bool:
        return relpath in self._files

    def read_text(self, relpath: str) -> str:
        if relpath not in self._files:
            raise FileNotFoundError(relpath)
        return self._files[relpath]

    def read_bytes(self, relpath: str) -> bytes:
        if relpath not in self._files:
            raise FileNotFoundError(relpath)
        return self._files[relpath].encode()

    def iter_files(
        self,
        under: str,
        *,
        recursive: bool,
        onerror: Callable[[str, OSError], None] | None = None,
    ) -> Iterator[str]:
        # under="." means the whole project (matches every relpath); otherwise
        # restrict to the named subtree. onerror is unused: an in-memory dict
        # has no permission-denied failure mode to report.
        prefix = "" if under == "." else under.rstrip("/") + "/"
        for relpath in sorted(self._files):
            if not relpath.startswith(prefix):
                continue
            remainder = relpath[len(prefix) :]
            if not recursive and "/" in remainder:
                continue
            yield relpath

    def iter_dir(self, under: str) -> Iterator[ProjectPath | ProjectDirectory]:
        return iter_dir_from_relpaths(self, under, self._files)

    def write_text(self, relpath: str, content: str) -> None:
        self._files[relpath] = content

    def delete_text(self, relpath: str) -> None:
        if relpath not in self._files:
            raise FileNotFoundError(relpath)
        del self._files[relpath]


@pytest.fixture
def in_memory_project() -> Callable[..., Project]:
    """The shared dict-backed ``Project`` double, delivered without an import.

    Call it like the class: ``in_memory_project(root, {"charts/x.yml": "..."})``,
    or with an explicit display name: ``in_memory_project(root, {}, name="...")``.
    """
    return InMemoryProject


@pytest.fixture
def local_project() -> Callable[..., FilesystemProject]:
    """Factory for FilesystemProject, the one blessed way to build a test project.

    Pending dbt-charts.local extraction: this fixture is the single call site
    that migration will need to update.
    """
    return FilesystemProject


class NoGlobTraversable:
    """Minimal importlib.resources.Traversable double.

    Deliberately omits ``glob``/``stem`` — real ``Traversable`` objects don't
    have them (only ``iterdir``/``joinpath``/``is_dir``/``is_file``/``open``/
    ``read_bytes``/``read_text``/``name``/``__truediv__``). Catches a
    regression where enumeration code silently falls back to Path-only sugar.
    Implements every other protocol member (including ``open``/``read_bytes``)
    so ``isinstance(x, Traversable)`` — enforced by ``Skill.directory``'s
    ``arbitrary_types_allowed`` validation — still passes.

    Shared from this top-level conftest rather than an importable module: a
    test file under ``dbt-charts/tests`` that is analyzed by pyright (unlike
    ``tests/core``, which is excluded) cannot import from the
    ``dbt-charts.tests`` namespace package — it isn't statically resolvable.
    """

    def __init__(self, path: Path) -> None:
        self._path = path

    def iterdir(self) -> Iterator[NoGlobTraversable]:
        return (type(self)(p) for p in self._path.iterdir())

    def is_dir(self) -> bool:
        return self._path.is_dir()

    def is_file(self) -> bool:
        return self._path.is_file()

    def joinpath(self, *parts: str) -> NoGlobTraversable:
        return type(self)(self._path.joinpath(*parts))

    def __truediv__(self, child: str) -> NoGlobTraversable:
        return self.joinpath(child)

    def open(self, mode: str = "r", *args: Any, **kwargs: Any) -> IO[Any]:
        return self._path.open(mode, *args, **kwargs)

    def read_bytes(self) -> bytes:
        return self._path.read_bytes()

    def read_text(self, encoding: str | None = None) -> str:
        return self._path.read_text(encoding=encoding)

    @property
    def name(self) -> str:
        return self._path.name


@pytest.fixture
def no_glob_traversable() -> Callable[[Path], Any]:
    """Factory for ``NoGlobTraversable``, delivered without an import.

    Typed as ``Callable[[Path], Any]`` (not ``NoGlobTraversable`` itself) for
    the same reason ``in_memory_project`` returns ``Project`` rather than
    ``InMemoryProject``: the concrete double lives only in this conftest.
    """
    return NoGlobTraversable


def _record_compiled_text() -> None:
    """Let ``tests/_compile.py`` find the text of every board ``compile`` returns."""
    import dbt_charts.core.compile as compile_package
    import dbt_charts.core.compile.compiler as compiler_module

    from ._compile import remember

    compile_text = compile_package.compile

    def compile_and_remember(text: str, *args: Any, **kwargs: Any) -> Any:
        result = compile_text(text, *args, **kwargs)
        if result.board is not None:
            remember(
                result.board,
                text,
                kwargs.get("base_dir", args[1] if len(args) > 1 else None),
                kwargs.get("project_sources", args[2] if len(args) > 2 else None),
            )
        return result

    compile_package.compile = compile_and_remember
    compiler_module.compile = compile_and_remember


_record_compiled_text()
