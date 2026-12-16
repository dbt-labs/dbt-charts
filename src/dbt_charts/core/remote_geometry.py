"""Whether this process fetches URL geo sources, kept apart from the loader so
importing it does not load the render stack."""

from __future__ import annotations

_allowed = False


def allow_remote_geometry(allowed: bool) -> None:
    """Declared once by an entry point whose renders may fetch any URL."""
    global _allowed
    _allowed = allowed


def remote_geometry_allowed() -> bool:
    return _allowed
