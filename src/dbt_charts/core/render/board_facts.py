"""What the render shell reads of a compiled board: the engine's host facts and board document.

Parsed once per render from the `CompiledBoard`, so no stage rebuilds a board model.
"""

from __future__ import annotations

import json
from collections.abc import Generator, Mapping
from contextlib import contextmanager
from dataclasses import dataclass
from functools import cached_property
from zoneinfo import ZoneInfo

from dbt_charts import _engine
from dbt_charts.core.engine.document import (
    Document,
    DocumentChart,
    DocumentLayout,
    parse_document,
)
from dbt_charts.core.engine.host_facts import (
    HostBoard,
    HostChart,
    HostFacts,
    HostQuery,
    HostVariable,
    parse_host_facts,
)
from dbt_charts.core.execute.query_plan import QueryPlan
from dbt_charts.core.text.format_d3 import (
    TimeLocaleDefinition,
    house_locale_from_wire,
    regional_scope,
)


@dataclass(frozen=True)
class BoardFacts:
    host: HostFacts
    document: Document

    @classmethod
    def of(cls, compiled: _engine.CompiledBoard) -> BoardFacts:
        return cls(
            parse_host_facts(compiled.host_facts_json()),
            parse_document(compiled.document_json()),
        )

    @cached_property
    def queries_by_name(self) -> dict[str, HostQuery]:
        """The queries under the stored name a chart or variable reads them by."""
        return {query["name"]: query for query in self.host["queries"].values()}

    @property
    def variables(self) -> dict[str, HostVariable]:
        return {variable["name"]: variable for variable in self.host["variables"]}

    @property
    def charts(self) -> Mapping[str, HostChart]:
        return self.host["charts"]

    def drawn(self, plan: QueryPlan) -> dict[str, HostChart]:
        """The charts the plan holds: a render scoped to one tab plans that tab's charts only."""
        return {
            chart_id: chart
            for chart_id, chart in self.charts.items()
            if chart_id in plan["chart_queries"]
        }

    @property
    def document_charts(self) -> dict[str, DocumentChart]:
        return {chart["id"]: chart for chart in self.document["charts"]}

    @property
    def boards(self) -> list[HostBoard]:
        return self.host["boards"]

    @property
    def tab_variables(self) -> set[str]:
        return _tab_variables(self.document["layout"])

    @contextmanager
    def regional(self) -> Generator[None]:
        """The board's own language, locales, week start and time zone."""
        regional = self.host["regional"]
        time_locale: TimeLocaleDefinition = json.loads(regional["time_locale"])
        with regional_scope(
            house_locale_from_wire(regional["format_locale"]),
            time_locale,
            regional["week_start"],
            ZoneInfo(regional["zone"]),
            language=regional["language"],
        ):
            yield


def _tab_variables(layout: DocumentLayout) -> set[str]:
    """Every tab variable in ``layout`` and the boards nested in it."""
    names = {layout["tabs"]["variable"]} if layout["tabs"] else set()
    for item in layout["items"]:
        if item["kind"] == "board":
            names |= _tab_variables(item["layout"])
    return names
