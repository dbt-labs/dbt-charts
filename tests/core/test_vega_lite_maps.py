"""Tests for Vega-Lite map chart generation.

Tests the map rendering functionality in dbt_charts.core.render.vega_lite module:
- generate_map_spec() for choropleth rendering
- generate_point_map_spec() for point/bubble maps
- Data joining/lookup transforms
- Projection handling
- Geo source URL resolution
- Terminal fallback behavior
"""

from dbt_charts.core.compile.config import get_theme_style

_KPI_COMPACT = get_theme_style().charts.kpi.value.compact


# Uses make_chart fixture from tests/conftest.py


# ============================================================================
# Tests for generate_map_spec (Choropleth)
# ============================================================================


class TestGenerateMapSpecChoropleth:
    """Tests for generate_map_spec() choropleth rendering."""


class TestGenerateMapSpecEmpty:
    """Tests for generate_map_spec() with no data."""


# ============================================================================
# Tests for World Map Choropleth
# ============================================================================


class TestGenerateWorldMapSpec:
    """Tests for world map choropleth rendering."""


# ============================================================================
# Tests for US Counties Map
# ============================================================================


class TestGenerateUSCountiesMapSpec:
    """Tests for US counties map rendering."""


# ============================================================================
# Tests for generate_point_map_spec (Point/Bubble Maps)
# ============================================================================


class TestGeneratePointMapSpec:
    """Tests for generate_point_map_spec() for point maps."""


class TestGenerateBubbleMapSpec:
    """Tests for generate_point_map_spec() for bubble maps."""


class TestPointMapWithBackground:
    """Tests for point/bubble maps with background geoshape."""


# ============================================================================
# Tests for Projection Handling
# ============================================================================


class TestProjectionHandling:
    """Tests for map projection handling."""


# ============================================================================
# Tests for Geo Source URL Resolution
# ============================================================================


class TestGeoSourceResolution:
    """Tests for geographic source URL resolution."""


# ============================================================================
# Tests for City Neighborhood Presets
# ============================================================================


class TestCityNeighborhoodPresets:
    """Tests for city-level geographic presets."""


# ============================================================================
# Tests for Color Scheme Handling
# ============================================================================


class TestMapColorSchemes:
    """Tests for map color scheme handling."""


# ============================================================================
# Tests for Map Tooltips
# ============================================================================


class TestMapTooltips:
    """Tests for map tooltip generation."""


# ============================================================================
# Tests for Data Type Handling
# ============================================================================


class TestMapDataTypes:
    """Tests for map data type handling."""


# ============================================================================
# Tests for Map Type Aliases
# ============================================================================


class TestMapTypeAliases:
    """Tests for map type aliases."""


# ============================================================================
# Tests for Autosize Configuration
# ============================================================================


class TestMapAutosize:
    """Tests for map autosize configuration."""


# ============================================================================
# Integration-style Tests
# ============================================================================


class TestMapSpecIntegration:
    """Integration-style tests for complete map specifications."""
