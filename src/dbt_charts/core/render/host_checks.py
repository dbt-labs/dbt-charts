"""The per-chart facts the host hands the engine that need files, read off the engine's
host facts rather than a compiled chart model."""

from __future__ import annotations

from dbt_charts.core.diagnostics import ERR_INTERNAL
from dbt_charts.core.engine.document import DocumentChart
from dbt_charts.core.engine.host_facts import HostChart
from dbt_charts.core.image_assets import project_images
from dbt_charts.core.project import CHARTS_SUBDIR
from dbt_charts.core.render.errors import RenderError


def image_dir(base_dir: str | None) -> str:
    """The `ProjectDirectory` path images resolve against: the wire spells the project root
    `""`, and a board with no project location reads from the project's `charts/`."""
    if base_dir is None:
        return CHARTS_SUBDIR
    if base_dir == "":
        return "."
    return base_dir


def callout_images(chart: HostChart, document: DocumentChart) -> dict[str, str]:
    """Each project image a callout's text writes, as `project_images` reads it from the
    project in scope: its title and message are its only markdown."""
    if chart["type"] != "callout":
        return {}
    message = document["message"]
    if message is None:
        raise RenderError.from_code(
            ERR_INTERNAL, message=f"the callout {document['id']!r} has no message"
        )
    title = document["title"]
    texts = [message] if title is None else [title, message]
    return {
        ref: url
        for text in texts
        for ref, url in project_images(text, image_dir(chart["base_dir"])).items()
    }
