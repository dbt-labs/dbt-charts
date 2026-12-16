# pyright: reportUndefinedVariable=false, reportUnusedExpression=false
# vulture-whitelist.py — confirmed dynamic-name false positives.
#
# Each entry MUST have a `# WHY:` line that names the specific dynamic-dispatch
# surface (Django `clean_<field>`, lark `visit_<rule>`, registry `_register("name")`,
# etc.). If you can't write one, the symbol is probably dead — delete it instead
# of whitelisting it.
#
# This file is input to vulture, not runnable Python — entries are bare names
# scattered across the codebase, so the file is not importable. Vulture's own
# `--make-whitelist` emits the same bare-name format. Ruff B018/F821 are
# suppressed for this path in ruff.toml [lint.per-file-ignores].

# === Duck-typed adapter stub (tests/core/inspect/test_sources_dbt.py) ===
# WHY: this stub's execute(sql, fetch) matches a real warehouse adapter's
# execute() signature for duck-typing purposes; the stub always returns the
# same fixed result regardless of fetch.
fetch  # tests/core/inspect/test_sources_dbt.py:793 (stub execute())
