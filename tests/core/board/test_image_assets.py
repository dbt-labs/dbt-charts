"""Local image refs in board markdown resolve to embedded ``data:`` URIs."""

from __future__ import annotations

from contextlib import AbstractContextManager
from pathlib import Path

import pytest

from dbt_charts.core.errors import CompilationError
from dbt_charts.core.image_assets import image_scope, project_images, resolve_image_ref

from ...conftest import InMemoryProject

_SVG = '<svg xmlns="http://www.w3.org/2000/svg" width="480" height="600"></svg>'
_EMBEDDED = "data:image/svg+xml;base64,"


def _bound(files: dict[str, str]) -> AbstractContextManager[None]:
    return image_scope(InMemoryProject(Path("/proj"), files))


class TestResolveImageRef:
    @pytest.mark.parametrize(
        "ref",
        [
            "https://example.com/a.png",
            "HTTP://example.com/a.png",
            "//cdn.example.com/a.png",
            "data:image/svg+xml;base64,"
            "PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciLz4=",
        ],
    )
    def test_remote_and_data_refs_pass_through(self, ref: str) -> None:
        assert resolve_image_ref(ref, None) == ref

    def test_relative_ref_embeds_the_file(self) -> None:
        with _bound({"charts/img/a.svg": _SVG}):
            assert resolve_image_ref("img/a.svg", "charts").startswith(_EMBEDDED)

    def test_no_project_bound_raises(self) -> None:
        with pytest.raises(CompilationError, match="no project") as e:
            resolve_image_ref("img/a.svg", "charts")
        assert e.value.code.code == "ERR-IMAGE-REF-UNRESOLVED"

    def test_the_scope_ends_with_its_block(self) -> None:
        with _bound({"charts/img/a.svg": _SVG}):
            resolve_image_ref("img/a.svg", "charts")
        with pytest.raises(CompilationError, match="no project"):
            resolve_image_ref("img/a.svg", "charts")

    def test_no_location_raises(self) -> None:
        with _bound({}), pytest.raises(CompilationError, match="no project location"):
            resolve_image_ref("img/a.svg", None)

    def test_missing_file_names_the_ref(self) -> None:
        with (
            _bound({}),
            pytest.raises(CompilationError, match="charts/img/missing.svg"),
        ):
            resolve_image_ref("img/missing.svg", "charts")

    def test_malformed_file_raises_not_a_bare_value_error(self) -> None:
        with (
            _bound({"charts/img/broken.svg": "<not xml at all"}),
            pytest.raises(CompilationError, match="malformed image data"),
        ):
            resolve_image_ref("img/broken.svg", "charts")

    def test_malformed_data_ref_is_named_by_header_and_size(self) -> None:
        uri = "data:image/png;base64," + "!" * 12_000
        with pytest.raises(CompilationError) as e:
            resolve_image_ref(uri, None)
        assert "data:image/png;base64,… (12 KB)" in e.value.message
        assert "!!!!" not in e.value.message


class TestProjectImages:
    def test_each_project_image_maps_to_its_embedded_bytes(self) -> None:
        markdown = (
            "![a](img/a.svg) and ![remote](https://example.com/b.png)\n\n"
            "- ![again](img/a.svg)"
        )
        with _bound({"charts/img/a.svg": _SVG}):
            images = project_images(markdown, "charts")
        assert list(images) == ["img/a.svg"]
        assert images["img/a.svg"].startswith(_EMBEDDED)

    def test_a_project_image_that_does_not_resolve_raises(self) -> None:
        with _bound({}), pytest.raises(CompilationError) as e:
            project_images("![a](img/missing.svg)", "charts")
        assert e.value.code.code == "ERR-IMAGE-REF-UNRESOLVED"
