from metricflow_sql.compiler.catalog.semantic import SemanticCatalog
from sqlglot.dialects.dialect import NormalizationStrategy

class Cluster:
    def __init__(
        self,
        catalogs: dict[str, SemanticCatalog] | None = ...,
        *,
        normalization_strategy: NormalizationStrategy | None = ...,
    ) -> None: ...
