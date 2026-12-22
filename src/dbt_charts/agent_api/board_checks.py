"""The one stateless check set of a compiled board: what `dct validate`, the editor
buffer and Cloud's save gate all report."""

from __future__ import annotations

from dbt_charts import _engine
from dbt_charts.core.dbt_model_columns import check_model_columns
from dbt_charts.core.dbt_ref_check import check_manifest_refs
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.engine.compile import wire_diagnostic
from dbt_charts.core.engine.host_facts import parse_host_facts
from dbt_charts.core.link_targets import check_link_targets
from dbt_charts.core.project import Project


def check_compiled(
    compiled: _engine.CompiledBoard,
    project: Project,
    relpath: str | None,
    *,
    project_checks: bool = True,
) -> tuple[list[Diagnostic], list[Diagnostic]]:
    """The errors and warnings of *compiled*: the engine's compile findings and
    validate findings, then the project checks that read the manifest and the
    boards beside it. A board with no path has no link targets to check; a
    caller whose project config did not load passes ``project_checks=False``."""
    found = [
        wire_diagnostic(wire)
        for wire in (*compiled.diagnostics(), *compiled.validate_findings())
    ]
    errors = [d for d in found if d.level == "error"]
    warnings = [d for d in found if d.level == "warning"]
    if not project_checks:
        return errors, warnings
    facts = parse_host_facts(compiled.host_facts_json())
    # A board declares no sources of its own; the project's are the registry.
    for diagnostic in check_manifest_refs(facts["queries"], project):
        (errors if diagnostic.level == "error" else warnings).append(diagnostic)
    for diagnostic in check_model_columns(facts["queries"], project):
        if diagnostic.level == "warning":
            warnings.append(diagnostic)
        elif diagnostic not in errors:
            errors.append(diagnostic)
    if relpath is not None:
        warnings += check_link_targets(facts["links"], project, relpath)
    return errors, warnings
