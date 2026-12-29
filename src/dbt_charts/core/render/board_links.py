"""Board link facts.

Resolves the board slug an authored link names, so authors can use
dashboard-root-relative paths (e.g. ``/zendesk/tickets/list?status=open``)
that work in both ``dct serve`` and Cloud, and qualifies stored SVG links
with a serving origin.
"""

from __future__ import annotations

import re
from dataclasses import dataclass
from posixpath import normpath

from dbt_charts import _engine
from dbt_charts.core.project import BOARD_CANDIDATE_SUFFIXES

# Markdown link pattern: [text](url), excluding image syntax ![alt](src)
_MD_LINK_RE = re.compile(r"(?<!!)\[([^\]]*)\]\(([^)]+)\)")

# Raw HTML anchor pattern: captures the href= prefix and the root-relative path.
# Only matches root-relative hrefs (starting with /) — external URLs are left to
# is_board_link's _PASSTHROUGH_PREFIXES guard.
_RAW_ANCHOR_RE = re.compile(r'(<a\s[^>]*href=")(/[^"]*)"', re.IGNORECASE)

# Stored SVG artifacts may contain links emitted for the in-app root. Standalone
# formats need those same attributes qualified with the serving origin. Keep this
# byte-oriented: rendered SVG can contain browser-valid script that is not strict XML.
_SVG_ROOT_LINK_RE = re.compile(
    r"(?P<prefix>\b(?:href|xlink:href)\s*=\s*(?P<quote>['\"]))"
    r"(?P<path>/(?!/)[^'\"]*)(?P=quote)",
    re.IGNORECASE,
)

# Schemes that bypass rewriting. cursor://, vscode://, file:// pass through so
# editor-deeplink URLs (e.g. ``cursor://file/{abs}/board.yaml`` from the compare
# UI) reach the browser unchanged — both the scheme and the .yaml suffix.
# "?" passes through so variable-update links (?var=value) reach variables.js
# unchanged instead of being treated as relative board paths.
_PASSTHROUGH_PREFIXES = (
    "http://",
    "https://",
    "mailto:",
    "#",
    "?",
    "command:",
    "cursor://",
    "vscode://",
    "file://",
)


@dataclass(frozen=True)
class LinkContext:
    """Runtime context for resolving board links.

    Attributes:
        root: URL prefix for this host's dashboard/view root, e.g.
            ``/charts`` for dct serve,
            ``/{org}/{project}/d`` for Cloud. Links are built as
            ``{origin}{root}/{slug}``. Empty string means serve-at-root:
            links are ``/{slug}``. The ``/d`` segment is the host's
            responsibility — core emits a uniform ``{root}/{slug}`` for
            every slug (dashboard or system view).
        current_board_slug: Author-space slug of the board being rendered
            (e.g. ``"zendesk/tickets/list"``). Used to resolve relative links.
        origin: When non-empty (e.g. ``"https://dbtcharts.com"``),
            emitted links are fully-qualified. In-app renders leave this
            empty so links stay root-relative. Set for exported artifacts
            (downloaded HTML/PDF/PNG) opened outside the app where no base
            URL is implied by the browser context. When ``root`` is empty
            (serve-at-root or ``dct render`` with ``public_url``), the
            resolved link is ``{origin}/{slug}`` — ``origin`` is the sole
            absolute prefix.
        thumbnail_origin: The public origin (e.g. ``"https://dbtcharts.com"``)
            of a host that serves a picture of each board at
            ``{board url}/t/latest.svg``, one with the board's own title at
            ``{board url}/t/card-….svg``, and the board as drawn at
            ``{board url}/t/literal.svg``. A board card then loads the one it needs
            and names the last for the host's page to fade in on hover,
            and a full URL of any board on this origin is a card too. Empty for a
            host that serves none: a card draws a static picture.
    """

    root: str = ""
    current_board_slug: str = ""
    origin: str = ""
    thumbnail_origin: str = ""

    def __post_init__(self) -> None:
        from dbt_charts.core.diagnostics import ERR_INPUT_INVALID
        from dbt_charts.core.render.errors import RenderError

        if self.root and not self.root.startswith("/"):
            raise RenderError.from_code(
                ERR_INPUT_INVALID,
                message=f"root must be empty or start with '/'; got {self.root!r}",
            )
        if self.root.endswith("/"):
            raise RenderError.from_code(
                ERR_INPUT_INVALID,
                message=f"root must not end with '/'; got {self.root!r}",
            )
        for name, origin in (
            ("origin", self.origin),
            ("thumbnail_origin", self.thumbnail_origin),
        ):
            if origin.endswith("/"):
                raise RenderError.from_code(
                    ERR_INPUT_INVALID,
                    message=f"{name} must not end with '/'; got {origin!r}",
                )


def _resolve_slug(path: str, current_board_slug: str) -> str:
    """Map an authored link path to a board slug.

    Root-relative maps from the author namespace; relative resolves against the
    linking board's directory; ``.md``/``.yml``/``.yaml`` are author sugar and
    come off.
    """
    if path.startswith("/"):
        resolved = path.lstrip("/")
    else:
        # Relative: resolve against current board's directory
        board_dir = "/".join(current_board_slug.split("/")[:-1])
        resolved = normpath(f"{board_dir}/{path}") if board_dir else normpath(path)
        # normpath may produce leading ".." — clamp to root
        if resolved.startswith(".."):
            resolved = resolved.lstrip("./")

    # Strip author-sugar suffixes
    for suffix in BOARD_CANDIDATE_SUFFIXES:
        if resolved.endswith(suffix):
            resolved = resolved[: -len(suffix)]
            break
    return resolved


def is_board_link(href: str) -> bool:
    """Whether *href* is in-app board navigation at all.

    False for the passthrough schemes: external URLs, ``mailto:``, fragments,
    query-only variable links, and the editor deeplinks. Those name no board,
    so there is nothing to resolve.
    """
    return not href.startswith(_PASSTHROUGH_PREFIXES)


def board_link_slug(href: str, current_board_slug: str) -> str:
    """The board slug *href* navigates to.

    Answers "which board" a link names, for a caller that needs to know what
    a board points at (the Home network graph). Root-relative paths map from
    the author namespace, relative paths resolve against the linking board's
    directory, and ``.md``/``.yml``/``.yaml`` suffixes come off.

    Callers gate on ``is_board_link`` first; passing a passthrough href here is
    a caller bug, not a value to encode in the return type. An empty slug is a
    real answer — ``/`` names the root, which is not a board.
    """
    from dbt_charts.core.diagnostics import ERR_INPUT_INVALID
    from dbt_charts.core.render.errors import RenderError

    if not is_board_link(href):
        raise RenderError.from_code(
            ERR_INPUT_INVALID,
            message=(f"not board navigation: {href!r} — gate on is_board_link() first"),
        )
    path, _query, _fragment = _split_url(href)
    # `/spend/` is a normal authored spelling and resolves to the same board as
    # `/spend`. A URL keeps the trailing slash; a slug never has one.
    return _resolve_slug(path, current_board_slug).rstrip("/")


def markdown_link_slugs(markdown: str, current_board_slug: str) -> list[str]:
    """Board slugs the links in *markdown* point at, in document order.

    Reads markdown ``[text](url)`` links, board cards (``![alt](/board)``) and raw
    ``<a href="/path">`` links, so a link that renders as board navigation is
    exactly a link that shows up here.
    """
    hrefs = [match.group(2) for match in _MD_LINK_RE.finditer(markdown)]
    hrefs += _engine.markdown_board_cards(markdown)
    hrefs += [match.group(2) for match in _RAW_ANCHOR_RE.finditer(markdown)]
    slugs = [
        board_link_slug(href, current_board_slug)
        for href in hrefs
        if is_board_link(href)
    ]
    return [slug for slug in slugs if slug]


def _split_url(href: str) -> tuple[str, str, str]:
    """Split href into (path, query, fragment), preserving Jinja in the query."""
    fragment = ""
    hash_idx = href.find("#")
    if hash_idx != -1:
        href, fragment = href[:hash_idx], href[hash_idx + 1 :]
    q_idx = href.find("?")
    if q_idx == -1:
        return href, "", fragment
    return href[:q_idx], href[q_idx + 1 :], fragment


def absolutize_svg_links(svg: str, origin: str) -> str:
    """Qualify root-relative SVG link attributes with *origin*.

    Only ``href`` and ``xlink:href`` values beginning with exactly one slash are
    rewritten. Absolute, protocol-relative, fragment-only, and query-only values
    remain byte-identical. The SVG body is deliberately not XML-parsed because
    rendered dashboard scripts are browser-valid without being strict XML.
    """
    from dbt_charts.core.diagnostics import ERR_INPUT_INVALID
    from dbt_charts.core.render.errors import RenderError

    if not origin:
        raise RenderError.from_code(
            ERR_INPUT_INVALID, message="origin must be non-empty"
        )
    if origin.endswith("/"):
        raise RenderError.from_code(
            ERR_INPUT_INVALID,
            message=f"origin must not end with '/'; got {origin!r}",
        )

    def _replace(match: re.Match[str]) -> str:
        return (
            f"{match.group('prefix')}{origin}{match.group('path')}"
            f"{match.group('quote')}"
        )

    return _SVG_ROOT_LINK_RE.sub(_replace, svg)
