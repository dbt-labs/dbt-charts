"""The config no longer carries a projections section."""


class TestProjectionsConfigRemoved:
    """Verify the projections section is no longer in config."""

    def test_no_projections_in_compiled_config(self):
        from dbt_charts.core.config import get_config

        config = get_config()
        assert not hasattr(config, "projections")
