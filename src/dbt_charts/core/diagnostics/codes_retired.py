"""Warning codes an earlier release or Cloud shipped and a later one removed.

A project config that suppresses one must keep loading: the code can no longer
fire, so the entry is dead weight rather than a typo, and
``validate_suppression_codes`` says so once. Lives beside ``codes``, which the
registry-emission scan treats as a declaration rather than an emit site.
"""

from __future__ import annotations

RETIRED_WARNING_CODES: frozenset[str] = frozenset(
    {
        "WARN-CUSTOM-COLOR-MISMATCH",
        "WARN-FANOUT-RISK",
        "WARN-H1-BODY-NO-TITLE",
        "WARN-LIKELY-CURRENCY-OR-PERCENT-MISSING-FORMATTER",
        "WARN-PIE-TOO-MANY-SEGMENTS",
        "WARN-REDUNDANT-AUTHORED-DEFAULT",
        "WARN-REDUNDANT-AUTHORED-LABEL",
        # A static export never drops its cap note (the pager shows the true page count), so it could not fire; the text
        # format's page counts are the engine's finished line now.
        "WARN-STATIC-PAGINATION-CAPPED",
        "WARN-TABLE-CRAMPED",
        "WARN-VALUE-LABELS-CROWD-WIDTH",
        "WARN-VALUE-LABELS-THINNED",
    }
)
