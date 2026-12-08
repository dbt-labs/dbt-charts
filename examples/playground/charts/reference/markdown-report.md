---
board:
  title: Regional sales report
  source: examples_db
  variables:
    region:
      options:
        static: [North, South, East, West]
      default: North
  queries:
    weekly_revenue: |
      SELECT
        DATE_TRUNC('week', date) AS week,
        SUM(revenue) AS revenue
      FROM ecommerce_orders
      WHERE region = {{ region }}
      GROUP BY week
      ORDER BY week
    top_products: |
      SELECT
        product,
        category,
        SUM(revenue) AS revenue
      FROM ecommerce_orders
      WHERE region = {{ region }}
      GROUP BY product, category
      ORDER BY revenue DESC
      LIMIT 5
---
A `.md` file under `charts/` is a board. The frontmatter's `board:` key holds
the title, the `region` variable and the shared queries; the prose below is
plain Markdown, and each `charts` fence places a chart where it sits.

## Revenue in the {{ region }} region

Weekly revenue for the region picked above. Change the region and every chart
and every mention of it in the prose follows.

```charts
type: line
query: weekly_revenue
x: week
y: revenue
```

## Top products

The five products that brought in the most revenue in the {{ region }}
region.

```charts
type: table
query: top_products
```

A fence can also hold a whole board, the name of a chart the frontmatter
defines, or the path of another board file.
