"""Meta.yml cascade discovery.

Stage: COMPILE
Purpose: Find the meta.yml chain from board file to project root.

Entry Points:
    find_meta_files(board_path, root_dir) -> list[ProjectPath]
"""

from __future__ import annotations

from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from dbt_charts.core.project import ProjectDirectory, ProjectPath


def find_meta_files(
    board_path: ProjectPath, root_dir: ProjectDirectory
) -> list[ProjectPath]:
    """Find all meta.yml files from board directory up to root.

    Walks up the directory tree from the board file's directory to root_dir,
    collecting meta.yml files found. Returns them ordered root → board directory
    (so child configs come last for proper override order).

    A package board (``dbt_packages/<pkg>/charts/...``) additionally gets the
    host's own ``charts/meta.yml`` inserted above any project-root layers and
    below its own: the walk
    above never reaches it (it stops at ``root_dir``, above ``dbt_packages/``,
    without ever visiting the sibling ``charts/`` subtree) but a package ships
    no ``source:`` of its own — the host names one for it, in the one place
    presentation defaults already live.

    Args:
        board_path: ProjectPath handle for the board file.
        root_dir:  Root directory to stop searching (the walk upper bound).
    """
    meta_paths: list[ProjectPath] = []
    current = board_path.parent

    while True:
        for name in ("meta.yml", "meta.yaml"):
            candidate = current / name
            if candidate.exists():
                meta_paths.append(candidate)
                break

        if (
            current.relpath == root_dir.relpath
            or current.parent.relpath == current.relpath
        ):
            break
        current = current.parent

    meta_paths.reverse()

    if board_path.is_package:
        # Above the package's own layers, below the project-root layers the
        # walk collected: the same order a host board reads them in.
        host_layer = sum(1 for p in meta_paths if not p.is_package)
        host_charts = board_path.project.host_charts_directory()
        for name in ("meta.yml", "meta.yaml"):
            host_meta = host_charts / name
            if host_meta.exists():
                meta_paths.insert(host_layer, host_meta)
                break

    return meta_paths
