"""Tests for FilesystemProject's dbt_root/dbt_project/manifest_project seams."""

from __future__ import annotations

from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.project import BoardLabel, ProjectPath


def test_dbt_root_defaults_to_project_root(tmp_path: Path) -> None:
    project = FilesystemProject(tmp_path)
    assert project.dbt_root == tmp_path.resolve()


def test_dbt_root_uses_explicit_external_dir(tmp_path: Path) -> None:
    external = tmp_path / "external_dbt"
    external.mkdir()
    project = FilesystemProject(tmp_path, dbt_root=external)
    assert project.dbt_root == external.resolve()


def test_dbt_project_is_self_when_same_dir(tmp_path: Path) -> None:
    project = FilesystemProject(tmp_path)
    assert project.dbt_project is project


def test_dbt_project_is_second_instance_when_external(tmp_path: Path) -> None:
    external = tmp_path / "external_dbt"
    external.mkdir()
    project = FilesystemProject(tmp_path, dbt_root=external)

    assert project.dbt_project is not project
    assert isinstance(project.dbt_project, FilesystemProject)
    assert project.dbt_project.root == external.resolve()


def test_dbt_project_reads_files_from_external_dir(tmp_path: Path) -> None:
    external = tmp_path / "external_dbt"
    external.mkdir()
    (external / "dbt_project.yml").write_text("name: x\n")
    project = FilesystemProject(tmp_path, dbt_root=external)

    assert project.dbt_project.exists("dbt_project.yml")
    assert not project.exists("dbt_project.yml")


def test_manifest_project_returns_self_when_same_dir(tmp_path: Path) -> None:
    project = FilesystemProject(tmp_path)
    assert project.manifest_project() is project


def test_manifest_project_returns_dbt_project_when_external(tmp_path: Path) -> None:
    external = tmp_path / "external_dbt"
    external.mkdir()
    project = FilesystemProject(tmp_path, dbt_root=external)

    assert project.manifest_project() is project.dbt_project


def test_symlinked_package_stays_read_only(tmp_path: Path) -> None:
    pkg = tmp_path / "pkg_src"
    (pkg / "charts").mkdir(parents=True)
    (pkg / "charts" / "x.yml").write_text("title: X\n")
    host = tmp_path / "host"
    (host / "dbt_packages").mkdir(parents=True)
    (host / "dbt_packages" / "pkg").symlink_to(pkg, target_is_directory=True)
    project = FilesystemProject(host)

    with pytest.raises(ValueError, match="escapes the project root"):
        project.write_text("dbt_packages/pkg/charts/x.yml", "title: Y\n")
    with pytest.raises(ValueError, match="escapes the project root"):
        project.delete_text("dbt_packages/pkg/charts/x.yml")
    assert (pkg / "charts" / "x.yml").read_text() == "title: X\n"


def _package_with_a_board_and_a_model(root: Path) -> None:
    board = root / "dbt_packages" / "pkg_a" / "charts" / "overview.yml"
    board.parent.mkdir(parents=True)
    board.write_text("title: Zendesk\n")
    model = root / "dbt_packages" / "pkg_a" / "models" / "m.sql"
    model.parent.mkdir(parents=True)
    model.write_text("select zendesk\n")
    (root / "charts").mkdir()


def test_glob_and_grep_enter_a_package_boards_folder(tmp_path: Path) -> None:
    _package_with_a_board_and_a_model(tmp_path)
    project = FilesystemProject(tmp_path)

    globbed = [p.relpath for p in project.files.glob("dbt_packages/pkg_a/charts/**/*")]
    grepped = [
        h.relpath
        for h in project.files.grep(
            "zendesk", glob="dbt_packages/pkg_a/charts/**/*", ignore_case=True
        )
    ]

    assert globbed == ["dbt_packages/pkg_a/charts/overview.yml"]
    assert grepped == ["dbt_packages/pkg_a/charts/overview.yml"]


@pytest.mark.parametrize(
    "pattern",
    [
        "dbt_packages/**/*",
        "dbt_packages/pkg_a/**/*",
        "dbt_packages/pkg_a/models/**/*",
        "**/*",
    ],
)
def test_glob_still_skips_the_rest_of_dbt_packages(
    tmp_path: Path, pattern: str
) -> None:
    _package_with_a_board_and_a_model(tmp_path)

    found = [p.relpath for p in FilesystemProject(tmp_path).files.glob(pattern)]

    assert not [r for r in found if r.startswith("dbt_packages/")]


def test_a_boards_label_is_read_once_until_the_file_changes(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    from dbt_charts.cli import filesystem_project

    board = tmp_path / "charts" / "a.yml"
    board.parent.mkdir()
    board.write_text("title: Old\n")
    project = FilesystemProject(tmp_path)
    reads: list[str] = []
    real = filesystem_project.read_board_label

    def counting(path: ProjectPath) -> BoardLabel:
        reads.append(path.relpath)
        return real(path)

    monkeypatch.setattr(filesystem_project, "read_board_label", counting)

    assert [label.title for label in project.board_labels()] == ["Old"]
    assert [label.title for label in project.board_labels()] == ["Old"]
    assert reads == ["charts/a.yml"]


def test_an_edited_boards_title_shows_on_the_next_call(tmp_path: Path) -> None:
    board = tmp_path / "charts" / "a.yml"
    board.parent.mkdir()
    board.write_text("title: Old\n")
    project = FilesystemProject(tmp_path)
    assert [label.title for label in project.board_labels()] == ["Old"]

    board.write_text("title: A newer title\n")

    assert [label.title for label in project.board_labels()] == ["A newer title"]


def test_a_deleted_board_leaves_the_labels(tmp_path: Path) -> None:
    board = tmp_path / "charts" / "a.yml"
    board.parent.mkdir()
    board.write_text("title: Old\n")
    project = FilesystemProject(tmp_path)
    assert project.board_labels()

    board.unlink()

    assert project.board_labels() == []


def test_a_board_that_vanishes_after_listing_drops_out_of_the_labels(
    tmp_path: Path,
) -> None:
    for name in ("a", "b"):
        board = tmp_path / "charts" / f"{name}.yml"
        board.parent.mkdir(exist_ok=True)
        board.write_text(f"title: {name}\n")

    class Vanishing(FilesystemProject):
        def file_version(self, relpath: str) -> str:
            if relpath == "charts/a.yml":
                raise FileNotFoundError(relpath)
            return super().file_version(relpath)

    labels = Vanishing(tmp_path).board_labels()

    assert [label.title for label in labels] == ["b"]


def test_a_deleted_boards_cached_label_is_evicted(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    import os

    from dbt_charts.cli import filesystem_project

    board = tmp_path / "charts" / "a.yml"
    board.parent.mkdir()
    board.write_text("title: Old\n")
    stamp = board.stat().st_mtime_ns
    project = FilesystemProject(tmp_path)
    reads: list[str] = []
    real = filesystem_project.read_board_label

    def counting(path: ProjectPath) -> BoardLabel:
        reads.append(path.relpath)
        return real(path)

    monkeypatch.setattr(filesystem_project, "read_board_label", counting)
    project.board_labels()
    board.unlink()
    project.board_labels()
    board.write_text("title: New\n")
    os.utime(board, ns=(stamp, stamp))

    assert [label.title for label in project.board_labels()] == ["New"]
    assert reads == ["charts/a.yml", "charts/a.yml"]
