"""Object title renderers apply ``style.title.font.case`` consistently.

Chart, table, and spark titles share the case transform. Pre-fix, Vega chart
titles ran ``apply_case`` via ``set_chart_title`` but table titles called
``prepare_title_text`` directly and skipped it — adjacent chart/table titles
disagreed on casing in any theme that set ``style.title.font.case``.
"""

from __future__ import annotations

from typing import Any

from .._engine_render import render_chart_svg
from .._svg_texts import svg_texts


def _title_case(
    case: str,
) -> dict[str, Any]:  # type-state: explicit_any — board style YAML
    return {"title": {"font": {"case": case}}}


class TestTableTitleCaseTransform:
    """Table title renderer applies ``style.title.font.case``."""

    _data = [{"col_a": "x", "col_b": 1}]

    def _render(self, title: str, case: str) -> str:
        return render_chart_svg(
            {"type": "table", "title": title},
            self._data,
            width=720.0,
            style=_title_case(case),
        )

    def test_upper_case_title_renders_in_uppercase(self) -> None:
        """style.title.font.case='upper' uppercases the table title in the SVG."""
        painted = [t.text for t in svg_texts(self._render("hello world", "upper"))]
        assert "HELLO WORLD" in painted, (
            "Table title must uppercase when style.title.font.case=='upper'. "
            "The Vega chart path applies this via apply_case in set_chart_title; "
            "the table path must agree."
        )
        assert "hello world" not in painted, (
            "Table SVG still paints lowercase 'hello world' beside the "
            "uppercased title — case transform was not applied."
        )

    def test_title_case_renders_in_title_case(self) -> None:
        """style.title.font.case='title' produces Title Case (Chicago/Gruber)."""
        svg = self._render("the rise of dashboards", "title")
        # 'the' is a stopword that Chicago title-case lowercases except as
        # first word — full input lowercased should not appear verbatim.
        assert "The Rise of Dashboards" in svg, (
            "Table title must apply Chicago title-case when "
            "style.title.font.case=='title'."
        )

    def test_none_case_leaves_title_unchanged(self) -> None:
        """style.title.font.case='none' (default) emits the authored string."""
        svg = self._render("hello world", "none")
        assert "hello world" in svg
        assert "HELLO WORLD" not in svg


class TestSparkTitleCaseTransform:
    """Spark title renderer applies ``style.title.font.case``."""

    _data = [{"k": "a", "v": 1}, {"k": "b", "v": 2}]

    def _render(self, case: str) -> str:
        return render_chart_svg(
            {"type": "spark_bar", "title": "spark narrow", "x": "v", "y": "k"},
            self._data,
            width=400.0,
            style=_title_case(case),
        )

    def test_title_case_renders_in_title_case(self) -> None:
        assert "Spark Narrow" in self._render("title"), (
            "Spark title must apply Chicago title-case when "
            "style.title.font.case=='title' (matches chart and table)."
        )

    def test_upper_case_renders_in_uppercase(self) -> None:
        assert "SPARK NARROW" in self._render("upper")
