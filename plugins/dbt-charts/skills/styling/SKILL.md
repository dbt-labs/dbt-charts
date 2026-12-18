---
name: styling
description: 'Every style option a board author uses beyond the basics: where `style:`
  lives and what beats what, axes and scale types (log, explicit ticks, time grains),
  marks and value labels, legends, colors, conditional formatting, KPI, table and
  callout paint, number formats, fonts, frame, layout and filter-bar styling. Use
  when a board''s look must change or a chart needs more than the defaults.'
metadata:
  author: fivetran
---
# Styling

There are two groups of visual objects, boards and charts (a table or KPI is a chart type), and each has a `style:`. These are its options; the lists are complete and an unknown key is rejected with the keys allowed there. `style:` goes on a board, a nested board, a chart and `charts/meta.yml`, and merges low to high: theme, `extends`, the board's `style`, a nested board's, `style.charts`, `style.charts.<type>`, a chart's own; an explicit key beats any theme. Inside one chart's `style:` write its family's keys directly (`charts.<c>.style.orientation`), never under `bar:` or `table:` as in `style.charts.bar`.

For no border, omit `border`; `border: none` is rejected.

Any value under `style:`, and the board's `theme:`, can be one `"{{ expr }}"` over the board's variables (by bare name) and single-row query results (`queries.<name>.<column>`): `theme: "{{ 'neon' if dark else 'paper' }}"`, `visible: "{{ show_cost }}"`, `domain: ["{{ queries.bounds.lo }}", "{{ queries.bounds.hi }}"]`. The result is read as if authored, so the key's type check applies. A text value (a label template, a title) keeps its braces for its own template.
## Board

`style`:
- `background`: Working-surface background color (board and card fills)
- `accent`: Accent color token cascaded to focus rings
- `font` (mapping): Root font: literal family, size, weight, color; never a `fonts` name
- `fonts` (map of mapping|text): Named fonts as `<name>: {family, size, weight, color}`, never a bare family string; other font slots reference one as `font: <name>` or `font: {extends: <name>, ...}`. `heading` carries the H1–H6 ramp in `sizes`, `section` the H2–H6 section-title sizes and `chart_title` a chart title's, by title level. Any other entry no slot references paints nothing
- `formats` (map of mapping|text): Format alias map
- `palettes` (map of name): Theme palette role assignments: role name to a built-in palette name, never a color. Custom colors go in `charts.color.categorical.palette: [hex, ...]`. Default seed: chrome, info, negative, positive, warning, category, sequence, diverge
- `border` (text|{width, color, radius, dash_array, line_cap, dash_offset}): Frame drawn around the whole board: `{width, color, radius}` or `'2px solid #333'`. Omit the key for no border
- `frame` ({max_width, min_height, margin, card_padding, card_gap}): Board-level structural frame dimensions
- `title` ({compact_weight, width_offsets: {tiny, narrow, medium, wide}, min_height, max_lines, position: {anchor, angle, offset, baseline}, level, subtitle: {font, max_lines}, font}): Typography for every heading
- `text` (mapping): Markdown and plain text content style
- `footer` ({visible, text, link, font, y_offset, brand_weight, divider: {visible, color, width, dasharray, gap}}): Page footer chrome visibility
- `charts` (mapping): Root of all chart-type styles and shared chart configuration
Also exist: `box_shadow`, `opacity`, `placeholder`, `comments`, `annotations`, `layout`, `variables`, `timestamp`, `tones`, `roles`, `padding`, `margin`, `gap`.

`style.frame`:
- `max_width` (number): Widest a board without an exact width may grow, in pixels
- `margin` (number): Board outer margin in pixels
- `card_padding` (number): Padding added to each card side in pixels
- `card_gap` (number): Gap between cards in pixels
Also exist: `min_height`.

`style.font`:
- `family` (default 'Inter Variable', Inter, system-ui, sans-serif): Font family or CSS stack; single-quote multiword names: "'Source Serif 4', serif"
- `size` (number, default 11.0): Font size in pixels
- `weight` (text|number, default 400): How heavy the type is drawn (e.g., 'bold', 400, 700)
- `color`: Text color as a CSS color string
Also exist: `features`, `style`, `decoration`, `case`, `line_height`, `emoji`.

`style.fonts.<name>`:
- `family`: Font family or CSS stack; single-quote multiword names: "'Source Serif 4', serif"
- `size` (number): Font size in pixels
- `weight` (text|number): How heavy the type is drawn (e.g., 'bold', 400, 700)
- `color`: Text color as a CSS color string
Also exist: `extends`, `features`, `style`, `decoration`, `case`, `line_height`, `sizes`.

`style.footer`:
- `visible` (bool): Show the footer attribution line
- `text`: Attribution text shown in the footer
- `divider` ({visible, color, width, dasharray, gap}): Hairline above the footer text
Also exist: `link`, `font`, `y_offset`, `brand_weight`.

`style.text`:
- `font` (mapping|text): Text font style overrides
- `align` (left|center|right): Text alignment for the board body-text block
- `paragraph` ({margin_top, margin_bottom}): Spacing above/below each paragraph block
- `heading` ({margin_top, margin_bottom}): Heading spacing: margin_top above H1 and H2, margin_bottom below H3 to H6
- `column` ({max_number, divider: {visible, color, width, dasharray}, max_chars}): Multi-column layout for the board body-text block
- `divider` ({visible, color, width, dasharray}): Markdown horizontal rules (`---`) and markdown-table gridlines
Also exist: `code`, `blockquote`, `bold`.

`style.formats.<name>`:
- `spec`: D3 format string (`,.0f`; `.2s` writes 1.2M), or preset name (e.g., 'currency'). A format is this string alone, or a mapping with `spec`. A date also takes strftime (`%b '%y`)
- `prefix`: Text placed before the formatted value (e.g., '$')
- `suffix`: Text placed after the formatted value (e.g., ' USD', '%')
- `notation` (analytic|narrative): Notation style: 'analytic' for SI-prefix (1B, 1M) or 'narrative' for prose-style (1bn, 1m)
Also exist: `sign_placement`, `repeat`.

`style.variables`: `position`, `collapsed`, `title_inline_band_bottom_pad`, `gap`, `label_placement`, `title_inline_title_max_width`, `font`, `label`, `value`, `placeholder`, `container_height`, `compact_height`, `border`, `control_gap`, `input`, `presets`, `presets_display`, `overflow`.

## Charts

`style.charts (all charts; style.charts.<type> for one type)`:
- `tooltip` (mapping): Board-wide chart tooltip style
- `category_colors` (map of mapping): Board-wide category colors as `<column>: {values: {<value>: color}}`. Pins a category to one swatch across every chart on the board
- `border` (text|{width, color, radius, dash_array, line_cap, dash_offset}): Border around every chart card: `{width, color, radius}` or `'1px solid #ccc'`. Omit the key for no border; callout cards keep their own
- `default_chart_height` (number): Fallback chart height in pixels when aspect-ratio sizing is unavailable
- `default_table_height` (number): Placeholder table height in pixels
- `marks` (mapping): Global mark defaults (tier-1 of the marks cascade)
- `font` (mapping|text): Chart-level font overrides
Also exist: `preferred_width`, `padding`, `background`, `aspect_ratio`, `min_height`, `max_height`, `color`, `title`, `category_patterns`, `hover_emphasis`, `dashes`, `label_usable_ratio`, `axis`, `axis_x`, `axis_y`, `axis_quantitative`, `axis_band`, `plot`, `bar`, `funnel`, `line`, `area`, `scatter`, `histogram`, `heatmap`, `geoshape`, `point_map`, `pie`, `donut`, `key`, `kpi`, `table`, `spark_bar`, `support_table`, `callout`.

`style.charts.bar, a bar chart's style`:
- `background`: Chart-local background color override
- `padding` ({left, right, top, bottom}): Padding as {top, right, bottom, left} in pixels, never one number
- `aspect_ratio` (number): Chart aspect ratio (width/height)
- `color` ({gradient: {palette, domain, nice, null_color, hinge, arm_mode}, categorical: {palette, single_series_palette, gray_series}}): Chart color scales: categorical palette and/or gradient
- `axis_x` (mapping): The category or time axis, in either orientation (a horizontal bar's category axis is still `axis_x`). Takes the global axis_x
- `axis_y` (mapping): The measure axis, in either orientation: its number format goes here, a horizontal bar's too. Takes the global axis_y
- `key` ({visible, type, legend: {}, direct: {offset, font, height, edge}}): How the chart names its series, a sparse override of `ChartsStyle.key`
- `marks` ({bar: {}, text: {font, align}}): Bar-family mark overrides
- `stack` (none|zero|normalize|center): Default stack mode for bar charts; none renders side-by-side columns
- `orientation` (auto|horizontal|vertical): Preferred bar orientation
- `outliers` ({median_multiplier, variant, reveal, cap: {band, length}}): Tear bars far longer than the rest
Also exist: `annotations`, `axis_quantitative`, `title`, `preferred_width`, `min_height`, `max_height`, `axis`, `axis_band`, `support_table`, `overlap`, `series_order`, `grouped`, `max_thickness`, `labels_above`, `pattern`, `conditional`.

`outliers (bar charts)`:
- `median_multiplier` (number|none): Tear bars at least this many times the median bar; none turns it off
- `variant` (torn|torn_with_cap): How a torn bar is drawn
Also exist: `reveal`, `cap`.

Tearing is on by default. `torn` draws vertical bars only; a horizontal or stacked bar warns, so set `variant: torn_with_cap` for those.

### Axes

`axis_x`:
- `type` (auto|ordinal|temporal|nominal): X scale type; nominal draws values as plain categories, never dates
- `time_unit` (auto|year|yearquarter|yearmonth|yearweek|yearmonthdate|monthofyear|dayofweek|dayofmonth|dayofyear|hourofday|none): Time-unit bucketing for temporal x-axes
Also exist: `grid`, `line`, `ticks`, `labels`, `title`, `scale`, `position`, `fill`, `fiscal_year_start_month`.

`axis_x.grid, axis_y.grid`: `visible`, `opacity`, `width`, `color`, `dash`, `threshold`, `torn_baseline`.

`torn_baseline` is on by default for lines and floating bars. Scatter opts in per chart (`style.axis`) or per axis. Turn it off on rank axes: counting has no zero.

`axis_x.ticks`: `visible`, `color`, `length`, `width`, `offset`, `count`, `step`, `time_unit`.

`axis_x.labels, axis_y.labels`: `font`, `padding`, `max_width`, `angle`, `align`, `overlap`, `min_gap`, `visible`, `expr`, `bound`, `flush`, `offset`, `format`, `time_unit`, `clock`, `tilt_increments`, `values`.

`axis_x.title`: `font`, `padding`, `angle`, `align`, `visible`.

`axis_y.scale`:
- `values` (list of any): Explicit tick values for the scale
- `nice` (bool): Round the axis domain to nice values
- `headroom` (number): Fractional breathing room at measure-axis edges, exact (never nice-rounded)
Also exist: `round`, `clamp`, `padding`, `include`, `continuous`, `y_reverse`.

`axis_y.scale.continuous`:
- `type` (linear|log|pow|sqrt|symlog|temporal): Scale type override; a bar rejects 'log', so use 'symlog'
- `domain` (list of any|{min, max}): Where the scale's ends sit, as [min, max]; unset fits the data
- `zero` (bool|auto): Force the zero baseline
Also exist: `log`, `pow`, `symlog`.

### Marks

`marks.bar`:
- `band_width` (number, default 0.8): Bar width as a fraction of the band step (0 to 1)
- `border` (text|{width, color, radius, dash_array, line_cap, dash_offset}): Bar border style (color/width also serve as the bar stroke)
- `labels` (mapping): Value label style for bar marks
- `total_label` ({visible, format, dx, dy, font}): Stack total label style
Also exist: `color`, `padding`, `size`, `gap`, `min_size`, `max_size`, `opacity`, `ribbons`.

`marks.bar.labels`:
- `visible` (bool|auto|last, default false): Show numeric value labels on every mark or on listed anchors
- `format` ({spec, prefix, suffix, notation, sign_placement, repeat}|name|text): Value label format: a name or d3 spec
- `position` (above|top|middle|middle_aligned|bottom, default top): Label position: `above` (past the bar's end), `top` (inside the end), `middle`, `middle_aligned` (all at one height), `bottom` (inside the start)
- `field`: Column whose text labels each mark; `''` where unlabeled, never NULL
Also exist: `dx`, `dy`, `font`, `stacked`, `preferred`, `template`.

`marks.line`:
- `stroke` ({color, width, cap, join, dasharray}): Line stroke style
- `curve` (linear|monotone|natural|basis|cardinal|step|step-before|step-after, default linear): Line interpolation curve, one of a fixed set
- `labels` ({visible, field, format, dx, dy, font, position}): Value label style for line marks
Also exist: `connect`, `disconnected_cap`, `disconnected_width`, `halo_pad`.

`marks.point`: `size`, `color`, `shape`, `opacity`, `filled`, `fill`, `stroke_width`, `labels`.

With a `size:` column, `style.size` sizes the points and `marks.point.size` is ignored.

`size`:
- `range` (list of any): Mark area in px² for the smallest and largest value, as [low, high] with 0 <= low < high (same unit as `style.marks.point.size`)
- `type` (linear|sqrt|log): How a value maps onto the area range

`marks.area`: `color`, `opacity`, `curve`, `backdrop`, `stacked`, `total_label`.

### Key and color

`key`:
- `visible` (bool): Name the series at all; false hides the key
- `type` (auto|legend|direct): Legend, direct labels, or `auto` to let the engine pick
- `legend` (mapping): Legend style
- `direct` ({offset, font, height, edge}): Direct label style

`key.direct (line, area)`:
- `position` (auto|end|overlay): Beside the lines' end, over the plot, or `auto` to pick
- `overlay_x` (map of number|int|text): Where each series prefers its name inside the plot, by series name
Also exist: `offset`, `font`.

`key.legend`:
- `position` ({align, overlay, edge}): Legend edge, align along it, overlay or reserve
- `values` (list of text): Explicit legend entry order/filter
- `label` ({font, padding, max_width, halo}): Legend label style
- `symbol` ({shape, fill, size}): Legend glyph style
- `background`: Fill behind the legend; the canvas the chart paints on by default
- `padding` (number|auto, default auto): Space in pixels between the entries and the background's edge
- `border` (text|{width, color, radius, dash_array, line_cap, dash_offset}): Legend border: width, color, radius, dash_array, line_cap
Also exist: `direction`, `columns`, `compact_columns`, `entry_gap`, `opacity`, `title`, `limit`.

`color`:
- `categorical` ({palette, single_series_palette, gray_series}): Palettes used when color encodes distinct categories, or a lone series
- `gradient` ({palette, domain, nice, null_color, hinge, arm_mode}): Continuous gradient scale for the color encoding

`color.categorical`:
- `palette` (name|text|list of text, default category): Palette name, or a list of colors, even one: ['#2E6B4F']
- `single_series_palette` (name|text|list of text): Ink without a color column: palette name, or colors list, even one: ['#2E6B4F']
Also exist: `gray_series`.

`color.gradient`: `palette`, `domain`, `nice`, `null_color`, `hinge`, `arm_mode`.

### Palettes

A palette is a built-in name or a color list.

- Categorical, with how many colors each holds (more categories on one chart than that is `ERR-CATEGORY-COLOR-PALETTE-EXHAUSTED`): `category-6-tonal-blue` (6), `category-6-tonal-brown` (6), `category-6-tonal-green` (6), `category-6-tonal-orange` (6), `category-6-tonal-purple` (6), `editorial-10` (10), `hero-6` (6), `tableau` (10), `vivid-10` (10).
- Sequential: `dbt-seq-amber`, `dbt-seq-blue`, `dbt-seq-brown`, `dbt-seq-gray`, `dbt-seq-green`, `dbt-seq-purple`, `dbt-seq-rust`, `dbt-seq-teal` (each also as `<name>-dark`).
- Diverging: `dbt-div-blue-red`, `dbt-div-coolwarm`, `dbt-div-crimson-green`, `dbt-div-orange-teal`, `dbt-div-sunset` (each also as `<name>-dark`).
- Tones: `info`, `negative`, `positive`, `warning`.
- Scaffolds `dbt-creams`, `dbt-grays`, addressed by step number from lightest to darkest (`dbt-grays.8`, or `chrome[8]` to follow the theme's scaffold); stops of `dbt-grays`: `0`, `1-12`, `100`. `white` and `black` name the endpoints.

A color request ("make Created orange") pins `category.<hue>` under `style.charts.category_colors`, never a raw hex. If the palette lacks the hue, say so and name the nearest alias it does have.

## KPI

`a kpi's style`:
- `variant` (stacked|inline|compact): Card layout
- `align` (left|center|right): Horizontal alignment of the value, label, and support text within the card
- `value` ({font, format, compact: {spec, threshold}, affix: {font}, glyph: {up, down, neutral, font, arrow: {}}}): KPI headline value slot
- `label` ({font, max_lines}): KPI card label slot
- `support` ({font, format, tone, glyph: {up, down, neutral, font}}): KPI support row slot
- `background` ({column, scale: {palette, domain, nice, null_color, hinge, arm_mode}}|text): Card background color, or a {column, scale} gradient by value
- `conditional` (map of list of mapping): Rules that restyle the card by value, keyed by column name
Also exist: `preferred_width`, `padding`, `font`, `min_card_width`, `default_height`, `border`, `content_padding`.

`kpi style.value`: `font`, `format`, `compact`, `affix`, `glyph`.

`kpi style.support`:
- `tone` (positive|negative|warning|info): Semantic color for the support value and glyph
Also exist: `font`, `format`, `glyph`.

`style.conditional.<column>[], on a kpi`: `eq`, `ne`, `lt`, `lte`, `gt`, `gte`, `between`, `in`, `is_null`, `default`, `background`, `value`, `label`, `support`.

## Table

`a table's style`:
- `max_lines` (int|text|trim_outliers|square|all): Lines a text cell takes before an ellipsis
- `header` ({visible, height, font, font_compact, background, max_lines, divider: {visible, color, width, dasharray, continuous}}): Table header row style
- `row` ({height, stripe: {color}, divider: {visible, color, width, dasharray, continuous}, roles: {summary: {}, total: {}}, level: {indent, top_weight}, conditional}): Table body row style
- `pagination` ({enabled, page_rows, mode}): Client-side pagination defaults for table charts
- `column_defaults` ({width, align, format, background, font}): Table-level column defaults applied to every column
- `columns` (map of mapping): Per-column display configuration keyed by column name (label, format, width, etc.)
- `row_numbers` ({visible, header, align, font}): Leading row-number column configuration
Also exist: `title`, `preferred_width`, `padding`, `background`, `font`, `border`, `color`, `scale_palettes_follow_ink`, `outer_padding`, `bottom_padding`, `column_layout`, `title_row`, `hide_underscore_columns`, `paginator`, `scrollbar`, `scroll_shadow`, `symbol_mode`, `more_rows`, `empty_state`, `spark`, `transpose`, `text_baseline_offset`, `title_subtitle_gap`.

`table style.header`: `visible`, `height`, `font`, `font_compact`, `background`, `max_lines`, `divider`.

`table style.column_defaults`:
- `width` (int|text): Override column width in pixels (integer) or a CSS width string
- `align` (left|center|right): Override cell text alignment (left, center, or right)
- `background`: Override cell background color (CSS color string), or a column ID
- `font` (mapping|text): Override cell font style (size, weight, color, family)
Also exist: `format`.

`table style.row`:
- `height` (number): Body row height in pixels
- `stripe` ({color}): Alternating row stripe style
- `conditional` (map of list of mapping): Rules that restyle a row by any column's value, hidden ones included
Also exist: `divider`, `roles`, `level`.

`table style.pagination`: `enabled`, `page_rows`, `mode`.

`table style.columns.<column>`:
- `visible` (bool): Whether this column renders
- `label`: Header, default the prettified column name (`first_year` reads "First year")
- `format` ({spec, prefix, suffix, notation, sign_placement, repeat}|name|text): How the number is written: a D3 spec or a preset name
- `align` (left|center|right): Text alignment in cells (left, center, right)
- `width` (int|text): Column width (integer pixels or CSS string like '10%')
- `link` ({url, open}|text): URL template for cell values, with the row's fields available
- `background`: Cell background color (hex string, or 'transparent'/'none'), or a column ID
- `font` (mapping|text): Cell font style overrides
- `scale` ({background: {palette, domain, nice, null_color, hinge, arm_mode}, color: {palette, domain, nice, null_color, hinge, arm_mode}}): Continuous color mapping configuration for this column
- `glyph`: Text shown before every cell value
- `spark` (line|area|bar|bar_normalize|column|columns): Miniature chart drawn inside each cell
- `conditional` (list of mapping): Rules that restyle this column's cells by the cell's own value
Also exist: `type`, `swatch`, `list`, `max_width`, `header_max_lines`, `header_link`, `glyph_color`, `tooltip`.

`style.columns.<column>.conditional[]`: `eq`, `ne`, `lt`, `lte`, `gt`, `gte`, `between`, `in`, `is_null`, `default`, `tone`, `background`, `font`, `glyph`, `glyph_color`.
- A conditional rule requires exactly one condition operator.
- A conditional rule requires exactly one condition operator, got: <set>.
- A conditional rule requires at least one style to apply.

`style.row.conditional.<column>[]`: `eq`, `ne`, `lt`, `lte`, `gt`, `gte`, `between`, `in`, `is_null`, `default`, `background`, `font`, `columns`.
- A conditional rule requires exactly one condition operator.
- A conditional rule requires exactly one condition operator, got: <set>.
- A conditional rule requires at least one style to apply.
- A row rule's `background` and `font` paint the whole row; `columns.<column>` paints one cell and alone takes `glyph`, `glyph_color` and `tone`. A cell's own `conditional` and `scale` beat it. Not for pivot or `transpose`.
- A condition on several columns (`profit < 0 and region = 'EU'`, `actual < target`) becomes a hidden underscore column in SQL (`_flag`) that a row rule keys on: `style.row.conditional._flag: [{eq: true, background: warning.bg}]`.

Layouts with `grid:` (rare; a chart spanning rows):

`grid`:
- `columns` (int, default 24): Grid columns, 24 unless set; write it only when it differs
- `items` (list of mapping): Cells of this grid, each pairing content with its placement

`grid.items[]`:
- `item` (mapping|text|map of mapping): Chart name or nested board to place in this grid cell
- `col` (int): Column position (0-indexed)
- `row` (int): Row position (0-indexed)
- `col_span` (int): Number of columns to span
- `row_span` (int): Number of rows to span
Also exist: `width`, `height`, `notes`.

After any edit, run `render_board(yaml_content=<yaml>)` (or `render_board(path=<board>)` once saved) and fix what it reports until it reports no errors.
