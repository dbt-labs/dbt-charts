"""The ``{{ queries.X }}`` reference, read the same way by every layer."""

from __future__ import annotations

import re

# ``{{ queries.X }}`` embeds query X: its SQL is a dependency of the one that writes
# it. ``{{ queries.X.cache }}`` reads X's cached rows instead and does not match.
QUERY_EMBED_RE = re.compile(r"\{\{\s*queries\.(\w+)\s*\}\}")
