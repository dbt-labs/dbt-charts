"""Built-in directory-navigation template variables.

Produces four auto-injected Jinja context keys scoped to a board's own directory:

    this_dir   — dict: name, path (project-relative), url
    parent_dir — same shape; None when the board is at the project root
    siblings   — lazy proxy for entries in the board's directory (one level)
    tree       — lazy proxy for a pre-rendered markdown indented listing (depth-bounded)

The ``list_dir_entries`` function is the shared implementation consumed by both
the serve-layer ``_render_directory_listing`` and ``lazy_dir_context``.  Both
source through ``Project.iter_dir`` — the single seam that defines the
dirs-first / case-insensitive / dotfile-and-SKIP_SCAN_DIRS-exclusion contract
once, for every host — so the two listing surfaces can never drift.

URL generation:
    URLs are serve-router-relative.  The serve router mounts the ``charts/``
    directory at ``/`` and explicitly 404s any ``/charts/*`` request.  The
    caller passes ``url_mount_dir`` (e.g. ``"charts"``) so the helper can strip
    that prefix from generated URLs, producing ``/reports/`` instead of
    ``/charts/reports/``.

Host-agnostic: ``lazy_dir_context`` takes a ``ProjectDirectory`` handle, never
a filesystem path, so it works identically for a disk-backed ``Project`` and a
git-blob-backed one (Cloud). "Confined to the project" is structural here —
a ``ProjectDirectory`` only ever carries a project-relative path — rather than
a runtime sandbox check against an absolute path.
"""

from __future__ import annotations

import re
from collections.abc import Callable
from dataclasses import dataclass
from importlib.resources import files
from pathlib import PurePosixPath
from typing import Any, TypeVar

from dbt_charts.core.compile.config import get_inspector_config, get_project_nav_order
from dbt_charts.core.compile.models.board.normalized import VariableValues
from dbt_charts.core.project import (
    BOARD_CANDIDATE_SUFFIXES,
    Project,
    ProjectDirectory,
    ProjectPath,
    board_directory_candidates,
    board_namespace_for_root,
    board_roots,
    package_board_roots,
)

# File extensions treated as renderable board files (.yml/.yaml/.md/.markdown).
_BOARD_EXTENSIONS = frozenset(BOARD_CANDIDATE_SUFFIXES)

_T = TypeVar("_T")


def nav_ordered(
    project: Project, url_path: str, entries: list[tuple[str, _T]]
) -> list[_T]:
    """*entries* (``(name, entry)`` in their default order) of the folder served
    at *url_path*, reordered by its ``server.nav_order`` entry: listed names
    first, in list order, then the rest in their default order.

    A name is a board's file stem or a subfolder's name; one the folder holds
    no entry, or several entries, by raises ``ERR-NAV-ORDER-INVALID``.
    """
    folder = url_path.strip("/")
    if not folder:
        folder = "."
    orders = get_project_nav_order(project)
    if folder not in orders:
        return [entry for _, entry in entries]
    nav = orders[folder]
    by_name: dict[str, list[_T]] = {}
    for name, entry in entries:
        by_name.setdefault(name, []).append(entry)
    for name, line in zip(nav.names, nav.lines, strict=True):
        if name not in by_name:
            held = ", ".join(sorted(by_name)) if by_name else "nothing"
            raise nav.error(
                line,
                f"lists {name!r}, but the folder holds no board or subfolder by "
                f"that name (it holds: {held})",
            )
        if len(by_name[name]) > 1:
            raise nav.error(
                line, f"lists {name!r}, but the folder holds more than one entry by it"
            )
    listed = set(nav.names)
    return [by_name[name][0] for name in nav.names] + [
        entry for name, entry in entries if name not in listed
    ]


@dataclass(frozen=True)
class DirEntry:
    """A single entry returned by list_dir_entries."""

    name: str
    url: str
    is_dir: bool
    ext: str  # empty string for directories
    label: str  # filename stem (without extension) for display
    handle: ProjectPath | ProjectDirectory  # the handle this entry was built from


def list_dir_entries(dir_handle: ProjectDirectory, url_prefix: str) -> list[DirEntry]:
    """Return sorted entries in *dir_handle*, sourced from ``Project.iter_dir``.

    Includes:
    - Subdirectories, in ``iter_dir``'s dirs-first / case-insensitive order
    - Files with a board extension (.yml, .yaml, .md, .markdown)

    Excludes:
    - Anything ``iter_dir`` itself excludes (dotfiles, SKIP_SCAN_DIRS
      directory names, symlink escapes on a filesystem host)
    - Files with non-board extensions
    - ``meta.yml`` / ``meta.yaml`` (cascade fragments, never standalone boards)

    Args:
        dir_handle: Directory to list.
        url_prefix: URL path prefix for building entry URLs (no trailing slash).

    Returns:
        List of DirEntry, in ``iter_dir``'s dirs-first / case-insensitive order
        (filtering out non-board files never reorders the remaining entries).
    """
    prefix = url_prefix.rstrip("/")
    entries: list[DirEntry] = []
    for child in dir_handle.project.iter_dir(dir_handle.relpath):
        name = child.name
        if isinstance(child, ProjectDirectory):
            entries.append(
                DirEntry(
                    name=name,
                    url=f"{prefix}/{name}/",
                    is_dir=True,
                    ext="",
                    label=name,
                    handle=child,
                )
            )
        else:
            if child.is_meta:
                continue
            suffix = PurePosixPath(name).suffix
            if suffix not in _BOARD_EXTENSIONS:
                continue
            # Strip the file extension from the URL: the serve router resolves
            # board slugs without extensions (e.g. /reports/sales not /reports/sales.yml).
            stem = PurePosixPath(name).stem
            entries.append(
                DirEntry(
                    name=name,
                    url=f"{prefix}/{stem}",
                    is_dir=False,
                    ext=suffix,
                    label=stem,
                    handle=child,
                )
            )
    return entries


def _render_tree(
    dir_handle: ProjectDirectory,
    url_prefix: str,
    depth: int = 0,
) -> list[str]:
    """Recursively build indented markdown lines for a directory tree."""
    if depth >= get_inspector_config().tree_max_depth:
        return []
    lines: list[str] = []
    indent = "  " * depth
    for entry in list_dir_entries(dir_handle, url_prefix):
        if isinstance(entry.handle, ProjectDirectory):
            lines.append(f"{indent}- [{entry.name}/]({entry.url})")
            lines.extend(_render_tree(entry.handle, entry.url.rstrip("/"), depth + 1))
        else:
            lines.append(f"{indent}- [{entry.name}]({entry.url})")
    return lines


def _dir_dict(name: str, path_rel: str, url: str) -> dict[str, str]:
    return {"name": name, "path": path_rel, "url": url}


def _strip_mount_prefix(url: str, mount_dir: str) -> str:
    """Rewrite *url*'s leading board-root prefix to its serve-router-relative form.

    ``mount_dir`` is a board root's own relpath (``core.project.BoardRoot.relpath``
    — ``"charts"`` for the host, ``"dbt_packages/<pkg>/charts"`` for a package):
    the whole prefix is replaced by ``/<namespace>`` (empty for the host root),
    which is a strip for the host root and a rewrite for a package root — the
    serve router mounts the host ``charts/`` directory at ``/`` and namespaces
    a package root at ``/<pkg>/``.

    A directory above the root (a package's ``dbt_packages/<pkg>`` parent) has
    no route of its own; it maps to ``/``, where the package is a virtual group.
    Does nothing when *mount_dir* is empty or the URL is outside the root.

    Examples:
        _strip_mount_prefix("/charts/reports/", "charts") → "/reports/"
        _strip_mount_prefix("/charts/", "charts") → "/"
        _strip_mount_prefix("/reports/", "charts") → "/reports/"  (no-op)
        _strip_mount_prefix("/charts/reports/", "") → "/charts/reports/"  (no-op)
        _strip_mount_prefix("/dbt_packages/pkg_a/charts/x/", "dbt_packages/pkg_a/charts") → "/pkg_a/x/"
        _strip_mount_prefix("/dbt_packages/pkg_a/", "dbt_packages/pkg_a/charts") → "/"
    """
    if not mount_dir:
        return url
    prefix = f"/{mount_dir}"
    namespace = board_namespace_for_root(mount_dir)
    replacement = f"/{namespace}" if namespace else ""
    if url == prefix or url == prefix + "/":
        return replacement + "/" if replacement else "/"
    if url.startswith(prefix + "/"):
        stripped = url[len(prefix) :]
        result = replacement + stripped
        return result if result else "/"
    if f"{mount_dir}/".startswith(url.lstrip("/")):
        return "/"
    return url


class _Lazy:
    """Thunk that computes on first use and memoizes per-instance.

    Forwards the access dunders Jinja templates use so the proxy is transparent:
    iteration (siblings), string coercion (tree), truthiness, length, item/attr
    access.  The board-text Jinja env has autoescape OFF so __html__ is never
    consulted; omitting it lets {{ tree }} fall through to __str__ which matches
    the prior eager-string behavior.
    """

    __slots__ = ("_thunk", "_value", "_done")

    def __init__(self, thunk: Callable[[], Any]) -> None:
        self._thunk = thunk
        self._done = False
        self._value: Any = None

    def _get(self) -> Any:
        if not self._done:
            self._value = self._thunk()
            self._done = True
        return self._value

    def __str__(self) -> str:
        return str(self._get())

    def __iter__(self) -> Any:
        return iter(self._get())

    def __len__(self) -> int:
        return len(self._get())

    def __bool__(self) -> bool:
        return bool(self._get())

    def __getitem__(self, key: Any) -> Any:
        return self._get()[key]

    def __getattr__(self, name: str) -> Any:
        # __slots__ names are resolved before __getattr__ so no recursion risk.
        return getattr(self._get(), name)


def _dir_meta(
    dir_handle: ProjectDirectory,
    url_mount_dir: str,
) -> tuple[str, dict[str, str], dict[str, str] | None]:
    """Compute the cheap, I/O-free parts of the dir context.

    Returns (sibling_url_prefix, this_dir, parent_dir). Pure relpath math — no
    filesystem resolution needed since a ProjectDirectory is already confined
    to its project by construction.
    """
    project_display_name = dir_handle.project.name
    dir_path_rel = dir_handle.relpath
    if dir_path_rel == ".":
        raw_url = "/"
        this_path = ""
        this_name = project_display_name
    else:
        raw_url = f"/{dir_path_rel}/"
        this_path = dir_path_rel
        this_name = dir_handle.name

    this_url = _strip_mount_prefix(raw_url, url_mount_dir)

    parent_dir: dict[str, str] | None = None
    if dir_path_rel != ".":
        parent = dir_handle.parent
        parent_rel = parent.relpath
        if parent_rel == ".":
            parent_raw_url = "/"
            parent_path = ""
            parent_name = project_display_name
        else:
            parent_raw_url = f"/{parent_rel}/"
            parent_path = parent_rel
            parent_name = parent.name
        parent_url = _strip_mount_prefix(parent_raw_url, url_mount_dir)
        parent_dir = _dir_dict(parent_name, parent_path, parent_url)

    sibling_url_prefix = this_url.rstrip("/")
    return sibling_url_prefix, _dir_dict(this_name, this_path, this_url), parent_dir


def _sibling_dicts(
    dir_handle: ProjectDirectory, sibling_url_prefix: str
) -> list[dict[str, Any]]:
    return [
        {
            "name": e.name,
            "url": e.url,
            "is_dir": e.is_dir,
            "ext": e.ext,
            "label": e.label,
        }
        for e in list_dir_entries(dir_handle, sibling_url_prefix)
    ]


def lazy_dir_context(
    dir_handle: ProjectDirectory,
    url_mount_dir: str = "",
) -> dict[str, Any]:
    """Build the four built-in directory-navigation variables for a board.

    this_dir and parent_dir are computed eagerly (pure relpath ops, no I/O).
    siblings and tree are wrapped in _Lazy: the project scan is deferred until
    the template actually accesses them.  Boards that never reference
    siblings/tree pay zero scan cost.

    Args:
        dir_handle: The board's own directory.
        url_mount_dir: On-disk directory name that the serve router mounts at
            ``/`` (e.g. ``"charts"``).  When non-empty, this prefix is stripped
            from all generated URLs so they are serve-router-relative.  Pass
            ``""`` (default) when the project root is served at ``/`` without a
            mounted subdirectory.

    Returns a dict containing:
        this_dir   — dict(name, path, url) for the board's own directory.
        parent_dir — same shape for the parent directory; None at the project root.
        siblings   — lazy proxy for DirEntry dicts; ``| tojson`` not supported
                     (force to list first if ever needed).
        tree       — lazy proxy for a pre-rendered markdown indented listing.
    """
    sibling_url_prefix, this_dir, parent_dir = _dir_meta(dir_handle, url_mount_dir)

    # siblings is a lazy proxy — `| tojson` in templates is not supported;
    # force to list first if ever needed: `siblings | list | tojson`.
    siblings: _Lazy = _Lazy(lambda: _sibling_dicts(dir_handle, sibling_url_prefix))
    tree: _Lazy = _Lazy(
        lambda: "\n".join(_render_tree(dir_handle, sibling_url_prefix, depth=0))
    )

    return {
        "this_dir": this_dir,
        "parent_dir": parent_dir,
        "siblings": siblings,
        "tree": tree,
    }


def eager_values(builtins: VariableValues) -> VariableValues:
    """*builtins* without the lazy ones: a query binds only what costs nothing to read, since
    forcing ``siblings`` or ``tree`` scans the project on every render."""
    return {k: v for k, v in builtins.items() if not isinstance(v, _Lazy)}


def folder_entries(
    dir_handles: list[ProjectDirectory], url_prefix: str
) -> list[DirEntry]:
    """The entries a folder's listing page and sidebar show: folders first, then
    boards, case-insensitively, before any ``server.nav_order``.

    *dir_handles* are every directory the folder's URL names (host first);
    entries merge per URL, the first directory's entry winning, so a host board
    shadows the package board with the same slug. The project root drops
    ``inspect/`` (its templates need query params; a bare link 500s) and adds
    one folder per installed package that ships boards, a sibling subtree of
    ``charts/`` that ``list_dir_entries`` cannot see.
    """
    project = dir_handles[0].project
    merged: dict[str, DirEntry] = {}
    for handle in dir_handles:
        for found in list_dir_entries(handle, url_prefix):
            merged.setdefault(found.url, found)
    entries = sorted(merged.values(), key=lambda e: (not e.is_dir, e.name.lower()))
    if dir_handles[0].relpath != project.host_charts_directory().relpath:
        return entries
    prefix = url_prefix.rstrip("/")
    return [e for e in entries if not (e.is_dir and e.name == "inspect")] + [
        DirEntry(
            name=root.namespace,
            url=f"{prefix}/{root.namespace}/",
            is_dir=True,
            ext="",
            label=root.namespace,
            handle=project.directory(root.relpath),
        )
        for root in sorted(package_board_roots(project), key=lambda r: r.namespace)
        if f"{prefix}/{root.namespace}/" not in merged
    ]


def served_directories(project: Project, url_path: str) -> list[ProjectDirectory]:
    """Every directory the folder URL *url_path* lists, host first: a host
    folder and a package root can share one URL. The root always lists."""
    dirs = [
        project.directory(f"{root.relpath}/{rest}" if rest else root.relpath)
        for root, rest in board_directory_candidates(url_path, board_roots(project))
    ]
    return [d for d in dirs if not url_path or project.exists(d.relpath)]


def check_nav_order(project: Project) -> None:
    """Raise ``ERR-NAV-ORDER-INVALID`` for a ``server.nav_order`` folder or name
    the project does not serve."""
    for folder, nav in get_project_nav_order(project).items():
        url_path = "" if folder == "." else folder
        dirs = served_directories(project, url_path)
        if not dirs:
            raise nav.error(nav.line, "names a folder the project does not hold")
        prefix = f"/{url_path}" if url_path else ""
        nav_ordered(
            project, url_path, [(e.label, e) for e in folder_entries(dirs, prefix)]
        )


def directory_listing(
    dir_handles: list[ProjectDirectory], url_path: str
) -> tuple[str, dict[str, str]]:
    """The board text and variables of a directory's listing page.

    *dir_handles* are every directory *url_path* names (host first); entries
    merge per URL, the first directory's entry winning, so a host board shadows
    the package board with the same slug. Render the text with the variables
    as built-in variables.
    """
    listing_lines: list[str] = []
    if url_path:
        parent_parts = url_path.strip("/").split("/")[:-1]
        parent_url = "/" + "/".join(parent_parts)
        listing_lines.append(f"- [../]({parent_url})")

    url_prefix = f"/{url_path}" if url_path else ""
    entries = nav_ordered(
        dir_handles[0].project,
        url_path,
        [(e.label, e) for e in folder_entries(dir_handles, url_prefix)],
    )
    listing_lines += [
        f"- [{e.name}/]({e.url})" if e.is_dir else f"- [{e.name}]({e.url})"
        for e in entries
    ]

    # ``directory_title``/``listing_markdown`` carry untrusted filenames, so they
    # reach the board only as render-time Jinja variable values below -- never
    # spliced into template text ahead of a render (same rule as
    # ``expand_query_refs``'s docstring: a value substituted before the final
    # pass is live template source by the time that pass reads it).
    listing_variables = {
        "directory_title": f"/{url_path}" if url_path else "/",
        "listing_markdown": "\n".join(listing_lines),
    }

    board_text = (
        files("dbt_charts.core.render")
        .joinpath("templates/directory.yml")
        .read_text(encoding="utf-8")
    )
    return board_text, listing_variables


def engine_values(
    builtins: VariableValues, board_text: Callable[[], str]
) -> dict[str, Any]:  # type-state: explicit_any — run values of any kind
    """*builtins* as the engine reads them: a lazy listing is scanned only when
    the board's text names it, and then as the list or text it stands for."""
    lazy = [name for name, value in builtins.items() if isinstance(value, _Lazy)]
    text = board_text() if lazy else ""
    return {
        name: value._get()  # noqa: SLF001
        if isinstance(value, _Lazy)
        else value
        for name, value in builtins.items()
        if not isinstance(value, _Lazy) or re.search(rf"\b{re.escape(name)}\b", text)
    }
