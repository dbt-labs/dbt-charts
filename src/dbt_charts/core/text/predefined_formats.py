"""The engine's predefined format names, read from `d3rs/src/predefined_formats.rs`.

The Rust tables are the one source; the engine formats every value with them. These
sets only tell the host which names exist (schema completions, skill pages), so they
are read once from `_engine.predefined_formats`, never restated here.
"""

from __future__ import annotations

from dbt_charts import _engine

_TABLES = _engine.predefined_formats()

# A number name with a d3 spec, by name: `{name, d3, suffix, kind}`.
PREDEFINED_SPECS = {row["name"]: row for row in _TABLES["number"]}
# A time name with a strftime spec, by name. The grain names carry none.
PREDEFINED_TIME_SPECS = _TABLES["time"]
# Names that bypass d3 (the value is already in its unit); a chart-painted slot cannot
# carry PYTHON_ONLY_NATIVE_NAMES.
PREDEFINED_NATIVE = _TABLES["native"]
PYTHON_ONLY_NATIVE_NAMES = frozenset(_TABLES["python_only_native"])
# `date_<grain>`: the engine's own axis label per date grain, meaningful in a slot only
# once a board redefines it.
GRAIN_NAMES = _TABLES["grain"]
PREDEFINED_TEXT_NAMES = frozenset(_TABLES["text"])
