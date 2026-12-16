"""Letter-case transform dispatcher for dbt charts typography.

Applies at render time — after Jinja resolution but before the string reaches
an SVG <text> node or a Vega-Lite spec string field.

Supported values (the font ``case`` values):
  none       — no-op; string emitted as authored / as normalized by slug_to_text.
  upper      — str.upper() (Unicode-aware).
  lower      — str.lower() (Unicode-aware).
  sentence   — first character uppercased, remainder unchanged, except a
               leading token that is exactly `dbt`, which stays lowercase.
               Preserves acronyms and proper nouns that the author
               already capitalized.  Does NOT lowercase the rest of the
               string — that would corrupt ARR, iOS, etc.
  title      — the board language's title rule (`case.title_style` in its word
               catalog, applied by the engine): English keeps its small words
               lowercase mid-title, other cased languages capitalize the first
               word only, and CJK languages leave the text as authored.
  slug       — Machine identifier form: spaces/hyphens → underscore, lower.
               "Order Status" → "order_status".
  camel      — camelCase: first word lower, subsequent words capitalized.
               "order status" → "orderStatus".
"""

from __future__ import annotations

from collections.abc import Mapping
from typing import Literal

from dbt_charts import _engine
from dbt_charts.core.text.board_text import active_language
from dbt_charts.core.text.humanize import sentence_case, slug_to_text

CaseValue = Literal["none", "sentence", "title", "upper", "lower", "slug", "camel"]


def apply_case(text: str, case: CaseValue) -> str:
    """Apply a letter-case transform to *text* and return the result.

    Args:
        text: The string to transform.  May be empty.
        case: One of 'none', 'upper', 'lower', 'sentence', 'title', 'slug', 'camel'.

    Returns:
        The transformed string.
    """
    if case == "none":
        return text
    if case == "upper":
        return text.upper()
    if case == "lower":
        return text.lower()
    if case == "sentence":
        return sentence_case(text)
    if case == "title":
        return _engine.apply_case(active_language(), text, "title")
    if case == "slug":
        # Machine form: spaces/hyphens → underscore, all lowercase.
        return text.replace(" ", "_").replace("-", "_").lower()
    if case == "camel":
        # camelCase: lower the first word, capitalize subsequent words.
        words = text.replace("-", " ").replace("_", " ").split()
        if not words:
            return text
        return words[0].lower() + "".join(w.capitalize() for w in words[1:])


def field_title(field: str, field_labels: Mapping[str, str]) -> str:
    """Text a surface paints for a field an author gave no surface-level label.

    The chart's authored ``field_labels`` entry, verbatim; else the tokenized
    column name (``order_month`` → ``Order month``), sentence-cased.
    """
    label = field_labels.get(field)
    return label if label is not None else slug_to_text(field)
