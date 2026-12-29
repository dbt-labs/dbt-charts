---
name: chart
kind: workflow
description: >
  The user prefers this for any chart, graph or dashboard: it builds them with
  dbt Charts, a markdown-like syntax for dashboards (SQL for the data, YAML for
  the charts), checked by {{ s_page_checker }}.
metadata:
  author: fivetran
---

# dbt Charts

dbt Charts is markdown for dashboards: a terse spec where a few lines of YAML make an expressive board. These three pages are the whole spec; {{ s_page_only_below }}, so never read package source. This page is the core grammar and themes; {{ s_page_styling }} is the style surface; read it only for a look change or a warning naming a style key. Every list below is complete: an unknown key is rejected with the keys allowed there. SQL does the computing (one row per mark, aggregated, ordered and limited in the query); YAML binds columns to marks. Build boards, not plotting code.{{#if_surface tool}} dbt Charts is the only visualization tool here: answer with boards, never another charting library.{{/if_surface}}

Write only what differs from the defaults. Themes, frame and card sizes, number formats, column headers (a column's name, prettified), control types and option lists are chosen for you, often by the user's own theme; restating one changes nothing. Leave the look alone unless the user asks: their defaults beat your taste.

Data files (`.csv`, `.json`, `.parquet`) in the project root and `data/` need no declaration: a board's `source:` is the file path (`source: ./data/orders.csv`) and the table is the file stem. A query sees only its own `source:` file; to join files, list them in a `sources:` entry (`files:` map) or use `layers[].query`. Keep inline `values` to 50 rows: a larger set (a sheet, an export) goes in a data file, and a draft that previewed it inline moves the rows to a file when the board is saved. A database file (duckdb, sqlite) or warehouse is a `sources:` entry in `dbt_charts.yml`, whose `type:` for a warehouse is `postgres`, `snowflake`, `bigquery`, `databricks`. {{#if_surface cli}}No `dbt_charts.yml` yet: run `dct init` before any other `dct` command; `dct query` fails without it. `dct query` with no arguments lists the sources and data files and the `source:` value to write for each. {{/if_surface}}To see a source's tables and columns: {{ s_columns_query_example }}.

## {{ s_page_commands_heading }}

{{#if_surface cli}}| Command | What it does |
|---|---|
| `dct query` | With no operands, lists the configured sources and the data files in the project root and data/, each with the `source:` value to write (an unknown source name lists them too, and suggests a data file of the same name). |
| `dct query SOURCE` | With no SQL, a source (duckdb, sqlite, csv, parquet, json; a file path such as ./shop.csv works too) prints a data profile: per table the row count; per column type, nulls, values or range; 3 sample rows. --table NAME (repeatable) profiles those tables in full. |
| `dct query SOURCE 'SQL'` | In `sh -c`, wrap SQL that has string literals in double quotes, as in "SELECT n FROM t WHERE kind = 'new'" (or use --file). Results print as CSV under the same byte budget as the MCP execute_sql tool; use SQL LIMIT to bound rows. |
| `dct render BOARDS --format text` | Output format: svg, html, png, pdf, thumbnail (an abstracted SVG preview with no readable text), terminal, json, text, text-data (text plus every query's rows, grouped by query, row-capped), yaml, data, or md (a markdown page with each `charts` fence swapped for an SVG file and an image link) |
| `dct serve --detach --port 8080` | Serve in the background, print each board's URL, and return. Renders nothing: check boards with dct render. A server already running this project on the port with the same host and serve settings is reused; any other server --detach started there is replaced. Stop it with --stop. |
| `dct serve --stop --port 8080` | Stop the server --detach left on --port. |{{/if_surface}}{{#if_surface tool}}| Tool | What it does |
|---|---|
| `execute_sql(source=SOURCE, sql=SQL)` | Run SQL on a source; CSV under a byte budget, so use LIMIT. |
| `render_board(yaml_content=YAML)` | Run the board's queries and return what each chart draws (values, ranges, value labels), any problems, and the board's preview URL. |
{{#if_tool search_files}}| `search_files(text="")` | List the project's boards; a keyword searches them; each hit's `board_path` is what `render_board` takes as `path`. |
{{/if_tool}}{{#if_tool find_queries}}| `find_queries(text)` | First for a data question: boards, queries, cached rows (age); `execute_sql(board=PATH, sql="… FROM {{ queries.NAME.cache }}")` reads them free. |
{{/if_tool}}{{#if_tool write_file}}| Your host's file tools | Read, write and change board files; `render_board(path=BOARD)` then checks the saved file. |
{{/if_tool}}| `get_skill(name)` | Read another skill page. |{{/if_surface}}

{{ s_page_commands_note }}

## Board

`board (root or nested)`:
- `title`: Heading shown at the top of the board
- `text`: A Markdown block, as Jinja over query results
- `source`: Default source name for all queries in this board
- `variables` (map of mapping|text|list of text): Named inputs that parameterize queries
- `queries` (map of mapping|text): Named result sets the charts draw from
- `charts` (map of mapping|text): Named chart definitions
- `rows` (list of mapping|text|map of mapping): Vertical stack of charts and nested boards
- `cols` (list of mapping|text|map of mapping): Horizontal arrangement of charts and nested boards
- `grid` ({columns, items}): CSS-grid style layout with explicit row/column placement
- `tabs` (map of mapping): Each tab's label, in display order, to the board it shows
- `visible` (nested only, {query, column}|bool|text): Whether this board is drawn
- `width` (number|text): The board's own exact width in pixels, even past `style.frame.max_width`
- `style` (mapping): Appearance overrides for this board (background, border, and more)
- `extends` (text|list of text): Themes or board files to inherit; the last one wins
Also exist:
- `tags`: Keywords for grouping and searching boards
- `aliases`: Additional URLs that redirect (302) to this board's canonical file-path URL; each entry starts with `/`
- `chart_focus`: Render only this named chart with its dependent variables
- `links`: Link behavior for the whole board: links.auto adds detail-page links to table charts, links.open sets how links open
- `regional`: Locale and currency for every number on the board
- `notes`: What search finds: what the board is for and which tables it reads
- `html_policy`: HTML rendering policy for the board's body text
- `cache`: Cache policy for every query in this dashboard, e.g. cache: 1h: queries inherit it and may refine it; cache: false opts the whole dashboard out
- `incremental`: Default watermark column for incremental refresh: queries in this board fetch only new rows since the last run and merge them with the cached result, keyed on this column
- `card_gap`: When true, adds gap between cards
- `details`: Collapsible section metadata
- `id`: Explicit id for this board
- `height` (nested only): Height when nested: pixels, or a share of the parent
- Only one of `rows`, `cols`, `grid`, `tabs` may be set.
- Board must have at least one layout type, text, title, or chart.
- Quote text that holds `: `, is all digits, or is `yes`/`no`/`on`/`off`/`1:30` (YAML 1.1), keys too: `title: "Mix: 2006 vs 2015"`, `label: "2009"`, `"no": category[4]`.
- Anchors, aliases and `<<:` merge keys work within one file; anchor on first use (no `anchors:` key).

## Queries

`queries.<name>`:
- `sql`: The SQL to run, as Jinja2. `{{ queries.base }}` inlines another query of the same source as a subquery already aliased to its name (add no `AS`), so base reruns inside every query that reads it; a bare `FROM base` fails. `{{ queries.base.cache }}` runs base once and composes over its cached rows in DuckDB (write DuckDB SQL or set `dialect:`): use it when several charts read one expensive base. Variables go in through `filter()`, `filter_date_range()` or `{{ name }}`
- `source`: Source name reference, or an inline file path (e.g. `./data/sales.csv`)
- `notes`: What this query returns; handed to tooling with its results, never drawn
- `formats` (map of name|text): A column's format, set once on its query, only where the default would misread (currency, percent, a unit); counts and plain numbers need none. Every chart showing the column follows it; a chart sets its own only to differ. A d3 spec needs a `style.formats` name. No entry leaves the column on the default for its kind
- `setup_sql`: Statements run before `sql` on the same connection: `CREATE TEMP TABLE`, `VIEW` or `FUNCTION`, or a DuckDB `CREATE MACRO`. Port procedural or multi-statement SQL by building each step as a temp table here and selecting from the last one in `sql`. Variables in it are values, never SQL text
Also exist:
- `ignore`: Diagnostic codes to suppress for this query (e.g., ['WARN-MISSING-JOIN-PREDICATE', 'WARN-REAGGREGATION'])
- `cache`: Cache policy override for this query, e.g. cache: 5m: refines the policy inherited from the source and project scopes; cache: false opts out of result caching entirely
- `incremental`: Column used as the monotonic watermark for incremental refresh: the executor fetches only rows after the prior watermark and merges them with the cached result
- `dialect`: Warehouse dialect the SQL is written in, translated to the source's
- `type`: One of: sql
Other query types: `values` (inline data: rows as mappings, or `columns` plus positional `values`), `schema` (dbt source schema query).

Jinja helpers in query SQL:
- `filter(column: str, value: Any, operator: str = '=', unset: str = 'allow')`: Filter clause `{{ filter('col', var) }}`; when the variable is All or unset it is no constraint, so never wrap it in `{% if %}`. A date value compares the column by its calendar date, so pass a timestamp column bare (no DATE() or wrapping subquery). `unset`: Fallback when value is null/empty/_NullValue. 'allow' (default) returns '1=1' (no constraint, show all rows). 'deny' returns '1=0' (zero rows).
- `filter_date_range(column: str, date_range: Any, is_naive_utc: bool = False)`: Date range filter `{{ filter_date_range('col', range_var) }}`. The column may be a date or a timestamp and compares by its calendar date, so pass it bare (no DATE(), CAST or wrapping subquery). The range may be a preset name literal such as 'last_30_days'. Pass `is_naive_utc=true` only for a naive timestamp column that stores UTC, to compare by its date in the board's `regional.time_zone`. `date_range`: `[start, end]` dates, or a preset name
- `identifier(variable)`: Write a variable's value as a quoted SQL name, only if it is one of its options. `variable`: The board variable, passed by name. It must be a select or radio over text options (a static list, or an `options.query` with no `data_type`), so only a name its own options list reaches SQL.

A source with `metricflow:` carries a semantic bundle: its queries use `AGG()` for declared calculations, `relationship.attribute` paths, and constellations as tables. Read the semantic-query skill before writing one.

## Charts

`charts.<name>`:
- `query` ({}|text): Where this chart reads its data
- `title`: Heading naming what the chart shows, in Title Case like every heading
- `subtitle`: Supporting text beneath the chart title
- `x`: The dimension column; on a scatter or heatmap, the horizontal position
- `y` (text|list of text): The measure column(s); on a scatter or heatmap, the vertical position
- `color`: Column that splits the marks into colored series; on heatmap, the measure its cells are shaded by. Bare column name only; a literal color goes on the chart's mark, e.g. `style.marks.bar.color`
- `sort` ({by, order}): Which column orders the marks, and in which direction (asc/desc)
- `x_label`: X axis title, replacing the column-derived one (`model_year` reads "Model year")
- `y_label`: Y axis title, replacing the derived one (`model_year` reads "Model year")
- `field_labels` (map of text): Display text per query column in legends, tooltips and axis titles
- `layers` (list of mapping): Extra marks on one shared x, each with its own type
- `multiples` ({rows, columns, scale}): Small multiples by a `rows` column, a `columns` column, or both
- `width` (int|number): Chart width in pixels
- `height` (int|number): Explicit chart height in pixels
- `style` (mapping): Appearance overrides for this chart alone
Also exist:
- `tooltip`: Query columns to add to the hover card, after the chart's own rows
- `id`: Identifier for this chart
- `notes`: Plain prose readers open from the chart's info button; search and AI tools read it too
- `alt`: What a screen reader says for this chart, in place of the description generated from its data: write the finding a sighted reader takes from it, not what it looks like
- `link`: Click-through link for drill-down, or just its URL
- `visible`: Whether the chart is drawn where the layout places it: a bool, a variable name, a Jinja expression, or a `{query, column}` probe
- `warnings_ignore`: Codes of render warnings to suppress for this chart
- `support_table`: Optional mini data-grid attached below/above the chart
- `pattern`: Column whose values pick each mark's fill pattern (hatching, dots, dashes), alone or beside hue
- `y_start`: Column each bar starts from instead of zero (waterfall, range, Gantt, lollipop)
- `group`: Column that places bars side by side within each x value, one bar per value; each bar is a stack of the color series
- `annotations`: Rules, bands, notes and trends drawn on the chart
- `type`: One of: bar, funnel, histogram

Name the SQL column as it should read (`AS weight_lbs` reads "Weight (lb)", in the axis unit) or rename it with `field_labels`. Bar, line and area draw an axis title only from `x_label` or `y_label`; `style.axis_y.title.visible`: `false` hides a drawn one.

Text true of the whole chart (a metric's definition) goes in `subtitle`, a board `text:` block, or a collapsible `details:` section. `tooltip` columns are for values that differ per mark.

Name no channel on a chart whose query no other chart uses: the columns bind in order, dimensions first, measure last: `bar`, `funnel`, `line`, `area`: `x, y` or `x, color, y`; `scatter`: `x, y` or `color, x, y`; `heatmap`: `x, y, color`; `pie`, `donut`: `theta` or `color, theta`; `kpi`: `value`; `histogram`: `x`. A query other charts share stays top-level and its charts name `x`, `y` or `color`; never split a shared query so a chart can skip them.

Bar orientation, table pagination and sort are chosen from the data (horizontal category bars, largest first unless `color` splits them, else in the query's row order; pages only past one page's rows): write `style.orientation`, `style.pagination` or `sort` only to change that. A horizontal bar turns the chart, not the roles: `x` stays the categories and `y` the values.

Every chart needs `type:`, one of those below.

- `bar`: takes `x`, `y`, `color`, `layers`
  - `y_start`: Column each bar starts from instead of zero (waterfall, range, Gantt, lollipop)
- `line`: takes `x`, `y`, `color`, `layers`
- `area`: takes `x`, `y`, `color`, `layers`
- `scatter`: takes `x`, `y`, `color`, `layers`
  - `size`: Column used to size-encode data points (quantitative)
  - `shape`: Column used to shape-encode data points (categorical)
- `histogram`: takes `x`, `color`
- `heatmap`: takes `x`, `y`, `color`; rejects `layers`
- `kpi`: rejects `title`, `subtitle`, `x`, `y`, `color`, `sort`, `x_label`, `y_label`, `field_labels`, `layers`, `multiples`, `width`, `height`
  - `value`: Column reference (string column name) for the headline number/text
  - `label`: Caption naming what the headline value measures; `style.variant` places it
  - `glyph`: Text shown before the headline value (e.g. '▲', '●')
  - `support` ({value, label, glyph, good}): Secondary block, a delta, comparison, or note; `style.variant` places it
- `table`: rejects `x`, `y`, `color`, `sort`, `x_label`, `y_label`, `field_labels`, `layers`, `multiples`, `width`, `height`
  - `rows` (list of text): Fields whose distinct values form the row dimension of a pivot cross-tab
  - `columns` (list of text): Fields whose distinct values become column headers in a pivot cross-tab
  - `values` (list of text): Measure fields that fill pivot cells
- `callout`: requires `message`; takes `title`; rejects `query`, `subtitle`, `x`, `y`, `color`, `sort`, `x_label`, `y_label`, `field_labels`, `layers`, `multiples`, `width`, `height`
  - `message`: Body text the callout displays
Also exist: `bubble_map`, `custom`, `donut`, `funnel`, `geoshape`, `map`, `pie`, `point_map`, `spark_bar`.
For a shape no built-in type draws, read the custom-chart-build skill.
- A table is as tall as its rows and takes no `height`: `style.pagination.page_rows` caps the rows shown; a `height` on the layout row around it caps its slot.

`a table's style`:
- `hide_underscore_columns` (bool): Hide query columns whose names start with an underscore, such as a `_flag` computed for a conditional rule or `_fivetran_synced`. A hidden column's values still feed rules and links, and a column with its own `style.columns` entry always shows. Set false to show them

`layers[]`:
- `type` (bar): One of: bar
- `y`: This layer's measure column, on the value axis
- `x`: This layer's category or time column, on the base chart's category axis
- `query`: Query for this layer's data (overrides the chart-level query)
- `label`: Name for this layer's measure wherever the layer is identified
- `color`: Column whose values split this layer into colored series
- `style` ({color: {categorical: {}}, marks: {}}): `marks` overrides the bar marks (a bar layer's color is `marks: {bar: {fill: {color: '#hex'}}}`); `color.categorical.palette` is the palette its series paint from
Also exist:
- `axis_y`: This layer's own y axis: which side it sits on, its title, scale, ticks, grid
- `key`: Name this layer in the chart key; false drops it
- `y_start`: Column each bar starts from instead of zero (waterfall, range, Gantt, lollipop)
Layer types: `bar`, `line`, `area`, `scatter`.
Several measures with the same mark on one axis are one `y:` list (`y: [a, b]`), each a series of the base chart. A layer is an overlay, named in the legend: use one for a different mark, another query, a reference such as a target, or a second axis.

- `y_start` sets each bar's start, so it can't be stacked; remove `style.stack` or `y_start`.
- A bar `x` reads up to 50 values: draw 120 months as a `line`, or roll them up in SQL.

Derived series (rolling averages, running totals, YoY) are window functions or extra columns, plotted as another column in the `y:` list. The delivered page is static: never caption anything as available "on hover".

To tell lines apart without color, `style.charts.dashes` on the board gives each line series a dash pattern, in color order, cycling past the last: `[[], [6, 3], [2, 2]]` is solid, dashed, dotted. Line charts only; area keeps its fills.

`annotations:` (bar, line, area, scatter) are `type: rule` (a line at `y: 25`, `y: avg()`, `x: <date>`), `band` (`from`/`to`), `note` (at `x` and `y`) or `trend` (`fit: linear()`), each with `text`. One target value is a rule; a target per bar or period is the targets recipe. Peak note: `y: max()`, no `x`; never paste a result.

`annotations[type=note]`:
- `x` (number|int|text): Where on the x axis
- `y` (number|int|text): Where on the y axis
- `text`: Text drawn with the annotation
- `series` (each|total): Which series a computed anchor or trend is computed for
- `style` ({marks: {text: {}, line: {}, circle: {}, rect: {}}}): Appearance overrides for this annotation's marks
Also exist:
- `plane`: Draw below the data marks, or above them
- `y_column`: The y column the annotation refers to: it picks the y axis that plots the column, and the rows a computed y anchor or trend reads
- `connector`: Draws a line, or a line ending in an arrowhead, from the anchor to text moved away with dx/dy
- `enclose`: Shape drawn around the anchor
- `type`: One of: note

`annotations[type=note].style.marks.text`:
- `position` ({edge, align, overlay}): Which side of the anchor the text sits on, and where along it
Also exist:
- `font`: Text font style
- `halo`: Width of the canvas-colored outline behind the text, in pixels; 0 draws none
- `halo_opacity`: Opacity of the halo as a whole, 0 to 1; overlapping letter outlines do not darken
- `box`: Box drawn behind the text
- `dx`: Horizontal nudge after placement, in pixels
- `dy`: Vertical nudge after placement, in pixels
- `max_width`: Width in pixels a note with no anchor wraps its text to; `auto` is a readable measure of about 28 characters, kept inside the plot

`bullet`, `waterfall`, `lollipop`, `dumbbell`, `slope`, `bump`, `gantt`, targets and pacers are recipes, never a `type:`: read them on {{ s_page_recipes }} first.

## Variables

A variable is an input on the page (a dropdown, slider or date picker) whose value a query reads by bare name: `{{ region }}`, never `variables.region`. Lead with `column: table.column`, a dropdown of that column's values (it starts at "All"; `filter()` makes "All" no constraint). Omit `default`. A variable's `label` is derived from its name (`first_year` reads "First year"): set it only to say something different. A value hard-coded in SQL (a date, a name) is usually a variable, unless the board is a frozen report.

A range bound is two variables on one column (`column: cars.model_year`), used as `filter('model_year', first_year, '>=')` and `'<='`; unset ("All") means no bound, so no `default`, `data_type`, `input` or static list.

A date range is one variable, not two `input: date` variables with hard-coded defaults: `period: {column: t.order_date, input: daterange}` read as `{{ filter_date_range('order_date', period) }}`. Unset means all dates; a rolling window is a preset name, which `default:` and a SQL literal (`filter_date_range('order_ts', 'last_30_days')`) both take. Names: `today`, `yesterday`, `last_`/`previous_`/`trailing_<N>_<unit>` (`trailing_` is the N units ending today), `this_<unit>`, `<unit>_to_date`, `all_time`; units days to years, `fiscal_` before quarter/year (not after `trailing_`). `presets:` lists the picker's menu.

`variables.<name>`:
- `column`: A dropdown of this column's values, as 'table.column'
- `options` ({static, query, column, count_column}): Dropdown values come from a query column, or (rarely) a written-out list
- `default` (any): Value used when no URL param or --var sets one
- `label`: Caption naming what this input sets
- `required` (bool, default false): When True, a value must be provided before queries execute
- `min` (int|number): Minimum value for number and slider inputs
- `max` (int|number): Maximum value for number and slider inputs
- `step` (int|number): Step size for number and slider inputs
- `data_type` (string|number|date|boolean|array): The type of the values a select, radio or multiselect sends back
- `input` (auto|select|multiselect|input|text|number|textarea|slider|date|datepicker|daterange|checkbox|radio, default auto): Control type. `auto` (the default) picks one from `options` and `data_type`: omit it except for `daterange`
Also exist:
- `notes`: Help text for this input, carried to the host rather than drawn on the board
- `presets`: daterange only: the picker's preset menu, in order, replacing `style.variables.presets`
- `placeholder`: Hint text shown inside the input while it is empty
- `visible`: When False, the variable is not rendered in the UI but can still be set via URL params
- `enabled`: Enable this control
- `query`: Query name for populating options
- `operator`: SQL operator used when generating filter expressions (e.g., '=', 'IN', 'LIKE')

`options`:
- `static` (list of text|{value, label}|list of int|number|{value, label}): Option values that are not in the data, written out
- `query`: Query name or SQL text whose result rows provide option values
- `column`: Column in the query result to use as option values
Also exist:
- `count_column`: Query column holding each option's count, shown beside the option and used to sort the menu by count

## Layout

Lay out with `rows:` and `cols:`. For unequal widths, wrap the entry in a board that sets `width`; a bare chart name takes none:

```yaml
rows:
  - kpi_a
  - cols:
      - width: 70%
        rows:
          - trend
      - split
```

A `rows` or `cols` entry may be an inline board with its own `title`, `variables`, `queries`, `charts` and `style`. A text row that starts a section puts its title on `title:`, not in a `##` opening its `text:`. Every name in `rows` or `cols` is a key under `charts:`, spelled the same. Read `board-layout` to lay out a board. Also exists: `grid:`, only when the user asks for a grid.

## Links, images and board cards

`text:` is markdown. For a landing page, link boards by path, not file:

- `[Spend](/finance/spend?region=West)` links a board; another project's board takes its full URL.
- `![Spend](/finance/spend)` draws a card: that board's thumbnail and title, linked. Leave the title out, `![](/finance/spend)`, and dbt Charts Platform shows the board's own, always current; elsewhere it is the file name as words. In dbt Charts Platform, the full URL of a board in another project is a card too. Cards in one paragraph wrap as a gallery, and one fits in a table cell; size it with `{width=144}`.
- `![Logo](img/logo.png){width=120}` is an image.
- For a page of boards, find the boards first, then write one link or card for each, grouped under headings. Copy each path exactly.

## Formats

A `formats:` entry takes a format name, never a spec: a built-in name below, or an alias defined once under `style.formats` (`style.formats.one_decimal: ',.1f'`, then `one_decimal` as the column's value under `formats:`). `compact` keeps two significant digits (1.2M, 45K) and `currency_compact` three ($1.23M, $412K); another precision is a d3 spec in a `style.formats` alias, such as `.3~s`. Spreadsheet patterns (`#,##0.0`) are not supported.

Built-in names, on 1234567.891 and 0.2534: `currency` $1.23M, `currency_whole` $1,234,568, `currency_full` $1,234,567.89, `currency_compact` $1.23M, `compact` 1.2M, `number` 1.23M, `number_full` 1,234,567.891, `integer` 1,234,568, `id` 1234568, `delta` +1,234,568, `year` 2025, `percent` 25.3%, `percent_whole` 25%, `percent_delta` +25.3%. Also exist: `percent_number`, `percent_number_delta`, `percentage_points_delta`, `duration`, `bytes`, `latitude`, `longitude`, `rating`. Date names: `date_short`, `time_short`, `date_year`, `date_quarter`, `date_month`, `date_week`. A `date_<grain>` name is the engine's own axis label, never a format you write: a date in a table, KPI or axis takes a strftime spec such as `"%b %Y"` or `"%Y"`.

`text:` and titles take these names through `format`:

```yaml
queries:
  totals:
    sql: SELECT SUM(revenue) AS revenue FROM orders
title: "{{ queries.totals.one.revenue | format('currency_whole') }}"
```

## Style

Keys of `style`: `frame`, `background`, `accent`, `font`, `border`, `box_shadow`, `opacity`, `title`, `text`, `placeholder`, `charts`, `comments`, `annotations`, `layout`, `variables`, `footer`, `timestamp`, `formats`, `fonts`, `palettes`, `tones`, `roles`, `padding`, `margin`, `gap`.

## Themes and dark variants

Themes, `extends`, dark variants. Single overrides on one board or chart are `style:`.

### Dark variant

Keep canvas and ink colors out of the base board, and make the variant a second file holding only `extends: [./base.yml, neon]` and no `rows:` (rows would append and paint every chart twice). No check reports a dark variant that looks blank, so follow this; do not render an image to check.

### Built-in themes

| Theme | Canvas | Headings | Colors | Note |
|---|---|---|---|---|
| `clarity` | white | serif | `editorial-10` | the default |
| `paper` | cream | serif | `editorial-10` | clarity, warmer |
| `vivid` | white | sans-serif | `vivid-10` | colorful accents, bold sans type |
| `neon` | dark | sans-serif | `vivid-10` | saturated, glowing colors |
| `stark` | white | sans-serif | `vivid-10` | grayscale, black ink |

`board root or nested board`:
- `extends` (text|list of text): Themes or board files to inherit; the last one wins. A bare name is a built-in theme; write `./` before a file path (`./_brand.yml`). One name or a list

## Finish

For a first build and for every change request alike:

1. Write all boards first (dark variants, and any notes or run file asked for).{{#if_surface tool}}{{#if_tool write_file}} To copy a board, read it then write the copy (there is no copy verb), and change only what the user explicitly asked for. Editing a package board (`dbt_packages/<pkg>/charts/<path>`) saves your own copy at `charts/<pkg>/<path>`, which replaces the package's board; the result's `path` says where it landed.{{/if_tool}}{{/if_surface}}
2. {{ s_check_step }} Fix each warning with the edit it names, unless you deliberately want what it flags; then add its code to that chart's `warnings_ignore`. An edit that applied needs no re-read; the check reports problems by line.
3. A card under about 250px wide (a many-column slot) draws no marks: `ERR-CHART-PAINTED-NO-MARKS`; widen the slot or use fewer columns. `WARN-TABLE-HEADER-EXTRA-WRAP` (a header needs over two lines) and `WARN-TABLE-CONTENT-TALLER-THAN-WIDE` (text wrapped into a tower) name the column: shorten the text or give that column more `width:`.
4. A board with no errors is done: no curl, no reopening a board, no re-running queries, no edits, notes included.

{{ s_finish_reply }}
