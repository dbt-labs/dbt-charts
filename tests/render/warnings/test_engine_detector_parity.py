"""The engine's warnings equal the Python detectors' over the warning corpus, in every code the engine anchors.

The corpus is every test that renders a board for a warning (`render/warnings/`, the `*warning*` and `*oracle*`
e2e files of `core/render/`). It runs in a child pytest under the `_engine_detector_relay` plugin, with the engine
forced, which compares each `run_all` against the warnings the engine drew that render. The child's own pass or
fail is another test's business; this one reads the log it wrote: not one `diff` and not one `generic_failed`.
"""

from __future__ import annotations

import collections
import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

from ..._paths import DBT_CHARTS_DIR

_TESTS = DBT_CHARTS_DIR / "tests"
_CHILD = "ENGINE_DETECTOR_PARITY_CHILD"

# An anchored code no corpus test reaches through the engine: a gap this test names rather than hides.
_UNCOVERED = frozenset(
    {
        "WARN-PATTERN-FALLBACK-FLAT",
        "WARN-TABLE-ALIGN-NO-VISIBLE-EFFECT",
    }
)


def _corpus() -> list[str]:
    here = Path(__file__).resolve()
    files = {
        *(_TESTS / "render" / "warnings").glob("test_*.py"),
        *(_TESTS / "core" / "render").glob("test_*warning*.py"),
        *(_TESTS / "core" / "render").glob("test_*oracle*.py"),
    }
    return sorted(str(path) for path in files if path != here)


@pytest.mark.timeout(600)
@pytest.mark.skipif(
    os.environ.get(_CHILD) == "1", reason="the child run is the corpus, not this test"
)
def test_every_engine_warning_equals_its_detectors(tmp_path: Path) -> None:
    log = tmp_path / "relay.jsonl"
    env = {
        **os.environ,
        _CHILD: "1",
        "ENGINE_DETECTOR_RELAY_LOG": str(log),
        "DCT_RENDER_ENGINE": "engine",
        "PYTHONPATH": os.pathsep.join(
            filter(None, [str(_TESTS), os.environ.get("PYTHONPATH")])
        ),
    }
    command = [
        sys.executable,
        "-m",
        "pytest",
        "-p",
        "_engine_detector_relay",
        "-p",
        "no:cacheprovider",
        "-q",
        "--tb=no",
        "-n",
        "2",
        *_corpus(),
    ]
    child = subprocess.run(
        command, env=env, check=False, capture_output=True, text=True, timeout=580
    )
    rows = (
        [json.loads(line) for line in log.read_text(encoding="utf-8").splitlines()]
        if log.exists()
        else []
    )
    drawn = [row for row in rows if not row.get("fallback")]
    problems = [row for row in drawn if row["kind"] in ("diff", "generic_failed")]
    assert not problems, "\n".join(
        json.dumps(row, default=str) for row in problems[:10]
    )
    covered = collections.Counter(
        row["code"] for row in drawn if row["kind"] == "parity"
    )
    assert len(covered) >= 40, (
        sorted(covered),
        child.stdout[-2000:],
        child.stderr[-1000:],
    )
    assert not _UNCOVERED & set(covered), (
        "a code in _UNCOVERED is now covered: take it off the list"
    )
