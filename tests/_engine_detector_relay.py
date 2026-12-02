"""Pytest plugin: for every `run_all` the detector registry makes, compare what the Python detectors
reported with the warnings the engine drew that render, as the sinks record them.

Each (code, chart) pair is one row of the JSON-lines file named by `ENGINE_DETECTOR_RELAY_LOG`:
`parity` when the two sides hold the same (message, path, field, fix) keys, `diff` when they do not
(`only_detector` and `only_engine` hold the first key found on one side only), `generic_failed` when the
engine's params cannot word the code, `no_detector_result` when no detector reported it. A row with
`fallback` true came from the legacy chart-renderer draw, which carries no anchors and goes with the fallback.
Only the warnings of a call the sinks record from (`record_warnings`, not `measuring`) are compared:
a sizing probe's warnings are never reported.
"""

from __future__ import annotations

import collections
import json
import os
from collections.abc import Sequence
from pathlib import Path
from typing import Any

import pytest

from dbt_charts import _engine

_LOG = os.environ["ENGINE_DETECTOR_RELAY_LOG"]
_current: dict[str, str] = {"test": ""}


@pytest.hookimpl(tryfirst=True)
def pytest_runtest_setup(item: pytest.Item) -> None:
    _current["test"] = item.nodeid


def _write(row: dict[str, Any]) -> None:
    row["test"] = _current["test"]
    with Path(_LOG).open("a", encoding="utf-8") as log:
        log.write(json.dumps(row, default=str) + "\n")


def _key(diagnostic: Any) -> tuple[Any, ...]:
    return (diagnostic.message, diagnostic.path, diagnostic.field, diagnostic.fix)


def pytest_configure(config: pytest.Config) -> None:
    from dbt_charts.core.compile.engine import wire_diagnostic
    from dbt_charts.core.render import engine, engine_cell, engine_router, renderer
    from dbt_charts.core.render.warnings import registry

    seen: list[tuple[str, dict[str, Any]]] = []
    original_record = engine.record_engine_warnings

    def record(
        chart_id: str,
        width: float,
        warnings: Sequence[Any],
        authored: Any,
        **kwargs: Any,
    ) -> None:
        if kwargs.get("record_warnings") and not kwargs.get("measuring"):
            for warning in warnings:
                seen.append(
                    (
                        chart_id,
                        {**dict(warning), "_fallback": bool(kwargs.get("fallback"))},
                    )
                )
        return original_record(chart_id, width, warnings, authored, **kwargs)

    engine.record_engine_warnings = record
    engine_cell.record_engine_warnings = record
    engine_router.record_engine_warnings = record

    original_run_all = registry.run_all

    def run_all(ctx: Any) -> Any:
        results = original_run_all(ctx)
        drawn = list(seen)
        seen.clear()
        sides: dict[tuple[str, str | None], tuple[list[Any], list[Any]]] = (
            collections.defaultdict(lambda: ([], []))
        )
        fallback: dict[tuple[str, str | None], bool] = {}
        for result in results:
            sides[(result.code, result.chart)][0].append(_key(result))
        for chart_id, warning in drawn:
            code = warning["code"]
            if not code.startswith("WARN-"):
                continue
            wire: _engine.CompileDiagnostic = {
                "code": code,
                "params": {**warning.get("params", {}), "chart_id": chart_id},
                "level": "warning",
                "related": [],
            }
            anchored = engine.anchor_text(warning.get("path"))
            if anchored is not None:
                wire["path"] = anchored
            elif "path" in wire["params"]:
                wire["path"] = wire["params"]["path"]
            if warning.get("field") is not None:
                wire["field"] = warning["field"]
            try:
                relayed = wire_diagnostic(wire)
            except (KeyError, TypeError, ValueError) as error:
                _write(
                    {
                        "code": code,
                        "kind": "generic_failed",
                        "detail": repr(error)[:200],
                    }
                )
                continue
            relayed = relayed.model_copy(update={"chart": chart_id})
            if relayed.path is None:
                relayed = relayed.model_copy(update={"path": f"charts.{chart_id}"})
            sides[(code, chart_id)][1].append(_key(relayed))
            fallback[(code, chart_id)] = warning["_fallback"]
        for (code, chart), (detected, engine_side) in sides.items():
            if not engine_side:
                continue
            row: dict[str, Any] = {
                "code": code,
                "fallback": fallback.get((code, chart)),
            }
            if not detected:
                _write({**row, "kind": "no_detector_result"})
            elif sorted(detected, key=str) == sorted(engine_side, key=str):
                _write({**row, "kind": "parity"})
            else:
                only_detector = [key for key in detected if key not in engine_side]
                only_engine = [key for key in engine_side if key not in detected]
                _write(
                    {
                        **row,
                        "kind": "diff",
                        "only_detector": [str(key)[:160] for key in only_detector[:1]],
                        "only_engine": [str(key)[:160] for key in only_engine[:1]],
                        "detected": len(detected),
                        "drawn": len(engine_side),
                    }
                )
        return results

    registry.run_all = run_all
    renderer.run_all = run_all
