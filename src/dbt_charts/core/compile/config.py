"""Compilation configuration module.

Stage: COMPILE
Purpose: Provide default values and configuration for compilation.

Entry Points:
    - get_config() -> Config
    - load_config(project) -> Config
    - reset_config() -> None

Configuration is loaded from the defaults stack and accessed via dot notation:
    config = get_config()
    config.execution.max_workers
    config.server.port

Runtime defaults are assembled from:
    - core/defaults/default_config.yml (engine knobs)
    - core/defaults/palettes/<family>/*.yml (color palettes)

YAML is the single source of truth — no Python dataclass defaults.

Presentation (style, board width) belongs in the Board cascade via
charts/meta.yml — NOT in dbt_charts.yml. Any stray ``style:`` key in
``dbt_charts.yml`` raises a pydantic ValidationError (``Extra inputs are not
permitted``).

Project-wide theme defaults live in ``charts/meta.yml: extends: <theme>``,
not in ``dbt_charts.yml``. Unknown top-level keys in ``dbt_charts.yml`` raise a
pydantic ValidationError (``Extra inputs are not permitted``).
"""

from __future__ import annotations

import os
from collections.abc import Iterator, Mapping
from dataclasses import dataclass
from datetime import timedelta
from functools import cache, reduce
from pathlib import Path  # noqa: TID251 — reads package-shipped default/theme YAML
from types import MappingProxyType
from typing import TYPE_CHECKING, Any, NamedTuple, TypeGuard, get_args

import yaml
from importlib_resources import files
from platformdirs import user_cache_dir
from pydantic import ValidationError

from dbt_charts.core.compile.errors import CompilationError
from dbt_charts.core.compile.models.config import (
    Config,
    ConfigNode,
    ExecutionConfig,
    InspectorConfig,
    LakeComputeExecutionConfig,
    ProjectCacheConfig,
    RenderingConfig,
    ServerConfig,
    as_plain_mapping,
    is_mapping_like,
)
from dbt_charts.core.compile.models.primitives import HtmlPolicy
from dbt_charts.core.compile.models.schema_names import ThemeName, built_in_theme_stems
from dbt_charts.core.compile.models.source import (
    VALID_SOURCE_TYPES,
    parse_source_config,
    reject_credential_literals,
)
from dbt_charts.core.compile.sources.dbt_jinja import (
    nothing_to_render,
    render_dbt_jinja_in_dict,
)
from dbt_charts.core.diagnostics.codes_compile import (
    ERR_CONFIG_KEY_MOVED,
    ERR_PROJECT_CONFIG_SCHEMA,
    ERR_SOURCE_CONFIG_INVALID,
)
from dbt_charts.core.diagnostics.codes_serve import ERR_INVALID_DEFAULT_THEME
from dbt_charts.core.diagnostics.hints import CHART_RENDERING_SUCCESSORS
from dbt_charts.core.diagnostics.suppression import validate_suppression_codes
from dbt_charts.core.utils import UniqueKeyLoader, deep_merge_dict

if TYPE_CHECKING:
    from importlib_resources.abc import Traversable

    from dbt_charts.cli.filesystem_project import FilesystemProject
    from dbt_charts.core.compile.models.style.theme import Style
    from dbt_charts.core.project import Project

# ============================================================================
# GLOBAL CONFIGURATION
# ============================================================================

_config: Config | None = None
# The shipped cascade root, memoized: `_load_defaults()` reads every palette
# file, and shipped_cache_root() is called per query normalization.
# Deliberately NOT cleared by reset_config(), unlike every other memo in this
# module: those cache project-derived state, which reset_config() exists to
# drop, whereas this is read from the packaged defaults stack and cannot change
# within a process. Clearing it would only re-read the same files.
_shipped_cache_root: ProjectCacheConfig | None = None
_defaults_dir = files("dbt_charts.core").joinpath("defaults")
_default_config_path = _defaults_dir.joinpath("default_config.yml")
_built_in_unified_theme_dir = _defaults_dir.joinpath("themes")
_palettes_dir = _defaults_dir.joinpath("palettes")

# Per-module default YAML files colocated with their consumers.
# Each file contributes one or more top-level config namespaces.
# Add a path here when a new module ships its own defaults.
_core_dir = files("dbt_charts.core")
_MODULE_DEFAULT_PATHS = [
    _core_dir / "inspect" / "defaults.yml",
    _core_dir / "render" / "geo_defaults.yml",
    _core_dir / "render" / "terminal_defaults.yml",
]

# Theme cache (avoid repeated resolution of inheritance)
_compiled_theme_cache: dict[str, Any] = {}  # str -> Style

# Shipped built-in default theme name. Immutable — never patched at runtime.
# Project-wide overrides live in charts/meta.yml: extends: <name>.
# The VS Code inspector flips the theme per-session via DCT_DEFAULT_THEME env var,
# read at call time by get_default_theme_name() without any global mutation.
SHIPPED_DEFAULT_THEME_NAME: str = "clarity"


def _load_yaml_data(path: Traversable) -> Any:
    """Load YAML as plain Python containers from a Traversable."""
    result = yaml.load(path.read_text(encoding="utf-8"), Loader=UniqueKeyLoader)
    return {} if result is None else result


def _as_mapping(value: Any, context: str) -> dict[str, Any]:
    """Normalize mapping-like content into a plain dict."""
    if is_mapping_like(value):
        return as_plain_mapping(value)
    raise TypeError(f"{context} must decode to a mapping")


def _load_dbt_charts_yml(project: Project) -> tuple[str, dict[str, Any]]:
    # tach-ignore(pre-existing compile->project coupling — accepted debt)
    from dbt_charts.core.project import PROJECT_CONFIG_NAME

    doc = project.config_document()
    if doc is None:
        return PROJECT_CONFIG_NAME, {}
    name, parsed = doc
    return name, _as_mapping({} if parsed is None else parsed, name)


def _dbt_charts_yml_mapping_section(
    project: Project, key: str
) -> tuple[str, dict[str, Any] | None]:
    filename, file_data = _load_dbt_charts_yml(project)
    value = file_data.get(key)
    if value is None:
        return filename, None
    return filename, _as_mapping(value, f"{filename} {key} section")


def _dbt_charts_yml_string_value(project: Project, key: str) -> str | None:
    filename, file_data = _load_dbt_charts_yml(project)
    if key not in file_data:
        return None
    value = file_data[key]
    if not isinstance(value, str):
        raise TypeError(
            f"{filename}: {key} must be a string, got {type(value).__name__}: {value!r}"
        )
    return value


def _load_defaults() -> dict[str, Any]:
    """Assemble the built-in defaults stack (no project YAML)."""
    data = _load_yaml_data(_default_config_path)
    for module_path in _MODULE_DEFAULT_PATHS:
        data = deep_merge_dict(data, _load_yaml_data(module_path))
    return data


def get_config() -> Config:
    """Get the current config.

    Loads the defaults stack on first call. In a project context, call
    load_config(project) first to merge project-level dbt_charts.yml.

    Returns:
        Config with typed configuration values
    """
    global _config

    if _config is None:
        _config = Config.model_validate(_load_defaults())

    return _config


_YamlValue = Any  # type-state: explicit_any — parsed YAML values are heterogeneous by construction
_YamlTree = Mapping[str, _YamlValue]


def _leaf_paths(node: _YamlTree, prefix: str = "") -> Iterator[tuple[str, _YamlValue]]:
    for key, value in node.items():
        if isinstance(value, Mapping) and value:
            yield from _leaf_paths(value, f"{prefix}{key}.")
        else:
            yield f"{prefix}{key}", value


def _moved_key_error(key: str, replacement: str) -> CompilationError:
    return CompilationError.from_code(
        ERR_CONFIG_KEY_MOVED, key=key, replacement=replacement
    )


def _reject_moved_keys(project_data: _YamlTree, filename: str) -> None:
    """Raise for a project key whose value moved out of ``dbt_charts.yml``.

    The retired ``chart_rendering`` section no longer exists in the config
    model, so a project that still sets it is told where each key went.
    """
    if "vega" in project_data:
        raise _moved_key_error(
            "vega",
            "Chart styling is theme-owned; set the matching fields under "
            "`style:` in charts/meta.yml.",
        )
    section = project_data.get("chart_rendering")
    if not isinstance(section, Mapping):
        return
    for path, value in _leaf_paths(section):
        if path not in CHART_RENDERING_SUCCESSORS:
            continue
        successor = CHART_RENDERING_SUCCESSORS[path]
        if successor is None:
            raise _moved_key_error(
                f"chart_rendering.{path}",
                "engine constant, not configurable; delete the key.",
            )
        snippet = reduce(
            lambda inner, part: {part: inner}, reversed(successor.split(".")), value
        )
        home = "charts/meta.yml" if successor.startswith("style.") else filename
        raise _moved_key_error(
            f"chart_rendering.{path}",
            f"set `{successor}` in {home} instead:\n"
            + yaml.safe_dump(snippet, default_flow_style=False),
        )


def load_config(project: Project) -> Config:
    """Load and validate project config from dbt_charts.yml.

    Merges the defaults stack with the project's dbt_charts.yml. Any unknown
    top-level key in dbt_charts.yml (e.g. ``style:``, ``board:``, ``theme:``)
    raises a pydantic ValidationError; presentation and theme defaults belong
    in charts/meta.yml.

    Args:
        project: Project whose dbt_charts.yml to read.

    Returns:
        Config validated from the merged defaults + project YAML.

    Raises:
        pydantic.ValidationError: Unknown key in dbt_charts.yml, or invalid value.
    """
    global _config, _compiled_theme_cache
    from dbt_charts.core.compile.resolve.style.board import clear_resolve_style_cache

    data = _load_defaults()
    filename, project_data = _load_dbt_charts_yml(project)
    if project_data:
        _reject_moved_keys(project_data, filename)
        data = deep_merge_dict(data, project_data)

    config = Config.model_validate(data)
    _config = config
    _compiled_theme_cache = {}
    clear_resolve_style_cache()
    return config


def reset_config() -> None:
    """Reset configuration to reload from YAML."""
    global _config, _compiled_theme_cache
    from dbt_charts.core.compile.resolve.style.board import clear_resolve_style_cache

    _config = None
    _compiled_theme_cache = {}
    clear_resolve_style_cache()


def get_inspector_config() -> InspectorConfig:
    """Narrow getter — inspector / directory-tree config."""
    return get_config().inspector


def get_terminal_config() -> ConfigNode:
    """Narrow getter — terminal rendering defaults."""
    return get_config().terminal


def get_rendering_config() -> RenderingConfig:
    """Narrow getter — export/output rendering config."""
    return get_config().rendering


def get_execution_config() -> ExecutionConfig:
    """Narrow getter — query execution config (e.g. max_workers)."""
    return get_config().execution


def get_lakecompute_config() -> LakeComputeExecutionConfig:
    """Narrow getter — lake compute endpoint defaults."""
    return get_config().execution.lakecompute


@dataclass(frozen=True)
class ExportConfig:
    """Export settings slice of the project config."""

    public_url: str


def get_export_config(project: Project | None = None) -> ExportConfig:
    """Narrow getter — export settings (public_url for origin-absolute links).

    When *project* is provided, reads ``public_url`` from the project's
    ``dbt_charts.yml`` if present; otherwise falls back to the global default
    (empty string, meaning root-relative links).
    """
    if project is not None:
        project_value = _dbt_charts_yml_string_value(project, "public_url")
        if project_value is not None:
            return ExportConfig(public_url=project_value.rstrip("/"))
    return ExportConfig(public_url=get_config().public_url.rstrip("/"))


def resolve_max_workers(explicit: int | None) -> int:
    """Resolve the query-parallelism width: explicit arg → DCT_MAX_WORKERS → config.

    Single source of truth for both the render-time worker pool and the
    per-source connection pool, so the two never disagree on width.
    """
    if explicit is not None:
        return explicit
    env_val = os.getenv("DCT_MAX_WORKERS")  # noqa: TID251 — DCT_MAX_WORKERS knob
    if env_val is not None:
        return int(env_val)
    return get_execution_config().max_workers


# Derived from HtmlPolicy's Literal declaration — declaration order is the
# canonical ordering (most to least restrictive). Never hand-state this tuple.
_HTML_POLICY_ORDER: tuple[str, ...] = get_args(HtmlPolicy)


def _is_html_policy(val: str) -> TypeGuard[HtmlPolicy]:
    return val in _HTML_POLICY_ORDER


class HtmlPolicyCeiling(NamedTuple):
    """Resolved html_policy ceiling with its attribution source.

    ``source`` is the human-readable name for the ``{ceiling_source}`` slot in
    WARN-HTML-POLICY-CAPPED — e.g. ``"DCT_HTML_POLICY_CEILING env var"`` or
    ``"project config"``.  Keeping attribution inside the resolver means
    compiler.py never independently reads the env var.
    """

    value: HtmlPolicy
    source: str


def html_policy_pin() -> HtmlPolicy | None:
    """The tier ``DCT_HTML_POLICY_CEILING`` pins, or None when the host pins none.

    Raises:
        ValueError: If DCT_HTML_POLICY_CEILING is set to an unrecognized value.
    """
    env_val = os.getenv("DCT_HTML_POLICY_CEILING")  # noqa: TID251 — DCT_HTML_POLICY_CEILING knob
    if env_val is None or _is_html_policy(env_val):
        return env_val
    raise ValueError(
        f"DCT_HTML_POLICY_CEILING={env_val!r} is not a valid html_policy_ceiling tier; "
        f"expected one of {_HTML_POLICY_ORDER}"
    )


def resolve_html_policy_ceiling() -> HtmlPolicyCeiling:
    """Resolve the html_policy ceiling: DCT_HTML_POLICY_CEILING env var → project config.

    The ceiling is the maximum html_policy tier any board in this deployment may
    use.  Cloud hard-pins DCT_HTML_POLICY_CEILING=safe-subset; local development
    has no env var and the default_config.yml ships trusted-raw (no ceiling).

    Returns:
        HtmlPolicyCeiling with the resolved tier and its attribution source.

    Raises:
        ValueError: If DCT_HTML_POLICY_CEILING is set to an unrecognized value.
    """
    pinned = html_policy_pin()
    if pinned is None:
        return HtmlPolicyCeiling(get_config().html_policy_ceiling, "project config")
    return HtmlPolicyCeiling(pinned, "DCT_HTML_POLICY_CEILING env var")


def cap_html_policy(policy: HtmlPolicy, ceiling: HtmlPolicy) -> HtmlPolicy:
    """Return the lesser of policy and ceiling using the policy tier ordering.

    Args:
        policy: The board's requested html_policy tier.
        ceiling: The deployment/project ceiling tier.

    Returns:
        The capped policy — whichever of policy or ceiling is more restrictive.
    """
    capped = _HTML_POLICY_ORDER[
        min(_HTML_POLICY_ORDER.index(policy), _HTML_POLICY_ORDER.index(ceiling))
    ]
    if not _is_html_policy(capped):
        raise AssertionError(f"cap_html_policy: {capped!r} is not a valid HtmlPolicy")
    return capped


def resolve_max_query_duration_seconds(source_config: Mapping[str, Any] | None) -> int:
    """Resolve the per-query duration cap: per-source override → global config default.

    ``source_config`` is the raw dumped source dict (typed field or passthrough
    key alike — both surface the same way in the dict), so this
    works uniformly whether the warehouse has a typed
    ``max_query_duration_seconds`` field or not.

    Raises:
        ValueError: If the per-source override is not a positive integer.
    """
    if source_config is not None:
        raw = source_config.get("max_query_duration_seconds")
        if raw is not None:
            try:
                val = int(raw)
            except (TypeError, ValueError) as exc:
                raise ValueError(
                    f"max_query_duration_seconds must be a positive integer, got {raw!r}"
                ) from exc
            if val <= 0:
                raise ValueError(f"max_query_duration_seconds must be > 0, got {val!r}")
            return val
    return get_execution_config().max_query_duration_seconds


def _resolve_positive_int_env_ceiling(env_name: str) -> int | None:
    """Resolve a positive-integer deployment ceiling env var, if set.

    ``None`` means no ceiling (local development default) — callers skip the
    ``min()`` clamp entirely in that case rather than treating it as unbounded.
    A non-positive or non-integer value would silently zero out (or worse,
    negate) every render's row/byte budget, so it is rejected here rather
    than handed to ``min()`` as a legitimate ceiling.

    Raises:
        ValueError: If the env var is set but not a positive integer.
    """
    env_val = os.getenv(env_name)  # noqa: TID251 — deployment ceiling knob
    if env_val is None:
        return None
    try:
        val = int(env_val)
    except ValueError as exc:
        raise ValueError(f"{env_name}={env_val!r} is not a valid integer") from exc
    if val <= 0:
        raise ValueError(f"{env_name}={env_val!r} must be a positive integer")
    return val


def resolve_max_rows_ceiling() -> int | None:
    """Resolve the DCT_MAX_ROWS_CEILING deployment ceiling, if set.

    Raises:
        ValueError: If DCT_MAX_ROWS_CEILING is set to a non-positive or
            non-integer value.
    """
    return _resolve_positive_int_env_ceiling("DCT_MAX_ROWS_CEILING")


def resolve_max_result_bytes_ceiling() -> int | None:
    """Resolve the DCT_MAX_RESULT_BYTES_CEILING deployment ceiling, if set.

    Raises:
        ValueError: If DCT_MAX_RESULT_BYTES_CEILING is set to a non-positive
            or non-integer value.
    """
    return _resolve_positive_int_env_ceiling("DCT_MAX_RESULT_BYTES_CEILING")


def resolve_max_rows() -> int:
    """Resolve the effective max_rows: project config, clamped to the
    deployment ceiling (DCT_MAX_ROWS_CEILING) if one is set.

    A project's own dbt_charts.yml can never raise the value above the
    deployment ceiling — only the ceiling or a tighter config value wins.
    """
    ceiling = resolve_max_rows_ceiling()
    config_value = get_execution_config().max_rows
    return config_value if ceiling is None else min(config_value, ceiling)


def resolve_max_result_bytes() -> int:
    """Resolve the effective max_result_bytes: project config, clamped to the
    deployment ceiling (DCT_MAX_RESULT_BYTES_CEILING) if one is set.

    A project's own dbt_charts.yml can never raise the value above the
    deployment ceiling — only the ceiling or a tighter config value wins.
    """
    ceiling = resolve_max_result_bytes_ceiling()
    config_value = get_execution_config().max_result_bytes
    return config_value if ceiling is None else min(config_value, ceiling)


def resolve_max_template_output_bytes_ceiling() -> int | None:
    """Resolve the DCT_MAX_TEMPLATE_OUTPUT_BYTES_CEILING deployment ceiling,
    if set.

    Raises:
        ValueError: If DCT_MAX_TEMPLATE_OUTPUT_BYTES_CEILING is set to a
            non-positive or non-integer value.
    """
    return _resolve_positive_int_env_ceiling("DCT_MAX_TEMPLATE_OUTPUT_BYTES_CEILING")


def resolve_max_template_output_bytes() -> int:
    """Resolve the effective max_template_output_bytes: project config,
    clamped to the deployment ceiling (DCT_MAX_TEMPLATE_OUTPUT_BYTES_CEILING)
    if one is set.

    A project's own dbt_charts.yml can never raise the value above the
    deployment ceiling — only the ceiling or a tighter config value wins.
    """
    ceiling = resolve_max_template_output_bytes_ceiling()
    config_value = get_execution_config().max_template_output_bytes
    return config_value if ceiling is None else min(config_value, ceiling)


def resolve_file_source_max_bytes_ceiling() -> int | None:
    """Resolve the DCT_FILE_SOURCE_MAX_BYTES_CEILING deployment ceiling, if set.

    Raises:
        ValueError: If DCT_FILE_SOURCE_MAX_BYTES_CEILING is set to a
            non-positive or non-integer value.
    """
    return _resolve_positive_int_env_ceiling("DCT_FILE_SOURCE_MAX_BYTES_CEILING")


def resolve_file_source_max_tables_ceiling() -> int | None:
    """Resolve the DCT_FILE_SOURCE_MAX_TABLES_CEILING deployment ceiling, if set.

    Raises:
        ValueError: If DCT_FILE_SOURCE_MAX_TABLES_CEILING is set to a
            non-positive or non-integer value.
    """
    return _resolve_positive_int_env_ceiling("DCT_FILE_SOURCE_MAX_TABLES_CEILING")


def resolve_file_source_max_bytes() -> int:
    """Resolve the effective file_source_max_bytes: project config, clamped to
    the deployment ceiling (DCT_FILE_SOURCE_MAX_BYTES_CEILING) if one is set.

    A project's own dbt_charts.yml can never raise the value above the
    deployment ceiling — only the ceiling or a tighter config value wins.
    """
    ceiling = resolve_file_source_max_bytes_ceiling()
    config_value = get_execution_config().file_source_max_bytes
    return config_value if ceiling is None else min(config_value, ceiling)


def resolve_file_source_max_tables() -> int:
    """Resolve the effective file_source_max_tables: project config, clamped to
    the deployment ceiling (DCT_FILE_SOURCE_MAX_TABLES_CEILING) if one is set.

    A project's own dbt_charts.yml can never raise the value above the
    deployment ceiling — only the ceiling or a tighter config value wins.
    """
    ceiling = resolve_file_source_max_tables_ceiling()
    config_value = get_execution_config().file_source_max_tables
    return config_value if ceiling is None else min(config_value, ceiling)


# How long an entry may sit in the per-user cache file. Nobody chose that file's
# location, so warehouse data must not accumulate in it without bound.
DEFAULT_CACHE_MAX_AGE = timedelta(days=7)


def default_cache_path() -> Path:
    """The per-user query-result cache file, shared by every project.

    One file serves every project and every git worktree of a project: the
    cache key carries the source identity, so entries never cross sources, and
    worktrees running identical SQL share hits. It sits in the per-user cache
    directory under dbt's ``com.getdbt`` namespace, beside the warehouse drivers
    — ``user_cache_dir()`` takes no application name for the same reason as
    ``driver_cache_path``.

    Example, on macOS::

        ~/Library/Caches/com.getdbt/charts/query-cache.duckdb
    """
    return Path(user_cache_dir()) / "com.getdbt" / "charts" / "query-cache.duckdb"


@dataclass(frozen=True)
class CacheBoot:
    """Resolved boot-time decision: whether/where to open the result cache.

    ``path`` is None only when not ``enabled``. ``max_age`` is set only for the
    per-user default file: entries older than it are deleted when the file is
    opened. A file the user named is theirs to manage and is never pruned.
    """

    enabled: bool
    path: Path | None
    max_age: timedelta | None = None


def resolve_cache_boot(
    project: FilesystemProject,
    *,
    no_cache: bool = False,
    cache_path: Path | None = None,
) -> CacheBoot:
    """Resolve the boot-time result-cache decision: flag > env > project config.

    ``no_cache`` is the only kill switch: the project's ``cache: false`` sets
    the *cascade* default to off, and a source/board/query below it can still
    opt back in (``cache: 1h``), so the store is provisioned either way — the
    per-query policy, resolved at compile time, decides what actually gets
    written. ``cache_path`` (``--cache``, whose ``DCT_CACHE_PATH`` env backing
    is handled upstream by the CLI's ``envvar=`` binding) wins over config.
    Otherwise the project's ``cache:`` block picks the location: a configured
    ``path`` opens that file (created if absent, resolved relative to the
    project root); no path opens the per-user file (``default_cache_path``).

    ``CacheBoot.path`` is always returned absolute and symlink-resolved.

    Reads only the ``cache:`` section of ``dbt_charts.yml`` (like
    ``get_project_server_config``'s narrow ``server:`` read) rather than the
    whole file through ``load_config`` — dbt_charts.yml also serves as a
    lightweight project marker in tests/examples, so unrelated top-level keys
    must not make cache resolution (and therefore server boot) fail.
    """
    if no_cache:
        return CacheBoot(enabled=False, path=None)
    if cache_path is not None:
        return CacheBoot(enabled=True, path=cache_path.resolve())

    project_cache = get_project_cache_root(project)
    if not project_cache.path:
        return CacheBoot(
            enabled=True,
            path=default_cache_path().resolve(),
            max_age=DEFAULT_CACHE_MAX_AGE,
        )
    candidate = Path(project_cache.path)
    resolved_path = candidate if candidate.is_absolute() else project.root / candidate
    return CacheBoot(enabled=True, path=resolved_path.resolve())


def get_project_cache_root(project: Project) -> ProjectCacheConfig:
    """Read the project's ``cache:`` block — the root of the cascade.

    Narrow read, like ``get_project_server_config``'s ``server:`` one: the whole
    file through ``load_config`` would make an unrelated top-level key fail
    every compile, and dbt_charts.yml doubles as a lightweight project marker.

    This is the *only* way a project's root reaches the cascade. It is threaded
    down to ``normalize_query`` (via ``Project.cache``) rather than installed in
    the process global that ``load_config`` writes: ``_config`` is per-process
    and one Cloud worker serves many orgs, so a global root leaks one project's
    policy into another's compile.
    """
    data = _load_defaults()
    _, file_data = _load_dbt_charts_yml(project)
    if "cache" in file_data:
        data = deep_merge_dict(data, {"cache": file_data["cache"]})
    return Config.model_validate(data).cache


def shipped_cache_root() -> ProjectCacheConfig:
    """The cascade root for a compile with no project attached.

    A board compiled from text (tests, the playground) has no dbt_charts.yml to
    read, and the shipped ``cache:`` in ``defaults/default_config.yml`` is the
    documented answer for that case. Read from the defaults stack rather than
    ``get_config()`` so it cannot pick up a ``load_config`` mutation — that
    global is exactly what ``get_project_cache_root`` exists to bypass.
    """
    global _shipped_cache_root

    if _shipped_cache_root is None:
        _shipped_cache_root = Config.model_validate(_load_defaults()).cache
    return _shipped_cache_root


@cache
def _shipped_server_config() -> ServerConfig:
    """The ``server:`` defaults the package ships: the same for every caller."""
    return Config.model_validate(_load_defaults()).server


def get_project_server_config(project: Project) -> ServerConfig:
    """Read project-level ``server:`` config from dbt_charts.yml/yaml.

    Only the ``server:`` section is validated here. dbt_charts.yml is also used
    as a lightweight project marker in tests and examples, so unrelated top-level
    keys must not make serve startup fail.
    """
    # The shipped defaults, not `get_config()`: `load_config` keeps the last
    # project's `server:` section there, which another project must not inherit.
    base = _shipped_server_config().to_plain_dict(exclude_none=False)
    _, server_section = _dbt_charts_yml_mapping_section(project, "server")
    if server_section is None:
        return ServerConfig.model_validate(base)
    return ServerConfig.model_validate(deep_merge_dict(base, server_section))


@dataclass(frozen=True)
class NavOrder:
    """One folder's ``server.nav_order`` entry, with the dbt_charts.yml line of
    the folder key and of each name, so an error points at what is wrong."""

    file: str
    folder: str
    line: int
    names: tuple[str, ...]
    lines: tuple[int, ...]

    def error(self, line: int, reason: str) -> CompilationError:
        from dbt_charts.core.diagnostics.codes_compile import ERR_NAV_ORDER_INVALID

        return CompilationError.from_code(
            ERR_NAV_ORDER_INVALID,
            file=self.file,
            line=line,
            folder=self.folder,
            reason=reason,
        )


def get_project_nav_order(project: Project) -> dict[str, NavOrder]:
    """``server.nav_order`` from dbt_charts.yml, keyed by folder."""
    from dbt_charts.core.compile.authoring.paths import join_path
    from dbt_charts.core.compile.parse.source_map import build_source_index

    order = get_project_server_config(project).nav_order
    if not order:
        return {}
    filename, _ = _load_dbt_charts_yml(project)
    ranges = build_source_index(project.read_text(filename), filename).source_map

    def line(*path: str | int) -> int:
        # A key a YAML merge (`<<: *anchor`) brought in has no source position
        # of its own; it reports at the nearest written ancestor.
        segments = ["server", "nav_order", *path]
        while segments and join_path(segments) not in ranges:
            segments.pop()
        if not segments:
            return 1  # the whole of `server:` came from a merge: name the file
        return ranges[join_path(segments)].start_line

    return {
        folder: NavOrder(
            filename,
            folder,
            line(folder),
            tuple(names),
            tuple(line(folder, i) for i in range(len(names))),
        )
        for folder, names in order.items()
    }


def get_project_markdown_metadata_table(project: Project) -> bool:
    """Return whether the project has the markdown_metadata_table flag enabled."""
    return get_project_server_config(project).markdown_metadata_table


@cache
def list_built_in_theme_fragments() -> list[str]:
    """Sorted stems of every shipped theme file, private fragments included."""
    return built_in_theme_stems(_built_in_unified_theme_dir)


def list_built_in_themes() -> list[str]:
    """Sorted names a board may take as `theme:`/`extends:` or as the default theme.

    Excludes `_`-prefixed fragments: `_base` binds no axis, tick, grid or root-font
    color and leaves them to the themes that extend it.
    """
    return [n for n in list_built_in_theme_fragments() if not n.startswith("_")]


def user_facing_theme_names() -> list[str]:
    """Built-in theme names offered to authors as `theme:` completions.

    The single canonical theme listing — the playground `/api/themes`
    endpoint, LSP hints, and the Cloud design panel's theme picker all read
    this instead of each filtering list_built_in_themes() on their own. (The
    VS Code/engine-shipped JSON Schema's `theme`/`extends` enum arms arrive
    separately, via the SchemaSugar marker on AuthoredBoardInput in
    authored.py — not through this function.) Backed by the ThemeName
    Literal (private `_base`, diagnostic-only and hidden themes already excluded),
    not a second hand-maintained filter.
    """
    return sorted(get_args(ThemeName))


NO_REBINDS: Mapping[str, str] = MappingProxyType({})


def _with_rebinds(
    style: Style, palettes: Mapping[str, str], roles: Mapping[str, str]
) -> Style:
    # _base seeds both maps for every built-in theme.
    assert style.palettes is not None and style.roles is not None
    return style.model_copy(
        update={
            "palettes": {**style.palettes, **palettes},
            "roles": {**style.roles, **roles},
        }
    )


def _resolve_theme_tokens(style: Style) -> Style:
    from dbt_charts.core.compile.resolve.style.tokens import (
        _resolve_color_tokens,
        expand_palette_refs,
    )

    style = _resolve_color_tokens(style, keep_self_tokens=True)
    # Roles are resolvable only now that `style.palettes` is final; expanding
    # here keeps every downstream consumer seeing plain stop lists.
    return expand_palette_refs(style, path="style")


def _require_theme_role_addresses(role_rebinds: Mapping[str, str]) -> None:
    """Refuse a role bound to ``single_series[N]``: that slot is a chart-level
    ink, still unresolved while the theme loads its roles."""
    from dbt_charts.core.compile.errors import CompilationError
    from dbt_charts.core.diagnostics.codes_compile import ERR_COLOR_TOKEN

    for name, address in role_rebinds.items():
        if address.startswith("single_series["):
            raise CompilationError.from_code(
                ERR_COLOR_TOKEN,
                scope=f"style.roles.{name} ({address})",
                reason=(
                    f"{address!r} is a chart-level token and cannot be bound in "
                    "a theme role; bind a palette address such as category[N], "
                    "chrome[N], diverge[N], info[N], negative[N], positive[N], "
                    "sequence[N] or warning[N]"
                ),
            )


def _require_role_families(palette_rebinds: Mapping[str, str]) -> None:
    """Refuse a rebind that binds a role to a palette of the wrong family.

    Checked for every theme alike, before the theme loads, so no theme accepts
    a binding another refuses.
    """
    from dbt_charts.core.compile.errors import CompilationError
    from dbt_charts.core.compile.resolve.style.palette import (
        FILL_CATEGORY,
        _get_index,
    )
    from dbt_charts.core.diagnostics.codes_compile import ERR_PALETTE_REBIND_UNSATISFIED

    # The theme reads `category` as an ordered categorical stop list, `sequence`
    # and `diverge` as continuous ramps; a chart patterned by `fill_category`
    # draws its series from a pattern palette.
    role_family = {
        "category": "categorical",
        "sequence": "sequential",
        "diverge": "diverging",
        FILL_CATEGORY: "pattern",
    }
    index = _get_index()
    for role, bound in palette_rebinds.items():
        required = role_family.get(role)
        family = index[bound.partition(".")[0]]["family"]
        if required is not None and family != required:
            raise CompilationError.from_code(
                ERR_PALETTE_REBIND_UNSATISFIED,
                field_path=f"style.palettes.{role}",
                bound=bound,
                family=family,
                required=required,
            )


def get_theme_style(
    theme_name: str | None = None,
    palette_rebinds: Mapping[str, str] = NO_REBINDS,
    role_rebinds: Mapping[str, str] = NO_REBINDS,
) -> Any:  # type-state: explicit_any — Style types `.palettes`/`.roles` as `| None`; callers index them
    """Load a built-in theme as a fully-resolved Style via the resolution engine.

    Folds the theme's extends chain via resolve_built_in_theme, sharing the
    same merge_patches core as board compilation so theme YAML is processed
    identically to board extends fragments.

    Palette tokens are resolved to hex once at load time. Theme-self tokens
    (``theme.background``) stay in place until ``resolve_style`` has merged
    any layer or board canvas; read knockout leaves from a resolved style,
    not from this base.

    Role tokens resolve against ``style.palettes`` and ``style.roles`` as they
    stand at that moment, so a board or layer that rebinds one has to hand its
    rebinds in here: they overlay the theme's own maps before any token or role
    expands. Only the shipped theme (no rebinds) is cached; a caller that
    passes rebinds owns the memo.

    Args:
        theme_name: Built-in theme stem (e.g. "clarity", "paper") or None
            to use the configured default theme.
        palette_rebinds: Role → palette name overrides authored by the board
            or project layers; empty loads the theme as shipped.
        role_rebinds: Shortcut → color token overrides, same provenance.

    Returns:
        Style with all required fields populated and tokens resolved.

    Raises:
        ValueError:       Theme resolved but produced no style data.
        CompilationError: Unknown theme name, cycle, I/O / YAML parse error, or
            a role rebound to a palette of the wrong family
            (ERR-PALETTE-REBIND-UNSATISFIED).
    """
    from dbt_charts.core.compile.models.style.theme import Style

    name = theme_name or get_default_theme_name()
    rebound = bool(palette_rebinds) or bool(role_rebinds)
    if not rebound and name in _compiled_theme_cache:
        return _compiled_theme_cache[name]

    from dbt_charts.core.compile.merge import built_in_theme_style

    style_obj = built_in_theme_style(name)
    if style_obj is None:
        available = user_facing_theme_names()
        raise ValueError(
            f"Theme '{name}' produced no style data. Available themes: {available}"
        )
    style_data = style_obj.model_dump(exclude_unset=True)
    compiled = Style.model_validate(style_data)
    if not rebound:
        compiled = _resolve_theme_tokens(compiled)
        _compiled_theme_cache[name] = compiled
        return compiled
    _require_role_families(palette_rebinds)
    _require_theme_role_addresses(role_rebinds)
    return _resolve_theme_tokens(_with_rebinds(compiled, palette_rebinds, role_rebinds))


# ============================================================================
# HELPER FUNCTIONS
# ============================================================================


def get_default_theme_name() -> str:
    """Return the engine-level default chart theme name.

    The floor used wherever no theme is otherwise resolved — sizing computations
    and the ``theme_name or get_default_theme_name()`` fallback in the normalizer.
    Reads ``DCT_DEFAULT_THEME`` at call time (a process-level override the VS Code
    inspector sets per session — no module mutation), falling back to
    ``SHIPPED_DEFAULT_THEME_NAME`` when unset (an empty value counts as unset).
    A non-empty value outside ``list_built_in_themes()`` — ``_base`` included —
    raises ``ERR_INVALID_DEFAULT_THEME``; this is the one place it is checked.

    This is distinct from per-board theming: ``extends:``/``theme:`` on a board (or
    ``charts/meta.yml``) resolves through the cascade and wins over this default
    via ``theme_name or get_default_theme_name()``.
    """
    env_value = os.getenv("DCT_DEFAULT_THEME")  # noqa: TID251 — DCT_DEFAULT_THEME knob
    if not env_value:
        return SHIPPED_DEFAULT_THEME_NAME
    if env_value not in list_built_in_themes():
        raise CompilationError.from_code(
            ERR_INVALID_DEFAULT_THEME,
            source="DCT_DEFAULT_THEME env var",
            theme=env_value,
            available=user_facing_theme_names(),
        )
    return env_value


# ============================================================================
# PROJECT SOURCES
# ============================================================================


def load_project_sources(project: FilesystemProject) -> ProjectSourcesConfig:
    """Read dbt_charts.yml from disk and return parsed source config.

    Reads disk every call — no cache. dbt_charts.yml edits are visible to the
    next call. Relative ``path:`` (duckdb) and ``file:`` (csv / parquet /
    json) values resolve against ``project.root`` so callers can pass the
    returned config straight into ``compile()`` without further work.

    The project's own dbt_charts.yml is the only input. The process-global
    ``_config`` is deliberately not consulted: the shipped defaults stack
    declares no ``sources:``, so ``get_config().sources`` is non-empty only
    when ``load_config`` has installed *some* project's registry into the
    global — for the same project that is redundant with the read below, and
    for any other project it is one project's warehouses appearing in
    another's registry. Any process holding more than one project hits that:
    a pytest session spanning several packages' suites did, silently. Same
    reasoning as ``get_project_cache_root``.

    ``sources.default`` is not supported at the project level; set
    ``source: <name>`` on the board or folder ``meta.yml`` instead. A dbt project
    that declares no sources gets the implicit one (``implicit_dbt_source``).
    """
    filename, sources_section = _dbt_charts_yml_mapping_section(project, "sources")
    normalized = _validate_sources_section(sources_section, filename)
    return _project_sources_config(normalized, project)


def load_declared_sources(project: FilesystemProject) -> ProjectSourcesConfig:
    """``load_project_sources`` for a verb that never connects.

    Names, types and the implicit source, reading no credential and connecting
    nowhere. A value holding a template is left out rather than rendered, except
    ``_DECLARED_RENDERED_KEYS``. An entry with nothing to render is validated as
    ``load_project_sources`` validates it; the rest are typed at their first query.
    """
    filename, sources_section = _dbt_charts_yml_mapping_section(project, "sources")
    entries = _source_entries(sources_section, filename)
    static = {k: v for k, v in entries.items() if nothing_to_render(v)}
    _validate_source_registry(static, filename)
    declared = {
        name: _declared_entry(name, entry, filename) for name, entry in entries.items()
    }
    return _project_sources_config(declared, project)


# What a board's static checks read: `type` names the SQL dialect and `target_path`
# the manifest `ref()` resolves against, so both must match what a run would use.
_DECLARED_RENDERED_KEYS = ("type", "target_path")


def _declared_entry(
    name: str,
    entry: dict[str, Any],  # type-state: explicit_any — raw source entry
    filename: str,
) -> dict[str, Any]:  # type-state: explicit_any — raw source entry
    static = {k: v for k, v in entry.items() if nothing_to_render(v)}
    templated = {
        k: entry[k] for k in _DECLARED_RENDERED_KEYS if k in entry and k not in static
    }
    try:
        declared = {**static, **render_dbt_jinja_in_dict(templated)}
    except ValueError as e:
        raise CompilationError.from_code(
            ERR_SOURCE_CONFIG_INVALID,
            source_name=name,
            filename=filename,
            detail=str(e),
        ) from e
    source_type = declared.get("type")
    if not isinstance(source_type, str) or source_type not in VALID_SOURCE_TYPES:
        raise CompilationError.from_code(
            ERR_SOURCE_CONFIG_INVALID,
            source_name=name,
            filename=filename,
            detail=f"unknown source type: {source_type!r}",
        )
    # The one type a wrong `target_path` misleads, and every field of it is optional.
    if source_type == "dbt_profile":
        _validate_source_registry({name: declared}, filename)
    return declared


def _project_sources_config(
    normalized: _NormalizedSources, project: FilesystemProject
) -> ProjectSourcesConfig:
    sources = _absolutize_source_paths(normalized, project)
    # tach-ignore(pre-existing compile->project coupling — accepted debt)
    from dbt_charts.core.project_roots import implicit_dbt_source

    # The linked dbt project's profile is the one that connects.
    dbt_project = project.manifest_project()
    dbt_project_yaml = (
        dbt_project.read_text("dbt_project.yml")
        if dbt_project.exists("dbt_project.yml")
        else None
    )
    implicit = implicit_dbt_source(sources, dbt_project_yaml)
    if implicit is None:
        return ProjectSourcesConfig(sources=sources)
    name, entry = implicit
    return ProjectSourcesConfig(sources={name: entry}, implicit_source=name)


# The raw `sources:` YAML block (name -> untyped entry) and its normalized,
# still-not-absolutized counterpart (name -> entry, guaranteed a dict) -
# typed by parse_source_config during _validate_source_registry below, not here.
_RawSourcesBlock = dict[str, Any]  # type-state: explicit_any — raw source entries
_NormalizedSources = dict[str, dict[str, Any]]  # type-state: explicit_any — normalized


def _validate_sources_section(
    sources_section: _RawSourcesBlock | None, filename: str
) -> _NormalizedSources:
    """Schema-validate a raw ``sources:`` mapping: the disk-independent part
    of ``load_project_sources``, shared with ``validate_project_config_data``
    so an already-parsed (not-yet-absolutized) mapping validates identically
    on both paths.

    Raises:
        TypeError: ``sources.default`` is set (removed; see docstring above).
        CompilationError: a source entry fails typed ``SourceConfig``
            validation, or carries a raw credential literal.
    """
    normalized = _normalize_project_sources(_source_entries(sources_section, filename))
    _validate_source_registry(normalized, filename)
    return normalized


def _source_entries(
    sources_section: _RawSourcesBlock | None, filename: str
) -> _NormalizedSources:
    """The mapping entries of a raw ``sources:`` block, secrets rejected."""
    if sources_section is None:
        sources_section = {}
    elif "default" in sources_section:
        raise TypeError(
            f"{filename}: sources.default is no longer supported. "
            "Set the default source at the board or folder meta.yml level: `source: <name>`."
        )
    all_sources = {k: v for k, v in sources_section.items() if isinstance(v, dict)}
    for name, entry in all_sources.items():
        # Reject raw secret literals in the git-committed registry, on the
        # RAW authored value — before env_var rendering could turn a
        # reference into a literal (dbt defers `password`, renders the rest).
        reject_credential_literals(name, entry)
    return all_sources


def validate_config_data(
    mapping: dict[str, Any],  # type-state: explicit_any — raw YAML
    *,
    filename: str,
) -> Config:
    """The engine-knob schema (``Config``) applied to *mapping* over the
    defaults: an unknown top-level key or an invalid value raises
    ``pydantic.ValidationError``, a moved key raises ``CompilationError``.
    Publishes nothing to process-global state.
    """
    defaults = _load_defaults()
    _reject_moved_keys(mapping, filename)
    return Config.model_validate(deep_merge_dict(defaults, mapping))


def validate_project_config_data(
    data: Any,  # type-state: explicit_any — raw YAML-decoded content, not yet known to be a mapping; _as_mapping below is the type check
    *,
    filename: str,
) -> None:
    """Schema-validate already-parsed ``dbt_charts.yml`` content: the
    engine-knob schema (``Config``) plus the per-entry ``sources:`` schema -
    without publishing anything to process-global state.

    Unlike ``load_config``/``load_project_sources``, this never rebinds the
    module-global ``_config`` or clears the theme cache, so it is safe for a
    caller that does not own the process's live config: an editor validating
    an unsaved buffer, or a multi-tenant worker checking one project's
    dbt_charts.yml while compiling for another.

    It is a read-only replay of ``load_config``/``load_project_sources``/
    ``get_project_warnings_ignore``'s validation, not a new schema: see ``Raises`` below for the exact faults.

    Args:
        data: Parsed dbt_charts.yml content: the raw YAML-decoded value, not
            yet known to be a mapping (``None`` for an empty file).
        filename: Display name for error messages (the caller's own file
            identity: a disk path or a buffer's logical path).

    Raises:
        pydantic.ValidationError: unknown top-level key, or an invalid value.
        TypeError: ``sources.default`` is set, or ``data`` is a non-mapping,
            non-``None`` value (e.g. a bare scalar or list document).
        CompilationError: a source entry fails ``SourceConfig`` validation,
            or carries a raw credential literal, or a retired key is set.
        ValueError: ``warnings.ignore`` names an unregistered code.
    """
    mapping = {} if data is None else _as_mapping(data, filename)
    validate_config_data(mapping, filename=filename)

    sources_value = mapping.get("sources")
    sources_section = (
        _as_mapping(sources_value, f"{filename} sources section")
        if sources_value is not None
        else None
    )
    _validate_sources_section(sources_section, filename)
    _warnings_ignore_codes(mapping.get("warnings"), filename)
    read_locked_schema_version(mapping, filename)


def _validate_source_registry(
    sources: dict[str, dict[str, Any]], filename: str
) -> None:
    """Parse every registry entry through ``SourceConfig`` so a malformed entry
    errors at load (validate-and-error-fast) with the source name and file — not
    lazily when a resolver first touches it."""
    for name, config in sources.items():
        try:
            parse_source_config(config)
        except (ValueError, ValidationError) as e:
            raise CompilationError.from_code(
                ERR_SOURCE_CONFIG_INVALID,
                source_name=name,
                filename=filename,
                detail=str(e),
            ) from e


def _absolutize_source_paths(
    sources: dict[str, dict[str, Any]],
    project: FilesystemProject,
) -> dict[str, dict[str, Any]]:
    """Absolutize a relative duckdb database path against ``project.root``."""
    resolved: dict[str, dict[str, Any]] = {}
    for name, config in sources.items():
        cfg = dict(config)
        source_type = cfg.get("type")
        if source_type == "duckdb":
            path_value = cfg.get("path")
            if (
                isinstance(path_value, str)
                and path_value != ":memory:"
                and not Path(path_value).is_absolute()
            ):
                cfg["path"] = str(project.data_path(path_value))
        resolved[name] = cfg
    return resolved


# ============================================================================
# PROJECT WARNINGS IGNORE
# ============================================================================


def _warnings_ignore_codes(
    warnings_map: dict[str, Any] | None,  # type-state: explicit_any — raw YAML section
    filename: str,
) -> frozenset[str]:
    if warnings_map is None:
        return frozenset()
    raw_ignore = warnings_map.get("ignore")
    if raw_ignore is None:
        return frozenset()
    if not isinstance(raw_ignore, list):
        raise _project_config_error(
            f"{filename}: warnings.ignore must be a list of strings"
        )
    for entry in raw_ignore:
        if not isinstance(entry, str):
            raise _project_config_error(
                f"{filename}: warnings.ignore entries must be "
                f"strings, got {type(entry).__name__}: {entry!r}"
            )
    try:
        validate_suppression_codes(raw_ignore, source=f"{filename}: warnings.ignore")
    except ValueError as exc:
        raise _project_config_error(str(exc)) from None
    return frozenset(raw_ignore)


def _project_config_error(message: str) -> CompilationError:
    return CompilationError.from_code(ERR_PROJECT_CONFIG_SCHEMA, message=message)


def get_project_warnings_ignore(project: Project) -> frozenset[str]:
    """Return warning codes to suppress project-wide: the configured
    ``warnings.ignore`` plus every warning newer than the project's
    ``locked_schema_version``. Fresh read per call."""
    from dbt_charts.core.compile.migrations.locked_schema import (
        warnings_newer_than_lock,
    )

    filename, warnings_map = _dbt_charts_yml_mapping_section(project, "warnings")
    return _warnings_ignore_codes(warnings_map, filename) | warnings_newer_than_lock(
        get_project_locked_schema_version(project)
    )


def read_locked_schema_version(
    config: dict[str, Any],  # type-state: explicit_any — raw YAML section
    filename: str,
) -> str | None:
    """The released version a raw ``dbt_charts.yml`` mapping locks to, unset
    meaning ``latest``; ``None`` for ``preview``."""
    from dbt_charts.core.compile.migrations.locked_schema import (
        resolve_locked_schema_version,
    )

    value = config.get("locked_schema_version")
    if value is not None and not isinstance(value, str):
        raise _project_config_error(
            f"{filename}: locked_schema_version must be a string, "
            f"got {type(value).__name__}: {value!r}"
        )
    try:
        return resolve_locked_schema_version(value, source=filename)
    except ValueError as exc:
        raise _project_config_error(str(exc)) from None


def read_boards_dir(
    config: dict[str, Any],  # type-state: explicit_any — raw YAML section
    filename: str,
) -> str:
    """The normalized ``boards_dir`` of a raw ``dbt_charts.yml`` mapping, checked
    to be a project-relative folder; the shipped default when unset.

    A narrow read, like ``get_project_cache_root``: a host that stores files
    itself needs this one key before it can find any board, and must not fail
    on an unrelated key. Raises ``pydantic.ValidationError`` naming
    ``boards_dir``.
    """
    data = _load_defaults()
    if "boards_dir" in config:
        data = deep_merge_dict(data, {"boards_dir": config["boards_dir"]})
    return Config.model_validate(data).boards_dir


def get_project_boards_dir(project: Project) -> str:
    """The project's ``boards_dir``. Fresh read per call."""
    filename, config = _load_dbt_charts_yml(project)
    return read_boards_dir(config, filename)


def get_project_locked_schema_version(project: Project) -> str | None:
    """The released version the project locks to; ``None`` for ``preview``. Fresh
    read per call."""
    filename, config = _load_dbt_charts_yml(project)
    return read_locked_schema_version(config, filename)


# Authored source declarations by name, as the project holds them.
RawSources = Mapping[str, dict[str, Any]]  # type-state: explicit_any — raw config


class ProjectSourcesConfig:
    """Project-level sources configuration.

    A name→definition map. The project-level ``sources.default`` key has been
    removed; per-board defaults come from ``source:`` on the board or folder
    ``meta.yml``. ``implicit_source`` names the one entry a dbt project got
    without declaring it (``implicit_dbt_source``): the source sourceless SQL
    runs against.
    """

    def __init__(
        self,
        sources: dict[str, dict[str, Any]] | None = None,
        implicit_source: str | None = None,
    ) -> None:
        self.sources = sources or {}
        self.implicit_source = implicit_source


def _normalize_project_sources(
    sources: dict[str, dict[str, Any]],
) -> dict[str, dict[str, Any]]:
    return {name: render_dbt_jinja_in_dict(config) for name, config in sources.items()}
