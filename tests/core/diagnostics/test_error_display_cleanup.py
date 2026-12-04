"""Regression tests for error display cleanup.

Pins the new contract after the legacy formatter paths are removed:
1. Extra-forbidden pydantic errors populate range/path on Diagnostic rather
   than baking them into the message string.
2. CLI display shows relative path when file is under cwd.
3. No emoji or legacy prefix in error messages.
"""

from __future__ import annotations

from pathlib import Path, PureWindowsPath

import pytest


class TestQueryErrorNoWrapAndStringifyPrefix:
    """QueryError must not prepend "Query execution failed:" — that wrap-and-
    stringify prefix duplicates the "(query: name)" suffix already carried by
    ExecutionError, and forced a matching regex-strip in the VS Code preview
    panel. The message is the raw text, unwrapped."""

    def test_message_has_no_prefix(self) -> None:
        from dbt_charts.core.diagnostics.execution import QueryError

        err = QueryError("boom", "q1")

        assert str(err) == "boom (query: q1)", f"Got: {str(err)!r}"
        assert "Query execution failed" not in str(err)

    def test_init_has_no_prefix_message_param(self) -> None:
        import inspect

        from dbt_charts.core.diagnostics.execution import QueryError

        assert "prefix_message" not in inspect.signature(QueryError.__init__).parameters


class TestUnparseableSqlErrorUsesRegisteredTemplate:
    """UnparseableSqlError's message must be the registered ERR-UNPARSEABLE-SQL
    template, not a hand-rolled string that drifts from the generated docs."""

    def test_message_matches_registered_template(self) -> None:
        from dbt_charts.core.diagnostics.codes_execute import ERR_UNPARSEABLE_SQL
        from dbt_charts.core.diagnostics.execution import UnparseableSqlError

        err = UnparseableSqlError("boom")

        assert err.message == ERR_UNPARSEABLE_SQL.message_template.format(cause="boom")
        assert "could not be validated statically" not in err.message


class TestCliRelativePath:
    """CLI panel shows relative path when file is under cwd."""

    def test_display_path_relative_to_cwd(self, tmp_path: Path) -> None:
        from dbt_charts.cli._error_format import _display_path

        abs_file = str(tmp_path / "charts" / "missing-query.yml")
        result = _display_path(abs_file, None, cwd=tmp_path)

        assert result == "charts/missing-query.yml", f"Got: {result!r}"
        assert str(tmp_path) not in result, f"Absolute path leaked: {result!r}"

    def test_display_path_with_line(self, tmp_path: Path) -> None:
        from dbt_charts.cli._error_format import _display_path

        abs_file = str(tmp_path / "charts" / "bad.yml")
        result = _display_path(abs_file, 14, cwd=tmp_path)

        assert result == "charts/bad.yml:14", f"Got: {result!r}"

    def test_display_path_outside_cwd_stays_absolute(self, tmp_path: Path) -> None:
        from dbt_charts.cli._error_format import _display_path

        # file is under tmp_path/a; cwd is tmp_path/b — disjoint siblings
        abs_file = str(tmp_path / "a" / "bad.yml")
        unrelated_cwd = tmp_path / "b"
        result = _display_path(abs_file, None, cwd=unrelated_cwd)
        assert result == abs_file, f"Expected absolute path, got: {result!r}"

    def test_display_path_stays_posix_on_windows(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        """Host-independent regression: _display_path must call
        posix_relpath, not str(p.relative_to(base)) — the latter emits
        OS-native separators (WindowsPath.__str__ rejoins with backslash),
        rendering CLI error/warning locations as `boards\\bad.yml:14` on
        Windows. Monkeypatch the `Path` name bound in cli/_error_format.py
        to PureWindowsPath — the real, unpatched host it runs on doesn't
        matter — so the bug reproduces on any host, including POSIX CI,
        without needing a real Windows machine.
        """
        import dbt_charts.cli._error_format as error_format

        monkeypatch.setattr(error_format, "Path", PureWindowsPath)

        result = error_format._display_path(
            r"C:\proj\boards\bad.yml", 14, cwd=PureWindowsPath(r"C:\proj")
        )

        assert result == "boards/bad.yml:14", f"Got: {result!r}"
