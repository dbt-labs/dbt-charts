"""Tests for meta.yml resolution.

meta.yml is a partial AuthoredBoard, deep-merged as a lower-priority layer
beneath each board in its directory subtree. This module covers:
- finding meta files in the directory chain (find_meta_files)
- end-to-end compile_file integration, including fail-loud on bad meta
"""

import tempfile
from collections.abc import Callable
from pathlib import Path

import pytest
import yaml

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.parse.meta import (
    find_meta_files,
)

# ============================================================================
# FIXTURES
# ============================================================================


@pytest.fixture
def temp_project():
    """Create a temporary project directory."""
    with tempfile.TemporaryDirectory() as tmpdir:
        yield Path(tmpdir).resolve()


@pytest.fixture
def nested_dirs(temp_project):
    """Nested directory structure with meta.yml files (new top-level surface)."""
    root = temp_project

    (root / "meta.yml").write_text(
        yaml.dump(
            {
                "source": "production_db",
                "width": 700,
                "queries": {"common_query": "SELECT 1"},
            }
        )
    )

    analytics = root / "analytics"
    analytics.mkdir()
    (analytics / "meta.yml").write_text(
        yaml.dump(
            {
                "source": "analytics_db",
                "queries": {"analytics_common": "SELECT 2"},
            }
        )
    )

    sales = analytics / "sales"
    sales.mkdir()
    (sales / "meta.yml").write_text(
        yaml.dump(
            {"charts": {"revenue_chart": {"type": "line", "query": "sales_query"}}}
        )
    )

    (sales / "dashboard.yaml").write_text(
        yaml.dump(
            {
                "title": "Sales Dashboard",
                "queries": {"sales_query": "SELECT * FROM sales"},
                "rows": ["revenue_chart"],
            }
        )
    )

    return {
        "root": root,
        "analytics": analytics,
        "sales": sales,
        "board_path": sales / "dashboard.yaml",
    }


# ============================================================================
# find_meta_files
# ============================================================================


class TestFindMetaFiles:
    def test_single(
        self, temp_project, local_project: Callable[..., FilesystemProject]
    ):
        (temp_project / "meta.yml").write_text("source: db")
        project = local_project(temp_project)
        board_file = project.path("dashboard.yaml")
        files = find_meta_files(board_file, project.directory("."))
        assert len(files) == 1
        assert files[0].relpath == "meta.yml"

    def test_nested_root_to_leaf_order(
        self, nested_dirs, local_project: Callable[..., FilesystemProject]
    ):
        root = nested_dirs["root"]
        project = local_project(root)
        # board is at analytics/sales/dashboard.yaml relative to root
        board_file = project.path_for_fspath(nested_dirs["board_path"])
        files = find_meta_files(board_file, project.directory("."))
        assert len(files) == 3
        from pathlib import PurePosixPath

        assert PurePosixPath(files[0].relpath).parent == PurePosixPath()
        assert PurePosixPath(files[1].relpath).parent == PurePosixPath("analytics")
        assert PurePosixPath(files[2].relpath).parent == PurePosixPath(
            "analytics/sales"
        )

    def test_none(self, temp_project, local_project: Callable[..., FilesystemProject]):
        (temp_project / "subdir").mkdir()
        project = local_project(temp_project)
        board_file = project.path("subdir/dashboard.yaml")
        files = find_meta_files(board_file, project.directory("."))
        assert files == []

    def test_yaml_variant(
        self, temp_project, local_project: Callable[..., FilesystemProject]
    ):
        """`.yaml` stays accepted; only our own files are pinned to `.yml`."""
        (temp_project / "meta.yaml").write_text("source: db")
        project = local_project(temp_project)
        board_file = project.path("dashboard.yml")
        files = find_meta_files(board_file, project.directory("."))
        assert len(files) == 1
        from pathlib import PurePosixPath

        assert PurePosixPath(files[0].relpath).name == "meta.yaml"

    def test_prefers_yml_over_yaml(
        self, temp_project, local_project: Callable[..., FilesystemProject]
    ):
        """Same precedence as board resolution (BOARD_CANDIDATE_SUFFIXES)."""
        (temp_project / "meta.yaml").write_text("source: yaml_db")
        (temp_project / "meta.yml").write_text("source: yml_db")
        project = local_project(temp_project)
        board_file = project.path("dashboard.yml")
        files = find_meta_files(board_file, project.directory("."))
        from pathlib import PurePosixPath

        assert [PurePosixPath(f.relpath).name for f in files] == ["meta.yml"]

    def test_explicit_root_finds_meta_at_root(
        self, tmp_path, local_project: Callable[..., FilesystemProject]
    ):
        """When root_dir is explicitly given, meta.yml at root is found."""
        repo = (tmp_path / "repo").resolve()
        repo.mkdir()
        (repo / "meta.yml").write_text("source: root_db\n")

        (repo / "pkg" / "charts").mkdir(parents=True)
        board_path = repo / "pkg" / "charts" / "dashboard.yaml"
        board_path.write_text("title: test\n")

        project = local_project(repo)
        board_file = project.path_for_fspath(board_path)
        files = find_meta_files(board_file, project.directory("."))
        assert any(f.relpath == "meta.yml" for f in files)

    def test_non_dot_root_stops_walk_at_root(
        self, nested_dirs, local_project: Callable[..., FilesystemProject]
    ):
        """A root_dir below the project root must not climb above itself."""
        root = nested_dirs["root"]
        project = local_project(root)
        board_file = project.path_for_fspath(nested_dirs["board_path"])

        files = find_meta_files(board_file, project.directory("analytics"))

        # Stops at analytics/; the root-level meta.yml is above the bound.
        relpaths = [f.relpath for f in files]
        assert relpaths == ["analytics/meta.yml", "analytics/sales/meta.yml"]


class TestFindMetaFilesPackageBoards:
    """A package board's own directory-walk never reaches the host's
    charts/meta.yml (dbt_packages/pkg/charts -> dbt_packages/pkg ->
    dbt_packages -> the project root, never the sibling charts/ subtree) —
    it is prepended explicitly as the outermost layer instead."""

    def test_host_charts_meta_is_outermost_layer(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        (tmp_path / "charts").mkdir()
        (tmp_path / "charts" / "meta.yml").write_text("source: host_db\n")
        pkg_charts = tmp_path / "dbt_packages" / "pkg_a" / "charts"
        pkg_charts.mkdir(parents=True)
        (pkg_charts / "meta.yml").write_text("width: 700\n")
        board_path_fs = pkg_charts / "overview.yml"
        board_path_fs.write_text("title: Overview\n")

        project = local_project(tmp_path)
        board_file = project.path_for_fspath(board_path_fs)
        files = find_meta_files(board_file, project.directory("."))

        relpaths = [f.relpath for f in files]
        assert relpaths == [
            "charts/meta.yml",
            "dbt_packages/pkg_a/charts/meta.yml",
        ]

    def test_host_charts_meta_sits_above_project_root_meta(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        """Host boards read root meta.yml below charts/meta.yml; a package board
        must keep that order, so charts/meta.yml goes in after the root-level
        layers the walk collected, not at index 0 below them."""
        (tmp_path / "meta.yml").write_text("source: root_db\n")
        (tmp_path / "charts").mkdir()
        (tmp_path / "charts" / "meta.yml").write_text("source: charts_db\n")
        pkg_charts = tmp_path / "dbt_packages" / "pkg_a" / "charts"
        pkg_charts.mkdir(parents=True)
        (pkg_charts / "meta.yml").write_text("width: 700\n")
        board_path_fs = pkg_charts / "overview.yml"
        board_path_fs.write_text("title: Overview\n")

        project = local_project(tmp_path)
        files = find_meta_files(
            project.path_for_fspath(board_path_fs), project.directory(".")
        )

        assert [f.relpath for f in files] == [
            "meta.yml",
            "charts/meta.yml",
            "dbt_packages/pkg_a/charts/meta.yml",
        ]

    def test_no_host_meta_yields_only_package_meta(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        (tmp_path / "charts").mkdir()
        pkg_charts = tmp_path / "dbt_packages" / "pkg_a" / "charts"
        pkg_charts.mkdir(parents=True)
        (pkg_charts / "meta.yml").write_text("width: 700\n")
        board_path_fs = pkg_charts / "overview.yml"
        board_path_fs.write_text("title: Overview\n")

        project = local_project(tmp_path)
        board_file = project.path_for_fspath(board_path_fs)
        files = find_meta_files(board_file, project.directory("."))

        assert [f.relpath for f in files] == ["dbt_packages/pkg_a/charts/meta.yml"]

    def test_host_board_never_gets_the_package_prepend(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        """Sanity: the prepend is package-boards-only, applied once, never
        duplicated for a host board that already visits charts/meta.yml
        through the ordinary upward walk."""
        (tmp_path / "charts").mkdir()
        (tmp_path / "charts" / "meta.yml").write_text("source: host_db\n")
        (tmp_path / "charts" / "home.yml").write_text("title: Home\n")

        project = local_project(tmp_path)
        board_file = project.path("charts/home.yml")
        files = find_meta_files(board_file, project.directory("."))

        assert [f.relpath for f in files] == ["charts/meta.yml"]

    def test_host_meta_found_even_when_root_dir_is_not_the_project_root(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        """Regression: the host-meta prepend must come from the board's own
        project (board_path.project), not from `root_dir / "charts/meta.yml"`
        -- the old computation was only correct because every caller happened
        to pass the actual project root as root_dir. Passing a different
        (but still valid) root_dir -- the walk's upper bound for a scoped
        caller -- must not lose the host-meta layer."""
        (tmp_path / "charts").mkdir()
        (tmp_path / "charts" / "meta.yml").write_text("source: host_db\n")
        pkg_charts = tmp_path / "dbt_packages" / "pkg_a" / "charts"
        pkg_charts.mkdir(parents=True)
        board_path_fs = pkg_charts / "overview.yml"
        board_path_fs.write_text("title: Overview\n")

        project = local_project(tmp_path)
        board_file = project.path_for_fspath(board_path_fs)
        # A root_dir that is NOT project.directory(".") -- still a real,
        # valid ancestor for the upward walk, just not the project root.
        files = find_meta_files(board_file, project.directory("dbt_packages"))

        assert [f.relpath for f in files] == ["charts/meta.yml"]
