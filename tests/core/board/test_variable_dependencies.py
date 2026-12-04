"""Tests for variable dependency extraction and tracking.

Tests the extract_variable_dependencies function and the variable_dependencies
field on queries and charts computed during normalization.
"""

from dbt_charts.core.template.jinja import extract_variable_dependencies


class TestExtractVariableDependencies:
    """Tests for the extract_variable_dependencies function."""

    def test_simple_variable(self):
        """Test extraction of simple {{ var }} reference."""
        result = extract_variable_dependencies(
            "SELECT * FROM orders WHERE region = '{{ region }}'"
        )
        assert result == {"region"}

    def test_multiple_variables(self):
        """Test extraction of multiple variables."""
        template = """
        SELECT * FROM orders
        WHERE region = '{{ region }}'
          AND category = '{{ category }}'
          AND date >= '{{ start_date }}'
        """
        result = extract_variable_dependencies(template)
        assert result == {"region", "category", "start_date"}

    def test_conditional_if(self):
        """Test extraction from {% if var %} conditionals."""
        template = "SELECT * {% if region %}WHERE region = '{{ region }}'{% endif %}"
        result = extract_variable_dependencies(template)
        assert result == {"region"}

    def test_filter_helper(self):
        """Test extraction with filter() helper - should find var, not 'filter'."""
        template = "SELECT * FROM orders WHERE {{ filter('region', region) }}"
        result = extract_variable_dependencies(template)
        assert result == {"region"}
        assert "filter" not in result

    def test_filter_date_range_helper(self):
        """Test extraction with filter_date_range() helper."""
        template = (
            "SELECT * FROM orders WHERE {{ filter_date_range('date', date_range) }}"
        )
        result = extract_variable_dependencies(template)
        assert result == {"date_range"}
        assert "filter_date_range" not in result

    def test_queries_namespace(self):
        """Test that queries namespace is filtered out."""
        template = (
            "SELECT * FROM {{ queries.base_query }} WHERE region = '{{ region }}'"
        )
        result = extract_variable_dependencies(template)
        assert result == {"region"}
        assert "queries" not in result

    def test_no_variables(self):
        """Test plain string with no Jinja syntax."""
        result = extract_variable_dependencies(
            "SELECT * FROM orders WHERE status = 'active'"
        )
        assert result == set()

    def test_empty_string(self):
        """Test empty string."""
        result = extract_variable_dependencies("")
        assert result == set()

    def test_none_input(self):
        """Test None input."""
        result = extract_variable_dependencies(None)
        assert result == set()

    def test_complex_sql(self):
        """Test complex SQL with multiple patterns."""
        template = """
        SELECT
          o.order_id,
          o.revenue
        FROM orders o
        JOIN products p ON o.product_id = p.product_id
        WHERE o.order_date >= '{{ start_date }}'
          AND o.order_date <= '{{ end_date }}'
          {% if region %}AND o.region = '{{ region }}'{% endif %}
          {% if category %}AND p.category = '{{ category }}'{% endif %}
          {% if min_revenue %}AND o.revenue >= {{ min_revenue }}{% endif %}
        ORDER BY o.order_date
        """
        result = extract_variable_dependencies(template)
        assert result == {"start_date", "end_date", "region", "category", "min_revenue"}

    def test_title_template(self):
        """Test extraction from chart title template."""
        template = "Sales Report{% if region %} - {{ region }}{% endif %}"
        result = extract_variable_dependencies(template)
        assert result == {"region"}

    def test_invalid_syntax_returns_empty(self):
        """Test that invalid Jinja syntax returns empty set (doesn't crash)."""
        result = extract_variable_dependencies("Hello {{ name ")  # unclosed
        assert result == set()

    def test_dbt_builtin_as_call_not_in_deps(self):
        """{{ source('schema', 'table') }} — source used as a call — is not a user dep."""
        result = extract_variable_dependencies(
            "SELECT * FROM {{ source('myschema', 'mytable') }}"
        )
        assert "source" not in result

    def test_dbt_builtin_bare_is_in_deps(self):
        """{{ source }} as a bare name ref IS an (undefined) user dep."""
        result = extract_variable_dependencies("SELECT * FROM {{ source }}")
        assert "source" in result

    def test_ref_as_call_not_in_deps(self):
        """{{ ref('model') }} — ref used as a call — is not a user dep."""
        result = extract_variable_dependencies("SELECT * FROM {{ ref('fct_orders') }}")
        assert "ref" not in result
