"""Board text is parsed by libyaml's C loader — never the pure-Python scanner.

The two scanners do not accept the same language, so every parse of board
text must go through `YAML_LOADER`; a well-meaning swap back to
`yaml.SafeLoader`, or a stray `yaml.safe_load` on board text, is what this
file exists to catch.
"""

from __future__ import annotations

import io
import subprocess
import sys
import time
import tracemalloc
from collections.abc import Callable
from pathlib import Path

import pytest
import yaml

from dbt_charts import _engine
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core import config
from dbt_charts.core.config import read_locked_schema_version
from dbt_charts.core.engine.compile import engine_compile, engine_compile_layered
from dbt_charts.core.errors import CompilationError
from dbt_charts.core.parse import source_map
from dbt_charts.core.sources.models import parse_source_config
from dbt_charts.core.utils import (
    MAX_YAML_NESTING,
    YAML_LOADER,
    NestingTooDeepError,
    UniqueKeyLoader,
)


def test_yaml_loader_is_pinned_to_libyaml() -> None:
    assert issubclass(YAML_LOADER, yaml.CSafeLoader)
    assert issubclass(UniqueKeyLoader, yaml.CSafeLoader)


def test_source_map_composes_with_the_pinned_loader(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Not decorative: `build_source_index`'s own `yaml.compose` actually routes
    through `YAML_LOADER`, not a hardcoded `yaml.SafeLoader`."""
    seen: list[str] = []

    class _MarkerLoader(yaml.CSafeLoader):
        def __init__(self, stream: str) -> None:
            seen.append("used")
            super().__init__(stream)

    monkeypatch.setattr(source_map, "YAML_LOADER", _MarkerLoader)
    index = source_map.build_source_index("title: T\n", "f.yml")
    assert index.source_map
    assert seen == ["used"]


def test_a_pyyaml_without_libyaml_fails_at_import_with_the_install_hint() -> None:
    # A fresh interpreter: the flag is read at import, and this process has
    # already imported the module with libyaml present.
    # Block the C extension itself, as a wheel without libyaml would: PyYAML
    # then reports __with_libyaml__ False and our guard is what must fire.
    code = (
        "import sys; sys.modules['yaml._yaml'] = None; "
        "import yaml; assert not yaml.__with_libyaml__; "
        "import dbt_charts.core.utils"
    )
    proc = subprocess.run(
        [sys.executable, "-c", code], capture_output=True, text=True, check=False
    )
    assert proc.returncode != 0
    assert "ImportError: dbt-charts requires PyYAML built with libyaml" in proc.stderr


DEEP_BOARD = "title: T\nrows: " + "[" * 500 + "]" * 500 + "\n"


def test_nesting_past_the_ceiling_is_refused_not_composed() -> None:
    with pytest.raises(NestingTooDeepError) as caught:
        yaml.load(DEEP_BOARD, Loader=YAML_LOADER)  # noqa: S506 — BoardLoader, a safe loader
    assert caught.value.problem_mark is not None
    assert caught.value.problem_mark.line == 1


def test_nesting_at_the_ceiling_still_parses() -> None:
    # The top-level mapping is level one of the ceiling.
    inner = MAX_YAML_NESTING - 1
    text = "rows: " + "[" * inner + "]" * inner + "\n"
    assert yaml.load(text, Loader=YAML_LOADER)["rows"]  # noqa: S506 — BoardLoader, a safe loader


def test_a_stream_is_refused_rather_than_drained() -> None:
    with pytest.raises(TypeError, match="text, not a stream"):
        yaml.load(io.StringIO("title: T\n"), Loader=YAML_LOADER)  # noqa: S506 — BoardLoader, a safe loader


def _merge_chain(links: int) -> str:
    """A root that merges the last of *links* mappings, each merging the one
    before: the root is flattened first, so PyYAML recurses the whole chain."""
    chain = ["- &a0 {k: 1}"]
    chain += [f"- &a{i} {{<<: *a{i - 1}}}" for i in range(1, links)]
    return "defs:\n" + "\n".join(chain) + f"\n<<: *a{links - 1}\n"


def _alias_bomb(levels: int, last: str) -> str:
    """Lists holding ten aliases of the list before: 10**levels when walked."""
    lines = ["a0: &a0 [" + ", ".join(["x"] * 10) + "]"]
    lines += [
        f"a{i}: &a{i} [" + ", ".join([f"*a{i - 1}"] * 10) + "]"
        for i in range(1, levels)
    ]
    return "\n".join([*lines, last]) + "\n"


@pytest.mark.parametrize(
    "text",
    [
        _alias_bomb(8, "boards_dir: *a7"),
        _alias_bomb(8, "sources: {s: *a7}"),
        _merge_chain(2000),
        "a: &a [*a]\n",
        "a: &a {b: *a}\n",
    ],
    ids=["a bomb", "a bomb in a section", "a long merge chain", "loop", "map loop"],
)
def test_aliases_that_expand_past_the_bounds_are_refused(text: str) -> None:
    tracemalloc.start()
    with pytest.raises(yaml.MarkedYAMLError) as caught:
        yaml.load(text, Loader=UniqueKeyLoader)  # noqa: S506 — BoardLoader, a safe loader
    _current, peak = tracemalloc.get_traced_memory()
    tracemalloc.stop()

    assert peak < 20_000_000
    assert len(str(caught.value)) < 1000


def test_ordinary_anchors_and_merge_keys_still_load() -> None:
    text = _merge_chain(20) + "b: {<<: [{x: 1}, {y: 2}], z: 3}\n"
    loaded = yaml.load(text, Loader=UniqueKeyLoader)  # noqa: S506 — BoardLoader, a safe loader
    assert loaded["k"] == 1
    assert loaded["b"] == {"x": 1, "y": 2, "z": 3}
    shared = "a: &a [1, 2]\n" + "".join(f"k{i}: *a\n" for i in range(1000))
    assert yaml.load(shared, Loader=UniqueKeyLoader)["k999"] == [1, 2]  # noqa: S506 — BoardLoader, a safe loader
    # Only what aliases add is bounded: a long document without them is not.
    wide = "rows: [" + ", ".join(["1"] * 200_000) + "]\n"
    assert len(yaml.load(wide, Loader=UniqueKeyLoader)["rows"]) == 200_000  # noqa: S506 — BoardLoader, a safe loader


def _shared_list(levels: int) -> list[object]:
    value: list[object] = ["x"] * 10
    for _ in range(levels):
        value = [value] * 10
    return value


def _project_value(
    monkeypatch: pytest.MonkeyPatch,
    key: str,
    value: object,
    read: Callable[[FilesystemProject], object],
) -> None:
    monkeypatch.setattr(
        config, "_load_dbt_charts_yml", lambda _project: ("f", {key: value})
    )
    read(FilesystemProject(Path.cwd()))


@pytest.mark.parametrize(
    "echo",
    [
        lambda _m, v: read_locked_schema_version({"locked_schema_version": v}, "f"),
        lambda _m, v: parse_source_config({"type": v}),
        lambda _m, v: parse_source_config({("k" * 100_000,): 1}),
        lambda _m, v: parse_source_config(
            {"type": "csv", "files": {"1" * 100_000: "a.csv"}}
        ),
        lambda _m, v: config.resolve_max_query_duration_seconds(
            {"max_query_duration_seconds": v}
        ),
        lambda m, v: _project_value(
            m, "warnings", {"ignore": [v]}, config.get_project_warnings_ignore
        ),
        lambda m, v: _project_value(m, "public_url", v, config.get_export_config),
    ],
    ids=[
        "locked_schema_version",
        "source type",
        "non-string key",
        "file table name",
        "max_query_duration_seconds",
        "warnings.ignore",
        "public_url",
    ],
)
def test_a_refused_value_is_echoed_short(
    monkeypatch: pytest.MonkeyPatch,
    echo: Callable[[pytest.MonkeyPatch, object], object],
) -> None:
    with pytest.raises((CompilationError, ValueError, TypeError)) as caught:
        echo(monkeypatch, _shared_list(6))

    assert len(str(caught.value)) < 2000


@pytest.mark.parametrize(
    "text",
    [
        "a: !!bool nope\n",
        'a: !!int ""\n',
        "a: !!timestamp x\n",
        "a: !!timestamp {=: x}\n",
        'a: !!float ""\n',
        "a: 2024-99-99\n",
        f"a: {'9' * 5000}\n",
    ],
)
def test_a_value_its_tag_cannot_read_is_a_yaml_error(text: str) -> None:
    with pytest.raises(yaml.MarkedYAMLError):
        yaml.load(text, Loader=UniqueKeyLoader)  # noqa: S506 — BoardLoader, a safe loader


def _scalar_bomb(size: int, copies: int) -> str:
    """One *size*-character scalar repeated about *copies* times by aliases, well
    under the value bound."""
    fan = ", ".join(["*s"] * 100)
    lists = ", ".join(["*l"] * (copies // 100))
    return f"title: t\ns: &s '{'x' * size}'\nl: &l [{fan}]\nm: [{lists}]\n"


def test_aliases_that_repeat_too_much_text_are_refused() -> None:
    tracemalloc.start()
    started = time.monotonic()
    with pytest.raises(yaml.MarkedYAMLError, match="characters"):
        yaml.load(_scalar_bomb(5000, 45_000), Loader=UniqueKeyLoader)  # noqa: S506 — BoardLoader, a safe loader
    elapsed = time.monotonic() - started
    _current, peak = tracemalloc.get_traced_memory()
    tracemalloc.stop()

    assert elapsed < 5
    assert peak < 20_000_000


def test_aliased_text_under_the_bound_still_loads() -> None:
    loaded = yaml.load(_scalar_bomb(5000, 1000), Loader=UniqueKeyLoader)  # noqa: S506 — BoardLoader, a safe loader
    assert len(loaded["m"]) == 10


def test_the_engine_is_not_handed_text_past_the_loader_bounds(
    tmp_path: Path,
) -> None:
    """The engine reads YAML with its own reader, so the loader's bounds are
    applied to what it is handed."""
    (tmp_path / "dbt_charts.yml").write_text("")
    (tmp_path / "charts").mkdir()
    (tmp_path / "charts" / "bomb.yml").write_text(_scalar_bomb(5000, 45_000))
    path = FilesystemProject(tmp_path).path("charts/bomb.yml")

    with pytest.raises(_engine.CompileError, match="characters"):
        engine_compile(path)
    with pytest.raises(_engine.CompileError, match="characters"):
        engine_compile(path, content=_scalar_bomb(5000, 45_000))
    with pytest.raises(_engine.CompileError, match="characters"):
        engine_compile_layered(
            "charts/b.yml",
            "extends: base.yml\n",
            {"charts/base.yml": _scalar_bomb(5000, 45_000)},
        )
