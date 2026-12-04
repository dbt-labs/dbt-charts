"""Local image refs in board markdown -> embedded ``data:`` URIs.

A relative ref resolves through ``resolve_image`` against the directory of the
file its markdown was written in, and its bytes embed as a ``data:`` URI, so
every export format shows the image with no separate asset serving. Remote
refs pass through untouched: nothing here fetches over the network.
"""

from __future__ import annotations

import base64
from collections.abc import Generator
from contextlib import contextmanager
from contextvars import ContextVar
from pathlib import PurePosixPath
from typing import TYPE_CHECKING

from dbt_charts.core.diagnostics.codes_render import ERR_IMAGE_REF_UNRESOLVED
from dbt_charts.core.errors import CompilationError, ReferenceError
from dbt_charts.core.file_refs import (
    is_local_image,
    resolve_image,
)
from dbt_charts.core.parse.markdown_blocks import image_urls
from dbt_charts.core.utils import IMAGE_SUFFIXES
from mdsvg import parse as parse_markdown
from mdsvg.images import get_image_size

if TYPE_CHECKING:
    from dbt_charts.core.project import Project

# The project the compile or render in flight reads images from. Scoped,
# because images resolve in painters a dozen frames below
# the entry point. The anchor is never ambient: each surface passes its
# content's own ``base_dir``.
_image_source: ContextVar[Project | None] = ContextVar("_image_source", default=None)


@contextmanager
def image_scope(project: Project) -> Generator[None]:
    """Bind *project* as where images are read from for the duration of a compile or render.

    Restored on exit, so a scope nested in another puts the outer project back.
    """
    token = _image_source.set(project)
    try:
        yield
    finally:
        _image_source.reset(token)


def _unresolved(ref: str, reason: str) -> CompilationError:
    # A data: ref is named by its header and size: echoing the payload turns a
    # one-line error into pages of base64 that mdsvg must wrap, slowly.
    if ref.lower().startswith("data:"):
        ref = f"{ref.partition(',')[0]},… ({max(1, round(len(ref) / 1024))} KB)"
    return CompilationError.from_code(ERR_IMAGE_REF_UNRESOLVED, ref=ref, reason=reason)


def _validate_embeddable(url: str, ref: str) -> None:
    """Raise ``CompilationError`` if mdsvg cannot parse *url*'s own image payload.

    mdsvg's size probe raises ``ValueError`` on a malformed payload (a renamed
    non-SVG ``.svg``, a truncated export, a raster header declaring a zero
    dimension, a hand-typed ``data:`` URI with garbage bytes). Left uncaught it
    surfaces deep inside painting as an internal error that names no ref.
    """
    try:
        get_image_size(url)
    except ValueError as exc:
        raise _unresolved(ref, f"malformed image data: {exc}") from exc


def image_anchor(base_dir: str | None) -> str:
    """The directory a text's relative images resolve against: the directory of the file
    it was written in, or ``charts/`` for a board with no project location."""
    from dbt_charts.core.project import CHARTS_SUBDIR  # noqa: PLC0415

    return CHARTS_SUBDIR if base_dir is None else base_dir


def _read_image(ref: str, base_dir: str | None) -> str:
    project = _image_source.get()
    if project is None:
        raise _unresolved(ref, "no project is in scope to read images from")
    written_in = None if base_dir is None else project.directory(base_dir)
    try:
        path = resolve_image(ref, written_in)
    except ReferenceError as exc:
        raise _unresolved(ref, exc.message) from exc
    mime = IMAGE_SUFFIXES[PurePosixPath(path.relpath).suffix.lower()]
    encoded = base64.b64encode(project.read_bytes(path.relpath)).decode("ascii")
    return f"data:{mime};base64,{encoded}"


def resolve_image_ref(ref: str, base_dir: str | None) -> str:
    """Return an embeddable URL for *ref*, written in the file whose directory is
    *base_dir*, reading it from the project bound by ``image_scope``.

    Raises ``CompilationError`` (ERR-IMAGE-REF-UNRESOLVED) when a local ref does not
    resolve or any embedded payload, local or an authored ``data:`` URI, is
    malformed.
    """
    if not is_local_image(ref):
        if ref.lower().startswith("data:"):
            _validate_embeddable(ref, ref)
        return ref
    url = _read_image(ref, base_dir)
    _validate_embeddable(url, ref)
    return url


def project_images(markdown: str, base_dir: str | None) -> dict[str, str]:
    """The embeddable URL of each project image *markdown* writes, by that reference, for
    a renderer that reads no files (the engine's cell).

    Raises ``CompilationError`` (ERR-IMAGE-REF-UNRESOLVED) as ``resolve_image_ref`` does,
    for any image the markdown writes, remote or ``data:`` ones included.
    """
    images: dict[str, str] = {}
    for ref in image_urls(list(parse_markdown(markdown))):
        url = resolve_image_ref(ref, base_dir)
        if is_local_image(ref):
            images[ref] = url
    return images
