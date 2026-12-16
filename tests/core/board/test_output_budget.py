"""Tests for the render-scoped cumulative output budget.

Covers the primitive (dbt_charts.core.template.output_budget) and its
wiring into render_parameterized (parameterized.py), the highest-traffic Jinja
render call site, called roughly fifteen times per board across the compile,
normalize, render and execute stages. Another authored-template render site
(chart label templates) draws from the same shared budget directly; covered
separately where it's exercised, not repeated here.
"""

from __future__ import annotations

import contextvars
from concurrent.futures import ThreadPoolExecutor

import pytest

from dbt_charts.core.errors import TemplateOutputTooLargeError
from dbt_charts.core.template.output_budget import (
    TemplateOutputBudgetExceeded,
    draw_down_template_output,
    template_output_budget,
)
from dbt_charts.core.template.parameterized import render_parameterized

# {% for i in range(99999) %}{% for j in range(99999) %}x{% endfor %}{% endfor %}
# is individually under Jinja's MAX_RANGE sandbox cap (100000) on each range(),
# but the product is 10**10 emitted characters.
_AMPLIFICATION_PAYLOAD = (
    "{% for i in range(99999) %}{% for j in range(99999) %}x{% endfor %}{% endfor %}"
)


def _loop_template(n: int) -> str:
    """A template with real Jinja syntax that emits exactly `n` literal
    characters — needed because a plain literal string with no `{{`/`{%`
    takes render_parameterized's fast no-op path
    and never reaches the render call the budget guards."""
    return f"{{% for i in range({n}) %}}x{{% endfor %}}"


class TestDrawDownPrimitive:
    def test_no_op_when_no_budget_open(self) -> None:
        # Callers outside a render scope (e.g. a unit test exercising
        # render_parameterized in isolation) render unbounded — no scope,
        # no bound.
        draw_down_template_output(10**9)  # must not raise

    def test_raises_once_ceiling_crossed(self) -> None:
        with template_output_budget(100):
            draw_down_template_output(60)
            with pytest.raises(TemplateOutputBudgetExceeded):
                draw_down_template_output(60)

    def test_cumulative_across_many_small_draws(self) -> None:
        with template_output_budget(100):
            for _ in range(9):
                draw_down_template_output(10)  # 90 total, still under
            with pytest.raises(TemplateOutputBudgetExceeded):
                draw_down_template_output(20)  # 110 total, over

    def test_scope_resets_on_exit(self) -> None:
        with template_output_budget(100):
            draw_down_template_output(90)
        # A fresh scope starts its own budget, not a continuation of the last.
        with template_output_budget(100):
            draw_down_template_output(90)  # must not raise

    def test_reentering_an_open_scope_raises(self) -> None:
        with (
            template_output_budget(100),
            pytest.raises(RuntimeError, match="already open"),
            template_output_budget(100),
        ):
            pass


class TestBudgetCrossesThreadBoundary:
    """A ContextVar does not cross ThreadPoolExecutor.submit on its own — the
    open scope's binding stays with the thread that opened it unless the
    submitter explicitly hands a copy across. execute/run.py already
    does this (`pool.submit(contextvars.copy_context().run, fn, ...)`) for
    query execution, so a budget opened around a board render still holds for
    query-template rendering that happens off the main thread. This proves
    the mechanism itself, isolated from Executor's own caching/threading."""

    def test_copied_context_shares_the_open_budget(self) -> None:
        with template_output_budget(100):
            draw_down_template_output(60)
            ctx = contextvars.copy_context()
            with ThreadPoolExecutor(max_workers=1) as pool:
                future = pool.submit(ctx.run, draw_down_template_output, 60)
                with pytest.raises(TemplateOutputBudgetExceeded):
                    future.result()


class TestRenderParameterizedBudget:
    """The nested-loop payload must raise a coded error without the process
    ever materializing the full 10**10-character output."""

    def test_cumulative_across_many_calls_one_scope(self) -> None:
        """Distinguishes a real render-scoped bound from a per-field cap:
        many renders each individually under the ceiling must still trip it
        in aggregate. (parameterized.py turns a plain `{{ variable }}` into a
        placeholder, not the value text, so the growth vector is template
        structure: a loop emitting literal text.)"""
        with template_output_budget(100):
            for _ in range(5):
                render_parameterized(
                    _loop_template(15), {}, identifier_options={}
                )  # 75 total
            with pytest.raises(TemplateOutputTooLargeError):
                render_parameterized(
                    _loop_template(30), {}, identifier_options={}
                )  # 105 total, over

    def test_amplification_payload_via_parameterized_raises(self) -> None:
        with (
            template_output_budget(1000),
            pytest.raises(TemplateOutputTooLargeError) as exc_info,
        ):
            render_parameterized(_AMPLIFICATION_PAYLOAD, {}, identifier_options={})
        assert exc_info.value.fields["emitted_bytes"] < 1000 * 10
