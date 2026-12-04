"""A ``size:`` scale that cannot hold a negative value is a chart error.

Mark AREA cannot be negative, so the engine drops negative-size ``bubble_map`` rows with
``WARN_POINT_MAP_NEGATIVE_SIZE_VALUES`` (``render/test_geo_engine_route.py`` covers it from
a real board).
"""

from __future__ import annotations
