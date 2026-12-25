(function () {
    /*{# One script serves every board on a page, however many times a host #}*/
    /*{# loads it: a second load finds the first and leaves it be. #}*/
    if (window.dbtChartHover) return;

    /*{# Theme facts, read off each board root (data-dbt-font-family, #}*/
    /*{# data-dbt-tooltip-style, data-dbt-hover-emphasis): one static script #}*/
    /*{# for every board, shipped by the host — never templated into a board. #}*/
    /*{# The root carrying them is what makes an svg a board; the host's own #}*/
    /*{# icons are svgs too and stay untouched. Boards on one page may be #}*/
    /*{# themed differently, so each is parsed once and keyed by its root; #}*/
    /*{# `active` is the board whose event is running, set on entry by #}*/
    /*{# useBoard (handlers are synchronous, so it never goes stale). #}*/
    const boardConfigs = new WeakMap();
    let active = null;

    function useBoard(root) {
        let config = boardConfigs.get(root);
        if (!config) {
            config = {
                fontFamily: root.dataset.dbtFontFamily,
                tooltipStyle: Object.assign(JSON.parse(root.dataset.dbtTooltipStyle), { rowPad: ROW_PAD }),
                hoverEmphasis: JSON.parse(root.dataset.dbtHoverEmphasis),
            };
            boardConfigs.set(root, config);
        }
        if (config === active) return;
        active = config;
        /*{# A pinned card keeps its own board's look until it is let go. #}*/
        const state = window.__dbtChartsChartHoverState;
        if (state && !state.pinned) styleTooltip(state.tooltip);
    }

    /*{# Role markers baked by the engine's tooltip rows (ROLE_HEADER / ROLE_HEADER_SWATCHED / #}*/
    /*{# ROLE_SERIES / ROLE_TOTAL / ROLE_ORDER -- zero-width Unicode format characters, #}*/
    /*{# invisible on screen and not vocalized by screen readers, but valid XML/SVG #}*/
    /*{# attribute content (unlike C0 control chars). Keep these five codepoints in #}*/
    /*{# sync with that module. #}*/
    /*{# A tooltip row's padding above and below; Inkwell's box sets its rows tight. #}*/
    const ROW_PAD = 2;
    const ROLE_HEADER = '⁡';
    const ROLE_HEADER_SWATCHED = '⁤';
    const ROLE_SERIES = '⁢';
    const ROLE_TOTAL = '⁣';
    /*{# A precomputed display-order rank for this mark's series, baked once at #}*/
    /*{# emission time from the SAME order that already drives scale.domain / #}*/
    /*{# legend.values (features/structured_tooltip.py) -- present whenever that #}*/
    /*{# order exists, regardless of whether a legend actually renders. Families #}*/
    /*{# with no reordered domain (grouped bar, a numeric/boolean color field) #}*/
    /*{# carry no ROLE_ORDER entry; collectMatchingMarks falls back to reading #}*/
    /*{# the rendered legend's DOM order for those, as before. #}*/
    const ROLE_ORDER = '‌';
    /*{# Emphasis modifier (MUTED), orthogonal to the role #}*/
    /*{# markers above: prefixes a value/total row whose VALUE should render at the #}*/
    /*{# low-contrast label color, not the loud value color -- a companion number #}*/
    /*{# beside a percent lead (pie's raw slice count + grand total). Composes with #}*/
    /*{# a role marker, so it's peeled ahead of the role marker below. #}*/
    const MUTED = '⁠';
    /*{# Prefixes a row the author added with the chart's `tooltip:` (ROLE_EXTRA): #}*/
    /*{# a `label: value` row after the mark's own #}*/
    /*{# value rows. The label is resolved text, painted as written. #}*/
    const ROLE_EXTRA = '\u200D';
    /*{# Follows ROLE_EXTRA on a row whose value is a link's href (contract.rs's #}*/
    /*{# ROLE_LINK): a `url` or `email` column. #}*/
    const ROLE_LINK = '\u206F';
    /*{# Follows ROLE_EXTRA on a row whose value is prose from a text column. #}*/
    const ROLE_TEXT = '\u206E';
    /*{# Elements that own their click, so a click on them never pins a card. #}*/
    /*{# The link hint sits one step under the card's text size. #}*/
    const LINK_HINT_SCALE = 11.5 / 13;
    const CLICK_CONTROLS = 'a[href], button, input, textarea, select, label, [role="button"], [data-dbt-page-target], [data-dbt-legend-var], .dbt-chart-toolbar';
    /*{# The only hrefs a row links to; any other prints as text. #}*/
    const LINK_HREF = /^(https?:|mailto:)/i;
    /*{# Marks a (category, series) slot a sparse stack imputes: identity only, #}*/
    /*{# no datum (contract.rs's ROLE_IMPUTED). #}*/
    const ROLE_IMPUTED = '\u034F';
    /*{# Stands for a `;` inside a row's value (contract.rs's #}*/
    /*{# SEMICOLON_ESCAPE), since rows are split on `;`. #}*/
    const SEMICOLON_ESCAPE = '\uE000';
    /*{# Brackets a value row's own swatch color (SWATCH): #}*/
    /*{# one block listing several marks' values keys each row to its mark. #}*/
    const SWATCH = '\u200b';
    const HEX_COLOR = /^#[0-9a-fA-F]{3,8}$/;

    /*{# Peels a SWATCH-bracketed color off the front of a row. A row's text can #}*/
    /*{# be warehouse data, so only a well-formed hex counts: anything else (no #}*/
    /*{# closing marker, not a color) is left as text and draws no swatch. #}*/
    function peelSwatch(text) {
        if (text.charAt(0) !== SWATCH) return { swatch: null, text: text };
        const close = text.indexOf(SWATCH, 1);
        const color = close === -1 ? '' : text.slice(1, close);
        if (!HEX_COLOR.test(color)) return { swatch: null, text: text };
        return { swatch: color, text: text.slice(close + 1) };
    }

    /*{# Internal structural dividers (header underline, footer-total rule) are a #}*/
    /*{# fixed hairline, decoupled from the box frame's border.width. The frame #}*/
    /*{# width is 0 on the shadowed themes (the shadow separates the card) but the #}*/
    /*{# header/total lines must persist regardless -- they organize the content, #}*/
    /*{# they aren't the outer edge. Color still comes from the theme (border.color). #}*/
    const DIVIDER_WIDTH = 1;
    /*{# The grouped card's series-name column, floored so no other cell can #}*/
    /*{# squeeze a name to a letter per line. #}*/
    const NAME_COLUMN = 'minmax(5em,1fr)';
    // Vertical gap that detaches the overlay reference row (combo target/
    // goal) from the parts+total group in the x-unified bubble (xUnifiedHtml).
    const OVERLAY_DETACH_GAP = 8;

    /*{# The engine's mark-group class. A data mark is always INSIDE one; axes #}*/
    /*{# (role-axis), legends (role-legend), the chart <g>, and the board-root #}*/
    /*{# <svg> never are. #}*/
    const MARK_GROUP_SELECTOR = '.role-mark';

    /*{# Containment decides datum-hood; the label's text never does. The label #}*/
    /*{# shape only decides whether there is anything to SHOW: a role marker, or #}*/
    /*{# a bare "key: value" -- the latter is load-bearing for geo families, #}*/
    /*{# which carry a plain engine-written label and no role marker. #}*/
    /*{# Cheap test first: every [aria-label] in a scope runs through here on an #}*/
    /*{# index build and on each gap-snap sweep, so short-circuit on the label #}*/
    /*{# before paying for the ancestor walk. #}*/
    function isDataMark(element) {
        if (!element || typeof element.getAttribute !== 'function') return false;
        const label = element.getAttribute('aria-label');
        if (!label) return false;
        const showable = label.indexOf(ROLE_HEADER) !== -1 || label.indexOf(ROLE_SERIES) !== -1 ||
            label.indexOf(ROLE_HEADER_SWATCHED) !== -1 || label.indexOf(ROLE_TOTAL) !== -1 ||
            label.includes(':');
        return showable && element.closest(MARK_GROUP_SELECTOR) !== null;
    }

    /*{# Returns an ORDERED list of {role, label?, value} entries -- order matters #}*/
    /*{# (header -> series -> dependent values -> footer total), so a plain object #}*/
    /*{# (used pre-hierarchy, when every row rendered identically) can't carry it. #}*/
    function parseAriaLabel(label) {
        if (!label) return [];

        const entries = [];
        const pairs = label.split(';');

        for (const raw of pairs) {
            let pair = raw.trim();
            if (!pair) continue;

            /*{# Peel the emphasis modifier ahead of the role marker it composes #}*/
            /*{# with -- only value/total rows carry it (header/series never do). #}*/
            let muted = false;
            if (pair.charAt(0) === MUTED) { muted = true; pair = pair.slice(1); }

            if (pair === ROLE_IMPUTED) {
                entries.push({ role: 'imputed' });
                continue;
            }

            const marker = pair.charAt(0);
            if (marker === ROLE_HEADER || marker === ROLE_HEADER_SWATCHED) {
                entries.push({
                    role: 'header',
                    swatch: marker === ROLE_HEADER_SWATCHED,
                    value: pair.slice(1).split(SEMICOLON_ESCAPE).join(';'),
                });
                continue;
            }
            if (marker === ROLE_SERIES) {
                const peeled = peelSwatch(pair.slice(1));
                entries.push({ role: 'series', value: peeled.text, swatch: peeled.swatch });
                continue;
            }
            if (marker === ROLE_ORDER) {
                entries.push({ role: 'order', value: pair.slice(1) });
                continue;
            }
            if (marker === ROLE_EXTRA) {
                let body = pair.slice(1);
                const link = body.charAt(0) === ROLE_LINK;
                const text = body.charAt(0) === ROLE_TEXT;
                if (link || text) body = body.slice(1);
                const split = body.indexOf(':');
                if (split === -1) continue;
                entries.push({
                    role: 'extra',
                    label: body.substring(0, split).trim(),
                    value: body.substring(split + 1).trim().split(SEMICOLON_ESCAPE).join(';'),
                    link: link,
                    text: text,
                });
                continue;
            }

            const isTotal = marker === ROLE_TOTAL;
            const peeled = peelSwatch(isTotal ? pair.slice(1) : pair);
            const rest = peeled.text;
            const swatch = peeled.swatch;
            const colonIndex = rest.indexOf(':');
            if (colonIndex === -1) continue;

            const key = rest.substring(0, colonIndex).trim();
            const value = rest.substring(colonIndex + 1).trim().split(SEMICOLON_ESCAPE).join(';');
            /*{# A muted value may go unlabeled: a gray second line under the row above. #}*/
            if (!key && !muted) continue;

            entries.push({ role: isTotal ? 'total' : 'value', label: key, value: value, muted: muted, swatch: swatch });
        }

        return entries;
    }

    function markHeaderEntry(entries) {
        for (let i = 0; i < entries.length; i++) {
            if (entries[i].role === 'header') return entries[i];
        }
        return null;
    }

    /*{# ALL header-role entries, in aria-label order. Every family but heatmap #}*/
    /*{# carries exactly one (x, or the color dim); heatmap's compound [x, y] #}*/
    /*{# identity carries two -- both must contribute to the match key below, or #}*/
    /*{# grouping-by-header would collapse every heatmap cell sharing just the x #}*/
    /*{# value into one (wrong) bubble. #}*/
    function headerEntries(entries) {
        return entries.filter(function (e) { return e.role === 'header'; });
    }

    /*{# The identity to group marks by -- joins every header entry's value. #}*/
    /*{# Degenerates to a single value for every family but heatmap, so this is #}*/
    /*{# not a behavior change for the single-header case. #}*/
    function headerKey(entries) {
        return headerEntries(entries).map(function (e) { return e.value; }).join('|');
    }

    /*{# The hover band of a (category, series) a sparse stack imputes: it is #}*/
    /*{# no row of any card. #}*/
    function isImputed(entries) {
        return entries.some(function (e) { return e.role === 'imputed'; });
    }

    function markSeriesEntry(entries) {
        for (let i = 0; i < entries.length; i++) {
            if (entries[i].role === 'series') return entries[i];
        }
        return null;
    }

    function markOrderEntry(entries) {
        for (let i = 0; i < entries.length; i++) {
            if (entries[i].role === 'order') return entries[i];
        }
        return null;
    }

    /*{# The baked rank is the only genuinely numeric entry the aria-label carries. #}*/
    function orderRank(entry) {
        const n = parseInt(entry.value, 10);
        return isNaN(n) ? Infinity : n;
    }

    function findTotalEntry(matches) {
        for (let i = 0; i < matches.length; i++) {
            const total = matches[i].entries.find(function (e) { return e.role === 'total'; });
            if (total) return total;
        }
        return null;
    }

    /*{# The chart's canonical series order, read from the color legend's #}*/
    /*{# DOM order (the engine draws entries in color-scale domain order). #}*/
    /*{# Keys are legendEntryKey()'s: the label's `data-dbt-series` stamp, else #}*/
    /*{# the full value a label the engine cut short carries in a <title>. #}*/
    /*{# Returns a {seriesValue: index} map, or an empty map when there's no #}*/
    /*{# legend (e.g. endpoint-labeled lines) -- in which case matches #}*/
    /*{# keep their natural order. #}*/
    function legendSeriesOrder(svg) {
        const order = {};
        let i = 0;
        /*{# A row legend reads a pile baseline-first; the box is a column, and #}*/
        /*{# reads the pile top down as the legend group records it. #}*/
        const pile = svg.querySelector('.role-legend[data-dbt-pile]');
        if (pile) {
            JSON.parse(pile.getAttribute('data-dbt-pile')).forEach(function (name) { if (!(name in order)) order[name] = i++; });
            return order;
        }
        svg.querySelectorAll('.role-legend-label').forEach(function (el) {
            const name = legendEntryKey(el);
            if (name && !(name in order)) { order[name] = i++; }
        });
        return order;
    }

    /*{# Which PANEL a mark sits in for a small-multiples facet: the direct #}*/
    /*{# child of the shared `.role-scope.cell` group that contains it. #}*/
    /*{# `multiples:` (row facet, column facet, or grid) always emits exactly #}*/
    /*{# ONE such cell wrapping every panel, each an otherwise-unclassed #}*/
    /*{# sibling `<g>` -- identical shape for row and column facets and for #}*/
    /*{# every cartesian family. A non-faceted chart (layered, combo and #}*/
    /*{# dual-axis ones included) never emits a #}*/
    /*{# `.role-scope.cell`, so the walk finds none and this degenerates to #}*/
    /*{# `chartEl`: the panel IS the whole chart, today's behavior. #}*/
    function panelScope(mark, chartEl) {
        const cell = mark.closest('.role-scope.cell');
        if (!cell) return chartEl;
        let panel = mark;
        while (panel.parentNode !== cell) { panel = panel.parentNode; }
        return panel;
    }

    /*{# The reverse of panelScope(): which panel the cursor sits over, by #}*/
    /*{# GEOMETRY -- containment on the mousemove TARGET does not work. #}*/
    /*{# Every panel's own background is a `<path class="background">` with #}*/
    /*{# no `fill` of its own, nested under an ancestor `<g fill="none">` #}*/
    /*{# (verified against a live render: `dbt-charts/tests/visual/goldens/ #}*/
    /*{# fixtures/facet-panel-axis-title.svg`) -- so it inherits `fill: #}*/
    /*{# none`, and its gridlines carry `pointer-events="none"` on top of #}*/
    /*{# that. Nothing inside a panel's own empty space is ever painted, so #}*/
    /*{# the topmost element a mousemove there actually targets is the #}*/
    /*{# chart-wide background rect -- a sibling of the `<g fill="none">` #}*/
    /*{# that wraps `.role-scope.cell`, never #}*/
    /*{# a descendant of any one panel. Containment therefore never matches #}*/
    /*{# from inside a panel, which is exactly where the bounded proximity #}*/
    /*{# snap (nearestDataMark's `maxDistance` branch, below) needs to run. #}*/
    /*{# Walking each panel's own `getBoundingClientRect()` against the #}*/
    /*{# cursor's screen point sidesteps the DOM question entirely: it does #}*/
    /*{# not matter what got hit, only where the cursor is. Still returns #}*/
    /*{# null for the gutter between panels -- no panel's rect covers it -- #}*/
    /*{# so the caller's contract is unchanged: fall through to hiding the #}*/
    /*{# tooltip rather than guess which panel was meant. Degenerates to #}*/
    /*{# `chartEl` for a non-faceted chart, same as panelScope(). #}*/
    function panelAtPoint(chartEl, clientX, clientY) {
        const cell = chartEl.querySelector('.role-scope.cell');
        if (!cell) return chartEl;
        for (let i = 0; i < cell.children.length; i++) {
            const panel = cell.children[i];
            const rect = panel.getBoundingClientRect();
            if (clientX >= rect.left && clientX <= rect.right
                && clientY >= rect.top && clientY <= rect.bottom) {
                return panel;
            }
        }
        return null;
    }

    /*{# Past `groupLimit` rows a card names the hovered mark alone. #}*/
    function isGrouped(matches) {
        return matches.length > 1 && matches.length <= active.tooltipStyle.groupLimit;
    }

    /*{# A small multiple hovers as one: each other panel holding the hovered mark's x (a heat map's #}*/
    /*{# cell) hovers it too, without a card, from its own series' mark, else another's. A panel #}*/
    /*{# without that x stays at rest, and a scatter's points share no x to match. #}*/
    function linkedHovers(svg, chartEl, mark, entries) {
        const cell = mark.closest('.role-scope.cell');
        if (!cell || !markHeaderEntry(entries) || chartEl.getAttribute('data-chart-type') === 'scatter') return [];
        const own = panelScope(mark, chartEl);
        const identity = headerKey(entries);
        const seriesOf = function (rows) { const series = markSeriesEntry(rows); return series ? series.value : null; };
        const hovers = [];
        Array.prototype.forEach.call(cell.children, function (panel) {
            if (panel === own) return;
            const at = (markIndex(panel).byIdentity.get(identity) || []).filter(function (c) { return !isImputed(c.entries); });
            const same = at.filter(function (c) { return seriesOf(c.entries) === seriesOf(entries); });
            const pool = same.length ? same : at;
            const twin = pool.find(function (c) { return c.mark.getAttribute('data-dct-role') === mark.getAttribute('data-dct-role'); }) || pool[0];
            if (!twin) return;
            const matches = collectMatchingMarks(svg, twin.mark, twin.entries);
            hovers.push({ mark: twin.mark, lit: isGrouped(matches) ? matches : [twin] });
        });
        return hovers;
    }

    /*{# What a hover reads off a scope's (a chart's or one facet panel's) #}*/
    /*{# labeled marks, gathered in one pass on its first hover: the marks #}*/
    /*{# are static after render, and rescanning a large chart on every #}*/
    /*{# transition was most of a hover's cost. mount() drops every index, #}*/
    /*{# since armHidingItems() rewrites aria-labels in place. #}*/
    let markIndexes = new WeakMap();

    function markIndex(scope) {
        let index = markIndexes.get(scope);
        if (!index) {
            index = buildMarkIndex(scope);
            markIndexes.set(scope, index);
        }
        return index;
    }

    function buildMarkIndex(scope) {
        const byIdentity = new Map();
        const symbols = new Map();
        const grouped = [];
        scope.querySelectorAll('[aria-label]').forEach(function (el) {
            if (!el.closest(MARK_GROUP_SELECTOR)) return;
            grouped.push(el);
            const label = el.getAttribute('aria-label');
            if (isSymbolMark(el) && !symbols.has(label)) symbols.set(label, el);
            if (!isDataMark(el)) return;
            const entries = parseAriaLabel(label);
            if (!markHeaderEntry(entries)) return;
            const identity = headerKey(entries);
            if (!byIdentity.has(identity)) byIdentity.set(identity, []);
            byIdentity.get(identity).push({ mark: el, entries: entries });
        });
        const labels = Array.prototype.filter.call(scope.querySelectorAll('[data-dbt-category]'), function (el) {
            return !!el.closest(MARK_GROUP_SELECTOR);
        });
        const recedable = grouped.filter(isRecedableMark);
        const bars = grouped.filter(function (el) { return el.getAttribute('data-dct-role') === 'bar'; });
        /*{# A text mark that repeats a recedable mark's description (a heatmap cell's value) belongs to that mark, #}*/
        /*{# and so does an x-ray value that names its key (`data-dbt-on`, `markKeyOf`). #}*/
        const byDescription = new Map(recedable.map(function (el) { return [el.getAttribute('aria-label'), el]; }));
        const byKey = new Map(recedable.map(function (el) { return [markKeyOf(el), el]; }));
        const described = grouped.filter(function (el) {
            return el.getAttribute('data-dct-role') === 'text' && byDescription.has(el.getAttribute('aria-label'));
        }).map(function (el) { return { text: el, mark: byDescription.get(el.getAttribute('aria-label')) }; })
            .concat(Array.prototype.filter.call(scope.querySelectorAll('[data-dbt-on]'), function (el) {
                return byKey.has(el.getAttribute('data-dbt-on'));
            }).map(function (el) { return { text: el, mark: byKey.get(el.getAttribute('data-dbt-on')) }; }));
        return { byIdentity: byIdentity, symbols: symbols, recedable: recedable, bars: bars, labels: labels, described: described };
    }

    /*{# Groups every data mark in the chart whose IDENTITY (header value) #}*/
    /*{# EXACTLY matches the hovered mark's -- string equality only, no #}*/
    /*{# nearest-point tracking. A mark with no header (rare, deferred families) #}*/
    /*{# or a mismatched x never groups; the caller's single-mark path covers it. #}*/

    /*{# Dedup key is (header, series), not the raw aria-label text, so a datum #}*/
    /*{# that more than one mark announces still counts as one row. #}*/

    /*{# Rows are then ordered to match the chart's canonical series order, never #}*/
    /*{# the marks' DOM/stacking order -- so the tooltip reads top-to-bottom in #}*/
    /*{# that order. The per-mark baked rank (ROLE_ORDER) wins when present -- #}*/
    /*{# it's set directly from the same order authority regardless of whether a #}*/
    /*{# legend actually renders (a line with endpoint labels instead of a #}*/
    /*{# legend has no `.role-legend-label` DOM to read). Falls back to the #}*/
    /*{# rendered legend's DOM order otherwise. Series with neither sort last, #}*/
    /*{# stably. #}*/
    function collectMatchingMarks(svg, hoveredMark, hoveredEntries) {
        if (!markHeaderEntry(hoveredEntries)) return [{ mark: hoveredMark, entries: hoveredEntries }];
        const identity = headerKey(hoveredEntries);

        /*{# Scope grouping to the hovered mark's OWN chart. The runtime is #}*/
        /*{# bound once at the board-root <svg>, but each chart is a #}*/
        /*{# nested standalone <svg>; querying the whole board would collect #}*/
        /*{# same-identity marks from OTHER charts (e.g. two `x: month` charts) and #}*/
        /*{# contaminate the bubble with foreign rows / wrong values. Mirrors the #}*/
        /*{# .dbt-chart scoping nearestDataMark already uses. #}*/
        const chartScope = hoveredMark.closest('.dbt-chart') || svg;
        /*{# Narrower still to the hovered mark's own facet PANEL: identical #}*/
        /*{# x-values repeat across panels, so an unscoped sweep would pull a #}*/
        /*{# same-header mark from a sibling panel into this bubble. The #}*/
        /*{# legend stays scoped to the whole CHART below (`legendSeriesOrder`) #}*/
        /*{# -- a facet shares one legend outside every panel. #}*/
        const matchScope = panelScope(hoveredMark, chartScope);

        const seen = {};
        const matches = [];
        markIndex(matchScope).byIdentity.get(identity).forEach(function (candidate) {
            if (isImputed(candidate.entries)) return;

            const series = markSeriesEntry(candidate.entries);
            const key = identity + '|' + (series ? series.value : '');
            if (seen[key]) return;
            seen[key] = true;
            matches.push({ mark: candidate.mark, entries: candidate.entries });
        });

        const order = legendSeriesOrder(chartScope);
        const hasLegendOrder = Object.keys(order).length > 0;
        const hasBakedOrder = matches.some(function (m) { return markOrderEntry(m.entries); });
        if (hasLegendOrder || hasBakedOrder) {
            matches.forEach(function (m, idx) { m._i = idx; });
            matches.sort(function (a, b) {
                const oa = markOrderEntry(a.entries);
                const ob = markOrderEntry(b.entries);
                const sa = markSeriesEntry(a.entries);
                const sb = markSeriesEntry(b.entries);
                /*{# The rendered legend wins where a row appears in it: the bubble #}*/
                /*{# then reads in the order the reader already sees. A baked rank #}*/
                /*{# covers rows no legend lists (an endpoint-labeled chart). #}*/
                const ka = sa && sa.value in order ? order[sa.value] : (oa ? orderRank(oa) : Infinity);
                const kb = sb && sb.value in order ? order[sb.value] : (ob ? orderRank(ob) : Infinity);
                return ka !== kb ? ka - kb : a._i - b._i;
            });
        }
        return matches;
    }

    /*{# The match standing for the hovered mark: the mark itself, else the one #}*/
    /*{# naming the same datum (a hover band carries its bar's label). #}*/
    function hoveredMatch(matches, hoveredMark, hoveredEntries) {
        const byMark = matches.find(function (m) { return m.mark === hoveredMark; });
        if (byMark) return byMark;
        const series = markSeriesEntry(hoveredEntries);
        return matches.find(function (m) {
            const other = markSeriesEntry(m.entries);
            return headerKey(m.entries) === headerKey(hoveredEntries) &&
                (other ? other.value : '') === (series ? series.value : '');
        }) || null;
    }

    /*{# Splits matches into the rows to render individually and the rows to #}*/
    /*{# fold into a "+N" remainder -- always keeping the hovered mark's #}*/
    /*{# own row visible, even when it would otherwise fall past `rowCap` #}*/
    /*{# (the rows the viewport has room for). One series past the cap is shown #}*/
    /*{# itself -- a "+1" row hides it for no gain. #}*/
    function buildRowPlan(matches, hoveredMark, rowCap) {
        const visibleCount = rowCap;
        if (matches.length <= visibleCount + 1) {
            return { shown: matches, remainder: [] };
        }
        let hoveredIndex = -1;
        for (let i = 0; i < matches.length; i++) {
            if (matches[i].mark === hoveredMark) { hoveredIndex = i; break; }
        }
        let shown = matches.slice(0, visibleCount);
        if (hoveredIndex >= visibleCount) {
            shown = shown.slice(0, visibleCount - 1).concat([matches[hoveredIndex]]);
        }
        const shownMarks = shown.map(function (m) { return m.mark; });
        const remainder = matches.filter(function (m) { return shownMarks.indexOf(m.mark) === -1; });
        return { shown: shown, remainder: remainder };
    }

    /*{# Screen-pixel snap radius for the proximity fallback below. Deliberately #}*/
    /*{# in SCREEN px, not board units: a board declares a fixed viewBox and is #}*/
    /*{# then scaled to whatever width the host gives it, so a hit target sized #}*/
    /*{# at render time shrinks with the page. The invisible per-datum target #}*/
    /*{# the engine adds to line/area is 8.66 board units, which is a #}*/
    /*{# comfortable 8.7px at 1:1 and a 4px pinprick on a board scaled to half #}*/
    /*{# width -- and scatter has no such target at all, so its hit area is the #}*/
    /*{# visible dot. Snapping here fixes both, and cannot shrink. #}*/
    const HOVER_SNAP_RADIUS_PX = 24;

    /*{# `maxDistance` (screen px) bounds the search; omitted means unbounded. #}*/
    /*{# `accept`, when given, is a further predicate on candidates -- the #}*/
    /*{# bounded proximity snap passes `isSnappableMark`, which keeps this away #}*/
    /*{# from chart furniture (a value label, a series-label rail's legend #}*/
    /*{# text) that carries an aria-label but is nowhere near a real datum. #}*/
    function nearestDataMark(chart, x, y, maxDistance, accept) {
        const marks = Array.prototype.filter.call(chart.querySelectorAll('[aria-label]'), function (mark) {
            return isDataMark(mark) && (!accept || accept(mark));
        });
        return nearestTo(marks, x, y, maxDistance);
    }

    function nearestTo(marks, x, y, maxDistance) {
        let nearest = null;
        let nearestDistance = maxDistance === undefined ? Infinity : maxDistance * maxDistance;

        marks.forEach(function (mark) {
            const rect = mark.getBoundingClientRect();
            const dx = Math.max(rect.left - x, 0, x - rect.right);
            const dy = Math.max(rect.top - y, 0, y - rect.bottom);
            const distance = dx * dx + dy * dy;
            if (distance < nearestDistance) {
                nearest = mark;
                nearestDistance = distance;
            }
        });

        return nearest;
    }

    /*{# Screen px within which two marks' centers count as the same x. #}*/
    const SAME_X_TOLERANCE_PX = 0.5;

    /*{# The datum under a cursor that sits on an unlabeled fill or stroke #}*/
    /*{# (an area, a line path): the mark whose center is nearest the cursor's #}*/
    /*{# x, with vertical distance only choosing among series at that x. Plain #}*/
    /*{# 2D distance fails deep inside an area: far below the line, a dense #}*/
    /*{# series' nearest point is whichever neighbor dips lowest, so the hover #}*/
    /*{# sticks on local minima and then jumps several data at once. Centers, #}*/
    /*{# not box edges: neighboring hover targets overlap on a dense series, #}*/
    /*{# so several boxes contain the cursor's x. #}*/
    function markAtCursorX(scope, x, y) {
        let nearest = null;
        let nearestDx = Infinity;
        let nearestDy = Infinity;

        scope.querySelectorAll('[aria-label]').forEach(function (mark) {
            if (!isDataMark(mark) || !isSnappableMark(mark)) return;

            const rect = mark.getBoundingClientRect();
            const dx = Math.abs((rect.left + rect.right) / 2 - x);
            const dy = Math.max(rect.top - y, 0, y - rect.bottom);
            const sameX = Math.abs(dx - nearestDx) <= SAME_X_TOLERANCE_PX;
            if ((sameX && dy < nearestDy) || (!sameX && dx < nearestDx)) {
                nearest = mark;
                nearestDx = dx;
                nearestDy = dy;
            }
        });

        return nearest;
    }

    /*{# Whether the cursor is inside a line or area chart's plot: between its #}*/
    /*{# first and last time point, within the y axis's height. A line answers #}*/
    /*{# there whatever is under the pointer, at the nearest time point. A #}*/
    /*{# chart that draws its value scale only on hover has an empty y axis at #}*/
    /*{# rest; its x-ray's gridlines, hidden but laid out, span the plot instead. #}*/
    function inConnectedPlot(chartEl, x, y) {
        if (!isConnectedChart(chartEl)) return false;
        const spans = Array.prototype.map.call(chartEl.querySelectorAll('.mark-line, .mark-area'), function (el) { return el.getBoundingClientRect(); });
        const left = Math.min.apply(null, spans.map(function (r) { return r.left; }));
        const right = Math.max.apply(null, spans.map(function (r) { return r.right; }));
        let bands = yAxisBands(chartEl);
        /*{# Level gridlines are hairlines: together they span the plot. #}*/
        const grid = Array.prototype.map.call(chartEl.querySelectorAll('.role-xray-over line'), function (el) { return el.getBoundingClientRect(); });
        if (!bands.length && grid.length) bands = [{
            top: Math.min.apply(null, grid.map(function (r) { return r.top; })),
            bottom: Math.max.apply(null, grid.map(function (r) { return r.bottom; })),
        }];
        return x >= left && x <= right && bands.some(function (band) { return y >= band.top && y <= band.bottom; });
    }

    /*{# The mark a stamped label under the cursor belongs to: a name above a #}*/
    /*{# bar is part of its bar's row. #}*/
    function markOfLabelAt(scope, x, y) {
        const label = markIndex(scope).labels.find(function (el) {
            const r = el.getBoundingClientRect();
            return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
        });
        return label ? ownerMarkOf(label) : null;
    }

    /*{# The x-ray's inset: how far past a bar and its value label the cursor #}*/
    /*{# still hovers it along the value axis, and the gap a drop line leaves #}*/
    /*{# around printed text. #}*/
    const XRAY_INSET_PX = 4;

    function shownTexts(root) {
        return Array.prototype.filter.call(root.querySelectorAll('text'), function (text) {
            return text.textContent.trim() !== '' && getComputedStyle(text).visibility !== 'hidden';
        });
    }

    /*{# A wedge's bounding box spans its ring's hole and corners; it answers on itself and #}*/
    /*{# XRAY_INSET_PX past it, as a bar does. #}*/
    const WEDGE_REACH = [[0, 0]].concat([[1, 0], [-1, 0], [0, 1], [0, -1], [1, 1], [1, -1], [-1, 1], [-1, -1]].map(function (d) {
        return [d[0] * XRAY_INSET_PX, d[1] * XRAY_INSET_PX];
    }));
    function nearWedge(wedge, x, y) {
        const inverse = wedge.getScreenCTM().inverse();
        return WEDGE_REACH.some(function (d) {
            return wedge.isPointInFill(new DOMPoint(x + d[0], y + d[1]).matrixTransform(inverse));
        });
    }

    /*{# Between two bars nothing is a gap: a cursor inside the box the bars #}*/
    /*{# span belongs to the bar in its column (its row, for horizontal bars). #}*/
    function barBetween(scope, x, y) {
        const bars = markIndex(scope).bars.filter(isVisibleAtRest);
        const boxes = bars.map(function (el) { return el.getBoundingClientRect(); });
        if (!boxes.length) return null;
        const span = function (lo, hi) {
            return [Math.min.apply(null, boxes.map(lo)), Math.max.apply(null, boxes.map(hi))];
        };
        const [left, right] = span(function (r) { return r.left; }, function (r) { return r.right; });
        const [top, bottom] = span(function (r) { return r.top; }, function (r) { return r.bottom; });
        if (x < left || x > right || y < top || y > bottom) return null;
        /*{# Segments of one stacked column share their x span, so identical #}*/
        /*{# spans count once: the bars stand in columns when those spans #}*/
        /*{# never overlap, else in rows. #}*/
        const spans = boxes.map(function (r) { return [r.left, r.right]; }).sort(function (p, q) { return p[0] - q[0] || p[1] - q[1]; })
            .filter(function (p, i, all) { return i === 0 || p[0] !== all[i - 1][0] || p[1] !== all[i - 1][1]; });
        const columns = spans.every(function (p, i) { return i === 0 || p[0] >= spans[i - 1][1]; });
        const gapX = function (r) { return Math.max(r.left - x, 0, x - r.right); };
        const gapY = function (r) { return Math.max(r.top - y, 0, y - r.bottom); };
        const [main, cross] = columns ? [gapX, gapY] : [gapY, gapX];
        let nearest = 0;
        boxes.forEach(function (r, i) {
            const best = boxes[nearest];
            if (main(r) < main(best) || (main(r) === main(best) && cross(r) < cross(best))) nearest = i;
        });
        /*{# Along the value axis the bar answers only over its own reach: the #}*/
        /*{# bars in its column (its stack) and the resting value labels they #}*/
        /*{# own, and XRAY_INSET_PX past them. High above a short column is open. #}*/
        const best = boxes[nearest];
        const inLane = function (r) { return columns ? r.left < best.right && best.left < r.right : r.top < best.bottom && best.top < r.bottom; };
        const lane = bars.filter(function (el, i) { return inLane(boxes[i]); });
        const reach = boxes.filter(inLane).concat(markIndex(scope).labels.filter(function (label) {
            return lane.indexOf(ownerMarkOf(label)) !== -1;
        }).map(function (label) { return label.getBoundingClientRect(); }));
        const [lo, hi, at] = columns ? ['top', 'bottom', y] : ['left', 'right', x];
        const from = Math.min.apply(null, reach.map(function (r) { return r[lo]; })) - XRAY_INSET_PX;
        const to = Math.max.apply(null, reach.map(function (r) { return r[hi]; })) + XRAY_INSET_PX;
        return at >= from && at <= to ? bars[nearest] : null;
    }

    function escapeHtml(value) {
        if (value === null || value === undefined) return '';

        const div = document.createElement('div');
        div.textContent = String(value);
        return div.innerHTML;
    }

    /*{# A link reads in the value color whatever its row's emphasis, on one #}*/
    /*{# line cut to the card's max width, its full text on hover. An email #}*/
    /*{# shows its address, not its mailto: href. #}*/
    function extraValueHtml(entry, ts) {
        if (!entry.link || !LINK_HREF.test(entry.value)) return escapeHtml(entry.value);
        const mailto = /^mailto:/i.test(entry.value);
        const text = escapeHtml(mailto ? decodeURIComponent(entry.value.slice('mailto:'.length)) : entry.value);
        return '<a href="' + escapeHtml(entry.value).replace(/"/g, '&quot;') + '" title="' + text.replace(/"/g, '&quot;') +
            '" style="color:' + ts.value.font.color + ';text-decoration:underline;display:inline-block;max-width:100%;vertical-align:bottom;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;">' + text + '</a>';
    }

    function formatValue(value) {
        if (value === null || value === undefined) return "__DCT_NULL_DISPLAY__";
        return escapeHtml(value);
    }

    /*{# One money amount: a currency symbol (letters may lead it, as in US$), a sign #}*/
    /*{# either side of it, digits and a short suffix. Anything else is not split. #}*/
    const MONEY_VALUE = /^([+\u2212-]?)(\p{L}*\p{Sc})([+\u2212-]?)(\d+(?:[,.'\u00a0\u202f]\d+)*)(\p{L}{0,3})$/u;

    function valueHtml(value) {
        const money = MONEY_VALUE.exec(value);
        if (!money) return formatValue(value);
        return '<span data-dbt-amount="' + money[2] + '" data-dbt-suffix="' + money[5] +
            '" data-dbt-number="' + money[1] + money[3] + money[4] + money[5] + '">' +
            escapeHtml(value) + '</span>';
    }

    /*{# Two or more amounts sharing a symbol and a suffix stand the symbol in a #}*/
    /*{# column, the number (its sign with it) in a box squareMoney() makes as #}*/
    /*{# wide as the widest. The drawn split is hidden from readers and #}*/
    /*{# selection, which take the amount as written. #}*/
    function fillTooltipTemplate(html) {
        tooltipTemplate.innerHTML = html;
        const amounts = Array.from(tooltipTemplate.content.querySelectorAll('[data-dbt-amount]'));
        const sameUnit = function (a) {
            return a.dataset.dbtAmount === amounts[0].dataset.dbtAmount && a.dataset.dbtSuffix === amounts[0].dataset.dbtSuffix;
        };
        if (amounts.length < 2 || !amounts.every(sameUnit)) return;
        amounts.forEach(function (a) {
            a.innerHTML = '<span aria-hidden="true" style="white-space:nowrap;user-select:none">' + a.dataset.dbtAmount +
                ' <span data-dbt-money style="display:inline-block;text-align:right">' + a.dataset.dbtNumber + '</span></span>' +
                '<span style="position:absolute;width:1px;height:1px;overflow:hidden;clip-path:inset(50%);white-space:nowrap">' +
                escapeHtml(a.textContent) + '</span>';
        });
    }

    function squareMoney(tooltip) {
        const numbers = Array.from(tooltip.querySelectorAll('[data-dbt-money]'));
        const widest = Math.max.apply(null, numbers.map(function (n) { return n.getBoundingClientRect().width; }));
        numbers.forEach(function (n) { n.style.minWidth = widest + 'px'; });
    }

    /*{# The one tooltip box serves every board on the page, so the active #}*/
    /*{# board's theme is restyled onto it whenever the pointer changes boards. #}*/
    function styleTooltip(tooltip) {
        const ts = active.tooltipStyle;
        tooltip.style.background = ts.background;
        tooltip.style.padding = ts.padding.top + 'px ' + ts.padding.right + 'px ' + ts.padding.bottom + 'px ' + ts.padding.left + 'px';
        tooltip.style.borderRadius = ts.border.radius + 'px';
        tooltip.style.fontSize = ts.font.size + 'px';
        tooltip.style.lineHeight = String(ts.lineHeight);
        tooltip.style.maxWidth = ts.maxWidth + 'px';
        tooltip.style.boxShadow = ts.shadow.visible ? '0 10px 25px rgba(15, 23, 42, 0.25)' : 'none';
        tooltip.style.border = ts.border.width + 'px solid ' + ts.border.color;
        tooltip.style.fontFamily = active.fontFamily;
    }

    function ensureState() {
        if (window.__dbtChartsChartHoverState) {
            return window.__dbtChartsChartHoverState;
        }

        const tooltip = document.createElement('div');
        tooltip.className = 'dbt-tooltip';
        tooltip.setAttribute('role', 'tooltip');
        tooltip.style.position = 'fixed';
        tooltip.style.display = 'none';
        styleTooltip(tooltip);
        tooltip.style.pointerEvents = 'none';
        tooltip.style.zIndex = '10000';
        /*{# Size to content, capped at maxWidth. A fixed-position box is #}*/
        /*{# shrink-to-fit by default, but that only holds when it's laid out #}*/
        /*{# against the viewport; inside an embedding host's iframe the box can #}*/
        /*{# stretch toward maxWidth, ballooning the x-unified grid's 1fr name #}*/
        /*{# column and the hovered-row highlight with it. max-content pins the #}*/
        /*{# width to the content in every host, so the highlight stays tight. #}*/
        tooltip.style.width = 'max-content';
        tooltip.style.backdropFilter = 'blur(4px)';
        if (document.body) {
            document.body.appendChild(tooltip);
        }

        const state = {
            activeMark: null,
            tooltip: tooltip,
            /*{# The close button while a click holds the card open, else null. #}*/
            pinned: null,
            /*{# `painted` maps each element the emphasis styled to the paints #}*/
            /*{# it wrote, so clearing is "put back what I touched"; `drawn` #}*/
            /*{# holds the overlay nodes it inserted, `raised` the series nodes #}*/
            /*{# it lifted out of place, and `lifted` the groups that hold them. #}*/
            emphasis: { painted: new Map(), drawn: [], raised: [], lifted: [], undo: [], preview: null },
            /*{# Each panel's `{ mark, lit, directStack }`, the hovered one first. #}*/
            hovers: [],
        };
        window.__dbtChartsChartHoverState = state;

        /*{# A board's own click handler decides clicks inside it. A scroll or #}*/
        /*{# resize would leave the card beside a mark that moved. #}*/
        const unpin = function () { if (state.pinned) hideTooltip(state); };
        /*{# Capture, so a host's own Escape (dropping a selection) sees the key #}*/
        /*{# spent when it closed a pinned card. #}*/
        document.addEventListener('keydown', function (event) {
            if (event.key !== 'Escape' || !state.pinned) return;
            event.preventDefault();
            unpin();
        }, true);
        document.addEventListener('click', function (event) {
            const target = event.target;
            if (target && target.closest && (target.closest('.dbt-tooltip') || target.closest('svg[data-dbt-hover-initialized]'))) return;
            unpin();
        });
        window.addEventListener('scroll', unpin, true);
        window.addEventListener('resize', unpin);

        return state;
    }

    function pinTooltip(state) {
        const ts = active.tooltipStyle;
        const close = document.createElement('button');
        close.type = 'button';
        close.setAttribute('aria-label', 'Close');
        close.textContent = '\u00D7';
        /*{# Sits in the card's corner padding, so pinning never reflows the rows. #}*/
        close.style.cssText = 'position:absolute;top:1px;right:2px;border:0;background:none;padding:0;margin:0;cursor:pointer;font:inherit;line-height:1;color:' + ts.label.font.color + ';';
        close.addEventListener('click', function (event) {
            event.stopPropagation();
            hideTooltip(state);
        });
        /*{# A boxless chart pins its direct readout: nothing to close, the click only holds the picture. #}*/
        if (state.tooltip.style.display !== 'none') {
            state.tooltip.style.pointerEvents = 'auto';
            state.tooltip.setAttribute('role', 'dialog');
            state.tooltip.appendChild(close);
        }
        state.pinned = close;
    }

    /*{# The gap the tooltip keeps from the viewport's edges. #}*/
    const TOOLTIP_EDGE_PX = 12;

    /*{# The tooltip stands right of the pointer, else left of it; beside the bars it describes (`state.beside`, a #}*/
    /*{# grouped column's whole group), never over them. It keeps inside its card, in height and in width, where it #}*/
    /*{# fits there, else inside the viewport. Of the two sides it takes the first that covers none of the chart's #}*/
    /*{# printed text, else the first that stays in; below the pointer or flipped above it, shifted in where neither fits. #}*/
    function positionTooltip(state, x, y) {
        const padding = TOOLTIP_EDGE_PX;
        const rect = state.tooltip.getBoundingClientRect();
        let from = x;
        let to = x;
        if (state.beside && state.beside.length) {
            const boxes = state.beside.map(function (mark) { return mark.getBoundingClientRect(); });
            from = Math.min.apply(null, boxes.map(function (box) { return box.left; }));
            to = Math.max.apply(null, boxes.map(function (box) { return box.right; }));
        }

        let low = padding;
        let high = window.innerHeight - padding;
        let near = padding;
        let far = window.innerWidth - padding;
        const card = state.card ? cardBox(state.card).getBoundingClientRect() : null;
        /*{# Inside the card it keeps the same gap from the card's border as from the viewport's, or sits flush #}*/
        /*{# where only that fits. #}*/
        if (card) {
            const fit = function (lo, hi, size) {
                return [padding, 0].map(function (gap) { return [Math.max(lo[0] + gap, lo[1]), Math.min(hi[0] - gap, hi[1])]; })
                    .find(function (range) { return range[1] - range[0] >= size; });
            };
            const rows = fit([card.top, low], [card.bottom, high], rect.height);
            if (rows) { low = rows[0]; high = rows[1]; }
            const cols = fit([card.left, near], [card.right, far], rect.width);
            if (cols) { near = cols[0]; far = cols[1]; }
        }
        /*{# The box holds still within a column, and panning across columns keeps its height and its side: #}*/
        /*{# it moves only off text or a line it would cover, and flips sides only where its side won't fit. #}*/
        /*{# Kept relative to the card, so a scroll moves nothing. #}*/
        const ox = card ? card.left : 0, oy = card ? card.top : 0;
        const prev = state.placed && state.placed.card === state.card ? state.placed : null;
        if (prev && prev.from === from - ox && prev.to === to - ox && prev.width === rect.width && prev.height === rect.height) {
            state.tooltip.style.left = (prev.left + ox) + 'px';
            state.tooltip.style.top = (prev.top + oy) + 'px';
            return;
        }
        const clamp = function (top) { return Math.min(Math.max(top, low), high - rect.height); };
        /*{# Its last height, else below the pointer, then above it; then sliding along the side, nearest first. #}*/
        const tops = prev ? [clamp(prev.top + oy)] : [clamp(y + padding), clamp(y - rect.height - padding)];
        const fixed = tops.length;
        const toward = prev ? prev.top + oy : y;
        if (rect.height > 0) for (let top = low; top <= high - rect.height; top += rect.height / 2) tops.push(top);
        tops.sort(function (a, b) { return tops.indexOf(a) < fixed || tops.indexOf(b) < fixed ? 0 : Math.abs(a - toward) - Math.abs(b - toward); });
        /*{# Its last side while that fits, else the side away from the bars first; where neither side clears #}*/
        /*{# them, flush with the card's far side, never over the pointer. #}*/
        let sides = [to + padding, from - rect.width - padding].filter(function (left) {
            return left >= near && left + rect.width <= far;
        });
        if (prev && sides.length === 2) sides = [sides[prev.side === 'left' ? 1 : 0]];
        const flush = !sides.length;
        if (flush) sides = [Math.max(near, far - rect.width)];
        const printed = printedBoxes(state, card, from, to);
        const lines = card ? linePoints(state) : [];
        const bars = card ? barBoxes(state) : [];
        /*{# The marks lit in a small multiple's other panels; `beside` is set only by a mark's card. #}*/
        const lit = (state.beside ? state.hovers.slice(1) : []).reduce(function (boxes, hover) {
            return boxes.concat(hover.lit.map(function (m) { return m.mark.getBoundingClientRect(); }));
        }, []);
        /*{# A spot's cost, in order: the names and values it covers, then the other panels' lit marks, then #}*/
        /*{# whether a line runs under it, then the bar ends it covers. A bar's body costs nothing. #}*/
        const cost = function (left, top) {
            const inside = function (b) { return b.right > left && b.left < left + rect.width && b.bottom > top && b.top < top + rect.height; };
            const x0 = left - (card ? card.left : 0);
            const y0 = top - (card ? card.top : 0);
            const crossed = lines.some(function (pt) { return pt.x > x0 && pt.x < x0 + rect.width && pt.y > y0 && pt.y < y0 + rect.height; });
            const ends = bars.filter(function (b) {
                const overlaps = b.right > x0 && b.left < x0 + rect.width && b.bottom > y0 && b.top < y0 + rect.height;
                return overlaps && !(b.left <= x0 && b.right >= x0 + rect.width && b.top <= y0 && b.bottom >= y0 + rect.height);
            }).length;
            /*{# Once placed in this card, bar ends no longer move it: they change column by column. #}*/
            return [printed.filter(inside).length, lit.filter(inside).length, crossed ? 1 : 0, prev ? 0 : ends];
        };
        const cheaper = function (a, b) { return a[0] - b[0] || a[1] - b[1] || a[2] - b[2] || a[3] - b[3]; };
        let best = null;
        const each = function (left, top) {
            if (flush && y >= top && y <= top + rect.height && x >= left && x <= left + rect.width) return;
            const spot = [left, top, cost(left, top)];
            if (best === null || cheaper(spot[2], best[2]) < 0) best = spot;
        };
        tops.forEach(function (top) { sides.forEach(function (left) { each(left, top); }); });
        const left = Math.max(padding, best ? best[0] : sides[0]);
        const top = Math.max(padding, best ? best[1] : tops[0]);

        state.tooltip.style.left = left + 'px';
        state.tooltip.style.top = top + 'px';
        state.placed = { card: state.card, from: from - ox, to: to - ox, width: rect.width, height: rect.height, left: left - ox, top: top - oy, side: !flush && left + rect.width <= from ? 'left' : 'right' };
    }

    /*{# A card is its drawn box: the chart's own ink (an x-ray scale, a hanging label) may run past it. #}*/
    function cardBox(card) {
        return card.querySelector(':scope > .dbt-box-outer') || card;
    }

    /*{# Points along the chart's lines relative to the card, measured once per card: a box keeps #}*/
    /*{# off the lines it describes where it can. #}*/
    const LINE_SAMPLE_PX = 6;
    function linePoints(state) {
        const cache = state.lineCache;
        if (!cache || cache.card !== state.card) {
            const card = cardBox(state.card).getBoundingClientRect();
            const points = [];
            state.card.querySelectorAll('.mark-line path').forEach(function (path) {
                const length = path.getTotalLength ? path.getTotalLength() : 0;
                if (!(length > 0)) return;
                const m = path.getScreenCTM();
                const steps = Math.min(400, Math.ceil(length / LINE_SAMPLE_PX));
                for (let i = 0; i <= steps; i += 1) {
                    const p = path.getPointAtLength(length * i / steps);
                    points.push({ x: m.a * p.x + m.c * p.y + m.e - card.left, y: m.b * p.x + m.d * p.y + m.f - card.top });
                }
            });
            state.lineCache = { card: state.card, points: points };
        }
        return state.lineCache.points;
    }

    /*{# The chart's bars relative to the card, measured once per card. #}*/
    function barBoxes(state) {
        const cache = state.barCache;
        if (!cache || cache.card !== state.card) {
            const card = cardBox(state.card).getBoundingClientRect();
            state.barCache = { card: state.card, boxes: Array.prototype.filter.call(state.card.querySelectorAll('[data-dct-role="bar"]'), isVisibleAtRest).map(function (bar) {
                const r = bar.getBoundingClientRect();
                return { left: r.left - card.left, right: r.right - card.left, top: r.top - card.top, bottom: r.bottom - card.top };
            }) };
        }
        return state.barCache.boxes;
    }

    /*{# The chart's printed text the box keeps off, all of it shown: titles, names, values, the x-ray, the axis #}*/
    /*{# labels with the bolded hovered category. Measured once per hovered column and kept relative to the card, so moving within a #}*/
    /*{# column (or scrolling) measures nothing. #}*/
    function printedBoxes(state, card, from, to) {
        if (!card) return [];
        const key = Math.round(from - card.left) + ':' + Math.round(to - card.left);
        const cache = state.printedCache;
        if (!cache || cache.card !== state.card || cache.key !== key) {
            state.printedCache = { card: state.card, key: key, boxes: shownTexts(state.card).map(function (text) {
                const r = text.getBoundingClientRect();
                return { left: r.left - card.left, right: r.right - card.left, top: r.top - card.top, bottom: r.bottom - card.top };
            }) };
        }
        return state.printedCache.boxes.map(function (b) {
            return { left: b.left + card.left, right: b.right + card.left, top: b.top + card.top, bottom: b.bottom + card.top };
        });
    }

    function hideTooltip(state) {
        if (state.pinned) {
            state.pinned.remove();
            state.pinned = null;
            state.tooltip.style.pointerEvents = 'none';
            state.tooltip.setAttribute('role', 'tooltip');
            styleTooltip(state.tooltip);
        }
        state.activeMark = null;
        state.beside = null;
        state.card = null;
        state.hovers = [];
        state.tooltip.style.display = 'none';
        if (dotLayer) dotLayer.replaceChildren();
        showShares(state, []);
        showWedge(state, null);
        showDrops(state, null);
        clearHoverEmphasis(state);
    }

    /*{# A scatter with an x-ray draws a hidden pair of drops for each point, #}*/
    /*{# from the point to its frame lines: pointing at a point shows its own, #}*/
    /*{# found by its two solid frame ticks, at the point's x and at its y. #}*/
    function showDrops(state, mark) {
        if (state.drop) state.drop.style.visibility = '';
        state.drop = null;
        const chart = mark && mark.closest('.dbt-chart');
        const drops = chart ? chart.querySelectorAll('.role-xray-drop') : [];
        if (!drops.length) return;
        const box = mark.getBoundingClientRect();
        const cx = box.left + box.width / 2;
        const cy = box.top + box.height / 2;
        let distance = Infinity;
        drops.forEach(function (drop) {
            const ticks = drop.querySelectorAll('line:not([stroke-dasharray])');
            const atX = ticks[0].getBoundingClientRect();
            const atY = ticks[1].getBoundingClientRect();
            const d = Math.pow(atX.left + atX.width / 2 - cx, 2) + Math.pow(atY.top + atY.height / 2 - cy, 2);
            if (d < distance) { state.drop = drop; distance = d; }
        });
        state.drop.style.visibility = 'visible';
    }

    /*{# ---------------------------------------------------------------- #}*/
    /*{# Hover emphasis (bar family). Hovering a bar recedes the marks the #}*/
    /*{# tooltip is NOT describing; the hovered ones are left alone. #}*/
    /*{#                                                                  #}*/
    /*{# Receding writes a mark's fill and stroke as a SOLID color: its own #}*/
    /*{# paint mixed toward the chart's background, as far as it takes for #}*/
    /*{# the result to read at the theme's recede contrast against that #}*/
    /*{# background (recedeShare) -- so a light and a dark canvas get the #}*/
    /*{# same separation, where a fixed blend fraction does not. Arithmetically #}*/
    /*{# a mix is the composite the mark would show at partial opacity over #}*/
    /*{# the background, so it is the same pixel a background-colored veil #}*/
    /*{# would produce. It is #}*/
    /*{# not an opacity write, deliberately: a faded bar shows the gridlines #}*/
    /*{# straight through it, and every repair for that is heavy -- an opaque #}*/
    /*{# twin painted under each bar at render time, or a veil with every #}*/
    /*{# element that must stay lit cloned back above it at reconstructed #}*/
    /*{# geometry. A solid color needs neither; what lies behind the mark #}*/
    /*{# never enters into it. #}*/
    /*{#                                                                  #}*/
    /*{# The browser does the mixing (CSS color-mix), so no color parser #}*/
    /*{# lives here: an engine hex, an author's named color and an rgb() #}*/
    /*{# literal all mix alike. Nothing here moves a node, so identity #}*/
    /*{# mismatches are COSMETIC (something stays lit that could have #}*/
    /*{# receded), never structural (a clone landing at the wrong offset). #}*/
    /*{# That is the whole robustness argument for this shape. #}*/

    /*{# Which marks may recede, read off what the engine already says about #}*/
    /*{# each one rather than from a stamp of our own: it names every mark's #}*/
    /*{# family in the SVG, and writes its translucency as an attribute. #}*/
    /*{# This is the GEOMETRY half of the gate only ("is receding legible for #}*/
    /*{# this mark's shape"): bars, wedges, cells, map regions, and the dots of #}*/
    /*{# a scatter. A dot on a line is the line's own ink, which recedes with #}*/
    /*{# its series (planHoverEmphasis), not as a mark. Whether receding is #}*/
    /*{# SAFE for a chart -- whether its color encodes identity or magnitude #}*/
    /*{# -- is the isMagnitudeColored() check below, and the two are #}*/
    /*{# independent: a heatmap cell is geometry-eligible regardless of which #}*/
    /*{# palette it uses. #}*/
    const RECEDE_ROLES = ['bar', 'arc', 'rect'];
    /*{# Marks without data-dct-role (stored renders, and the engine's map regions) are named by their description. #}*/
    const DESCRIBED_RECEDE_ROLES = ['bar', 'arc mark', 'rect mark', 'geoshape'];

    /*{# A line or area chart reads its datum by x. A bar or scatter chart #}*/
    /*{# carrying a line layer does not: its marks answer one by one. #}*/
    let connectedCharts = new WeakMap();
    function isConnectedChart(chartEl) {
        if (!chartEl) return false;
        if (!connectedCharts.has(chartEl)) {
            const type = chartEl.getAttribute('data-chart-type');
            connectedCharts.set(chartEl, type !== 'bar' && type !== 'scatter' && !!chartEl.querySelector('.mark-line, .mark-area'));
        }
        return connectedCharts.get(chartEl);
    }

    function isRecedableMark(el) {
        const role = el.getAttribute('data-dct-role');
        if (role === null) {
            return DESCRIBED_RECEDE_ROLES.indexOf(el.getAttribute('aria-roledescription')) !== -1;
        }
        if (role === 'point') return !isConnectedChart(el.closest('.dbt-chart'));
        return RECEDE_ROLES.indexOf(role) !== -1;
    }

    /*{# opacity="0" is the engine's marker for an invisible hit target #}*/
    /*{# (a `hover_band_marks` band), whose paint is never on screen. #}*/
    function isVisibleAtRest(el) {
        const v = el.getAttribute('opacity');
        return v === null || parseFloat(v) > 0;
    }

    /*{# The share of `prop`'s paint a translucent mark puts on screen. A #}*/
    /*{# recede plans against that on-screen color, so a translucent bar #}*/
    /*{# reads at the same recede contrast as an opaque one. Assumes the #}*/
    /*{# canvas lies behind the mark, true for every recedable family. #}*/
    function paintAlpha(el, prop) {
        return ['opacity', prop + '-opacity'].reduce(function (alpha, attr) {
            const v = el.getAttribute(attr);
            return v === null ? alpha : alpha * parseFloat(v);
        }, 1);
    }

    /*{# The color receded marks mix toward: the chart's own opaque canvas, #}*/
    /*{# stamped on its wrapper (`data-dbt-chart-canvas`) per chart, which is #}*/
    /*{# what a chart-local background override needs. #}*/
    function chartBackground(mark) {
        const chartEl = mark.closest('.dbt-chart');
        const canvas = chartEl && chartEl.getAttribute('data-dbt-chart-canvas');
        return isColor(canvas) ? canvas : null;
    }

    /*{# Whose a mark or a label is: the category (the x value, or a ring #}*/
    /*{# slice's color value) and the series it prints. A mark states both in #}*/
    /*{# its description; a label carries them as the renderer's #}*/
    /*{# `data-dbt-category` and `data-dbt-series`, either of which may be #}*/
    /*{# absent: a column's total has no series, a series' name no category. #}*/
    function markOwner(el) {
        const entries = parseAriaLabel(el.getAttribute('aria-label'));
        const header = markHeaderEntry(entries);
        const series = markSeriesEntry(entries);
        return {
            category: header ? header.value : null,
            series: series ? series.value : (header && header.swatch ? header.value : null),
        };
    }

    function labelOwner(label) {
        return { category: label.getAttribute('data-dbt-category'), series: label.getAttribute('data-dbt-series') };
    }

    /*{# A label is lit with any mark whose category and series it names; what #}*/
    /*{# it leaves unnamed it does not constrain. #}*/
    function belongsToAny(label, owners) {
        const own = labelOwner(label);
        return owners.some(function (o) {
            return (own.category === null || own.category === o.category) && (own.series === null || own.series === o.series);
        });
    }

    /*{# The mark a label belongs to: the visible one in its panel with the same #}*/
    /*{# category and, when the label names one, series. Null for a label with #}*/
    /*{# no mark standing for it (the hover resolves the label itself). #}*/
    function ownerMarkOf(label) {
        const chartEl = label.closest('.dbt-chart');
        if (!chartEl) return null;
        const own = labelOwner(label);
        const found = (markIndex(panelScope(label, chartEl)).byIdentity.get(own.category) || []).find(function (candidate) {
            if (candidate.mark.hasAttribute('data-dbt-category') || !isVisibleAtRest(candidate.mark)) return false;
            const series = markSeriesEntry(candidate.entries);
            return own.series === null || (!!series && series.value === own.series);
        });
        return found ? found.mark : null;
    }

    /*{# Color that encodes MAGNITUDE (a sequential/diverging scale) rather #}*/
    /*{# than identity is excluded: a receded mark's color IS a different #}*/
    /*{# value on that scale, and the color legend sits outside the plot and #}*/
    /*{# never recedes with it, so every demoted mark stops matching its own #}*/
    /*{# legend. Checked per CHART, not by family name -- a bar colored by a #}*/
    /*{# continuous field is legal and hits exactly this, and a heatmap #}*/
    /*{# colored by a categorical field is equally legal and does NOT hit it. #}*/
    /*{#                                                                  #}*/
    /*{# Read off a fact core/render/chart/rendering.py stamps onto the #}*/
    /*{# `.dbt-chart` wrapper (data-dbt-magnitude-colored), not off the #}*/
    /*{# rendered legend: a rendered gradient swatch is DOM guesswork that #}*/
    /*{# misses a chart with its legend hidden (style.legend.visible: false) #}*/
    /*{# and, on a small-multiples facet, a chart whose one shared legend #}*/
    /*{# renders outside every panel by default -- either way, no gradient #}*/
    /*{# node ever reaches the DOM this function can see, so the old sniff #}*/
    /*{# wrongly called the chart categorical. The compile-time fact behind #}*/
    /*{# the stamp is `ResolvedChart.resolved_channels["color"]` -- whether #}*/
    /*{# its mode is a continuous ramp, plus heatmap's own case (a bare #}*/
    /*{# numeric `color:` field, which resolves to the same "series" mode a #}*/
    /*{# categorical field gets, yet still paints a magnitude gradient by #}*/
    /*{# default) -- computed once, correctly, regardless of what the #}*/
    /*{# legend renders. #}*/
    function isMagnitudeColored(chartEl) {
        return chartEl.hasAttribute('data-dbt-magnitude-colored');
    }

    /*{# The two paints a mark can carry. Both recede: a bar's border left at #}*/
    /*{# full strength around a receded fill outlines it harder than the #}*/
    /*{# hovered bar, which reads as the opposite emphasis. #}*/
    const RECEDABLE_PAINT = ['fill', 'stroke'];

    /*{# A pattern fill: `url(#id)`, optionally followed by the outline color #}*/
    /*{# as SVG's paint fallback (markSeriesColor()). #}*/
    const PATTERN_PAINT = /^url\(#([\w-]+)\)(?:\s+(\S+))?$/;
    function patternPaint(paint) {
        const m = PATTERN_PAINT.exec(paint || '');
        return m ? { id: m[1], url: 'url(#' + m[1] + ')', ink: m[2] || null } : null;
    }
    function isPatternUrl(paint) {
        return patternPaint(paint) !== null;
    }
    /*{# A ladder's flat fill (solid or open) under its pattern's ink outline, #}*/
    /*{# as markSeriesColor() reports it: "fill ink". #}*/
    const KEYED_FLAT = /^(#[0-9A-Fa-f]{3,8})\s+(#[0-9A-Fa-f]{3,8})$/;

    /*{# A receded pattern is a clone of the referenced <pattern> with every #}*/
    /*{# child paint mixed toward the background by the same rule as a flat #}*/
    /*{# mark's (recededPaint), swapped in as the mark's fill and dropped on #}*/
    /*{# clear: still solid colors only, never an opacity. One clone per #}*/
    /*{# (pattern, background, alpha), in the same <defs>, found again by #}*/
    /*{# its id. #}*/
    function recededPattern(el, paint, background, alpha, soft) {
        const source = el.ownerDocument.getElementById(patternPaint(paint).id);
        if (!source) return null;
        const id = source.id + '-recede-' + background.replace(/[^\w]/g, '') + (alpha === 1 ? '' : '-' + String(alpha).replace(/\W/g, '')) + (soft ? '-soft' : '');
        if (!el.ownerDocument.getElementById(id)) {
            const clone = source.cloneNode(true);
            clone.id = id;
            clone.querySelectorAll('*').forEach(function (child) {
                RECEDABLE_PAINT.forEach(function (prop) {
                    const value = child.getAttribute(prop);
                    if (isColor(value)) child.style.setProperty(prop, recededPaint(value, background, alpha, soft));
                });
            });
            source.parentNode.appendChild(clone);
        }
        return 'url(#' + id + ')';
    }

    /*{# 'none' is the explicit not-painted value and a url() is a pattern #}*/
    /*{# or gradient; neither is a color, so neither can mix. 'transparent' #}*/
    /*{# is a color, but mixing toward it yields an alpha -- the exact #}*/
    /*{# write this mechanism exists to avoid -- so a see-through ground is #}*/
    /*{# no ground at all. #}*/
    function isColor(paint) {
        return !!paint && paint !== 'none' && paint !== 'transparent' && paint.indexOf('url(') !== 0;
    }

    /*{# A mark the board's selected variable value does not name, and a #}*/
    /*{# hidden series' legend entry, arrive already receded: the engine #}*/
    /*{# baked the same mix into the paint and kept the paint it had beside #}*/
    /*{# it (data-dbt-rest-fill / -stroke). Hover treats the selection as #}*/
    /*{# suspended -- the hovered datum lights up at its own color and the #}*/
    /*{# rest recede from theirs, exactly as on a board with nothing selected. #}*/
    function isBakedReceded(el) {
        return RECEDABLE_PAINT.some(function (prop) { return el.hasAttribute('data-dbt-rest-' + prop); });
    }

    /*{# Detached canvas, not a probe under <body>: a body insert restyles the whole page. #}*/
    const rgbCache = new Map();
    let colorContext = null;
    function rgbOf(color) {
        let rgb = rgbCache.get(color);
        if (rgb) return rgb;
        colorContext = colorContext || document.createElement('canvas').getContext('2d');
        /*{# A color the canvas cannot parse leaves fillStyle as it was, so it reads back differently over two grounds. #}*/
        const over = function (ground) {
            colorContext.fillStyle = ground;
            colorContext.fillStyle = color;
            return colorContext.fillStyle;
        };
        const normalized = over('#000');
        if (normalized !== over('#fff')) throw new Error('dbt charts: hover cannot read the color "' + color + '"');
        rgb = normalized[0] === '#'
            ? [1, 3, 5].map(function (i) { return parseInt(normalized.slice(i, i + 2), 16); })
            : normalized.match(/[\d.]+/g).slice(0, 3).map(Number);
        rgbCache.set(color, rgb);
        return rgb;
    }

    function restPaint(el, prop) {
        return el.getAttribute('data-dbt-rest-' + prop);
    }

    function luminanceOf(rgb) {
        const [r, g, b] = rgb.map(function (v) {
            const c = v / 255;
            return c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
        });
        return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    }

    /*{# The share of `paint` that stays when it recedes toward `background`: #}*/
    /*{# the largest whose straight sRGB mix (what color-mix computes), drawn #}*/
    /*{# at `alpha`, reads at no more than the theme's recede contrast #}*/
    /*{# against the background, WCAG ratio. A paint already at or below it #}*/
    /*{# keeps everything -- receding never makes a mark louder. The scan #}*/
    /*{# runs from the full color down, so a mix whose channels move in #}*/
    /*{# opposite directions cannot land on a far branch of the curve. Same #}*/
    /*{# algorithm as the engine's baked recede, which takes no alpha. A #}*/
    /*{# `soft` recede stops halfway, on a log scale, between the paint's own #}*/
    /*{# contrast and the theme's: the middle tier of a chart whose board #}*/
    /*{# has faded around it. #}*/
    const recedeShares = {};
    function recedeShare(paint, background, alpha, soft) {
        const key = paint + '|' + background + '|' + alpha + '|' + !!soft;
        if (key in recedeShares) return recedeShares[key];
        const mark = rgbOf(paint);
        const ground = rgbOf(background);
        const groundLuminance = luminanceOf(ground);
        const contrastAt = function (share) {
            const kept = share * alpha;
            const lum = luminanceOf(mark.map(function (v, i) { return kept * v + (1 - kept) * ground[i]; }));
            return (Math.max(lum, groundLuminance) + 0.05) / (Math.min(lum, groundLuminance) + 0.05);
        };
        const target = soft
            ? Math.sqrt(contrastAt(1) * active.hoverEmphasis.recedeContrast)
            : active.hoverEmphasis.recedeContrast;
        let share = 1;
        if (contrastAt(1) > target) {
            const steps = 64;
            let hi = 1;
            let lo = 0;
            for (let i = 1; i <= steps; i++) {
                const probe = 1 - i / steps;
                if (contrastAt(probe) <= target) { lo = probe; break; }
                hi = probe;
            }
            for (let i = 0; i < 30; i++) {
                const mid = (lo + hi) / 2;
                if (contrastAt(mid) <= target) lo = mid; else hi = mid;
            }
            share = lo;
        }
        recedeShares[key] = share;
        return share;
    }

    function recededPaint(paint, background, alpha, soft) {
        const share = recedeShare(paint, background, alpha, soft);
        return share === 1 ? paint : 'color-mix(in srgb, ' + paint + ' ' + Number((share * 100).toFixed(2)) + '%, ' + background + ')';
    }

    /*{# Plans `el`'s paint into `next` (element -> {prop: paint}); repaint() #}*/
    /*{# writes it. False when there is nothing to paint. #}*/
    function emphasize(next, el, background, kept, soft) {
        const baked = isBakedReceded(el);
        if (kept && !baked) return false;
        const paints = {};
        RECEDABLE_PAINT.forEach(function (prop) {
            const paint = baked ? restPaint(el, prop) : el.getAttribute(prop);
            const alpha = paintAlpha(el, prop);
            if (prop === 'fill' && isPatternUrl(paint)) {
                const receded = kept ? paint : recededPattern(el, paint, background, alpha, soft);
                if (receded) paints[prop] = receded;
                return;
            }
            if (!isColor(paint)) return;
            paints[prop] = kept ? paint : recededPaint(paint, background, alpha, soft);
        });
        if (!Object.keys(paints).length) return false;
        next.set(el, paints);
        return true;
    }

    /*{# Plans `el` drawn through the dither `mask` in the paint it has at #}*/
    /*{# rest (a selection's baked recede restored, as hover suspends it). A #}*/
    /*{# mark stays opaque: a copy of its shape in `canvas` shows under it, so #}*/
    /*{# nothing behind (a gridline, the mark under a value's ground) shows #}*/
    /*{# through the dither's empty cells. #}*/
    function dithered(next, el, canvas) {
        const paints = { mask: ditherMask(el) };
        if (isBakedReceded(el)) {
            RECEDABLE_PAINT.forEach(function (prop) {
                const paint = restPaint(el, prop);
                if (paint) paints[prop] = paint;
            });
        }
        next.set(el, paints);
        next.set(canvasUnder(el, canvas), { visibility: 'visible' });
        return true;
    }

    /*{# The canvas-colored copy of `el`'s shape just ahead of it while it #}*/
    /*{# recedes; repaint() takes it away with the recede. #}*/
    function canvasUnder(el, canvas) {
        const before = el.previousElementSibling;
        if (before && before.hasAttribute(CANVAS_UNDER)) return before;
        const under = el.cloneNode(false);
        Array.from(under.attributes).forEach(function (attr) {
            if (!/^(d|x|y|width|height|rx|ry|cx|cy|r|x1|y1|x2|y2|points|transform|clip-path|stroke-width|stroke-linejoin|stroke-linecap|stroke-miterlimit|shape-rendering)$/.test(attr.name)) under.removeAttribute(attr.name);
        });
        const paint = function (prop) { const own = el.getAttribute(prop); return isColor(own) || isPatternUrl(own) ? canvas : 'none'; };
        under.setAttribute('fill', paint('fill'));
        under.setAttribute('stroke', paint('stroke'));
        under.setAttribute('pointer-events', 'none');
        under.setAttribute('visibility', 'hidden');
        under.setAttribute(CANVAS_UNDER, '');
        el.parentNode.insertBefore(under, el);
        return under;
    }
    const CANVAS_UNDER = 'data-dbt-canvas-under';

    /*{# The 50% ordered dither (a one-pixel checker) as a mask for `el`, its #}*/
    /*{# cells laid on the page's own pixel grid whatever scale the board is #}*/
    /*{# fitted at or group `el` sits in: a cell of one board unit at 1.14 #}*/
    /*{# pixels lands on one pixel or two and reads mottled, and marks in #}*/
    /*{# groups offset by fractional amounts would dither out of step, their #}*/
    /*{# overlapping strokes filling each other in to solid ink. A cell is a #}*/
    /*{# CSS pixel: a mask's pattern is drawn no finer. One mask per placement #}*/
    /*{# and scale, made the first time a mark there recedes. A mask covers a #}*/
    /*{# box a mark wide on every side of the mark, never the page: one the size #}*/
    /*{# of the page makes every receded mark repaint a page of mask on every move. #}*/
    /*{# A mark with no area (a zero-width bar) has no box to size one by. #}*/
    const DITHER_ID = 'dbt-dither-50';
    /*{# A placement is measured once per group and transform, and a mark's box once: reading either right #}*/
    /*{# after a move's restyle forces a layout, and a hover's overlay draws fresh marks on every move. A #}*/
    /*{# scroll or resize can shift the board's pixel phase, so it measures again. #}*/
    let placements = new WeakMap();
    let sizes = new WeakMap();
    /*{# Each drawing owns its masks: one borrowed from a drawing a tab hides draws nothing. #}*/
    const ditherOwners = new WeakMap();
    let ditherOwnerCount = 0;
    const remeasure = function () { placements = new WeakMap(); sizes = new WeakMap(); };
    window.addEventListener('scroll', remeasure, { capture: true, passive: true });
    window.addEventListener('resize', remeasure);
    function placement(el) {
        let top = el.ownerSVGElement;
        while (top.ownerSVGElement) top = top.ownerSVGElement;
        /*{# Where the board sits on the screen matters only up to a whole cell pair. #}*/
        const board = top.getScreenCTM();
        const screen = top.getScreenCTM();
        screen.e = ((screen.e % 2) + 2) % 2;
        screen.f = ((screen.f % 2) + 2) % 2;
        const placed = el.getScreenCTM().inverse().multiply(board).multiply(screen.inverse());
        return [placed.a, placed.b, placed.c, placed.d, placed.e, placed.f].map(function (v) { return Number(v.toFixed(4)); });
    }
    function ditherMask(el) {
        const parent = el.parentNode;
        if (!placements.has(parent)) placements.set(parent, new Map());
        const known = placements.get(parent);
        const transform = el.getAttribute('transform') || '';
        if (!known.has(transform)) known.set(transform, placement(el));
        const matrix = known.get(transform);
        if (!sizes.has(el)) {
            const box = el.getBBox();
            sizes.set(el, box.width > 0 && box.height > 0);
        }
        const sized = sizes.get(el);
        let top = el.ownerSVGElement;
        while (top.ownerSVGElement) top = top.ownerSVGElement;
        if (!ditherOwners.has(top)) ditherOwners.set(top, ++ditherOwnerCount);
        const id = DITHER_ID + '-' + ditherOwners.get(top) + '-' + matrix.join('_').replace(/[^0-9_-]/g, 'p') + (sized ? '' : '-page');
        const doc = el.ownerDocument;
        if (!doc.getElementById(id)) {
            const svgNs = 'http://www.w3.org/2000/svg';
            const make = function (tag, attrs, children) {
                const node = doc.createElementNS(svgNs, tag);
                Object.keys(attrs).forEach(function (name) { node.setAttribute(name, attrs[name]); });
                (children || []).forEach(function (child) { node.appendChild(child); });
                return node;
            };
            const far = { x: -1e5, y: -1e5, width: 2e5, height: 2e5 };
            const cells = make('pattern', { id: id + '-cells', width: 2, height: 2, patternUnits: 'userSpaceOnUse', patternTransform: 'matrix(' + matrix.join(' ') + ')' }, [
                make('rect', { width: 1, height: 1, fill: '#fff' }),
                make('rect', { x: 1, y: 1, width: 1, height: 1, fill: '#fff' }),
            ]);
            const region = sized ? { maskUnits: 'objectBoundingBox', x: -1, y: -1, width: 3, height: 3 } : Object.assign({ maskUnits: 'userSpaceOnUse' }, far);
            const mask = make('mask', Object.assign({ id: id }, region), [
                make('rect', Object.assign({ fill: 'url(#' + id + '-cells)' }, far)),
            ]);
            top.insertBefore(make('defs', {}, [cells, mask]), top.firstChild);
        }
        return 'url(#' + id + ')';
    }

    /*{# Moves the page from what the last hover painted to `next`, writing #}*/
    /*{# only what differs: a move between neighbors restyles the marks whose #}*/
    /*{# state flipped, not every mark in the panel. #}*/
    function repaint(state, next) {
        const painted = state.emphasis.painted;
        painted.forEach(function (paints, el) {
            if (!next.has(el) && el.hasAttribute(CANVAS_UNDER)) { el.remove(); return; }
            const keep = next.get(el) || {};
            Object.keys(paints).forEach(function (prop) {
                if (!(prop in keep)) el.style.removeProperty(prop);
            });
        });
        next.forEach(function (paints, el) {
            const was = painted.get(el) || {};
            Object.keys(paints).forEach(function (prop) {
                if (was[prop] !== paints[prop]) el.style.setProperty(prop, paints[prop]);
            });
        });
        state.emphasis.painted = next;
    }

    /*{# A solid bar is drawn fill-only too, its outline the open path right after #}*/
    /*{# it. A patterned pie wedge or area band is drawn fill-only; the line it #}*/
    /*{# shares with its neighbors is its own non-interactive path, right #}*/
    /*{# after the mark's group, tracing the same `d`. It recedes with the #}*/
    /*{# mark, or a receded fill is outlined harder than the hovered one. A #}*/
    /*{# wedge's rim is clipped to it, its clip path defined just before it. A #}*/
    /*{# bar standing on zero draws its sides and end as paths inside its own #}*/
    /*{# group, open along the base, so their `d` is not the mark's. #}*/
    function outlineNodes(el) {
        const group = el.closest(MARK_GROUP_SELECTOR);
        const nodes = [];
        if (group && group.querySelectorAll('[aria-label]').length === 1) {
            group.querySelectorAll('path[stroke]:not([aria-label]):not([' + CANVAS_UNDER + '])').forEach(function (path) { nodes.push(path); });
        }
        const shape = el.getAttribute('d');
        if (!shape) {
            let ring = el.nextElementSibling;
            /*{# A dithered outline has its canvas copy ahead of it. #}*/
            if (ring && ring.hasAttribute(CANVAS_UNDER)) ring = ring.nextElementSibling;
            if (el.getAttribute('data-dct-role') === 'bar' && !el.hasAttribute('stroke') && ring && ring.tagName.toLowerCase() === 'path'
                && ring.getAttribute('fill') === 'none' && !ring.hasAttribute('aria-label') && nodes.indexOf(ring) === -1) nodes.push(ring);
            return nodes;
        }
        let next = (group || el).nextElementSibling;
        for (; next && (next.tagName.toLowerCase() === 'clippath' || next.getAttribute('pointer-events') === 'none' && !next.hasAttribute('aria-label') && !next.matches(MARK_GROUP_SELECTOR)); next = next.nextElementSibling) {
            if (next.tagName.toLowerCase() !== 'clippath' && !next.hasAttribute(CANVAS_UNDER) && next.getAttribute('d') === shape) nodes.push(next);
        }
        return nodes;
    }

    /*{# A hovered patterned mark's shared line is half covered by the #}*/
    /*{# later-drawn, receded neighbor. Nothing moves a node, so the line is #}*/
    /*{# redrawn whole in the hover overlay in its own color (the canvas on an #}*/
    /*{# inverse ground, not the ink): a bar's own stroke, or a wedge's or #}*/
    /*{# band's edge path. `paint` (stroke attributes) draws the mark's own #}*/
    /*{# shape in that paint instead. #}*/
    const OUTLINE_OF = 'data-dbt-outline-of';
    function drawWholeOutline(overlay, el, paint) {
        const edges = paint || el.hasAttribute('stroke') ? [el] : outlineNodes(el);
        const to = overlay.getScreenCTM();
        edges.forEach(function (edge) {
            const from = edge.parentNode.getScreenCTM();
            if (!to || !from) return;
            const outline = edge.cloneNode(false);
            ['aria-label', 'role', 'aria-roledescription', 'data-dct-role', 'data-dbt-ink', 'data-dbt-swatch', 'fill-opacity', 'style', 'id']
                .forEach(function (name) { outline.removeAttribute(name); });
            outline.setAttribute('fill', 'none');
            outline.setAttribute('pointer-events', 'none');
            Object.keys(paint || {}).forEach(function (name) { outline.setAttribute(name, paint[name]); });
            const matrix = function (m) { return 'matrix(' + [m.a, m.b, m.c, m.d, m.e, m.f].join(' ') + ')'; };
            /*{# The label knockout that trims the line at rest trims it here too, #}*/
            /*{# placed in the space of the group it masks. #}*/
            const knockout = edge.parentNode.closest('[mask]');
            const masked = knockout && knockout.getScreenCTM();
            const placed = svgNode('g', { transform: matrix(masked ? masked.inverse().multiply(from) : to.inverse().multiply(from)) });
            placed.appendChild(outline);
            maskLaterBars(placed, outline, edge, el, from);
            const trimmed = masked ? svgNode('g', { transform: matrix(to.inverse().multiply(masked)), mask: knockout.getAttribute('mask') }) : placed;
            if (masked) trimmed.appendChild(placed);
            trimmed.setAttribute(OUTLINE_OF, markKeyOf(el));
            overlay.appendChild(trimmed);
        });
    }

    /*{# Grouped bars overlap: a later bar paints over an earlier one's side at rest. #}*/
    /*{# The earlier bar's redrawn edge must not cut across it, so the outline is #}*/
    /*{# masked out of each later bar it overlaps, inset by half the edge so a bar #}*/
    /*{# that only shares an edge keeps its whole stroke. #}*/
    let outlineMasks = 0;
    function maskLaterBars(placed, outline, edge, mark, from) {
        if (mark.getAttribute('data-dct-role') !== 'bar' || !edge.ownerSVGElement) return;
        const half = (parseFloat(outline.getAttribute('stroke-width')) || 1) / 2;
        const own = edge.getBBox();
        const inside = from.inverse();
        const holes = [];
        let later = false;
        panelScope(mark, mark.closest('.dbt-chart')).querySelectorAll('[data-dct-role="bar"]').forEach(function (bar) {
            if (bar === mark) { later = true; return; }
            if (!later || !bar.parentNode.getScreenCTM()) return;
            const b = bar.getBBox();
            const m = inside.multiply(bar.parentNode.getScreenCTM());
            const corners = [[b.x, b.y], [b.x + b.width, b.y + b.height]].map(function (c) {
                return [m.a * c[0] + m.c * c[1] + m.e, m.b * c[0] + m.d * c[1] + m.f];
            });
            const x0 = Math.min(corners[0][0], corners[1][0]) + half, x1 = Math.max(corners[0][0], corners[1][0]) - half;
            const y0 = Math.min(corners[0][1], corners[1][1]) + half, y1 = Math.max(corners[0][1], corners[1][1]) - half;
            if (x1 <= x0 || y1 <= y0) return;
            if (x0 >= own.x + own.width + half || x1 <= own.x - half || y0 >= own.y + own.height + half || y1 <= own.y - half) return;
            holes.push(svgNode('rect', { x: x0, y: y0, width: x1 - x0, height: y1 - y0, fill: 'black' }));
        });
        if (!holes.length) return;
        const id = 'dbt-outline-mask-' + (outlineMasks += 1);
        const pad = 2 * half + 1;
        /*{# The mask states its region: the default one is the viewport's, which #}*/
        /*{# cuts an outline standing above the group's origin. #}*/
        const region = { x: own.x - pad, y: own.y - pad, width: own.width + 2 * pad, height: own.height + 2 * pad };
        placed.appendChild(svgNode('mask', Object.assign({ id: id, maskUnits: 'userSpaceOnUse' }, region)));
        placed.lastChild.appendChild(svgNode('rect', Object.assign({ fill: 'white' }, region)));
        holes.forEach(function (hole) { placed.lastChild.appendChild(hole); });
        outline.setAttribute('mask', 'url(#' + id + ')');
    }

    function clearDrawn(state) {
        state.emphasis.drawn.forEach(function (el) {
            if (el.parentNode) el.parentNode.removeChild(el);
        });
        state.emphasis.drawn = [];
        state.emphasis.raised.reverse().forEach(function (r) { r.parent.insertBefore(r.node, r.next); });
        state.emphasis.raised = [];
        state.emphasis.lifted.forEach(function (el) { el.remove(); });
        state.emphasis.lifted = [];
        state.emphasis.undo.reverse().forEach(function (restore) { restore(); });
        state.emphasis.undo = [];
        state.emphasis.preview = null;
    }

    /*{# A mark's key: its `data-dbt-key` where the engine stamps one (a map region, whose description, its value #}*/
    /*{# alone, two regions can share), else its description. #}*/
    function markKeyOf(el) {
        return el.getAttribute('data-dbt-key') || el.getAttribute('aria-label');
    }

    function clearHoverEmphasis(state) {
        repaint(state, new Map());
        clearDrawn(state);
    }

    /*{# `kept` is a set of raw mark keys (`markKeyOf`), not nodes. The engine #}*/
    /*{# stamps every sublayer of one datum with the BYTE-IDENTICAL label, so #}*/
    /*{# matching on the string keeps a bar, its own value label, and its #}*/
    /*{# invisible hover band lit together with no sublayer bookkeeping at #}*/
    /*{# all -- the case that needed a repeat-count heuristic when marks had #}*/
    /*{# to be cloned above a veil instead. #}*/
    function applyHoverEmphasis(state) {
        clearDrawn(state);
        const next = new Map();
        planHovers(state, next, null);
        repaint(state, next);
    }

    /*{# Plans every panel's hover (`state.hovers`), each keeping its own lit marks unless `kept` #}*/
    /*{# names the marks for all of them. The legend and series names belong to the whole chart, so #}*/
    /*{# they fade once, against every panel's lit series together. #}*/
    function planHovers(state, next, kept) {
        let owners = [];
        state.hovers.forEach(function (hover) {
            const own = {};
            hover.lit.forEach(function (m) { own[markKeyOf(m.mark)] = true; });
            owners = owners.concat(planHoverEmphasis(state, hover, kept || own, next));
        });
        if (!owners.length) return;
        const chartEl = state.hovers[0].mark.closest('.dbt-chart');
        fadeOtherSeries(next, chartEl, chartBackground(chartEl), owners, !!chartEl.querySelector(OFF_CHART));
    }

    /*{# A magnitude-colored chart fades no tint, its tint being its value: in a #}*/
    /*{# light-ink theme the hovered mark is outlined in the text ink, on a canvas #}*/
    /*{# ring that keeps it legible on the darkest tint. A map's region takes no #}*/
    /*{# ring, which would run as a white line beside the outline. #}*/
    function outlineHovered(state, chartEl, mark) {
        const form = lightInkOf(chartEl);
        const background = chartBackground(chartEl);
        if (!form || !background || !isRecedableMark(mark)) return;
        const overlay = markerOverlay(chartEl, state);
        if (!overlay) return;
        if (chartEl.getAttribute('data-chart-type') !== 'geoshape') drawWholeOutline(overlay, mark, { stroke: background, 'stroke-width': 3 * form.outline });
        drawWholeOutline(overlay, mark, { stroke: active.hoverEmphasis.textInk, 'stroke-width': form.outline });
    }

    /*{# A light-ink heatmap or map leaves the hovered cell solid and recedes every #}*/
    /*{# other behind the dither: a tint is its value, so none mixes. #}*/
    function ditherOtherCells(next, chartEl, mark) {
        const key = markKeyOf(mark);
        const index = markIndex(panelScope(mark, chartEl));
        const dimmed = index.recedable.filter(function (el) { return markKeyOf(el) !== key && isVisibleAtRest(el); });
        dimmed.forEach(function (el) { dithered(next, el, chartBackground(mark)); });
        /*{# A map's no-data outlines are no marks: their dashes dither too. #}*/
        if (chartEl.getAttribute('data-chart-type') === 'geoshape') {
            panelScope(mark, chartEl).querySelectorAll('path[stroke-dasharray][fill="none"]').forEach(function (el) { next.set(el, { mask: ditherMask(el) }); });
        }
        recedeLabels(next, Array.from(panelScope(mark, chartEl).querySelectorAll('text')), dimmed, [], chartBackground(mark));
    }

    /*{# The grounds a printed value stands on: the inert rects just ahead of it, back to front. #}*/
    function groundsOf(text) {
        const grounds = [];
        for (let el = text.previousElementSibling; el && el.tagName.toLowerCase() === 'rect' && el.getAttribute('pointer-events') === 'none'; el = el.previousElementSibling) {
            if (!el.hasAttribute(CANVAS_UNDER)) grounds.unshift(el);
        }
        return grounds;
    }

    /*{# A receding mark's own label: its ink dithers with the mark, save light #}*/
    /*{# ink on a dark fill, which stays as it is over the dithered fill. A #}*/
    /*{# knockout it stands on at rest (a ground of the canvas's color) stays; #}*/
    /*{# any other ground is part of the fill and dithers. `labels` are receding #}*/
    /*{# where they stand on a dimmed mark; `receding` ones are wherever they stand. #}*/
    function recedeLabels(next, labels, dimmed, receding, canvas) {
        const boxes = dimmed.map(function (el) { return el.getBoundingClientRect(); });
        const onDimmed = function (text) {
            const r = text.getBoundingClientRect();
            const x = (r.left + r.right) / 2, y = (r.top + r.bottom) / 2;
            return boxes.some(function (b) { return x > b.left && x < b.right && y > b.top && y < b.bottom; });
        };
        const textInk = active.hoverEmphasis.textInk;
        const contrast = function (a, b) {
            const la = luminanceOf(rgbOf(a)), lb = luminanceOf(rgbOf(b));
            return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
        };
        new Set(labels.concat(receding)).forEach(function (text) {
            if (text.tagName.toLowerCase() !== 'text' || !isVisibleAtRest(text) || !(receding.indexOf(text) !== -1 || onDimmed(text))) return;
            groundsOf(text).forEach(function (under) {
                const fill = under.getAttribute('fill');
                if (!isColor(fill) || contrast(fill, canvas) !== 1) next.set(under, { mask: ditherMask(under) });
            });
            const ink = text.getAttribute('fill');
            if (isColor(ink) && contrast(ink, canvas) < contrast(ink, textInk)) return;
            next.set(text, { mask: ditherMask(text) });
        });
    }

    function recedeValue(next, pair, background, soft) {
        const grounds = groundsOf(pair.text);
        const fill = grounds.length ? grounds[0].getAttribute('fill') : pair.mark.getAttribute('fill');
        if (!isColor(fill)) return;
        grounds.forEach(function (under) { emphasize(next, under, background, false, soft); });
        const share = recedeShare(fill, background, 1, soft);
        const ground = rgbOf(background);
        const receded = 'rgb(' + rgbOf(fill).map(function (v, i) { return Math.round(share * v + (1 - share) * ground[i]); }).join(', ') + ')';
        const on = luminanceOf(rgbOf(receded));
        const contrast = function (color) {
            const lum = luminanceOf(rgbOf(color));
            return (Math.max(lum, on) + 0.05) / (Math.min(lum, on) + 0.05);
        };
        const textInk = active.hoverEmphasis.textInk;
        const ink = textInk && contrast(textInk) >= contrast(background) ? textInk : background;
        next.set(pair.text, { fill: recededPaint(ink, receded, 1, soft) });
    }

    /*{# Returns the owners of the marks it kept lit. #}*/
    function planHoverEmphasis(state, hover, keptLabels, next) {
        const mark = hover.mark;
        if (!active.hoverEmphasis.visible) return [];
        const chartEl = mark.closest('.dbt-chart');
        if (!chartEl) return [];
        if (isMagnitudeColored(chartEl)) {
            const type = chartEl.getAttribute('data-chart-type');
            if ((type === 'heatmap' || type === 'geoshape') && lightInkOf(chartEl)) ditherOtherCells(next, chartEl, mark);
            if (type !== 'heatmap' || !lightInkOf(chartEl)) outlineHovered(state, chartEl, mark);
            return [];
        }
        /*{# A chart with bars off the chart has the board faded around it #}*/
        /*{# (showOffChart), so its own marks recede only part way. #}*/
        const soft = !!chartEl.querySelector(OFF_CHART);
        const background = chartBackground(mark);
        if (!background) return [];

        /*{# Candidates are scoped to the hovered mark's own facet PANEL, not #}*/
        /*{# the whole chart -- a small-multiples facet packs every panel's #}*/
        /*{# marks under one shared `.role-scope.cell` (see panelScope()), so #}*/
        /*{# an unscoped sweep would recede every mark in every OTHER panel #}*/
        /*{# too, not just the ones the tooltip isn't describing. #}*/
        const inked = [];
        const index = markIndex(panelScope(mark, chartEl));
        const owners = [];
        /*{# A light-ink chart (Inkwell) recedes a mark by drawing it through a #}*/
        /*{# 50% ordered dither in its own ink, never a lighter gray. #}*/
        const dither = !!lightInkOf(chartEl);
        const dimmed = [];
        index.recedable.forEach(function (el) {
            if (!isVisibleAtRest(el)) return;
            const kept = !!keptLabels[markKeyOf(el)];
            if (kept) owners.push(markOwner(el));
            const inkedMark = el.hasAttribute('data-dbt-ink');
            if (kept && inkedMark) inked.push(el);
            if (!(dither && !kept ? dithered(next, el, background) : emphasize(next, el, background, kept, soft))) return;
            if (dither && !kept) dimmed.push(el);
            if (!kept && inkedMark) {
                outlineNodes(el).forEach(function (outline) {
                    if (dither) dithered(next, outline, background);
                    else next.set(outline, { stroke: recededPaint(outline.getAttribute('stroke'), background, paintAlpha(outline, 'stroke'), soft) });
                });
            }
        });
        /*{# A value printed on a mark recedes with it: against the mark's receded #}*/
        /*{# color it takes whichever of the text ink and the canvas reads better, #}*/
        /*{# mixed toward that color to the theme's recede contrast, so it stays #}*/
        /*{# legible and as quiet as its mark. A value on grounds of its own (a chip, #}*/
        /*{# a pattern's covers) recedes them too, and reads against the first. #}*/
        if (owners.length) {
            index.described.forEach(function (pair) {
                /*{# A hover-only value is a hidden group with its ground: it prints on the hovered #}*/
                /*{# column only, save a stack's segment value where its box gives them. #}*/
                if (pair.text.tagName === 'g') {
                    const segment = !pair.text.closest('.role-xray-total') && parseAriaLabel(pair.mark.getAttribute('aria-label')).some(function (entry) { return entry.role === 'total'; });
                    if (keptLabels[markKeyOf(pair.mark)] && (!segment || hover.directStack)) next.set(pair.text, { visibility: 'visible' });
                    return;
                }
                if (keptLabels[markKeyOf(pair.mark)]) return;
                if (!dither) recedeValue(next, pair, background, soft);
            });
        }
        /*{# A line chart has no lit mark to name an owner, so nothing fades. #}*/
        const receding = [];
        if (owners.length) {
            index.labels.forEach(function (label) {
                const kept = belongsToAny(label, owners);
                if (dither && label.tagName.toLowerCase() === 'text') {
                    if (!kept) receding.push(label);
                    return;
                }
                emphasize(next, label, background, kept, soft);
            });
        }
        if (dimmed.length) {
            /*{# A bar's value label sits beside the mark groups, so `index.labels` misses it. #}*/
            const values = Array.from(panelScope(mark, chartEl).querySelectorAll('text[data-dbt-category]'));
            recedeLabels(next, values.concat(index.described.map(function (pair) { return pair.text; })), dimmed, receding, background);
        }
        if (inked.length) {
            const overlay = markerOverlay(chartEl, state);
            if (overlay) {
                inked.forEach(function (el) {
                    drawWholeOutline(overlay, el);
                    /*{# The redrawn edge replaces the one at rest: drawn twice, its #}*/
                    /*{# antialiased sides would darken into a thicker line. #}*/
                    if (!el.hasAttribute('stroke')) outlineNodes(el).forEach(function (edge) { next.set(edge, { visibility: 'hidden' }); });
                });
            }
        }
        /*{# A ribbon names the two bars it joins: it stays lit while either one #}*/
        /*{# is kept, so the eye can follow the hovered bar into and out of it. #}*/
        panelScope(mark, chartEl).querySelectorAll('[data-dbt-ribbon-from]').forEach(function (el) {
            const kept = !!(keptLabels[el.getAttribute('data-dbt-ribbon-from')] || keptLabels[el.getAttribute('data-dbt-ribbon-to')]);
            emphasize(next, el, background, kept, soft);
        });
        /*{# A disconnected step plateau names its datum's hover point: it #}*/
        /*{# recedes with the bars at its band. A connected line stays lit. #}*/
        panelScope(mark, chartEl).querySelectorAll('[data-dbt-plateau]').forEach(function (el) {
            emphasize(next, el, background, !!keptLabels[el.getAttribute('data-dbt-plateau')], soft);
        });
        /*{# Whatever else the selection receded -- a pie slice label, an area's #}*/
        /*{# endpoint label -- sits in the same flagged link as its mark, so #}*/
        /*{# hover restores it with the rest of the suspended selection. #}*/
        panelScope(mark, chartEl).querySelectorAll('a[data-dbt-receded] *').forEach(function (el) {
            if (next.has(el)) return;
            const paints = {};
            RECEDABLE_PAINT.forEach(function (prop) {
                const paint = restPaint(el, prop);
                if (isColor(paint)) paints[prop] = paint;
            });
            if (Object.keys(paints).length) next.set(el, paints);
        });
        return owners;
    }

    /*{# Fades the names and key entries of series no lit mark belongs to. #}*/
    function fadeOtherSeries(next, chartEl, background, owners, soft) {
        const lit = {};
        owners.forEach(function (o) { if (o.series !== null) lit[o.series] = true; });
        if (!Object.keys(lit).length) return;
        const drawn = {};
        seriesInk(chartEl).forEach(function (item) { drawn[item.key] = true; });
        chartEl.querySelectorAll('[data-dbt-series]:not([data-dbt-category])').forEach(function (el) {
            if (el.closest('.role-legend') || el.hasAttribute('data-dbt-legend-hidden') || !isVisibleAtRest(el)) return;
            emphasize(next, el, background, !!lit[el.getAttribute('data-dbt-series')], soft);
        });
        legendEntries(chartEl).forEach(function (entry) {
            if (!drawn[entry.key]) return;
            [entry.label, entry.symbol].forEach(function (group) {
                if (group) group.querySelectorAll('*').forEach(function (el) { emphasize(next, el, background, !!lit[entry.key], soft); });
            });
        });
    }

    /*{# ---------------------------------------------------------------- #}*/
    /*{# Series preview: hovering a legend entry or a direct series label #}*/
    /*{# recedes every other series. The engine draws legend entries #}*/
    /*{# pointer-events="none", so an entry is found by its box. #}*/
    const LEGEND_HIT_SLOP_PX = 3;

    function legendEntryKey(label) {
        const stamped = label.getAttribute('data-dbt-series');
        if (stamped) return stamped;
        const full = label.querySelector('title');
        return ((full || label).textContent || '').trim();
    }

    function legendEntries(chartEl) {
        const entries = [];
        chartEl.querySelectorAll('.role-legend-label').forEach(function (label) {
            const symbol = label.previousElementSibling;
            entries.push({
                key: legendEntryKey(label),
                label: label,
                symbol: symbol && symbol.classList.contains('role-legend-symbol') ? symbol : null,
            });
        });
        return entries;
    }

    /*{# A pie slice names its color in a swatched header, not a series row. #}*/
    function seriesInk(chartEl) {
        const ink = [];
        markIndex(chartEl).recedable.forEach(function (el) {
            const entries = parseAriaLabel(el.getAttribute('aria-label'));
            const series = markSeriesEntry(entries) || entries.find(function (e) { return e.role === 'header' && e.swatch; });
            if (series && isVisibleAtRest(el)) ink.push({ el: el, key: series.value });
        });
        chartEl.querySelectorAll('[data-dbt-series]').forEach(function (el) {
            if (!el.closest('.role-legend') && !el.hasAttribute('data-dbt-legend-hidden')) {
                ink.push({ el: el, key: el.getAttribute('data-dbt-series') });
            }
        });
        return ink;
    }

    function within(el, x, y) {
        const r = el.getBoundingClientRect();
        return x >= r.left - LEGEND_HIT_SLOP_PX && x <= r.right + LEGEND_HIT_SLOP_PX
            && y >= r.top - LEGEND_HIT_SLOP_PX && y <= r.bottom + LEGEND_HIT_SLOP_PX;
    }

    function legendEntryAt(chartEl, x, y) {
        const legends = Array.prototype.filter.call(chartEl.querySelectorAll('.role-legend'), function (legend) {
            return within(legend, x, y);
        });
        if (!legends.length) return null;
        return legendEntries(chartEl).find(function (entry) {
            return [entry.label, entry.symbol].some(function (el) { return el && within(el, x, y); });
        }) || null;
    }

    function focusableChart(el) {
        const chartEl = el.closest('.dbt-chart');
        return chartEl && active.hoverEmphasis.visible && !isMagnitudeColored(chartEl) && chartBackground(chartEl) ? chartEl : null;
    }

    /*{# The series a pinned mark belongs to, when the chart can hold one in focus. #}*/
    function markSeriesHandle(mark) {
        const chartEl = focusableChart(mark);
        const series = chartEl && markSeriesEntry(parseAriaLabel(mark.getAttribute('aria-label')));
        return series ? { chartEl: chartEl, key: series.value } : null;
    }

    function seriesHandleAt(target, x, y) {
        const chartEl = focusableChart(target);
        if (!chartEl) return null;
        const direct = target.closest('text[data-dbt-series]:not([data-dbt-category])');
        const entry = direct && !direct.closest('.role-legend') ? null : legendEntryAt(chartEl, x, y);
        const key = entry ? entry.key : direct && direct.getAttribute('data-dbt-series');
        return key ? { chartEl: chartEl, key: key } : null;
    }

    /*{# False when `handle` names no drawn series (a layer's entry, say). #}*/
    function previewSeries(state, handle) {
        const preview = state.emphasis.preview;
        if (preview && preview.chartEl === handle.chartEl && preview.key === handle.key) return true;
        const ink = seriesInk(handle.chartEl);
        const background = chartBackground(handle.chartEl);
        const next = new Map();
        if (!ink.some(function (item) { return item.key === handle.key; })) {
            /*{# A hidden series has no marks to preview: its entry and its direct #}*/
            /*{# label light up, so they read as clickable. #}*/
            const lit = [];
            legendEntries(handle.chartEl).forEach(function (entry) {
                if (entry.key === handle.key && entry.label.hasAttribute('data-dbt-legend-hidden')) {
                    [entry.label, entry.symbol].forEach(function (group) {
                        if (group) group.querySelectorAll('*').forEach(function (el) { lit.push(el); });
                    });
                }
            });
            handle.chartEl.querySelectorAll('text[data-dbt-legend-hidden]').forEach(function (label) {
                if (!label.closest('.role-legend') && label.getAttribute('data-dbt-series') === handle.key) {
                    lit.push(label);
                    label.querySelectorAll('*').forEach(function (el) { lit.push(el); });
                }
            });
            if (!lit.length) return false;
            hideTooltip(state);
            lit.forEach(function (el) { emphasize(next, el, background, true); });
            repaint(state, next);
            state.emphasis.preview = handle;
            return true;
        }
        hideTooltip(state);
        paintSeriesFocus(state, handle, ink);
        return true;
    }

    /*{# A pinned card holds its mark's series in focus on top of the hover picture, which stays: its #}*/
    /*{# markers, its readouts, its hover-only values. The series out of focus recede as they do on hover #}*/
    /*{# (in light ink a bar is a dotted outline, a wedge, cell or area dithered, a line and its dots in the #}*/
    /*{# dotted light form). In light ink their names and values drop; in tone they recede. A mark with no series, and a chart of #}*/
    /*{# points alone (a scatter), pins as it is. #}*/
    function focusPinnedSeries(state) {
        const handle = markSeriesHandle(state.activeMark);
        if (!handle) return;
        /*{# The card's own hover marker is not a series' ink. #}*/
        const ink = seriesInk(handle.chartEl).filter(function (item) {
            return !state.emphasis.drawn.some(function (node) { return node.contains(item.el); });
        });
        if (!ink.some(function (item) { return item.key === handle.key; })) return;
        const background = chartBackground(handle.chartEl);
        const form = lightInkOf(handle.chartEl);
        if (form && isPointOnly(ink)) return;
        const kept = {};
        ink.forEach(function (item) { if (item.key === handle.key) kept[markKeyOf(item.el)] = true; });
        /*{# The hover drew its whole column's outlines; the pin redraws the focused series'. #}*/
        state.emphasis.drawn.forEach(function (overlay) {
            overlay.querySelectorAll('[' + OUTLINE_OF + ']').forEach(function (node) { node.remove(); });
        });
        const next = new Map();
        planHovers(state, next, kept);
        if (!form) fadeOtherSeries(next, handle.chartEl, background, [{ series: handle.key }], false);
        else {
            /*{# Light ink drops every unfocused series' text, its names and its values alike; a total is no #}*/
            /*{# series' and stays as it stands at rest. #}*/
            const light = { form: form, canvas: background };
            const index = markIndex(handle.chartEl);
            handle.chartEl.querySelectorAll('[data-dbt-series]:not([data-dbt-category])').forEach(function (el) {
                if (el.tagName.toLowerCase() === 'text' && !el.closest('.role-legend') && el.getAttribute('data-dbt-series') !== handle.key) planLightInk(next, el, light);
            });
            index.described.forEach(function (pair) {
                if (markOwner(pair.mark).series !== handle.key) planLightInk(next, pair.text, light);
            });
            /*{# A light-ink legend stays at rest: it names every series, focused or not. #}*/
            legendEntries(handle.chartEl).forEach(function (entry) {
                [entry.label, entry.symbol].forEach(function (group) {
                    if (group) group.querySelectorAll('*').forEach(function (el) { next.delete(el); });
                });
            });
            index.labels.forEach(function (label) {
                if (label.hasAttribute('data-dbt-series')) return;
                next.delete(label);
                groundsOf(label).forEach(function (under) { next.delete(under); });
            });
            /*{# An unfocused bar is a dotted outline in its own ink with an empty interior, its pattern dropped #}*/
            /*{# Not dithered, so no canvas copy stands under it. #}*/
            ink.forEach(function (item) {
                const el = item.el;
                if (item.key === handle.key || el.getAttribute('data-dct-role') !== 'bar') return;
                const before = el.previousElementSibling;
                if (before && before.hasAttribute(CANVAS_UNDER)) { next.delete(before); before.remove(); }
                next.delete(el);
                planLightInk(next, el, light);
            });
        }
        ink.forEach(function (item) {
            const el = item.el;
            if (form && item.key !== handle.key && el.tagName.toLowerCase() === 'text') { planLightInk(next, el, { form: form, canvas: background }); return; }
            if (el.tagName.toLowerCase() === 'text' || isRecedableMark(el)) return;
            const fill = el.getAttribute('fill');
            /*{# An area layer is a mark with a fill: dithered like a bar, not drawn as an outline. #}*/
            if (form && item.key !== handle.key && !isSymbolMark(el) && (isColor(fill) || isPatternUrl(fill))) dithered(next, el, background);
            else emphasizeSeries(next, el, background, item.key === handle.key, form && { form: form, canvas: background });
        });
        /*{# The hover's own hover-only values stay as the hover showed them. #}*/
        next.forEach(function (paints, el) { if (el.tagName === 'g' && paints.visibility === 'visible') next.delete(el); });
        state.emphasis.painted.forEach(function (paints, el) { if (el.tagName === 'g' && paints.visibility === 'visible') next.set(el, paints); });
        repaint(state, next);
    }

    /*{# A chart whose theme draws gray series in light ink (data-dbt-light-ink, #}*/
    /*{# the engine's own numbers for that form) takes it for the series out of #}*/
    /*{# focus, in place of the tone recede. A chart of points alone shows no #}*/
    /*{# focus there. #}*/
    function lightInkOf(chartEl) {
        const form = chartEl.getAttribute('data-dbt-light-ink');
        return form === null ? null : JSON.parse(form);
    }

    function isPointOnly(ink) {
        return ink.every(function (item) {
            return item.el.tagName.toLowerCase() === 'text' || isSymbolMark(item.el);
        });
    }

    function paintSeriesFocus(state, handle, ink) {
        const background = chartBackground(handle.chartEl);
        const form = lightInkOf(handle.chartEl);
        state.emphasis.preview = handle;
        const light = form && { form: form, canvas: background };
        const next = new Map();
        const drawn = {};
        /*{# A point's light form erases it: a receded line keeps no dots, while a chart of points recedes by tone. #}*/
        const lines = isConnectedChart(handle.chartEl);
        ink.forEach(function (item) {
            drawn[item.key] = true;
            emphasizeSeries(next, item.el, background, item.key === handle.key, isSymbolMark(item.el) && !lines ? null : light);
        });
        /*{# A light-ink legend stays at rest: it names every series, focused or not. #}*/
        if (!light) legendEntries(handle.chartEl).forEach(function (entry) {
            if (!drawn[entry.key]) return;
            [entry.label, entry.symbol].forEach(function (group) {
                if (!group) return;
                group.querySelectorAll('*').forEach(function (el) {
                    emphasizeSeries(next, el, background, entry.key === handle.key, light);
                });
            });
        });
        const litCategories = {};
        ink.forEach(function (item) {
            if (item.key === handle.key && item.el.hasAttribute('aria-label') && isRecedableMark(item.el)) litCategories[markOwner(item.el).category] = true;
        });
        markIndex(handle.chartEl).labels.forEach(function (label) {
            if (!label.hasAttribute('data-dbt-series')) emphasizeSeries(next, label, background, !!litCategories[label.getAttribute('data-dbt-category')], light);
        });
        markIndex(handle.chartEl).described.forEach(function (pair) {
            if (markOwner(pair.mark).series === handle.key) return;
            if (light) planLightInk(next, pair.text, light);
            else recedeValue(next, pair, background, false);
        });
        repaint(state, next);
        raiseSeries(state, handle, ink);
    }

    function emphasizeSeries(next, el, background, kept, light) {
        if (kept || !light) emphasize(next, el, background, kept);
        else planLightInk(next, el, light);
    }

    /*{# Plans `el` in the light-ink form of its kind. Light ink has no gray: #}*/
    /*{# an unfocused label (with its plate) or point is hidden, a bar is a #}*/
    /*{# dotted outline in its own ink on the canvas, a line the same dotted dash. #}*/
    function planLightInk(next, el, light) {
        const form = light.form;
        const tag = el.tagName.toLowerCase();
        if (tag === 'text' || isSymbolMark(el)) {
            if (tag === 'text') groundsOf(el).forEach(function (under) { next.set(under, { visibility: 'hidden' }); });
            next.set(el, { visibility: 'hidden' });
            return;
        }
        const own = function (prop) { return isBakedReceded(el) ? restPaint(el, prop) : el.getAttribute(prop); };
        const fill = own('fill');
        const stroke = own('stroke');
        if (isPatternUrl(fill) || isColor(fill)) {
            const rings = el.getAttribute('data-dct-role') === 'bar' ? outlineNodes(el) : [];
            /*{# A white bar's ink is the outline it draws beside itself, where it has one. #}*/
            const ink = isPatternUrl(fill) ? patternInk(el, fill, stroke, light.canvas)
                : fill.toLowerCase() !== light.canvas.toLowerCase() ? fill
                    : stroke || (rings.length ? rings[0].getAttribute('stroke') : null);
            if (!isColor(ink)) return;
            /*{# The solid outline would paint over the dotted one. #}*/
            rings.forEach(function (ring) {
                const under = ring.previousElementSibling;
                if (under && under.hasAttribute(CANVAS_UNDER)) { next.delete(under); under.remove(); }
                next.set(ring, { visibility: 'hidden' });
            });
            next.set(el, { fill: light.canvas, stroke: ink, 'stroke-width': form.outline + 'px', 'stroke-dasharray': form.dash.join(','), 'shape-rendering': 'auto' });
            return;
        }
        if (!isColor(stroke)) return;
        next.set(el, { 'stroke-width': form.lineWidth + 'px', 'stroke-dasharray': form.dash.join(','), 'stroke-linecap': 'butt' });
    }

    /*{# A patterned mark's ink: its own stroke, or the first paint its pattern draws that is not #}*/
    /*{# the canvas (canvas lines on an ink ground take the ground). #}*/
    function patternInk(el, fill, stroke, canvas) {
        if (isColor(stroke)) return stroke;
        const source = el.ownerDocument.getElementById(patternPaint(fill).id);
        const paints = source ? Array.prototype.flatMap.call(source.querySelectorAll('[fill], [stroke]'), function (node) {
            return [node.getAttribute('fill'), node.getAttribute('stroke')];
        }) : [];
        return paints.find(function (paint) { return isColor(paint) && paint.toLowerCase() !== canvas.toLowerCase(); });
    }

    /*{# Lifts the series' marks (a line or area, dots, bars, wedges) and the #}*/
    /*{# labels that belong to them after their plot's last mark group, so #}*/
    /*{# they paint over overlapping receded series. A name is never lifted: #}*/
    /*{# it is under the pointer, so the lift goes in under the plot's first #}*/
    /*{# direct name. A faceted chart lifts within each panel. #}*/
    /*{# The lifted group takes no pointer events; clearHoverEmphasis puts #}*/
    /*{# every node back. #}*/
    function raiseSeries(state, handle, ink) {
        const unit = function (el) {
            const node = el.parentNode.tagName.toLowerCase() === 'a' ? el.parentNode : el;
            const group = node.parentNode;
            return group.children.length === 1 && group.classList.contains('role-mark') ? group : node;
        };
        const byPlot = new Map();
        ink.filter(function (item) {
            const el = item.el;
            return item.key === handle.key && !!el.closest('.role-mark')
                && (el.tagName.toLowerCase() !== 'text' || el.hasAttribute('data-dbt-category'));
        }).map(function (item) { return unit(item.el); }).forEach(function (node) {
            const plot = node.closest('.role-mark').parentNode;
            byPlot.set(plot, (byPlot.get(plot) || []).concat(node));
        });
        byPlot.forEach(function (units, plot) {
            const marks = Array.prototype.filter.call(plot.children, function (el) { return el.classList.contains('role-mark'); });
            const lifted = document.createElementNS(SVG_NS, 'g');
            lifted.setAttribute('data-dbt-raised', '');
            lifted.setAttribute('pointer-events', 'none');
            const last = marks[marks.length - 1];
            const name = plot.querySelector(':scope > text[data-dbt-series]:not([data-dbt-category])');
            plot.insertBefore(lifted, name && name.compareDocumentPosition(last) & Node.DOCUMENT_POSITION_FOLLOWING ? name : last.nextSibling);
            Array.from(new Set(units)).forEach(function (node) {
                state.emphasis.raised.push({ node: node, parent: node.parentNode, next: node.nextSibling });
                lifted.appendChild(node);
            });
            state.emphasis.lifted.push(lifted);
        });
    }

    /*{# An entry is found by its box (legends take no pointer events); a direct #}*/
    /*{# label takes the click itself. #}*/
    function hidingItemAt(target, x, y) {
        const chartEl = target && target.closest && target.closest('.dbt-chart');
        if (!chartEl) return null;
        const label = target.closest(HIDING_ITEM_TEXT);
        if (label) return { chartEl: chartEl, item: label };
        const entry = legendEntryAt(chartEl, x, y);
        return entry && entry.label.hasAttribute('data-dbt-legend-var') ? { chartEl: chartEl, item: entry.label } : null;
    }

    /*{# A direct label gives up its mark role as a button; `picture()` restores it. #}*/
    /*{# The × CLEAR control the engine draws hidden for a held variable is armed #}*/
    /*{# the same way, and revealed: a static picture never shows it. #}*/
    const ARMED = 'data-dbt-armed';
    const ARMED_ATTRS = ['role', 'aria-roledescription', 'aria-label', 'visibility'];
    const HIDING_ITEM = '[data-dbt-legend-var], [data-dbt-clear-var]';
    const HIDING_ITEM_TEXT = 'text[data-dbt-legend-var], text[data-dbt-clear-var]';

    function armHidingItems(svg) {
        if (!window.dbtControls) return;
        svg.querySelectorAll(HIDING_ITEM).forEach(function (item) {
            const clear = item.hasAttribute('data-dbt-clear-var');
            if (!item.hasAttribute(ARMED)) {
                item.setAttribute(ARMED, JSON.stringify(ARMED_ATTRS.map(function (name) { return item.getAttribute(name); })));
                item.setAttribute('tabindex', '0');
                item.setAttribute('role', 'button');
                item.removeAttribute('aria-roledescription');
                if (clear) {
                    item.setAttribute('aria-label', 'Clear ' + item.getAttribute('data-dbt-clear-var') + ' filter');
                    const hint = document.createElementNS(SVG_NS, 'title');
                    hint.textContent = item.getAttribute('aria-label');
                    item.appendChild(hint);
                    item.removeAttribute('visibility');
                    const ink = item.getAttribute('data-dbt-clear-ink');
                    ['mouseover', 'focus'].forEach(function (type) {
                        item.addEventListener(type, function () { item.style.fill = ink; });
                    });
                    ['mouseout', 'blur'].forEach(function (type) {
                        item.addEventListener(type, function () { item.style.removeProperty('fill'); });
                    });
                } else {
                    item.setAttribute('aria-label', legendEntryKey(item));
                }
            }
            if (!clear) item.setAttribute('aria-pressed', item.hasAttribute('data-dbt-legend-hidden') ? 'false' : 'true');
        });
    }

    function disarmHidingItem(item) {
        const was = JSON.parse(item.getAttribute(ARMED));
        ARMED_ATTRS.forEach(function (name, i) {
            if (was[i] === null) item.removeAttribute(name);
            else item.setAttribute(name, was[i]);
        });
        ['tabindex', 'aria-pressed', ARMED].forEach(function (name) { item.removeAttribute(name); });
        if (item.hasAttribute('data-dbt-clear-var')) {
            item.style.removeProperty('fill');
            item.querySelectorAll('title').forEach(function (hint) { hint.remove(); });
        }
    }

    function clickHidingItem(state, item) {
        hideTooltip(state);
        const prefix = item.hasAttribute('data-dbt-clear-var') ? 'data-dbt-clear' : 'data-dbt-legend';
        window.dbtControls.update(item.getAttribute(prefix + '-var'), JSON.parse(item.getAttribute(prefix + '-next')));
    }

    /*{# ---------------------------------------------------------------- #}*/
    /*{# POC -- hover markers for the point families (line / area / scatter). #}*/
    /*{#                                                                  #}*/
    /*{# The bar family recedes what is NOT hovered, because a bar is big #}*/
    /*{# enough that removing ink from its neighbors reads as emphasis. A #}*/
    /*{# datum on a line is a few pixels, so the same move has nothing to #}*/
    /*{# act on -- the emphasis has to ADD ink at the datum instead. #}*/
    /*{#                                                                  #}*/
    /*{# Nothing here reconstructs geometry. The engine already emits a per-datum #}*/
    /*{# symbol for line/area (an invisible hover target, #}*/
    /*{# opacity 0) and a visible one for scatter, each positioned by its own #}*/
    /*{# `transform` -- so the datum's coordinates are read off the DOM, never #}*/
    /*{# derived from a scale. Same for the drop line's foot: the x-axis group #}*/
    /*{# carries the baseline in its own transform. #}*/
    const SVG_NS = 'http://www.w3.org/2000/svg';
    const MARKER_DOT_RADIUS = 5;
    const MARKER_RING_GAP = 3;
    const MARKER_STROKE_WIDTH = 2;
    /*{# A scatter ring at a glyph's own weight. #}*/
    const POINT_RING_STROKE_WIDTH = 1.25;

    function svgNode(name, attrs) {
        const el = document.createElementNS(SVG_NS, name);
        Object.keys(attrs).forEach(function (k) { el.setAttribute(k, String(attrs[k])); });
        /*{# Without this the marker becomes the mousemove target, the handler #}*/
        /*{# resolves no mark, and the tooltip hides itself the instant it draws. #}*/
        el.setAttribute('pointer-events', 'none');
        return el;
    }

    /*{# Where `el`'s own origin lands in `container`'s coordinate system. #}*/
    /*{# Via screen space, so it holds for any nesting or intermediate #}*/
    /*{# transform without this code knowing the chart's structure. An engine #}*/
    /*{# symbol's `d` is centered on that origin, so for a point this IS the #}*/
    /*{# datum; for the x-axis group it is the baseline. #}*/
    function localOriginIn(el, container) {
        const from = el.getScreenCTM();
        const to = container.getScreenCTM();
        if (!from || !to) return null;
        return new DOMPoint(0, 0).matrixTransform(to.inverse().multiply(from));
    }

    /*{# A step-band datum's other half: the engine doubles every row #}*/
    /*{# into a left/right-edge symbol pair with #}*/
    /*{# byte-identical aria-labels, emitted as immediate DOM siblings -- it #}*/
    /*{# never draws a mid-band symbol. Restricted to `previousElementSibling` #}*/
    /*{# / `nextElementSibling` (never a chart-wide label search) so a genuinely #}*/
    /*{# duplicate label elsewhere in the same symbol group -- a real repeated #}*/
    /*{# data value -- is never mistaken for a band pair. #}*/
    function stepBandPartner(point) {
        const label = point.getAttribute('aria-label');
        if (!label) return null;
        const prev = point.previousElementSibling;
        if (prev && prev.getAttribute && prev.getAttribute('aria-label') === label) return prev;
        const next = point.nextElementSibling;
        if (next && next.getAttribute && next.getAttribute('aria-label') === label) return next;
        return null;
    }

    /*{# `localOriginIn`, but averaged with a step-band partner when one #}*/
    /*{# exists. Without this, hovering a plateau's middle has the caller's #}*/
    /*{# own proximity snap (nearestDataMark) pick whichever edge symbol is #}*/
    /*{# spatially closer, so the drawn marker visibly flips between the two #}*/
    /*{# edges as the cursor crosses. Averaging both edges' screen origins #}*/
    /*{# gives the band's true midpoint regardless of which edge the caller #}*/
    /*{# passed in -- a pure DOM read, no tagging at emission time. Every #}*/
    /*{# non-step-band point (no partner) is unaffected: same result as #}*/
    /*{# localOriginIn. #}*/
    function bandAwareOrigin(point, container) {
        const at = localOriginIn(point, container);
        const partner = stepBandPartner(point);
        if (!at || !partner) return at;
        const partnerAt = localOriginIn(partner, container);
        if (!partnerAt) return at;
        return new DOMPoint((at.x + partnerAt.x) / 2, (at.y + partnerAt.y) / 2);
    }

    /*{# A mark is point-shaped only if the engine put it in a symbol group. This is #}*/
    /*{# what keeps a line's own path (one node for every datum) and an area's #}*/
    /*{# fill out of the marker path -- their coordinates would be meaningless. #}*/
    function isSymbolMark(el) {
        const group = el.closest(MARK_GROUP_SELECTOR);
        return !!group && group.classList.contains('mark-symbol');
    }

    /*{# What the proximity snap may land on: real data marks only. Every #}*/
    /*{# [aria-label] in a chart passes isDataMark, including a value label and #}*/
    /*{# a series-label rail's legend text -- snapping the cursor onto one of #}*/
    /*{# those would report a datum the cursor is nowhere near. #}*/
    function isSnappableMark(el) {
        return isSymbolMark(el) || isRecedableMark(el);
    }

    /*{# One overlay <g> per hover, appended last inside the chart's nested #}*/
    /*{# <svg> so it paints over the marks. Appending is the whole z-order #}*/
    /*{# story: no insertion-point search, and teardown is removing the node. #}*/
    function markerOverlay(chartEl, state) {
        const host = chartEl.querySelector('svg.marks');
        if (!host) return null;
        const overlay = svgNode('g', { class: 'dbt-hover-markers' });
        host.appendChild(overlay);
        state.emphasis.drawn.push(overlay);
        return overlay;
    }

    /*{# The datum's SERIES color, which is not always the color of the node #}*/
    /*{# the tooltip matched. A line is drawn as five stacked sublayers, and the #}*/
    /*{# first symbol layer in document order is a HALO painted in the background #}*/
    /*{# color -- so reading fill off the matched node yields the background and #}*/
    /*{# the marker vanishes into the card. Every sublayer of one datum carries #}*/
    /*{# the byte-identical aria-label, so the real color is found by scanning #}*/
    /*{# that datum's other symbol nodes for the one that is not the halo. #}*/
    /*{# With no canvas stamp there is no background to tell the halo apart #}*/
    /*{# from the real paint, so fall back to document order: the engine emits the #}*/
    /*{# halo first and the hover target last, so the LAST sublayer carries #}*/
    /*{# the series color. #}*/
    function datumColor(point, chartEl, background) {
        const label = point.getAttribute('aria-label');
        const all = panelScope(point, chartEl).querySelectorAll('.mark-symbol [aria-label]');
        const mine = [];
        all.forEach(function (el) {
            if (el.getAttribute('aria-label') === label) mine.push(el);
        });
        if (background === null) {
            for (let i = mine.length - 1; i >= 0; i--) {
                const color = markInkColor(mine[i]);
                if (color) return color;
            }
        } else {
            for (let i = 0; i < mine.length; i++) {
                const color = markInkColor(mine[i]);
                if (color && color !== background) return color;
            }
        }
        return markInkColor(point);
    }

    /*{# The y-axes, merged into the vertical bands they occupy. A row facet #}*/
    /*{# gives each panel its own axis, so the bands come out disjoint and one #}*/
    /*{# band is one plot; a dual-axis chart has two axes over the same plot, #}*/
    /*{# which overlap and merge into one. So band COUNT answers "is this #}*/
    /*{# split into rows", and a band's foot is that plot's floor. #}*/
    function yAxisBands(chartEl) {
        const bands = [];
        /*{# Stored renders without data-dct-role are English. #}*/
        chartEl.querySelectorAll('.role-axis[data-dct-role="y-axis"], .role-axis:not([data-dct-role])[aria-label^="Y-axis"]').forEach(function (axis) {
            const r = axis.getBoundingClientRect();
            if (r.height <= 0) return;
            for (let i = 0; i < bands.length; i++) {
                const b = bands[i];
                const overlap = Math.min(b.bottom, r.bottom) - Math.max(b.top, r.top);
                if (overlap > 0.5 * Math.min(b.bottom - b.top, r.height)) {
                    b.top = Math.min(b.top, r.top);
                    b.bottom = Math.max(b.bottom, r.bottom);
                    return;
                }
            }
            bands.push({ top: r.top, bottom: r.bottom });
        });
        return bands;
    }

    function bandFootAt(bands, screenY) {
        for (let i = 0; i < bands.length; i++) {
            if (screenY >= bands[i].top && screenY <= bands[i].bottom) return bands[i].bottom;
        }
        return null;
    }

    function overlayYFromScreen(screenY, overlay) {
        if (screenY === null) return null;
        const m = overlay.getScreenCTM();
        return m ? new DOMPoint(0, screenY).matrixTransform(m.inverse()).y : null;
    }


    /*{# Which X-axis group belongs to the hovered mark's own panel. For a #}*/
    /*{# column facet, the engine draws the tick-labeled X-axis groups as #}*/
    /*{# SIBLINGS of the plotting `.role-scope.cell`, never descendants of #}*/
    /*{# any one panel -- one axis #}*/
    /*{# group per column, in the same left-to-right order as the cell's own #}*/
    /*{# per-panel children (verified against a live render). A single #}*/
    /*{# chart-wide querySelector therefore always finds panel 0's axis #}*/
    /*{# regardless of which panel is hovered -- it read correctly before only #}*/
    /*{# because every column panel happened to share the same vertical #}*/
    /*{# position, a coincidence of geometry, not a guarantee. panelScope() #}*/
    /*{# already resolves the hovered mark's own panel <g>; its ordinal #}*/
    /*{# position among the cell's children is the same ordinal position #}*/
    /*{# among the chart's X-axis groups. Degenerates to the (only) axis group #}*/
    /*{# for anything that isn't a multi-column facet: a non-faceted chart, #}*/
    /*{# one column, or rows (one axis under all of them; see plotFloor). #}*/
    function panelXAxis(mark, chartEl) {
        /*{# Stored renders without data-dct-role are English. #}*/
        const axes = chartEl.querySelectorAll('.role-axis[data-dct-role="x-axis"] > g, .role-axis:not([data-dct-role])[aria-label^="X-axis"] > g');
        if (axes.length < 2) return axes[0] || null;
        const cell = mark.closest('.role-scope.cell');
        if (!cell) return axes[0];
        const panel = panelScope(mark, chartEl);
        const index = Array.prototype.indexOf.call(cell.children, panel);
        return index >= 0 && axes[index] ? axes[index] : axes[0];
    }

    /*{# Overlay y of the floor of `mark`'s plot, or null where no axis states it. #}*/
    /*{# A small multiple has one x-axis under all its rows: a row's floor is its #}*/
    /*{# y-axis group's top plus the plot height the foot row shows. #}*/
    function plotFloor(mark, chartEl, overlay) {
        const axis = panelXAxis(mark, chartEl);
        const foot = axis && localOriginIn(axis, overlay);
        if (!foot) return null;
        if (!mark.closest('.role-scope.cell')) return foot.y;
        const tops = Array.prototype.map.call(
            chartEl.querySelectorAll('.role-axis[data-dct-role="y-axis"] > g, .role-axis:not([data-dct-role])[aria-label^="Y-axis"] > g'),
            function (g) { const at = localOriginIn(g, overlay); return at && at.y; })
            .filter(function (top) { return top !== null; });
        if (!tops.length) return foot.y;
        /*{# A panel's origin stands at or above its own plot top, and below the row over it. #}*/
        const origin = localOriginIn(panelScope(mark, chartEl), overlay);
        const under = origin ? tops.filter(function (top) { return top > origin.y - 1; }) : [];
        if (!under.length) return null;
        return Math.min.apply(null, under) + foot.y - Math.max.apply(null, tops.filter(function (top) { return top < foot.y; }));
    }

    /*{# Every drop line is dotted in the theme's width and dash (round caps #}*/
    /*{# make each dash a dot), so it reads apart from data and gridlines. #}*/
    function dropLine(x1, y1, x2, y2, stroke) {
        const emphasis = active.hoverEmphasis;
        const line = svgNode('line', {
            x1: x1, y1: y1, x2: x2, y2: y2, stroke: stroke,
            'stroke-width': emphasis.dropLineWidth,
            'stroke-linecap': 'round',
        });
        /*{# Stored renders lack dropLineDash: their line stays solid. #}*/
        if (emphasis.dropLineDash) line.setAttribute('stroke-dasharray', emphasis.dropLineDash.join(' '));
        return line;
    }

    /*{# A drop line that crosses filled areas or bars takes one neutral along #}*/
    /*{# its whole length: of the theme's drop line color and the steps from #}*/
    /*{# its text ink to the canvas itself, the one whose weakest contrast #}*/
    /*{# against every surface under the line (the canvas, where it shows) is #}*/
    /*{# highest. A line that never crosses the canvas may take its color. #}*/
    /*{# A flat fill is one color, a pattern its ink and the canvas between its #}*/
    /*{# strokes. A line over the canvas alone keeps the theme's color. #}*/
    const DROP_RAMP_STEPS = 10;
    const DROP_KNOCKOUT_PX = 1;
    const DROP_SAMPLE_STEP = 2;
    /*{# What a text leaves of a drop line past it shows only if long enough to read #}*/
    /*{# as a line, not as a stray dot under the text. #}*/
    const DROP_MIN_PAST_TEXT_PX = 12;
    /*{# The engine's gridline break, for a drop line (vertical or level): it #}*/
    /*{# leaves out each printed text's box and the inset past it, where its ink #}*/
    /*{# would come within the inset of that text. #}*/
    function breakAtText(overlay, chartEl, segments) {
        const toScreen = overlay.getScreenCTM();
        const toOverlay = toScreen ? toScreen.inverse() : null;
        const boxes = shownTexts(chartEl).map(function (text) {
            const r = text.getBoundingClientRect();
            const corners = [new DOMPoint(r.left, r.top), new DOMPoint(r.right, r.bottom)]
                .map(function (p) { return toOverlay ? p.matrixTransform(toOverlay) : p; });
            return [[corners[0].x, corners[1].x], [corners[0].y, corners[1].y]];
        });
        const near = XRAY_INSET_PX + active.hoverEmphasis.dropLineWidth / 2;
        return segments.reduce(function (pieces, seg) {
            const along = seg[0] === seg[2] ? 1 : 0;
            const at = seg[1 - along];
            const low = Math.min(seg[along], seg[along + 2]), high = Math.max(seg[along], seg[along + 2]);
            const gaps = boxes.filter(function (box) { return box[1 - along][0] - near < at && at < box[1 - along][1] + near; })
                .map(function (box) { return [box[along][0] - XRAY_INSET_PX, box[along][1] + XRAY_INSET_PX]; })
                .sort(function (a, b) { return a[0] - b[0]; });
            /*{# Each piece runs the way the whole line did. #}*/
            const piece = function (from, to) {
                const ends = seg[along] > seg[along + 2] ? [to, from] : [from, to];
                const cut = ends[0] !== seg[along];
                if (cut && to - from < DROP_MIN_PAST_TEXT_PX) return;
                pieces.push(along ? [at, ends[0], at, ends[1]] : [ends[0], at, ends[1], at]);
            };
            let from = low;
            gaps.forEach(function (gap) {
                if (gap[0] > from && from < high) piece(from, Math.min(gap[0], high));
                from = Math.max(from, gap[1]);
            });
            if (from < high) piece(from, high);
            return pieces;
        }, []);
    }

    /*{# One hover's drop lines (`segments`, each [x1, y1, x2, y2]) share it. #}*/
    function appendDropLines(overlay, chartEl, whole, stroke) {
        const segments = breakAtText(overlay, chartEl, whole);
        /*{# Light ink has no neutral: the theme's ink keeps, each dot ringed in canvas. #}*/
        const canvas = chartEl.getAttribute('data-dbt-chart-canvas');
        if (lightInkOf(chartEl) !== null && isColor(canvas)) {
            const toScreen = overlay.getScreenCTM();
            const bars = Array.prototype.map.call(chartEl.querySelectorAll('[data-dct-role="bar"]'), function (bar) { return bar.getBoundingClientRect(); });
            segments.forEach(function (seg) {
                /*{# A bar already drops to the axis: a line along it would only perforate it. #}*/
                const ends = [new DOMPoint(seg[0], seg[1]), new DOMPoint(seg[2], seg[3])].map(function (p) { return toScreen ? p.matrixTransform(toScreen) : p; });
                if (seg[0] === seg[2] && bars.some(function (r) {
                    const slack = DROP_SAMPLE_STEP + DROP_KNOCKOUT_PX;
                    return ends.every(function (p) { return p.x >= r.left && p.x <= r.right && p.y >= r.top - slack && p.y <= r.bottom + slack; });
                })) return;
                const under = dropLine(seg[0], seg[1], seg[2], seg[3], canvas);
                under.setAttribute('stroke-width', Number(under.getAttribute('stroke-width')) + 2 * DROP_KNOCKOUT_PX);
                overlay.appendChild(under);
                overlay.appendChild(dropLine(seg[0], seg[1], seg[2], seg[3], stroke));
            });
            return;
        }
        const ink = dropLineInk(overlay, chartEl, segments, stroke);
        segments.forEach(function (seg) { overlay.appendChild(dropLine(seg[0], seg[1], seg[2], seg[3], ink)); });
    }

    function dropLineInk(overlay, chartEl, segments, stroke) {
        const canvas = chartEl.getAttribute('data-dbt-chart-canvas');
        if (!isColor(canvas)) return stroke;
        const fills = Array.prototype.filter.call(
            chartEl.querySelectorAll('.mark-area path, .mark-rect path, .mark-rect rect'),
            function (el) { return paintUnder(el, canvas) !== null; },
        );
        const toOverlay = overlay.getScreenCTM();
        const toFill = fills.map(function (el) { return el.getScreenCTM().inverse().multiply(toOverlay); });
        const under = new Map();
        let overCanvas = false;
        segments.forEach(function (seg) {
            const [x1, y1, x2, y2] = seg;
            const length = Math.hypot(x2 - x1, y2 - y1);
            /*{# Step midpoints: an end sits on the edge of the fill its dot marks. #}*/
            for (let along = DROP_SAMPLE_STEP / 2; along < length; along += DROP_SAMPLE_STEP) {
                const point = new DOMPoint(x1 + (x2 - x1) * along / length, y1 + (y2 - y1) * along / length);
                let top = null;
                fills.forEach(function (el, i) {
                    const local = point.matrixTransform(toFill[i]);
                    if (el.isPointInFill({ x: local.x, y: local.y })) top = el;
                });
                if (top) paintUnder(top, canvas).forEach(function (rgb) { under.set(rgb.join(','), rgb); });
                else overCanvas = true;
            }
        });
        if (!under.size) return stroke;
        const ground = rgbOf(canvas);
        if (overCanvas) under.set(ground.join(','), ground);
        const ink = rgbOf(active.hoverEmphasis.textInk);
        const ramp = [stroke];
        for (let k = 0; k <= DROP_RAMP_STEPS; k++) {
            const rgb = mixRgb(ink, ground, k / DROP_RAMP_STEPS).map(Math.round);
            ramp.push('rgb(' + rgb.join(', ') + ')');
        }
        return readableInk(ramp, Array.from(under.values()));
    }

    /*{# The colors a filled mark shows: its paint as drawn now (a recede's #}*/
    /*{# mix included), laid over the canvas at its fill opacity; a pattern's #}*/
    /*{# ink and the canvas. Null for a mark that paints no fill. #}*/
    function paintUnder(el, canvas) {
        const paint = el.style.getPropertyValue('fill') || el.getAttribute('fill');
        const pattern = patternPaint(paint);
        if (pattern) return pattern.ink ? [rgbOf(pattern.ink), rgbOf(canvas)] : null;
        if (!isColor(paint)) return null;
        const alpha = parseFloat(el.getAttribute('fill-opacity') || '1');
        return [mixRgb(paintRgb(paint), rgbOf(canvas), alpha)];
    }

    /*{# A recede writes color-mix(in srgb, <paint> <share>%, <canvas>); a style #}*/
    /*{# engine may read it back with the canvas's share spelled out too. #}*/
    const RECEDE_MIX = /^color-mix\(in srgb, (.+) ([\d.]+)%, (.+?)(?: [\d.]+%)?\)$/;
    function paintRgb(paint) {
        const mix = RECEDE_MIX.exec(paint);
        return mix ? mixRgb(rgbOf(mix[1]), rgbOf(mix[3]), parseFloat(mix[2]) / 100) : rgbOf(paint);
    }

    function mixRgb(a, b, share) {
        return a.map(function (v, i) { return share * v + (1 - share) * b[i]; });
    }

    function contrastOf(a, b) {
        const la = luminanceOf(a);
        const lb = luminanceOf(b);
        return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
    }

    /*{# The first of `inks` whose weakest contrast against `under` is highest. #}*/
    function readableInk(inks, under) {
        let best = inks[0];
        let bestScore = -1;
        inks.forEach(function (ink) {
            const rgb = rgbOf(ink);
            const score = Math.min.apply(null, under.map(function (color) { return contrastOf(rgb, color); }));
            if (score > bestScore) {
                best = ink;
                bestScore = score;
            }
        });
        return best;
    }

    /*{# Where a drop line meets the floor at overlay x. A torn baseline is #}*/
    /*{# paper whose edge wanders, and a gridline at this x stops on it, so a #}*/
    /*{# drop does too. The path's x only grows along it, which lets a bisection #}*/
    /*{# on length find the point at `x`; the hovered mark's own panel is the #}*/
    /*{# only place its paper can be. Without paper the floor stands as given. #}*/
    function floorAt(panel, overlay, x, floorY) {
        const paper = panel.querySelector('path.torn-baseline');
        if (!paper) return floorY;
        const to = overlay.getScreenCTM();
        const from = paper.getScreenCTM();
        if (!to || !from) return floorY;
        const m = to.inverse().multiply(from);
        const at = function (length) {
            const p = paper.getPointAtLength(length);
            return new DOMPoint(p.x, p.y).matrixTransform(m);
        };
        let lo = 0;
        let hi = paper.getTotalLength();
        for (let i = 0; i < 32; i++) {
            const mid = (lo + hi) / 2;
            if (at(mid).x < x) lo = mid; else hi = mid;
        }
        return at(hi).y;
    }

    /*{# The y-axis a drop line runs to: the edge it stands on, or null when #}*/
    /*{# the chart has none or several (dual axes), where no one edge is the #}*/
    /*{# measure. #}*/
    function yAxisEdge(chartEl, overlay) {
        /*{# Stored renders without data-dct-role are English. #}*/
        const yAxes = chartEl.querySelectorAll('.role-axis[data-dct-role="y-axis"] > g, .role-axis:not([data-dct-role])[aria-label^="Y-axis"] > g');
        return yAxes.length === 1 ? localOriginIn(yAxes[0], overlay) : null;
    }

    /*{# One series: a color split or stacked area draws one mark group per #}*/
    /*{# series inside each layer, so a layer holding two groups is several #}*/
    /*{# series, whatever points sit at the hovered x. A `layers:` overlay or a #}*/
    /*{# bar combo adds a series in a layer of its own, which shows as hover #}*/
    /*{# points in more than one layer, or as bar marks. #}*/
    let singleSeriesCharts = new WeakMap();
    function isSingleSeries(chartEl) {
        if (!singleSeriesCharts.has(chartEl)) singleSeriesCharts.set(chartEl, readSingleSeries(chartEl));
        return singleSeriesCharts.get(chartEl);
    }

    function readSingleSeries(chartEl) {
        const layerOf = function (group) { return (group.getAttribute('class').match(/\blayer_\d+_marks\b/) || [''])[0]; };
        const perLayer = new Map();
        /*{# Counted within a panel: small multiples of one line each are one series. #}*/
        const panels = [];
        chartEl.querySelectorAll('.mark-line, .mark-area').forEach(function (group) {
            const panel = panelScope(group, chartEl);
            if (panels.indexOf(panel) === -1) panels.push(panel);
            const layer = panels.indexOf(panel) + ' ' + layerOf(group);
            perLayer.set(layer, (perLayer.get(layer) || 0) + 1);
        });
        /*{# A point layer drawn on the line's own values (a dot on every #}*/
        /*{# datum) is the same series; a layer with values of its own is not. #}*/
        const pointLayers = new Map();
        chartEl.querySelectorAll('[data-dct-role="point"], [aria-roledescription="point"]').forEach(function (point) {
            const layer = layerOf(point.closest('.mark-symbol'));
            const at = localOriginIn(point, chartEl);
            if (!pointLayers.has(layer)) pointLayers.set(layer, []);
            pointLayers.get(layer).push(at ? Math.round(at.x) + ',' + Math.round(at.y) : '');
        });
        const positions = Array.from(pointLayers.values(), function (spots) { return spots.sort().join(' '); });
        return Array.from(perLayer.values()).every(function (count) { return count === 1; })
            && positions.every(function (spots) { return spots === positions[0]; })
            && !chartEl.querySelector('.mark-rect.role-mark');
    }

    /*{# Line/area: a dot on each datum the tooltip is describing, plus one #}*/
    /*{# drop line at that x from the topmost of them down to the axis. #}*/
    /*{# Hovering a bar keeps the dots and skips the drop line: the bar #}*/
    /*{# already marks the x, and the line would only cross it. #}*/
    function drawDatumMarkers(overlay, chartEl, points, hovered, withDropLine, scaleEnd) {
        const background = chartBackground(hovered);
        const spots = [];
        points.forEach(function (point) {
            const at = bandAwareOrigin(point, overlay);
            const color = datumColor(point, chartEl, background);
            if (at && color) spots.push({ x: at.x, y: at.y, color: color });
        });
        if (!spots.length) return;

        /*{# The drop line is anchored on the HOVERED datum's x -- every match #}*/
        /*{# shares it -- not on whichever series happens to sort first. Its #}*/
        /*{# color is a fixed theme neutral (active.hoverEmphasis.dropLineColor), #}*/
        /*{# never the hovered series' own paint (below, the one shared ink of a #}*/
        /*{# single-color pattern chart, which is every series' paint): the line reads as "here is #}*/
        /*{# the x", the dots beside it already say which series is which. #}*/
        const anchor = bandAwareOrigin(hovered, overlay) || spots[0];

        /*{# A chart whose patterns all share one ink (a single-color pattern #}*/
        /*{# chart) draws the line in it; any other chart keeps the neutral. #}*/
        const inks = new Set(Array.from(chartEl.querySelectorAll('[data-dbt-ink]'), function (el) { return el.getAttribute('data-dbt-ink'); }));
        const dropLineColor = inks.size === 1 && points.every(function (point) { return point.hasAttribute('data-dbt-ink'); })
            ? inks.values().next().value
            : active.hoverEmphasis.dropLineColor;

        /*{# The grid group carries the same transform as the real x-axis #}*/
        /*{# but is aria-hidden, so the axis is identified by its label. A #}*/
        /*{# chart with the x-axis hidden has neither, and simply gets no #}*/
        /*{# drop line rather than a guessed baseline. #}*/
        /*{# Where the drop line stops: the plot's floor (plotFloor). A board that #}*/
        /*{# hides the x-axis has none, so the foot of the y-axis band holding the #}*/
        /*{# datum stands in, approximately: the axis rect includes its tick labels, #}*/
        /*{# which overhang the floor by a pixel or two. #}*/
        const hoveredBox = hovered.getBoundingClientRect();
        const bands = yAxisBands(chartEl);
        let baselineY = plotFloor(hovered, chartEl, overlay);
        if (baselineY === null && bands.length) baselineY = overlayYFromScreen(bandFootAt(bands, hoveredBox.top + hoveredBox.height / 2), overlay);
        const drops = [];
        if (withDropLine && baselineY !== null) {
            let top = spots[0].y;
            spots.forEach(function (spot) { if (spot.y < top) top = spot.y; });
            const floorY = floorAt(panelScope(hovered, chartEl), overlay, anchor.x, baselineY);
            drops.push([anchor.x, top, anchor.x, floorY]);
        }
        /*{# A lone series is measured against its y-axis as a scatter point is. #}*/
        if (withDropLine && !chartEl.querySelector('.role-scope.cell') && isSingleSeries(chartEl)) {
            const edge = scaleEnd || yAxisEdge(chartEl, overlay);
            if (edge) drops.push([spots[0].x, spots[0].y, edge.x, spots[0].y]);
        }
        appendDropLines(overlay, chartEl, drops, dropLineColor);

        spots.forEach(function (spot) { drawDatumDot(overlay, spot, spot.color, background); });
    }

    function drawDatumDot(overlay, at, color, background) {
        overlay.appendChild(svgNode('circle', {
            cx: at.x, cy: at.y, r: MARKER_DOT_RADIUS,
            fill: color, stroke: background || 'none', 'stroke-width': MARKER_STROKE_WIDTH,
        }));
    }

    /*{# A line or area layer draws no point of its own: each datum is an #}*/
    /*{# invisible symbol, wider than a drawn point, laid over it to be hoverable. #}*/
    function isHoverTarget(point) {
        return point.getAttribute('opacity') === '0';
    }

    /*{# Scatter: the point is already drawn, so emphasis is a ring around it. #}*/
    /*{# getBBox gives the rendered radius, which a size encoding varies per #}*/
    /*{# datum -- reading it beats assuming the theme's default. #}*/
    function drawPointRing(overlay, mark) {
        const at = localOriginIn(mark, overlay);
        if (!at) return;
        const box = mark.getBBox();
        const chartEl = mark.closest('.dbt-chart');
        overlay.appendChild(svgNode('circle', {
            cx: at.x, cy: at.y,
            r: (Math.max(box.width, box.height) / 2) + MARKER_RING_GAP,
            fill: 'none',
            stroke: datumColor(mark, chartEl, chartBackground(mark)),
            'stroke-width': POINT_RING_STROKE_WIDTH,
        }));
    }

    /*{# Scatter: drop lines from the dot to each axis, in the theme's color #}*/
    /*{# and width. They stop at the dot as a gridline does: a canvas disk of #}*/
    /*{# the dot's radius plus 2 px is drawn over them and the dot again on #}*/
    /*{# top, so no line shows inside a hollow circle, triangle, plus or #}*/
    /*{# cross. An axis the chart does not draw (or draws once per panel) gets #}*/
    /*{# no line rather than a guessed one. A line layer's datum has no drawn #}*/
    /*{# point to stop at, so it gets the lines alone. #}*/
    const DROP_KNOCKOUT_GAP = 2;
    function drawDropLines(overlay, chartEl, point) {
        const at = localOriginIn(point, overlay);
        const background = chartBackground(point);
        if (!at || !background) return;
        const drops = [];
        const floor = plotFloor(point, chartEl, overlay);
        if (floor !== null) drops.push([at.x, at.y, at.x, floorAt(panelScope(point, chartEl), overlay, at.x, floor)]);
        const edge = yAxisEdge(chartEl, overlay);
        if (edge) drops.push([at.x, at.y, edge.x, at.y]);
        appendDropLines(overlay, chartEl, drops, active.hoverEmphasis.dropLineColor);
        if (isHoverTarget(point)) return;
        const box = point.getBBox();
        overlay.appendChild(svgNode('circle', {
            cx: at.x, cy: at.y, r: Math.max(box.width, box.height) / 2 + DROP_KNOCKOUT_GAP, fill: background,
        }));
        const to = overlay.getScreenCTM();
        const from = point.parentNode.getScreenCTM();
        if (!to || !from) return;
        const m = to.inverse().multiply(from);
        const placed = svgNode('g', { transform: 'matrix(' + [m.a, m.b, m.c, m.d, m.e, m.f].join(' ') + ')' });
        const copy = point.cloneNode(false);
        ['aria-label', 'role', 'aria-roledescription', 'data-dct-role', 'style', 'id'].forEach(function (name) { copy.removeAttribute(name); });
        copy.setAttribute('pointer-events', 'none');
        placed.appendChild(copy);
        overlay.appendChild(placed);
    }

    /*{# A column-faceted chart's mirrored right-edge y-axis (features/ #}*/
    /*{# mirror_axis.py) rides a ghost `opacity: 0` rule layer appended LAST #}*/
    /*{# per datum, purely to carry that axis -- it paints above the real #}*/
    /*{# symbol layers, so the mousemove handler resolves IT as `mark`, not #}*/
    /*{# the symbol underneath. Every sublayer of one datum carries the #}*/
    /*{# byte-identical aria-label (datumColor() above relies on exactly #}*/
    /*{# this), so the real symbol is found by re-scanning `mark`'s own #}*/
    /*{# PANEL (panelScope()) for the sibling that carries that label AND #}*/
    /*{# is shaped like a point. Returns `mark` itself when it's already a #}*/
    /*{# symbol -- the common case, and every non-faceted or row-faceted #}*/
    /*{# chart, where nothing sits above the symbols -- or null when no #}*/
    /*{# symbol sibling exists at all (a bar in a plain bar chart): callers #}*/
    /*{# must treat null as "nothing to mark here", not fall back to `mark`. #}*/
    function resolveSymbolMark(mark, chartEl) {
        if (isSymbolMark(mark)) return mark;
        const label = mark.getAttribute('aria-label');
        if (!label) return null;
        return markIndex(panelScope(mark, chartEl)).symbols.get(label) || null;
    }

    /*{# One series: a lone line or area, or bars whose descriptions name no series and no total. #}*/
    function oneSeries(chartEl, entries) {
        if (chartEl.querySelector('.mark-line, .mark-area')) return isSingleSeries(chartEl);
        return chartEl.getAttribute('data-chart-type') === 'bar'
            && !entries.some(function (entry) { return entry.role === 'series' || entry.role === 'total'; });
    }

    function exactValue(entries) {
        const values = entries.filter(function (entry) { return entry.role === 'value' && !entry.muted; });
        return values.length === 1 ? values[0].value : null;
    }

    /*{# The axis name of a mark: the label centered on it, along x or y, that begins its description. Null where #}*/
    /*{# the axis thins, turns or shortens its name, which leaves the card to say it. #}*/
    const NAME_SLACK_PX = 2;
    function axisName(chartEl, mark, entries, box = mark.getBoundingClientRect()) {
        const header = markHeaderEntry(entries);
        if (!header) return null;
        const names = Array.prototype.filter.call(chartEl.querySelectorAll('.role-axis text'), function (text) {
            if (!text.textContent || header.value.indexOf(text.textContent) !== 0) return false;
            const at = text.getBoundingClientRect();
            return Math.abs(at.left + at.width / 2 - box.left - box.width / 2) <= NAME_SLACK_PX
                || Math.abs(at.top + at.height / 2 - box.top - box.height / 2) <= NAME_SLACK_PX;
        });
        return names.length ? names[0] : null;
    }

    function setWhileHovered(state, el, styles) {
        Object.keys(styles).forEach(function (name) {
            const was = el.style.getPropertyValue(name);
            el.style.setProperty(name, styles[name]);
            state.emphasis.undo.push(function () { el.style.setProperty(name, was); });
        });
    }

    function overlaps(a, b) {
        return a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
    }

    /*{# A value over a gridline breaks it with a ring of the canvas. #}*/
    const READOUT_KNOCKOUT_PX = 5;
    function breakGridlines(state, chartEl, text, canvas) {
        const box = text.getBoundingClientRect();
        const crossed = Array.prototype.some.call(chartEl.querySelectorAll('.role-xray-over line'), function (line) {
            return overlaps(box, line.getBoundingClientRect());
        });
        const overlay = crossed && canvas ? markerOverlay(chartEl, state) : null;
        if (!overlay) return;
        /*{# A bar chart's gridlines draw over its labels, so the value is redrawn above them. #}*/
        const m = overlay.getScreenCTM().inverse().multiply(text.parentNode.getScreenCTM());
        const placed = svgNode('g', { transform: 'matrix(' + [m.a, m.b, m.c, m.d, m.e, m.f].join(' ') + ')' });
        const copy = text.cloneNode(true);
        ['aria-label', 'role', 'aria-roledescription', 'data-dbt-hide-on-hover', 'data-dbt-on'].forEach(function (name) { copy.removeAttribute(name); });
        copy.setAttribute('data-dbt-readout', '');
        copy.setAttribute('pointer-events', 'none');
        copy.style.cssText += ';visibility:visible;paint-order:stroke;stroke:' + canvas + ';stroke-width:' + READOUT_KNOCKOUT_PX + 'px;stroke-linejoin:round';
        placed.appendChild(copy);
        overlay.appendChild(placed);
        setWhileHovered(state, text, { visibility: 'hidden' });
    }

    /*{# A number beside its dot breaks the gridline once, from the dot through itself: a piece left between the #}*/
    /*{# two, or one shorter than a character past the number, would read as a minus sign. #}*/
    function clearFromDot(state, chartEl, number, dot, canvas) {
        const box = number.getBoundingClientRect();
        const size = parseFloat(getComputedStyle(number).fontSize);
        const half = READOUT_KNOCKOUT_PX / 2;
        chartEl.querySelectorAll('.role-xray-over line').forEach(function (line) {
            const at = line.getBoundingClientRect();
            const y = at.top + at.height / 2;
            if (!canvas || at.width <= at.height || y < box.top || y > box.bottom) return;
            let from = Math.min(dot, box.left - half);
            let to = Math.max(dot, box.right + half);
            if (from - at.left < size) from = Math.min(from, at.left);
            if (at.right - to < size) to = Math.max(to, at.right);
            from = Math.max(from, at.left);
            to = Math.min(to, at.right);
            if (from >= to) return;
            const local = line.getScreenCTM().inverse();
            const a = new DOMPoint(from, y).matrixTransform(local);
            const b = new DOMPoint(to, y).matrixTransform(local);
            const cover = svgNode('line', {
                x1: a.x, y1: a.y, x2: b.x, y2: b.y, stroke: canvas, 'pointer-events': 'none',
                'stroke-width': parseFloat(line.getAttribute('stroke-width') || 1) + 1.5,
            });
            line.parentNode.appendChild(cover);
            state.emphasis.drawn.push(cover);
        });
    }

    /*{# A value hidden for the scale comes back while its own point is pointed at, and the number it met gives way. #}*/
    function showMetValue(state, chartEl, point) {
        const label = point.getAttribute('aria-label');
        chartEl.querySelectorAll('[data-dbt-hide-on-hover]').forEach(function (value) {
            if (value.getAttribute('aria-label') !== label) return;
            setWhileHovered(state, value, { visibility: 'visible' });
            const box = value.getBoundingClientRect();
            chartEl.querySelectorAll('.role-xray-over text').forEach(function (rung) {
                if (overlaps(box, rung.getBoundingClientRect())) setWhileHovered(state, rung, { visibility: 'hidden' });
            });
            if (value.tagName === 'text') breakGridlines(state, chartEl, value, chartBackground(chartEl));
        });
    }

    function readoutText(like, string, at, anchor, weight) {
        const style = getComputedStyle(like);
        const text = svgNode('text', {
            x: at.x, y: at.y, 'text-anchor': anchor, 'font-family': style.fontFamily, 'font-size': style.fontSize,
            'font-weight': weight, fill: active.hoverEmphasis.textInk, 'pointer-events': 'none', 'data-dbt-readout': '',
        });
        text.textContent = string;
        return text;
    }

    /*{# Whether a text's box stands clear of its line or area and of every other printed text. #}*/
    function standsClear(chartEl, text) {
        const box = text.getBoundingClientRect();
        if (shownTexts(chartEl).some(function (other) { return other !== text && overlaps(box, other.getBoundingClientRect()); })) return false;
        return !Array.prototype.some.call(chartEl.querySelectorAll('.mark-line path, .mark-area path'), function (path) {
            const toLocal = path.getScreenCTM().inverse();
            const stroked = path.closest('.mark-line') !== null;
            /*{# The digits' ink, not the line box around them. #}*/
            for (let i = 0; i <= 12; i++) {
                for (let j = 0; j <= 4; j++) {
                    const p = new DOMPoint(box.left + box.width * i / 12, box.top + box.height * (0.22 + 0.14 * j)).matrixTransform(toLocal);
                    if (stroked ? path.isPointInStroke(p) : path.isPointInFill(p)) return true;
                }
            }
            return false;
        });
    }

    /*{# Inkwell, one series: the hovered mark's name goes bold where it stands and its exact value is written #}*/
    /*{# on the chart. A bar's value is the engine's; a line's or area's point is written here, by its dot and #}*/
    /*{# on the scale. #}*/
    /*{# A bar's name is centered on its category's bars, which a grouped bar alone is not. #}*/
    function categoryBox(chartEl, mark, entries) {
        const header = markHeaderEntry(entries);
        if (!header || mark.getAttribute('data-dct-role') !== 'bar') return mark.getBoundingClientRect();
        const boxes = Array.prototype.filter.call(panelScope(mark, chartEl).querySelectorAll('[data-dct-role="bar"]'), function (bar) {
            const named = markHeaderEntry(parseAriaLabel(bar.getAttribute('aria-label')));
            return !!named && named.value === header.value;
        }).map(function (bar) { return bar.getBoundingClientRect(); });
        const left = Math.min.apply(null, boxes.map(function (b) { return b.left; }));
        const top = Math.min.apply(null, boxes.map(function (b) { return b.top; }));
        return {
            left: left, top: top,
            width: Math.max.apply(null, boxes.map(function (b) { return b.right; })) - left,
            height: Math.max.apply(null, boxes.map(function (b) { return b.bottom; })) - top,
        };
    }

    function writeReadout(state, mark, chartEl) {
        const entries = parseAriaLabel(mark.getAttribute('aria-label'));
        const value = exactValue(entries);
        if (lightInkOf(chartEl) === null) return;
        const name = axisName(chartEl, mark, entries, categoryBox(chartEl, mark, entries));
        if (name) setWhileHovered(state, name, { 'font-weight': '600' });
        if (value === null || !oneSeries(chartEl, entries)) return;
        const canvas = chartBackground(chartEl);
        const label = mark.getAttribute('aria-label');
        const printed = Array.prototype.filter.call(chartEl.querySelectorAll('text[aria-label], text[data-dbt-on], [data-dbt-on] text'), function (text) {
            const owner = text.closest('[data-dbt-on]');
            return (text.getAttribute('aria-label') === label || (owner && owner.getAttribute('data-dbt-on') === label)) && text.textContent.trim() !== '';
        });
        printed.forEach(function (text) {
            setWhileHovered(state, text, { visibility: 'visible' });
            /*{# A shortened number (3.82k) turns exact while its mark is hovered. #}*/
            const was = text.textContent;
            if (/\d[kMBTG]/.test(was)) {
                text.textContent = value;
                state.emphasis.undo.push(function () { text.textContent = was; });
            }
            breakGridlines(state, chartEl, text, canvas);
        });
    }

    function writePoint(state, overlay, chartEl, mark, point, at) {
        const entries = parseAriaLabel(mark.getAttribute('aria-label'));
        const value = exactValue(entries);
        const like = chartEl.querySelector('.role-axis text');
        if (lightInkOf(chartEl) === null || value === null || !like || !oneSeries(chartEl, entries)) return null;
        const canvas = chartBackground(chartEl);
        const size = parseFloat(getComputedStyle(like).fontSize);
        const label = point.getAttribute('aria-label');
        const printed = Array.prototype.some.call(chartEl.querySelectorAll('.mark-text text[aria-label]'), function (text) {
            return text.getAttribute('aria-label') === label && text.textContent.trim() !== '';
        });
        /*{# Small multiples share one scale, too far from a panel to read as its own. #}*/
        const shared = chartEl.querySelector('.role-scope.cell') !== null;
        if (!printed) {
            const reach = MARKER_DOT_RADIUS + XRAY_INSET_PX;
            const side = reach + MARKER_STROKE_WIDTH;
            const text = readoutText(like, value, at, 'start', 500);
            overlay.appendChild(text);
            /*{# Beside the dot, else above or below it: the first seat clear of the marks and other texts. #}*/
            const seats = [
                [at.x + side, at.y + size * 0.35, 'start'], [at.x - side, at.y + size * 0.35, 'end'],
                [at.x, at.y - reach, 'middle'], [at.x, at.y + reach + size * 0.75, 'middle'],
            ];
            const sit = function (seat) {
                text.setAttribute('x', seat[0]);
                text.setAttribute('y', seat[1]);
                text.setAttribute('text-anchor', seat[2]);
                return standsClear(chartEl, text);
            };
            const seated = seats.some(sit);
            if (seated || !shared) {
                if (!seated) sit(seats[2]);
                breakGridlines(state, chartEl, text, canvas);
                if (text.getAttribute('text-anchor') !== 'middle') {
                    const dot = new DOMPoint(at.x, at.y).matrixTransform(overlay.getScreenCTM()).x;
                    clearFromDot(state, chartEl, text, dot, canvas);
                }
            } else {
                text.remove();
                state.unseated.push(mark);
            }
        }
        /*{# The scale's side is its labels': the value stands in their column, and the drop line ends there. #}*/
        const rungs = chartEl.querySelectorAll('.role-xray-over text');
        const toScreen = overlay.getScreenCTM();
        if (shared || !rungs.length || !toScreen) return null;
        /*{# Left of the plot the column ends at the labels' right edge; right of it, it starts at their left. #}*/
        const boxes = Array.prototype.map.call(rungs, function (other) { return other.getBoundingClientRect(); });
        const left = Math.min.apply(null, boxes.map(function (b) { return b.left; }));
        const right = Math.max.apply(null, boxes.map(function (b) { return b.right; }));
        const plot = chartEl.querySelector('.mark-line, .mark-area').getBoundingClientRect();
        const before = right < plot.left + plot.width / 2;
        const x = new DOMPoint(before ? right : left, boxes[0].top).matrixTransform(toScreen.inverse()).x;
        const scale = readoutText(rungs[0], value, { x: x, y: at.y + size * 0.35 }, before ? 'end' : 'start', 600);
        overlay.appendChild(scale);
        const box = scale.getBoundingClientRect();
        rungs.forEach(function (other) {
            if (overlaps(box, other.getBoundingClientRect())) setWhileHovered(state, other, { visibility: 'hidden' });
        });
        /*{# A value the hovered number lands on would say it twice: it gives way, and the dot is the marker's. #}*/
        chartEl.querySelectorAll('text').forEach(function (text) {
            if (text !== scale && text.textContent === value && overlaps(box, text.getBoundingClientRect())) setWhileHovered(state, text, { visibility: 'hidden' });
        });
        breakGridlines(state, chartEl, scale, canvas);
        const own = scale.getBBox();
        return { x: before ? own.x : own.x + own.width };
    }

    /*{# `matches` is the tooltip's own row set, so the chart marks exactly #}*/
    /*{# what the bubble lists -- the two cannot disagree about what is being #}*/
    /*{# pointed at, the same contract applyHoverEmphasis keeps for bars. #}*/
    /*{# The hovered mark does not have to be the marked one. On a combo chart #}*/
    /*{# the x-unified tooltip already groups the bar and the overlay line at #}*/
    /*{# one x, so hovering either should mark the other's datum -- the bubble #}*/
    /*{# names both values either way, and a chart that answers one direction #}*/
    /*{# and not the other reads as a bug rather than as a rule. What decides #}*/
    /*{# whether there is anything to draw is the MATCH SET, not the cursor: #}*/
    /*{# a pure bar, pie or heatmap chart has no point marks in it, so the #}*/
    /*{# filter below empties and nothing is drawn, with no family test here. #}*/
    function applyHoverMarkers(state, mark, matches) {
        if (!active.hoverEmphasis.visible) return;
        const chartEl = mark.closest('.dbt-chart');
        if (!chartEl) return;

        writeReadout(state, mark, chartEl);
        const points = matches
            .map(function (m) { return resolveSymbolMark(m.mark, chartEl); })
            .filter(Boolean);
        if (!points.length) return;

        const overlay = markerOverlay(chartEl, state);
        if (!overlay) return;

        /*{# A connected series (line or area) reads its datum as a position ON #}*/
        /*{# something, so the marker restates that position: a dot, and a drop #}*/
        /*{# to the axis it is measured against. A scatter point is already a #}*/
        /*{# free position, so it only needs to be picked out. #}*/
        const hoveredPoint = resolveSymbolMark(mark, chartEl);
        /*{# Structural, not isConnectedChart(): a bar chart's line layer is #}*/
        /*{# still a connected series, so its datum gets the dot and drop. #}*/
        if (chartEl.getAttribute('data-chart-type') !== 'scatter' && chartEl.querySelector('.mark-line, .mark-area')) {
            /*{# Anchor on a point, never on the hovered mark when that is a bar: #}*/
            /*{# a bar path's own origin is its top-left corner, so anchoring #}*/
            /*{# there would put the drop line on the bar's edge and paint it the #}*/
            /*{# bar's color rather than the marked series'. Anchored on the #}*/
            /*{# point it lands on the band's center, which is the bar's center. #}*/
            const anchorPoint = hoveredPoint || points[0];
            const spot = bandAwareOrigin(anchorPoint, overlay);
            const scaleEnd = spot ? writePoint(state, overlay, chartEl, mark, anchorPoint, spot) : null;
            if (!scaleEnd) showMetValue(state, chartEl, anchorPoint);
            drawDatumMarkers(overlay, chartEl, points, anchorPoint, isSymbolMark(mark) || !isRecedableMark(mark), scaleEnd);
        } else if (hoveredPoint) {
            drawDropLines(overlay, chartEl, hoveredPoint);
            if (isHoverTarget(hoveredPoint)) {
                /*{# A line layered on a scatter marks its datum as a line does. #}*/
                const at = localOriginIn(hoveredPoint, overlay);
                const background = chartBackground(hoveredPoint);
                if (at) drawDatumDot(overlay, at, datumColor(hoveredPoint, chartEl, background), background);
            } else {
                drawPointRing(overlay, hoveredPoint);
            }
        }
    }

    /*{# Marks paint the series color as fill (bar/pie/point) or stroke (line); #}*/
    /*{# 'none' is the explicit "not painted" value, not a real color. #}*/
    /*{# A mark the selected variable receded reports its own ink, not the #}*/
    /*{# baked mix: the tooltip swatch and hover markers key the SERIES, and #}*/
    /*{# the legend beside them recedes with its series, so it is no source. #}*/
    /*{# A pattern fill is a url(), which no HTML element can paint: its #}*/
    /*{# series color is the url() followed by the mark's ink (data-dbt-ink, #}*/
    /*{# the pattern's outline color) as the SVG paint fallback ("url(#id) #}*/
    /*{# #ink"), which is the tooltip key's whole recipe, and which #}*/
    /*{# markInkColor() reads the ink back out of. The ink is its own #}*/
    /*{# attribute because a stacked segment strokes the gap between #}*/
    /*{# neighbors and draws its outline on a sibling. #}*/
    function markSeriesColor(mark) {
        const own = function (prop) {
            return isBakedReceded(mark) ? restPaint(mark, prop) : mark.getAttribute(prop);
        };
        const fill = own('fill');
        const stroke = own('stroke');
        const ink = mark.getAttribute('data-dbt-ink');
        if (isPatternUrl(fill)) {
            return isColor(ink) ? fill + ' ' + ink : fill;
        }
        if (isColor(ink) && KEYED_FLAT.test(fill + ' ' + ink)) return fill + ' ' + ink;
        return fill && fill !== 'none' ? fill : stroke && stroke !== 'none' ? stroke : null;
    }

    /*{# The color a hover marker or ring takes from a mark: the ink it states #}*/
    /*{# (`data-dbt-ink`: a pattern's, or an outline-only series' whose fill is #}*/
    /*{# the canvas), else its series color. #}*/
    function markInkColor(mark) {
        const ink = mark.getAttribute('data-dbt-ink');
        if (isColor(ink)) return ink;
        const paint = markSeriesColor(mark);
        return isPatternUrl(paint) ? null : paint;
    }

    /*{# A line on a chart that also draws bars or points is keyed with a line; #}*/
    /*{# on a chart of lines or areas alone it is keyed with the square. A #}*/
    /*{# patterned mark (an area band's hover target too) is always a fill. #}*/
    /*{# Its hover target is either the stroke itself or the invisible point a #}*/
    /*{# line layer lays over each datum to be hoverable (opacity 0). #}*/
    function isStrokedMark(mark) {
        if (mark.hasAttribute('data-dbt-ink')) return false;
        const chartEl = mark.closest('.dbt-chart');
        if (isConnectedChart(chartEl) && !chartEl.querySelector('[data-dct-role="bar"]')) return false;
        const fill = mark.getAttribute('fill');
        if ((!fill || fill === 'none') && markSeriesColor(mark)) return true;
        /*{# Stored renders without data-dct-role are English. #}*/
        const role = mark.getAttribute('data-dct-role') ?? mark.getAttribute('aria-roledescription');
        return role === 'point' && isHoverTarget(mark);
    }

    /*{# A mark's paint value is authored markup; only a color-shaped one may #}*/
    /*{# land in the tooltip's own HTML. #}*/
    function swatchColor(color) {
        return /^[A-Za-z0-9#.,%()\/\s+-]*$/.test(color) ? color : 'transparent';
    }

    /*{# A pattern mark's key is the legend key's own 16 x 12 box: its tile #}*/
    /*{# names the key paint it draws (`data-dbt-key`), at the key's scale #}*/
    /*{# (ids are document-global in a served page, so the reference #}*/
    /*{# resolves), under the mark's ink outline. #}*/
    function patternSwatch(pattern) {
        const tile = document.getElementById(pattern.id);
        /*{# Stored renders without data-dbt-key draw the tile itself. #}*/
        const paint = tile && tile.hasAttribute('data-dbt-key') ? 'url(#' + tile.getAttribute('data-dbt-key') + ')' : pattern.url;
        return keySwatch(paint, pattern.ink);
    }

    /*{# The legend key's 16 x 12 box in `paint`, under the mark's `ink` outline. #}*/
    function keySwatch(paint, ink) {
        return '<svg data-dbt-tooltip-key width="16" height="12" viewBox="0 0 16 12" style="display:inline-block;' +
            'margin-right:6px;flex-shrink:0;"><rect x="0.5" y="0.5" width="15" height="11" fill="' +
            paint + '" stroke="' + swatchColor(ink) + '" stroke-width="1"/></svg>';
    }

    /*{# A hollow glyph keys its card with itself: a filled square names a mark #}*/
    /*{# the chart never draws. The view box clears half the stroke all round, #}*/
    /*{# so the glyph is never clipped. #}*/
    const GLYPH_SWATCH_PX = 12;
    const PATH_DATA = /^[MLHVCSQTAZmlhvcsqtaz0-9.,eE\s+-]+$/;
    function glyphSwatch(mark) {
        if (!isSymbolMark(mark) || isHoverTarget(mark) || mark.getAttribute('fill') !== 'none') return null;
        const d = mark.getAttribute('d');
        const ink = mark.getAttribute('stroke');
        if (!d || !PATH_DATA.test(d) || !isColor(ink)) return null;
        const width = Number(mark.getAttribute('stroke-width') || 1);
        const box = mark.getBBox();
        const pad = width / 2;
        const view = [box.x - pad, box.y - pad, box.width + 2 * pad, box.height + 2 * pad];
        const scale = GLYPH_SWATCH_PX / Math.max(view[2], view[3]);
        return '<svg data-dbt-tooltip-glyph width="' + view[2] * scale + '" height="' + view[3] * scale +
            '" viewBox="' + view.join(' ') + '" style="display:inline-block;margin-right:6px;flex-shrink:0;">' +
            '<path d="' + d + '" fill="none" stroke="' + ink + '" stroke-width="' + width +
            '" stroke-linejoin="round" vector-effect="non-scaling-stroke"/></svg>';
    }

    /*{# A series drawn as a line of its own width and dash is keyed by that line. #}*/
    function markKey(mark) {
        const entries = parseAriaLabel(mark.getAttribute('aria-label'));
        const series = markSeriesEntry(entries) || entries.find(function (e) { return e.role === 'header' && e.swatch; });
        const chartEl = mark.closest('.dbt-chart');
        /*{# Inkwell's lines differ by stroke alone, so a point on one keys by its line too, unless its series fills an area. #}*/
        const byStroke = !!series && !!chartEl && lightInkOf(chartEl) !== null && mark.getAttribute('data-dct-role') !== 'bar' &&
            !Array.prototype.some.call(chartEl.querySelectorAll('.mark-area path[data-dbt-series]'), function (el) { return el.getAttribute('data-dbt-series') === series.value; });
        const line = series && chartEl && (byStroke || isStrokedMark(mark)) && Array.prototype.find.call(chartEl.querySelectorAll('path[data-dbt-series]'), function (el) {
            return el.getAttribute('data-dbt-series') === series.value && el.getAttribute('fill') === 'none' && !el.closest('.role-legend');
        });
        if (line) return line;
        /*{# A patterned mark drawn as its flat tint names the key its series draws (`data-dbt-swatch`); #}*/
        /*{# its own paint stays the tint, which the hover recedes. #}*/
        const swatch = mark.getAttribute('data-dbt-swatch');
        const ink = mark.getAttribute('data-dbt-ink');
        return swatch && isColor(ink) ? 'url(#' + swatch + ') ' + ink : markSeriesColor(mark);
    }

    /*{# A series' line as it draws, long enough to show a dash and its gap: each of its strokes (a cased line's #}*/
    /*{# inlay follows it, unnamed) at its own width, dash and cap, so a dotted line keys as dots. #}*/
    function lineSwatch(line) {
        const sw = active.tooltipStyle.swatch;
        const long = 2 * sw.size;
        const strokes = [line];
        for (let next = line.nextElementSibling; next && next.tagName.toLowerCase() === 'path' && !next.hasAttribute('data-dbt-series'); next = next.nextElementSibling) {
            strokes.push(next);
        }
        const drawn = strokes.map(function (stroke) {
            const attr = function (name) { return swatchColor(restPaint(stroke, name) || stroke.getAttribute(name) || ''); };
            return '<line x1="0" x2="' + long + '" y1="' + sw.size / 2 + '" y2="' + sw.size / 2 + '" stroke="' + attr('stroke') + '" stroke-width="' + attr('stroke-width') + '"' +
                ['stroke-linecap', 'stroke-dasharray', 'stroke-dashoffset'].map(function (name) { const value = attr(name); return value ? ' ' + name + '="' + value + '"' : ''; }).join('') + '/>';
        }).join('');
        return '<svg data-dbt-tooltip-key width="' + long + '" height="' + sw.size + '" viewBox="0 0 ' + long + ' ' + sw.size + '" style="display:inline-block;' +
            'margin-right:6px;flex-shrink:0;">' + drawn + '</svg>';
    }

    function seriesSwatch(color, asLine) {
        if (color instanceof Element) return lineSwatch(color);
        const pattern = patternPaint(color);
        if (pattern) return patternSwatch(pattern);
        const flat = KEYED_FLAT.exec(color || '');
        if (flat) return keySwatch(flat[1], flat[2]);
        const sw = active.tooltipStyle.swatch;
        const height = asLine ? 2 : sw.size;
        return '<span style="display:inline-block;width:' + sw.size + 'px;height:' + height +
            'px;border-radius:' + (asLine ? 1 : sw.radius) + 'px;' +
            'background:' + swatchColor(color) + ';margin-right:6px;flex-shrink:0;"></span>';
    }

    /*{# active_marker: 'triangle' -- an edge-flush directional indicator on the #}*/
    /*{# hovered x-unified row, the alternative to the 'fill' background tint #}*/
    /*{# (stark's utilitarian look vs. every other theme's soft tint). Absolute- #}*/
    /*{# positioned inside the row's own left-padding gutter -- the row's left #}*/
    /*{# edge already sits at x = padding.left from the tooltip box's border, so #}*/
    /*{# left:-padding.left lands the wedge flush on the border line, pointing #}*/
    /*{# inward. Row content never shifts: this is an overlay, not a layout change. #}*/
    /*{# Rendered on every row, hidden when inactive, so the hover never adds a node. #}*/
    function triangleMarker(ts, isActive) {
        /*{# Inkwell's wedge stands in the row, before the swatch: every row keeps its slot, so the names align. #}*/
        if (ts.inkwell) {
            return '<span data-dbt-wedge style="' + (isActive ? '' : 'visibility:hidden;') + 'display:inline-block;width:0;height:0;flex-shrink:0;' +
                'border-top:4.5px solid transparent;border-bottom:4.5px solid transparent;' +
                'border-left:6px solid ' + ts.value.font.color + ';margin-right:5px;"></span>';
        }
        return '<span style="' + (isActive ? '' : 'display:none;') + 'position:absolute;left:-' + ts.padding.left + 'px;top:50%;' +
            'transform:translateY(-50%);width:0;height:0;' +
            'border-top:5px solid transparent;border-bottom:5px solid transparent;' +
            'border-left:6px solid ' + ts.value.font.color + ';"></span>';
    }

    /*{# header/series rows: bold identity headline, swatch+bare-value series row, #}*/
    /*{# field label dropped on both (the LUT's role marker already tells us which #}*/
    /*{# is which -- no title-text matching needed). Both set the themed value #}*/
    /*{# color EXPLICITLY: without it the text inherits the page/iframe default #}*/
    /*{# (black), which vanishes on dark-box themes (stark, plain, editorial). #}*/
    function headerRow(entry, seriesColor, ts, glyph) {
        const swatch = entry.swatch && seriesColor ? glyph || seriesSwatch(seriesColor) : '';
        return '<div style="display:flex;align-items:center;font-weight:700;padding:' + ts.rowPad + 'px 0 4px;color:' +
            ts.value.font.color + ';">' + swatch + formatValue(entry.value) + '</div>';
    }

    function seriesRow(entry, seriesColor, ts, glyph) {
        const color = entry.swatch || seriesColor;
        const swatch = !entry.swatch && glyph ? glyph : color ? seriesSwatch(color) : '';
        return '<div style="display:flex;align-items:center;padding:' + ts.rowPad + 'px 0;color:' +
            ts.value.font.color + ';">' + swatch + formatValue(entry.value) + '</div>';
    }

    /*{# A text row's label and value, for a wrapping flex container: a value #}*/
    /*{# that fits beside its label sits at the line's end, and a longer one #}*/
    /*{# drops under it, left-aligned across the card. #}*/
    function textRowHtml(entry, ts, valueColor) {
        return '<span style="flex:1 1 auto;color:' + ts.label.font.color + ';font-weight:' + ts.label.font.weight + ';">' + escapeHtml(entry.label) + '</span>' +
            '<span style="flex:0 1 auto;min-width:0;overflow-wrap:break-word;color:' + valueColor + ';font-weight:' + ts.label.font.weight + ';">' + escapeHtml(entry.value) + '</span>';
    }

    /*{# dependent value row (today's label -> value shape); the footer total #}*/
    /*{# reuses it with a top border + heavier weight instead of a new layout. #}*/
    function valueRow(entry, ts, isTotal, dividerAbove) {
        const ruled = isTotal || dividerAbove;
        const rowStyle = ruled
            ? 'display:flex;justify-content:space-between;gap:' + ts.gap + 'px;margin-top:4px;padding-top:4px;border-top:' + DIVIDER_WIDTH + 'px solid ' + ts.border.color + ';'
            : 'display:flex;justify-content:space-between;gap:' + ts.gap + 'px;padding:' + ts.rowPad + 'px 0;';
        const labelWeight = isTotal ? ts.value.font.weight : ts.label.font.weight;
        /*{# Contrast is color, not weight (matches the x-unified grid): a muted #}*/
        /*{# value drops to the low-contrast label color; weight stays uniform so #}*/
        /*{# the total's border still reads as the footer emphasis. #}*/
        const valueColor = entry.muted ? ts.label.font.color : ts.value.font.color;
        if (entry.text) {
            return '<div style="' + rowStyle + 'flex-wrap:wrap;row-gap:0;">' + textRowHtml(entry, ts, valueColor) + '</div>';
        }
        return (
            '<div style="' + rowStyle + '">' +
                '<span style="display:flex;align-items:center;color:' + ts.label.font.color + ';font-weight:' + labelWeight + ';">' + (entry.swatch ? seriesSwatch(entry.swatch) : '') + escapeHtml(entry.label) + '</span>' +
                '<span style="color:' + valueColor + ';font-weight:' + ts.value.font.weight + ';text-align:right;font-variant-numeric:tabular-nums lining-nums;' + (entry.link ? 'min-width:0;' : '') + '">' + (entry.link ? extraValueHtml(entry, ts) : valueHtml(entry.value)) + '</span>' +
            '</div>'
        );
    }

    /*{# The single-mark tooltip -- today's rendering, unchanged. This is the #}*/
    /*{# degenerate case of x-unified grouping (exactly one match) and the #}*/
    /*{# fallback when grouping doesn't apply (no header, misaligned-x lines) or #}*/
    /*{# cardinality exceeds the theme's tooltip.group_limit. #}*/
    /*{# An 'order' entry carries no `label` -- it's sort metadata for the #}*/
    /*{# x-unified path (xUnifiedRow filters to role === 'value' and never sees #}*/
    /*{# it), not a row to render here. Skipping it explicitly, rather than #}*/
    /*{# falling through to valueRow(), avoids escapeHtml(undefined). #}*/
    /*{# A value row with nothing to say (an optional second line, like a #}*/
    /*{# duration's other unit when it matches the first) is left out. #}*/
    function singleMarkHtml(entries, seriesColor, ts, glyph) {
        let dividerDrawn = false;
        return entries.map(function (entry) {
            if (entry.role === 'header') return headerRow(entry, seriesColor, ts, glyph);
            if (entry.role === 'series') return seriesRow(entry, seriesColor, ts, glyph);
            if (entry.role === 'order') return '';
            if (entry.role === 'value' && entry.value === '') return '';
            if (entry.role === 'extra') {
                const ruled = !dividerDrawn;
                dividerDrawn = true;
                return valueRow(entry, ts, false, ruled);
            }
            /*{# Each fact once: under its series' row a value does not name the series again. #}*/
            const named = entry.role === 'value' && ts.inkwell && entries.some(function (other) { return other.role === 'series' && other.value === entry.label; });
            return valueRow(named ? Object.assign({}, entry, { label: '' }) : entry, ts, entry.role === 'total', false);
        }).join('');
    }

    /*{# One cell inside the x-unified grid body. Rounding is applied ONLY to #}*/
    /*{# the first/last cell of a logical row: with the grid's column-gap:0, #}*/
    /*{# adjoining cells' backgrounds touch, so rounding just the two end #}*/
    /*{# corners makes a hovered row's per-cell tint read as ONE continuous #}*/
    /*{# span instead of a series of separate boxes with visible gaps. #}*/
    /*{# Spacing between columns comes from padding-right (never the gap), per #}*/
    /*{# the locked design -- the last cell in a row gets none. #}*/
    function xUnifiedCell(html, style, activeBg, isFirst, isLast, ts) {
        let radius = '';
        if (isFirst) radius += 'border-top-left-radius:3px;border-bottom-left-radius:3px;';
        if (isLast) radius += 'border-top-right-radius:3px;border-bottom-right-radius:3px;';
        /*{# Outer cells carry horizontal breathing room so the hovered-row tint #}*/
        /*{# insets a little past the swatch and past the last value, rather than #}*/
        /*{# sitting flush against the content edges (the "too tight" regression). #}*/
        const paddingLeft = isFirst ? '6px' : '0';
        const paddingRight = isLast ? '6px' : '8px';
        return '<div style="padding:' + ts.rowPad + 'px ' + paddingRight + ' ' + ts.rowPad + 'px ' + paddingLeft + ';' + (activeBg || '') + radius + style + '">' + html + '</div>';
    }

    /*{# One row in the x-unified bubble: swatch, series name, percent (value/ #}*/
    /*{# foreground color, only when the bubble's rows carry one), and raw #}*/
    /*{# value (label/dim color, weight 500, no parens) -- each its own grid #}*/
    /*{# cell so percent and raw form true right-aligned columns regardless of #}*/
    /*{# digit count, instead of one drifting joined string. #}*/
    /*{# Plain figures in a column stand on their decimal points: the longest fraction's digits, where #}*/
    /*{# every value is a plain number and one has a fraction; else null. #}*/
    const PLAIN_NUMBER = /^[-\u2212]?[\d,]+(\.(\d+))?$/;
    function fractionDigits(shown) {
        const texts = shown.map(function (m) {
            const value = m.entries.find(function (e) { return e.role === 'value'; });
            return value ? formatValue(value.value) : '';
        });
        if (!texts.length || !texts.every(function (t) { return PLAIN_NUMBER.test(t); })) return null;
        const most = Math.max.apply(null, texts.map(function (t) { return (PLAIN_NUMBER.exec(t)[2] || '').length; }));
        return most > 0 ? most : null;
    }

    /*{# A figure padded with a hidden fraction, in the same tabular digits, to `decimals` places. #}*/
    function onDecimalPoint(text, decimals) {
        const has = (PLAIN_NUMBER.exec(text)[2] || '').length;
        const pad = (has ? '' : '.') + '0'.repeat(decimals - has);
        return pad ? text + '<span data-dbt-decimal-pad style="visibility:hidden">' + pad + '</span>' : text;
    }

    /*{# A percent row's count that reads as its share, as the engine reads it: values already summing to 100. #}*/
    function restatesShare(values) {
        return values[0].value.replace('%', '') === values[values.length - 1].value;
    }

    function xUnifiedRow(entries, seriesColor, isActive, ts, hasPercent, asLine, recede, decimals) {
        const series = markSeriesEntry(entries);
        const values = entries.filter(function (e) { return e.role === 'value'; });
        const label = series ? formatValue(series.value) : (values[0] ? escapeHtml(values[0].label) : '');
        const swatch = seriesColor ? seriesSwatch(seriesColor, asLine) : '';

        /*{# active_marker='fill' (default): background-only tint on the row that #}*/
        /*{# triggered the hover -- no border/weight change, reads as a subtle tint, #}*/
        /*{# not a redraw. active_marker='triangle' (stark): an edge-flush wedge #}*/
        /*{# anchored to the row's first (swatch) cell instead -- see triangleMarker(). #}*/
        /*{# The wedge comes with a bold name and values (holdBoldColumns sizes for it). #}*/
        const useTriangle = ts.activeMarker === 'triangle';
        const bold = isActive && useTriangle ? 'font-weight:700;' : '';
        const activeBg = (isActive && !useTriangle) ? 'background:rgba(127,127,127,0.16);' : '';
        const marker = useTriangle ? triangleMarker(ts, isActive) : '';

        const swatchCell = xUnifiedCell(marker + swatch, 'position:relative;', activeBg, true, false, ts);
        /*{# The name column is minmax(0,1fr): a name with no break in it (an #}*/
        /*{# email) would overflow under the value, so it breaks before an @ or #}*/
        /*{# a dot first, and anywhere only when a piece still won't fit. #}*/
        const nameCell = xUnifiedCell(label.replace(/[@.]/g, '<wbr>$&'), 'color:' + ts.label.font.color + ';overflow-wrap:anywhere;' + bold, activeBg, false, false, ts);

        /*{# Weight is uniform across every numeric cell (matching the total row); #}*/
        /*{# lead-vs-companion contrast is carried by COLOR, not weight. #}*/
        const valueWeight = bold || 'font-weight:' + ts.value.font.weight + ';';

        let pctCell = '';
        let valueText;
        if (hasPercent) {
            pctCell = xUnifiedCell(
                formatValue(values[0].value),
                'text-align:right;color:' + ts.value.font.color + ';' + valueWeight + 'font-variant-numeric:tabular-nums lining-nums;',
                activeBg, false, false
            , ts);
            valueText = values.length > 1 ? valueHtml(values[values.length - 1].value) : '';
            /*{# Inkwell says each fact once: a count that is only the share again is not printed. #}*/
            if (ts.inkwell && restatesShare(values)) valueText = '';
        } else {
            valueText = values[0] ? valueHtml(values[0].value) : '';
            if (decimals && valueText) valueText = onDecimalPoint(valueText, decimals);
        }
        /*{# Contrast rule: the lead value takes the high-contrast value color; a #}*/
        /*{# value drops to the low-contrast label color ONLY when it's the raw #}*/
        /*{# companion beside a percent (there the % is the lead). A sole value #}*/
        /*{# (no % column) IS its row's lead -> value color, matching single-mark. #}*/
        const valueColor = (hasPercent || recede) ? ts.label.font.color : ts.value.font.color;
        const valueCell = xUnifiedCell(
            valueText,
            'text-align:right;color:' + valueColor + ';' + valueWeight + 'font-variant-numeric:tabular-nums lining-nums;',
            activeBg, false, true
        , ts);

        return swatchCell + nameCell + pctCell + valueCell;
    }

    /*{# The columns hold the widths they have with every row bold, so nothing shifts as the hover moves. #}*/
    function holdBoldColumns(grid) {
        const cells = Array.from(grid.children).filter(function (cell) { return cell.style.display !== 'none'; });
        const weights = cells.map(function (cell) { return cell.style.fontWeight; });
        cells.forEach(function (cell) { cell.style.fontWeight = '700'; });
        grid.style.gridTemplateColumns = window.getComputedStyle(grid).gridTemplateColumns;
        cells.forEach(function (cell, i) { cell.style.fontWeight = weights[i]; });
    }

    function xUnifiedExtraRow(entry, ts, hasPercent) {
        const muted = 'color:' + ts.label.font.color + ';';
        const swatchCell = xUnifiedCell('', '', '', true, false, ts);
        /*{# Text and links are too long for the value column: they take the name #}*/
        /*{# and value columns together. #}*/
        if (entry.text) {
            return swatchCell + xUnifiedCell(
                textRowHtml(entry, ts, ts.label.font.color),
                'grid-column:2 / -1;padding-left:12px;display:flex;flex-wrap:wrap;column-gap:' + ts.gap + 'px;',
                '', false, true
            , ts);
        }
        if (entry.link) {
            return swatchCell + xUnifiedCell(
                '<span style="padding-left:12px;flex-shrink:0;">' + escapeHtml(entry.label) + '</span>' +
                '<span style="min-width:0;text-align:right;font-weight:' + ts.value.font.weight + ';">' + extraValueHtml(entry, ts) + '</span>',
                'grid-column:2 / -1;display:flex;justify-content:space-between;gap:' + ts.gap + 'px;' + muted,
                '', false, true
            , ts);
        }
        const nameCell = xUnifiedCell('<span style="padding-left:12px;">' + escapeHtml(entry.label) + '</span>', muted, '', false, false, ts);
        const pctCell = hasPercent ? xUnifiedCell('', '', '', false, false, ts) : '';
        const valueCell = xUnifiedCell(
            valueHtml(entry.value),
            'text-align:right;' + muted + 'font-weight:' + ts.value.font.weight + ';font-variant-numeric:tabular-nums lining-nums;',
            '', false, true
        , ts);
        return swatchCell + nameCell + pctCell + valueCell;
    }

    /*{# "+N" overflow row for the series folded out of view. It carries NO #}*/
    /*{# value: the hidden rows are never summed here. Summing them client-side #}*/
    /*{# would fabricate a total for mixed-unit/combo families the emit layer never #}*/
    /*{# gated a total for -- the same no-fabrication rule the footer total follows #}*/
    /*{# via findTotalEntry -- and would be lossy regardless, since each row's value #}*/
    /*{# is an already-formatted display string (grouping separators and all). #}*/
    /*{# When a real group total exists it is shown by the footer total row below. #}*/
    /*{# Fits the same grid as the data rows: name-column "+N", value blank. #}*/
    function xUnifiedRemainderRow(remainder, ts, hasPercent) {
        const swatchCell = xUnifiedCell('', '', '', true, false, ts);
        const nameCell = xUnifiedCell('+' + remainder.length, 'font-style:italic;color:' + ts.label.font.color + ';', '', false, false, ts);
        const pctCell = hasPercent ? xUnifiedCell('', '', '', false, false, ts) : '';
        const valueCell = xUnifiedCell('', '', '', false, true, ts);
        return swatchCell + nameCell + pctCell + valueCell;
    }

    /*{# The shared identity header, spanning every grid column with a bottom #}*/
    /*{# border separating it from the rows below -- same header content as #}*/
    /*{# the single-mark path (headerRow, untouched), just wrapped to span. #}*/
    function xUnifiedHeaderCell(headerEntriesList, ts, ruled) {
        const inner = headerEntriesList.map(function (h) { return headerRow(h, null, ts); }).join('');
        const rule = ruled ? 'border-bottom:' + DIVIDER_WIDTH + 'px solid ' + ts.border.color + ';padding-bottom:4px;margin-bottom:4px;' : '';
        return '<div style="grid-column:1/-1;' + rule + '">' + inner + '</div>';
    }

    /*{# Footer total: the label spans grid-column 1 through the percent #}*/
    /*{# column (or through name when there's no percent column), and the #}*/
    /*{# value cell sits in the value column -- both carry border-top, and with #}*/
    /*{# the grid's column-gap:0 the two segments read as ONE unbroken line. #}*/
    function xUnifiedTotalRow(entry, ts, hasPercent) {
        const borderTop = 'border-top:' + DIVIDER_WIDTH + 'px solid ' + ts.border.color + ';';
        const labelSpan = hasPercent ? '1 / span 3' : '1 / span 2';
        const label = (
            '<div style="grid-column:' + labelSpan + ';' + borderTop +
                'margin-top:4px;padding:4px 8px 0 0;color:' + ts.label.font.color + ';font-weight:' + ts.value.font.weight + ';">' +
                escapeHtml(entry.label) +
            '</div>'
        );
        /*{# The total tracks the weight of the numbers it sums: dim when a #}*/
        /*{# percent leads the bubble (the total is a raw sum, matching its dim raw #}*/
        /*{# rows -- normalized stack, and pie via its own muted marker), dark when #}*/
        /*{# there's no percent (the value is itself the lead -- absolute stack). #}*/
        const totalColor = hasPercent ? ts.label.font.color : ts.value.font.color;
        const value = (
            '<div style="' + borderTop + 'margin-top:4px;padding:4px 6px 0 0;text-align:right;color:' +
                totalColor + ';font-weight:' + ts.value.font.weight + ';font-variant-numeric:tabular-nums lining-nums;">' +
                valueHtml(entry.value) +
            '</div>'
        );
        return label + value;
    }

    /*{# True when this row carries its own ROLE_TOTAL entry -- the shared #}*/
    /*{# group-total transform stamps one onto every commensurable base segment; #}*/
    /*{# a combo overlay reference never does. Only meaningful as a base-part #}*/
    /*{# vs. overlay-reference split when the bubble actually HAS a total (see #}*/
    /*{# the caller below) -- a bubble with no total at all (a non-combo grouped #}*/
    /*{# bar/multi-series line, or a single-series combo base + target) carries #}*/
    /*{# no ROLE_TOTAL on any row, so this predicate can't distinguish base from #}*/
    /*{# overlay there; there's nothing to sandwich a footer between anyway. #}*/
    function carriesGroupTotal(match) {
        return match.entries.some(function (e) { return e.role === 'total'; });
    }

    /*{# The x-unified bubble: a zero-column-gap CSS grid (swatch/name/%/value), #}*/
    /*{# shared header spanning it once, then rows -- the footer total ONLY when #}*/
    /*{# a matched mark actually carries a ROLE_TOTAL entry (the emit layer #}*/
    /*{# already gates that to commensurable/additive families: normalized #}*/
    /*{# stacks, pie; this never computes a total itself for a family that has #}*/
    /*{# none). When a total exists, base-part rows (the ones carrying it) come #}*/
    /*{# first, then the "+N" remainder, then the Total footer, then any #}*/
    /*{# combo overlay/reference rows (e.g. a target line) LAST -- the Total is #}*/
    /*{# the buildup the overlay is compared against, so it must land between #}*/
    /*{# the parts and the overlay, never after it. When there's no total at all #}*/
    /*{# (plain multi-series charts, or a combo whose base has none), every row #}*/
    /*{# renders together in its baked/legend order with the remainder last -- #}*/
    /*{# unchanged, prior behavior; the base/overlay split only matters when #}*/
    /*{# there's a footer to position between the two groups. #}*/
    /*{# The percent column is decided once per bubble (hasPercent) from #}*/
    /*{# whether any matched row carries 2 values ([%, raw], vs. 1 for a plain #}*/
    /*{# single value) and collapses to 3 columns when absent. #}*/
    function xUnifiedHtml(hoveredMark, hoveredEntries, matches, ts, rowCap, ruledTitle) {
        const hovered = hoveredMatch(matches, hoveredMark, hoveredEntries);
        const plan = buildRowPlan(matches, hovered ? hovered.mark : hoveredMark, rowCap);
        const hasPercent = matches.some(function (m) {
            return m.entries.filter(function (e) { return e.role === 'value'; }).length > 1;
        });
        const columns = 'auto ' + NAME_COLUMN + (hasPercent ? ' auto auto' : ' auto');
        /*{# When the legend puts an overlay ahead of the stacked parts (a bullet: #}*/
        /*{# actual and goal, then the bands they are read against), the parts are #}*/
        /*{# a backdrop: no total sums them, and only the leading row keeps the #}*/
        /*{# loud value color -- everything after it is reference. #}*/
        const overlayLeads = plan.shown.length > 0 && !carriesGroupTotal(plan.shown[0]) &&
            plan.shown.some(carriesGroupTotal);
        const totalEntry = overlayLeads || ts.totalPrinted ? null : findTotalEntry(matches);
        const decimals = ts.inkwell && !hasPercent ? fractionDigits(plan.shown) : null;
        function renderRow(m, i) {
            const row = xUnifiedRow(
                m.entries, markKey(m.mark), m === hovered, ts, hasPercent,
                isStrokedMark(m.mark), overlayLeads && i > 0, decimals
            );
            if (m !== hovered) return row;
            return row + m.entries.filter(function (e) { return e.role === 'extra'; }).map(function (e) {
                return xUnifiedExtraRow(e, ts, hasPercent);
            }).join('');
        }

        /*{# Cells stretch to their row, so a wrapped name's row tints whole and #}*/
        /*{# its swatch and value sit on the name's first line. #}*/
        let html = '<div style="display:grid;grid-template-columns:' + columns + ';column-gap:0;align-items:stretch;">';
        html += xUnifiedHeaderCell(headerEntries(hoveredEntries), ts, ruledTitle);
        if (totalEntry) {
            const baseShown = plan.shown.filter(carriesGroupTotal);
            const overlayShown = plan.shown.filter(function (m) { return !carriesGroupTotal(m); });
            html += baseShown.map(renderRow).join('');
            if (plan.remainder.length) {
                html += xUnifiedRemainderRow(plan.remainder, ts, hasPercent);
            }
            html += xUnifiedTotalRow(totalEntry, ts, hasPercent);
            // Detach the overlay reference row(s) (combo target/goal) from the
            // parts+total group: the sum line above the total already binds the
            // total to the parts it sums, so a target sitting flush below reads
            // as "grouped with the total". A full-width gap re-frames it as a
            // separate comparison against that total, not a member of the stack.
            if (overlayShown.length) {
                html += '<div style="grid-column:1/-1;height:' + OVERLAY_DETACH_GAP + 'px;"></div>';
            }
            html += overlayShown.map(renderRow).join('');
        } else {
            html += plan.shown.map(renderRow).join('');
            if (plan.remainder.length) {
                html += xUnifiedRemainderRow(plan.remainder, ts, hasPercent);
            }
        }
        html += '</div>';
        return html;
    }

    /*{# Never insert or remove nodes under <body> here (restyles the page); stale nodes are hidden instead. #}*/
    const tooltipTemplate = document.createElement('template');
    function syncChildren(target, source) {
        const current = Array.from(target.childNodes);
        let cursor = 0;
        Array.from(source.childNodes).forEach(function (node) {
            let match = cursor;
            while (match < current.length && current[match].nodeName !== node.nodeName) match++;
            if (match === current.length) {
                target.insertBefore(node, current[cursor] || null);
                return;
            }
            for (; cursor < match; cursor++) hideTooltipNode(current[cursor]);
            const existing = current[cursor++];
            if (node.nodeType === 1) {
                syncAttributes(existing, node);
                syncChildren(existing, node);
            } else if (existing.nodeValue !== node.nodeValue) {
                existing.nodeValue = node.nodeValue;
            }
        });
        for (; cursor < current.length; cursor++) hideTooltipNode(current[cursor]);
    }

    function hideTooltipNode(node) {
        if (node.nodeType === 1) {
            node.setAttribute('style', 'display:none');
        } else {
            node.nodeValue = '';
        }
    }

    /*{# An attribute the new node lacks goes too: a hidden node's `display:none` must not outlive its reuse. #}*/
    function syncAttributes(existing, node) {
        Array.from(existing.attributes).forEach(function (a) {
            if (!node.hasAttribute(a.name)) existing.removeAttribute(a.name);
        });
        Array.from(node.attributes).forEach(function (a) {
            if (existing.getAttribute(a.name) !== a.value) existing.setAttribute(a.name, a.value);
        });
    }

    /*{# Annotation rules. The engine emits an invisible wide hit line along each #}*/
    /*{# rule and its extension, and stamps every piece of a rule (line, stem, #}*/
    /*{# circles, label, key entry) with `data-dbt-annotation-rule`. A piece that answers #}*/
    /*{# hover carries `data-dbt-annotation-rule-tip`, a tooltip in the same wire a mark's #}*/
    /*{# aria-label speaks. Hover lifts the whole rule to the theme's text ink; #}*/
    /*{# widths never change. #}*/
    const RULE_TIP = '[data-dbt-annotation-rule-tip]';

    function ruleInkPlan(svg, id) {
        const next = new Map();
        if (!active.hoverEmphasis.visible) return next;
        const ink = active.hoverEmphasis.textInk;
        svg.querySelectorAll('[data-dbt-annotation-rule="' + CSS.escape(id) + '"]').forEach(function (piece) {
            piece.querySelectorAll('line, path, circle, text').forEach(function (el) {
                if (el.tagName.toLowerCase() === 'text') {
                    if (!el.hasAttribute('stroke')) next.set(el, { fill: ink });
                } else if (el.hasAttribute('stroke') && el.getAttribute('stroke') !== 'none') {
                    next.set(el, { stroke: ink });
                }
            });
        });
        return next;
    }

    /*{# The rule answering at a point: the first thing under the cursor that #}*/
    /*{# carries a tooltip, unless a datum comes first. The drawn line is above #}*/
    /*{# the data in the foreground and has none of its own, so the stack is #}*/
    /*{# walked for the hit line beneath it. #}*/
    function ruleAt(x, y) {
        const stack = document.elementsFromPoint(x, y);
        for (let i = 0; i < stack.length; i++) {
            const tip = stack[i].closest(RULE_TIP);
            if (tip) return tip;
            const labeled = stack[i].closest('[aria-label]');
            if (labeled && isDataMark(labeled)) return null;
        }
        return null;
    }

    function showRuleTooltip(state, target, event, svg) {
        const owner = target.closest('[data-dbt-annotation-rule]');
        const ts = active.tooltipStyle;
        state.activeMark = target;
        state.beside = null;
        state.card = target.closest('.dbt-chart');
        tooltipTemplate.innerHTML = singleMarkHtml(parseAriaLabel(target.getAttribute('data-dbt-annotation-rule-tip')), null, ts);
        syncChildren(state.tooltip, tooltipTemplate.content);
        state.tooltip.style.display = 'block';
        positionTooltip(state, event.clientX, event.clientY);
        clearDrawn(state);
        repaint(state, ruleInkPlan(svg, owner.getAttribute('data-dbt-annotation-rule')));
    }

    /*{# An x-unified card lists every series; one that overflows the viewport #}*/
    /*{# folds rows from the end into "+N", sized from two measured heights. #}*/
    /*{# It keeps at least two rows and the "+N", so a viewport shorter than #}*/
    /*{# that clips. #}*/
    /*{# A wedge label that leaves its value out has a hidden twin carrying it, #}*/
    /*{# tied to the wedge by data-dbt-on: pointing at the wedge shows the twin #}*/
    /*{# in the resting label's place. #}*/
    function showWedge(state, mark) {
        const chart = mark && mark.closest('.dbt-chart');
        const key = mark && mark.getAttribute('aria-label');
        const twin = chart ? Array.prototype.find.call(chart.querySelectorAll('.role-xray-wedge'), function (el) { return el.getAttribute('data-dbt-on') === key; }) || null : null;
        if (state.wedge === twin) return;
        if (state.wedge) state.wedge.style.visibility = '';
        (state.rested || []).forEach(function (el) { el.style.visibility = ''; });
        state.wedge = twin;
        state.rested = [];
        /*{# A twin that could not seat draws nothing; the resting label stays. #}*/
        if (!twin || !twin.querySelector('text')) return;
        twin.style.visibility = 'visible';
        chart.querySelectorAll('text[aria-label]').forEach(function (el) {
            if (el.getAttribute('aria-label') === key) {
                el.style.visibility = 'hidden';
                state.rested.push(el);
            }
        });
    }

    /*{# A 100% stack's hovered column shows its total over it. #}*/
    function showShares(state, marks) {
        /*{# The last hover's undo would put a ringed total back on screen: run it first. #}*/
        clearDrawn(state);
        (state.shared || []).forEach(function (el) { el.style.visibility = ''; });
        state.shared = [];
        const chart = marks.length ? marks[0].closest('.dbt-chart') : null;
        if (!chart) return;
        const keys = marks.map(markKeyOf);
        Array.prototype.forEach.call(chart.querySelectorAll('.role-xray-total [data-dbt-on]'), function (el) {
            if (keys.indexOf(el.getAttribute('data-dbt-on')) < 0) return;
            el.style.visibility = 'visible';
            state.shared.push(el);
        });
    }

    /*{# A heatmap cell that prints its value needs no card. A cell too small to #}*/
    /*{# print one keeps the card. #}*/
    /*{# In Inkwell the chart writes a mark's value where it can. Where the x-ray names #}*/
    /*{# a mark (data-dbt-on), its text alone says so -- empty when it had no room; #}*/
    /*{# elsewhere a text mark carrying the mark's own aria-label is its label. #}*/
    function printsItsValue(mark) {
        const chart = mark.closest('.dbt-chart');
        if (!chart || lightInkOf(chart) === null) return false;
        const key = markKeyOf(mark);
        const label = mark.getAttribute('aria-label');
        /*{# A bound (`<0.1m`, `>` when negative) leaves the value unsaid. #}*/
        const said = function (el) {
            const text = el.textContent.trim();
            return text !== '' && text[0] !== '<' && text[0] !== '>';
        };
        /*{# A column total carries its first segment's key, which it never speaks for. #}*/
        const xray = Array.prototype.filter.call(chart.querySelectorAll('[data-dbt-on]'), function (el) {
            return el.getAttribute('data-dbt-on') === key && !el.closest('.role-xray-total');
        });
        if (xray.length) return xray.some(said);
        /*{# A segment's label is named by its category and series rather than the mark's own label. #}*/
        const owner = markOwner(mark);
        return Array.prototype.some.call(panelScope(mark, chart).querySelectorAll('text[aria-label], [data-dbt-value-label] text[data-dbt-category]'), function (el) {
            const named = el.hasAttribute('aria-label') ? el.getAttribute('aria-label') === label
                : el.getAttribute('data-dbt-category') === owner.category && el.getAttribute('data-dbt-series') === owner.series;
            return named && said(el);
        });
    }

    /*{# Each fact once: a box shows only what the chart can't, a value it doesn't print or a field it #}*/
    /*{# doesn't draw. A grouped bar's own pattern names its series; a stack's segments don't sum on #}*/
    /*{# sight, so it boxes save where its column says every value (showTooltip); a scatter, a pie and a map always box. #}*/
    /*{# The test runs once per chart, over #}*/
    /*{# every mark, so a chart boxes all its marks or none. #}*/
    const chartsSayingIt = new WeakMap();
    function chartSaysIt(chartEl) {
        if (!chartsSayingIt.has(chartEl)) chartsSayingIt.set(chartEl, saysEveryValue(chartEl));
        return chartsSayingIt.get(chartEl);
    }

    function saysEveryValue(chartEl) {
        if (lightInkOf(chartEl) === null) return false;
        const type = chartEl.getAttribute('data-chart-type');
        if (type === 'scatter' || type === 'pie' || type === 'geoshape' || type === 'point_map') return false;
        const described = [];
        /*{# A bar's value label and companion rule share its identity; the bar answers for them. #}*/
        markIndex(chartEl).byIdentity.forEach(function (marks) {
            const bars = marks.filter(function (m) { return m.mark.getAttribute('data-dct-role') === 'bar'; });
            described.push.apply(described, bars.length ? bars : marks);
        });
        const connected = chartEl.querySelector('.mark-line, .mark-area') !== null;
        if (described.length > 0 && described.every(function (m) { return oneSeries(chartEl, m.entries); })) {
            /*{# A line's or area's points stand for it, and it writes any of their values itself (writePoint). #}*/
            const readable = described.filter(function (m) { return !connected || isSymbolMark(m.mark); });
            return readable.length > 0 && readable.every(function (m) {
                return axisName(chartEl, m.mark, m.entries) !== null && exactValue(m.entries) !== null
                    && (connected || printsItsValue(m.mark))
                    && !m.entries.some(function (entry) { return entry.role === 'extra'; });
            });
        }
        return described.length > 0 && described.every(function (m) {
            return printsItsValue(m.mark) && !m.entries.some(function (entry) {
                return entry.role === 'extra' || entry.role === 'total' || (entry.role === 'series' && m.mark.getAttribute('data-dct-role') !== 'bar');
            });
        });
    }

    /*{# A point map's dots, measured once relative to their chart: a map can hold thousands, and a move #}*/
    /*{# that measured every one would cost a layout's worth of reads. A resize measures again. #}*/
    let mapDots = new WeakMap();
    window.addEventListener('resize', function () { mapDots = new WeakMap(); });
    function nearestDot(chart, x, y) {
        const at = chart.getBoundingClientRect();
        if (!mapDots.has(chart)) {
            /*{# A dot's halo, under it, takes no pointer and is no dot. #}*/
            mapDots.set(chart, Array.prototype.map.call(chart.querySelectorAll('.mark-symbol path:not([pointer-events="none"])'), function (dot) {
                const r = dot.getBoundingClientRect();
                return { dot: dot, left: r.left - at.left, right: r.right - at.left, top: r.top - at.top, bottom: r.bottom - at.top };
            }));
        }
        const px = x - at.left;
        const py = y - at.top;
        let nearest = null;
        let best = XRAY_INSET_PX * XRAY_INSET_PX;
        mapDots.get(chart).forEach(function (box) {
            const dx = Math.max(box.left - px, 0, px - box.right);
            const dy = Math.max(box.top - py, 0, py - box.bottom);
            const distance = dx * dx + dy * dy;
            if (distance < best) { nearest = box.dot; best = distance; }
        });
        return nearest;
    }

    function showDot(state, dot) {
        hideTooltip(state);
        state.activeMark = dot;
        state.card = dot.closest('.dbt-chart');
        ringDot(dot);
    }

    /*{# A point map rings its dot on a layer of its own over the page: a ring drawn into the map #}*/
    /*{# re-rasters its thousands of dots on every move, and the ring lags the pointer. #}*/
    let dotLayer = null;
    function ringDot(dot) {
        if (!dotLayer) {
            dotLayer = svgNode('svg', { class: 'dbt-hover-markers', 'aria-hidden': 'true' });
            dotLayer.setAttribute('style', 'position:absolute;left:0;top:0;width:1px;height:1px;overflow:visible;pointer-events:none;will-change:transform;z-index:9999');
            document.body.appendChild(dotLayer);
        }
        const chart = dot.closest('.dbt-chart');
        const at = chart.getBoundingClientRect();
        const r = mapDots.get(chart).find(function (box) { return box.dot === dot; });
        dotLayer.replaceChildren(svgNode('circle', {
            cx: at.left + (r.left + r.right) / 2 + window.scrollX,
            cy: at.top + (r.top + r.bottom) / 2 + window.scrollY,
            r: Math.max(r.right - r.left, r.bottom - r.top) / 2 + MARKER_RING_GAP,
            fill: 'none',
            stroke: datumColor(dot, chart, chartBackground(dot)),
            'stroke-width': MARKER_STROKE_WIDTH,
        }));
    }

    function showTooltip(state, mark, event, svg) {
        const entries = parseAriaLabel(mark.getAttribute('aria-label'));
        if (!entries.length) {
            hideTooltip(state);
            return;
        }

        showDrops(state, mark);
        const ts = active.tooltipStyle;
        state.activeMark = mark;
        const matches = svg ? collectMatchingMarks(svg, mark, entries) : [{ mark: mark, entries: entries }];
        const useXUnified = isGrouped(matches);
        state.card = mark.closest('.dbt-chart');
        state.beside = (useXUnified ? matches.map(function (m) { return m.mark; }) : [mark]).filter(function (el) {
            return el.getAttribute('data-dct-role') === 'bar';
        });
        /*{# The card of one mark: the hovered one, or -- when it is an imputed #}*/
        /*{# slot with no value to report -- the only real mark at its x. #}*/
        const lone = !isImputed(entries) ? { mark: mark, entries: entries } : (matches.length === 1 ? matches[0] : null);
        if (!useXUnified && !lone) {
            hideTooltip(state);
            return;
        }

        /*{# A mark inside a link opens it on click; its card says so last, as a #}*/
        /*{# caption about the mark, never a control: the card stays inert. #}*/
        const linkHint = mark.closest('a[href]')
            ? '<div data-dbt-link-hint style="padding-top:4px;font-style:italic;font-size:' + (ts.font.size * LINK_HINT_SCALE) + 'px;color:' + ts.label.font.color + ';">Click to open</div>'
            : '';
        const lit = useXUnified ? matches : [lone];
        const chartEl = mark.closest('.dbt-chart');
        const linked = svg && chartEl ? linkedHovers(svg, chartEl, mark, entries) : [];
        state.hovers = [{ mark: mark, lit: lit }].concat(linked);
        showShares(state, state.hovers.reduce(function (marks, hover) {
            return marks.concat(hover.lit.map(function (m) { return m.mark; }));
        }, []));
        showWedge(state, mark);
        /*{# A wedge whose label could not seat its value boxes only what the label leaves unsaid. #}*/
        /*{# So does a framed scatter point, whose values stand on its frame lines. #}*/
        const said = state.wedge && state.wedge.hasAttribute('data-dbt-unsaid') ? state.wedge : mark.hasAttribute('data-dbt-unsaid') ? mark : null;
        const unsaid = said ? parseAriaLabel(said.getAttribute('data-dbt-unsaid')) : null;
        /*{# Inkwell says each fact once: its box keeps one rule only (above a total). #}*/
        const inkwell = !!state.card && lightInkOf(state.card) !== null;
        /*{# ...and sets its rows tight. #}*/
        const box = inkwell ? Object.assign({}, ts, { rowPad: 0, inkwell: true, totalPrinted: state.shared.some(function (el) { return panelScope(mark, chartEl).contains(el); }) }) : ts;
        /*{# A stack's hovered column says its values on its segments where every segment holds its #}*/
        /*{# own, its total over it, and shows no box unless it holds counts too. Where any segment #}*/
        /*{# can't hold its value, the box says them all and the segments say none. #}*/
        state.hovers.forEach(function (hover) {
            hover.directStack = inkwell && hover.lit.length > 1 && hover.lit.every(function (m) {
                return m.mark.getAttribute('data-dct-role') === 'bar' && m.entries.some(function (entry) { return entry.role === 'total'; }) && printsItsValue(m.mark);
            });
        });
        /*{# A 100% stack's segments print shares alone: its counts are the box's to say. #}*/
        const countsUnsaid = useXUnified && matches.some(function (m) {
            const values = m.entries.filter(function (entry) { return entry.role === 'value'; });
            return values.length > 1 && !restatesShare(values);
        });
        const directStack = state.hovers[0].directStack;
        const draw = function (rowCap) {
            fillTooltipTemplate((useXUnified
                ? xUnifiedHtml(mark, entries, matches, box, rowCap, !inkwell)
                : singleMarkHtml(unsaid || lone.entries, markKey(lone.mark), box, glyphSwatch(lone.mark))) + linkHint);
            syncChildren(state.tooltip, tooltipTemplate.content);
        };
        /*{# Each fact once: a mark whose value prints on it (`data-dbt-printed`: #}*/
        /*{# its label, or the x-ray its hovered card shows) draws no card, only #}*/
        /*{# its emphasis. A heatmap cell's label shares its description and #}*/
        /*{# follows it, so the one match is the cell whichever is hovered. #}*/
        if (!useXUnified && matches.length === 1 && matches[0].mark.hasAttribute('data-dbt-printed')) {
            state.tooltip.style.display = 'none';
            paintHovers(state);
            return;
        }
        draw(matches.length);
        /*{# A wedge's label carrying its value says everything but a tooltip field. #}*/
        const wedgeSaysIt = !!(state.wedge && state.wedge.querySelector('text')) && !entries.some(function (entry) { return entry.role === 'extra'; });
        state.tooltip.style.display = (directStack && !countsUnsaid) || wedgeSaysIt || (state.card && chartSaysIt(state.card)) ? 'none' : 'block';
        if (useXUnified && matches.length > 3) {
            const room = window.innerHeight - 2 * TOOLTIP_EDGE_PX;
            const whole = state.tooltip.getBoundingClientRect().height;
            if (whole > room) {
                draw(2);
                const floor = state.tooltip.getBoundingClientRect().height;
                /*{# Two rows and the "+N" row against all of them: the rest cost the same each. #}*/
                const perRow = (whole - floor) / (matches.length - 3);
                const rowCap = Math.min(matches.length - 2, 2 + Math.floor((room - floor) / perRow));
                if (rowCap > 2) draw(rowCap);
            }
        }
        squareMoney(state.tooltip);
        if (useXUnified && box.activeMarker === 'triangle') holdBoldColumns(state.tooltip.firstElementChild);
        positionTooltip(state, event.clientX, event.clientY);

        paintHovers(state);
        /*{# A hovered value the chart found no room to write is the card's to say. #}*/
        if (state.unseated.indexOf(state.hovers[0].mark) >= 0) {
            state.tooltip.style.display = 'block';
            positionTooltip(state, event.clientX, event.clientY);
        }
    }

    /*{# Emphasizes exactly the rows each hover lists, never the full (unshown) set, so bubble and #}*/
    /*{# chart agree. An invisible hover band carries its bar's label, so keying on it needs no unwrapping. #}*/
    function paintHovers(state) {
        applyHoverEmphasis(state);
        state.unseated = [];
        state.hovers.forEach(function (hover) { applyHoverMarkers(state, hover.mark, hover.lit); });
        (state.shared || []).forEach(function (total) {
            const chartEl = total.closest('.dbt-chart');
            breakGridlines(state, chartEl, total, chartBackground(chartEl));
        });
    }

    /*{# A "+N more" entry (a folded endpoint rail or legend) stands for the #}*/
    /*{# series it had no room to list; its `data-dbt-more-series` is their #}*/
    /*{# JSON `[{name, ink, value}]`. Hovering it lists them as the x-unified #}*/
    /*{# bubble lists its rows: a swatch in the series' ink, its name, and its #}*/
    /*{# value when the label would have led with one. #}*/
    function moreSeriesHtml(hidden, ts) {
        const rows = hidden.map(function (s) {
            const entries = [{ role: 'series', value: s.name }];
            if (s.value !== null) entries.push({ role: 'value', label: '', value: s.value });
            return xUnifiedRow(entries, s.ink, false, ts, false, false, false);
        });
        return '<div style="display:grid;grid-template-columns:auto ' + NAME_COLUMN + ' auto;column-gap:0;align-items:stretch;">' +
            rows.join('') + '</div>';
    }

    /*{# The mark a "+N more" entry hovers instead of listing: on a line or #}*/
    /*{# area chart, or beside a rail (which only a line, an area or a #}*/
    /*{# vertical bar draws), the chart's last x -- its rightmost data mark -- #}*/
    /*{# so the entry opens the same card and markers as the cursor #}*/
    /*{# there, every series in that card's order. Null for a legend that #}*/
    /*{# stands beside no x (a map's, a bar's), which lists its series. #}*/
    function lastXMark(note) {
        const chart = note.closest('.dbt-chart');
        if (!chart || (note.closest('.role-legend') && !chart.querySelector('.mark-line, .mark-area'))) return null;
        let last = null;
        let lastX = -Infinity;
        /*{# The marks the cursor snaps to: a rail's own labels announce their #}*/
        /*{# series too, and stand right of every mark. #}*/
        chart.querySelectorAll('[aria-label]').forEach(function (el) {
            if (!isDataMark(el) || !isSnappableMark(el)) return;
            const r = el.getBoundingClientRect();
            const x = r.left + r.width / 2;
            if (x > lastX) {
                lastX = x;
                last = el;
            }
        });
        return last;
    }

    function showMoreSeries(state, note, event) {
        if (state.activeMark !== note) {
            state.activeMark = note;
            state.beside = null;
            state.card = note.closest('.dbt-chart');
            fillTooltipTemplate(moreSeriesHtml(JSON.parse(note.getAttribute('data-dbt-more-series')), active.tooltipStyle));
            syncChildren(state.tooltip, tooltipTemplate.content);
            state.tooltip.style.display = 'block';
            squareMoney(state.tooltip);
        }
        positionTooltip(state, event.clientX, event.clientY);
    }

    /*{# Off the chart: a bar past its chart's axis maximum is cut at #}*/
    /*{# its card's top edge, and carries its true length in chart pixels #}*/
    /*{# (`data-dbt-off-chart`). Hovering that chart draws each such bar at #}*/
    /*{# true length over the board and fades everything but the chart. A bar #}*/
    /*{# that fits straight up to near the top of the board on screen stays #}*/
    /*{# straight; #}*/
    /*{# otherwise it climbs past its card's top edge to a turn and winds #}*/
    /*{# into an inward circular spiral, whose length grows with the square #}*/
    /*{# of its radius. It curls as little as it can: the widest spiral that #}*/
    /*{# fits, outside its card if one fits there, winding tighter only as #}*/
    /*{# its length needs. Turning above the card covers the card's tear and #}*/
    /*{# passes its value label, which stays where it rests. A spiral sits as #}*/
    /*{# high as it can, so it leaves its card when there is room; it may #}*/
    /*{# cross the card's header but never its plot #}*/
    /*{# (`data-dbt-off-chart-plot`, the plot's height in chart pixels). #}*/
    /*{# Several spirals in one chart curl apart (the left half #}*/
    /*{# counterclockwise) and turn lower, largest first, to keep clear. Where #}*/
    /*{# they cannot, each turns as high as it can and they overlap, each on a #}*/
    /*{# halo of the chart's canvas so the bars read apart. A bar with no #}*/
    /*{# spiral outside its plot runs straight #}*/
    /*{# off the top of the board, which cuts it as its card did: a shorter #}*/
    /*{# spiral would state a smaller value. A chart never mixes metaphors: #}*/
    /*{# if any bar has no spiral, every bar in the chart draws straight #}*/
    /*{# from its base at true length, and none curls. A horizontal bar runs #}*/
    /*{# right and curls up or down past its card's right edge, by the same rules. #}*/
    /*{# The paths exist from mount, hidden, so hover only sets attributes. #}*/
    /*{# Geometry is read at hover time, in the board root's own units: only #}*/
    /*{# the page knows where the card sits on the board, at what scale, and #}*/
    /*{# what is on screen. A curl nobody can see says nothing, so one is #}*/
    /*{# drawn only inside the window, and only while enough of its card shows. #}*/
    const OFF_CHART = '[data-dbt-off-chart]';
    const OFF_CHART_LABEL = '[data-dbt-off-chart-label]';
    const OFF_CHART_LAYER = 'dbt-off-chart-hover';
    const OFF_CHART_FADE = 0.15;
    const OFF_CHART_CEILING = 8;
    const OFF_CHART_LANE_GAP = 3;
    const OFF_CHART_HALO = 2;
    const OFF_CHART_CARD_SHOWN = 0.25;
    /*{# The tightest outer radius a curl may take, in bar widths, when the #}*/
    /*{# room allows nothing wider. Several curls may go down to the packed #}*/
    /*{# radius, below which the lane overlaps itself and reads as a blob. #}*/
    const OFF_CHART_MIN_RADIUS = 2.5;
    const OFF_CHART_PACKED_RADIUS = 1.5;
    const offChartStates = new WeakMap();

    /*{# Header content of a chart with torn bars (`data-dbt-lifted`: one #}*/
    /*{# band, then the title, subtitle and legend lines on it). The engine #}*/
    /*{# paints it over the torn bars, so it never moves; the copies layer #}*/
    /*{# repeats it over the true-length drawings. A hovered outlier is #}*/
    /*{# drawn over it (showFront). #}*/
    const LIFTED = '[data-dbt-lifted]';

    function mountOffChart(svg) {
        if (!svg.querySelector(OFF_CHART) || svg.querySelector('.' + OFF_CHART_LAYER)) return;
        const layer = document.createElementNS('http://www.w3.org/2000/svg', 'g');
        layer.setAttribute('class', OFF_CHART_LAYER);
        layer.setAttribute('pointer-events', 'none');
        layer.setAttribute('aria-hidden', 'true');
        /*{# A unit: one outlier drawn whole, base to tip, on its halo, with #}*/
        /*{# its label copied on top, so bar and curl stack as one piece. #}*/
        const unit = function (parent, cls) {
            const g = document.createElementNS(SVG_NS, 'g');
            g.setAttribute('class', cls);
            g.setAttribute('display', 'none');
            ['dbt-off-chart-halo', 'dbt-off-chart-bar'].forEach(function (pathCls) {
                const path = document.createElementNS(SVG_NS, 'path');
                path.setAttribute('class', pathCls);
                path.setAttribute('fill', 'none');
                path.setAttribute('stroke-linecap', 'butt');
                path.setAttribute('stroke-linejoin', 'round');
                g.appendChild(path);
            });
            g.appendChild(document.createElementNS(SVG_NS, 'use'));
            parent.appendChild(g);
        };
        svg.querySelectorAll(OFF_CHART).forEach(function () { unit(layer, 'dbt-off-chart-unit'); });
        /*{# Lifted content shows over the drawings through copies, and a #}*/
        /*{# hovered outlier over the content through the front slot. #}*/
        const copies = document.createElementNS(SVG_NS, 'g');
        copies.setAttribute('class', 'dbt-off-chart-content');
        copies.setAttribute('display', 'none');
        svg.querySelectorAll(LIFTED).forEach(function (node) {
            const use = document.createElementNS(SVG_NS, 'use');
            use.setAttribute('href', '#' + ensureId(node));
            use.setAttribute('display', 'none');
            copies.appendChild(use);
        });
        layer.appendChild(copies);
        svg.querySelectorAll(OFF_CHART_LABEL).forEach(ensureId);
        unit(layer, 'dbt-off-chart-front');
        svg.appendChild(layer);
    }

    let offChartIds = 0;
    function ensureId(el) {
        if (!el.id) el.setAttribute('id', 'dbt-off-chart-' + (++offChartIds));
        return el.id;
    }

    /*{# The transform that draws `el`, copied into the board root, where #}*/
    /*{# it sits: its own frame's map to the screen, undone by the root's. #}*/
    function frameOf(svg, el) {
        const root = svg.getScreenCTM();
        const own = el.parentNode.getScreenCTM();
        return 'matrix(' + [own.a / root.a, 0, 0, own.d / root.d, (own.e - root.e) / root.a, (own.f - root.f) / root.d].join(' ') + ')';
    }

    /*{# A box in the board root's units, from the page's own layout. #}*/
    function rootBox(svg, el) {
        const root = svg.getBoundingClientRect();
        const box = el.getBoundingClientRect();
        const view = svg.viewBox && svg.viewBox.baseVal && svg.viewBox.baseVal.width
            ? svg.viewBox.baseVal
            : { x: 0, y: 0, width: root.width, height: root.height };
        const scale = root.width / view.width;
        return {
            left: view.x + (box.left - root.left) / scale,
            right: view.x + (box.right - root.left) / scale,
            top: view.y + (box.top - root.top) / scale,
            bottom: view.y + (box.bottom - root.top) / scale,
            scale: scale,
            view: view,
        };
    }

    /*{# The part of the board inside the window, in the root's units. #}*/
    function boardOnScreen(svg, view) {
        const root = svg.getBoundingClientRect();
        const scale = root.width / view.width;
        const x = view.x + Math.max(-root.left, 0) / scale;
        const y = view.y + Math.max(-root.top, 0) / scale;
        return {
            x: x,
            y: y,
            width: view.x + (Math.min(root.right, window.innerWidth) - root.left) / scale - x,
            height: view.y + (Math.min(root.bottom, window.innerHeight) - root.top) / scale - y,
        };
    }

    /*{# The share of an element's box inside the window. #}*/
    function shownShare(el) {
        const box = el.getBoundingClientRect();
        const width = Math.min(box.right, window.innerWidth) - Math.max(box.left, 0);
        const height = Math.min(box.bottom, window.innerHeight) - Math.max(box.top, 0);
        return Math.max(width, 0) * Math.max(height, 0) / (box.width * box.height);
    }

    /*{# Straight up from (cx, base) to y0, then an inward spiral of outer #}*/
    /*{# radius r0 curling right (turn 1) or left (turn -1), until the path is #}*/
    /*{# `length` long. Null when the spiral runs out of turns first. #}*/
    function spiralPoints(cx, base, y0, r0, turn, width, length) {
        const pitch = (width + OFF_CHART_LANE_GAP) / (2 * Math.PI);
        const points = [[cx, base], [cx, y0]];
        let left = length - (base - y0);
        let t = 0;
        let px = cx;
        let py = y0;
        const ox = cx + turn * r0;
        while (left > 0) {
            const r = r0 - pitch * t;
            if (r < width / 2) return null;
            t += Math.min(0.05, 1 / r);
            const nr = r0 - pitch * t;
            const angle = turn === 1 ? Math.PI + t : -t;
            let x = ox + nr * Math.cos(angle);
            let y = y0 + nr * Math.sin(angle);
            const step = Math.hypot(x - px, y - py);
            if (step >= left) {
                x = px + (x - px) * left / step;
                y = py + (y - py) * left / step;
            }
            left -= step;
            points.push([x, y]);
            px = x;
            py = y;
        }
        return points;
    }

    /*{# The least curl whose circle's top is `top` that holds `length`: the #}*/
    /*{# widest spiral, of outer radius from `widest` down to `narrowest`, that #}*/
    /*{# turns at or above the bar's card top, stays on the board and keeps its #}*/
    /*{# circle above `floor`, so it winds no tighter than its length needs; #}*/
    /*{# or null. #}*/
    function fitSpiral(bar, length, top, turn, bounds, floor, widest, narrowest) {
        const w = bar.width;
        for (let r0 = widest; r0 >= narrowest; r0 -= 1) {
            const y0 = top + w / 2 + r0;
            if (y0 > bar.cardTop) continue;
            if (y0 + r0 + w / 2 + OFF_CHART_HALO > floor) continue;
            const lo = turn === 1 ? bar.cx - w / 2 : bar.cx - 2 * r0 - w / 2;
            const hi = turn === 1 ? bar.cx + 2 * r0 + w / 2 : bar.cx + w / 2;
            if (lo < bounds.left || hi > bounds.right) continue;
            const capacity = Math.PI * (r0 * r0 - w * w / 4) / (w + OFF_CHART_LANE_GAP);
            if (capacity < length - (bar.base - y0)) return null;
            const points = spiralPoints(bar.cx, bar.base, y0, r0, turn, w, length);
            if (points) return { circle: { cx: bar.cx + turn * r0, cy: y0, r: r0 + w / 2 }, lane: lane(bar, y0), points: points };
        }
        return null;
    }

    /*{# Where a curl may reach: outside its card, then over its header too. #}*/
    /*{# Each is tried in turn, so a wider curl never buys its way into the #}*/
    /*{# card while one fits above it. #}*/
    const CURL_FLOORS = [
        function (bar) { return Math.min(bar.plotTop, bar.cardTop); },
        function (bar) { return bar.plotTop; },
    ];

    /*{# A bar's least curl turning at `top` above `floor`, in its own #}*/
    /*{# direction or the other. #}*/
    function fitCurl(bar, top, bounds, floor, widest, narrowest) {
        return fitSpiral(bar, bar.length, top, bar.turn, bounds, floor(bar), widest, narrowest)
            || fitSpiral(bar, bar.length, top, -bar.turn, bounds, floor(bar), widest, narrowest);
    }

    /*{# Every curl at one shared radius, the widest at which each of them #}*/
    /*{# fits without crossing another or a straight bar, so curls compare by #}*/
    /*{# eye: equal bars match, a longer one winds further. Each turns as high #}*/
    /*{# as it can, longest first. False, with no bar planned, when no shared #}*/
    /*{# radius fits them all. #}*/
    function planShared(bars, curling, bounds, ceiling) {
        const w = curling[0].width;
        return CURL_FLOORS.some(function (floor) {
            for (let r = (bounds.right - bounds.left) / 2; r >= OFF_CHART_PACKED_RADIUS * w; r -= 2) {
                if (planSharedAt(bars, curling, bounds, ceiling, floor, r)) return true;
            }
            return false;
        });
    }

    function planSharedAt(bars, curling, bounds, ceiling, floor, r) {
        const placed = bars.filter(function (bar) { return curling.indexOf(bar) < 0; })
            .map(function (bar) { return { lane: lane(bar, bar.base - bar.length) }; });
        const spirals = new Map();
        const fits = curling.every(function (bar) {
            for (let top = ceiling; top < bar.plotTop; top += 4) {
                const spiral = fitCurl(bar, top, bounds, floor, r, r);
                if (spiral && placed.every(function (other) { return clearOf(spiral, other); })) {
                    placed.push(spiral);
                    spirals.set(bar, spiral);
                    return true;
                }
            }
            return false;
        });
        if (fits) spirals.forEach(function (spiral, bar) { bar.points = spiral.points; });
        return fits;
    }

    /*{# The straight climb from a bar's base up to `y`, as a box. #}*/
    function lane(bar, y) {
        return { left: bar.cx - bar.width / 2, right: bar.cx + bar.width / 2, top: y, bottom: bar.base };
    }

    /*{# Whether a drawn bar (a lane, and a circle if it winds) keeps clear of #}*/
    /*{# another by a lane gap: circle to circle, and each circle to each lane. #}*/
    function clearOf(a, b) {
        const g = OFF_CHART_LANE_GAP;
        const circleBox = function (c, box) {
            const dx = Math.max(box.left - c.cx, 0, c.cx - box.right);
            const dy = Math.max(box.top - c.cy, 0, c.cy - box.bottom);
            return Math.hypot(dx, dy) >= c.r + g;
        };
        if (a.circle && b.circle && Math.hypot(a.circle.cx - b.circle.cx, a.circle.cy - b.circle.cy) < a.circle.r + b.circle.r + g) return false;
        if (a.circle && !circleBox(a.circle, b.lane)) return false;
        if (b.circle && !circleBox(b.circle, a.lane)) return false;
        return true;
    }

    /*{# A rightward bar (`data-dbt-off-chart-run="right"`) plans as an #}*/
    /*{# upright one in a frame turned a quarter turn, (x, y) -> (y, -x): its #}*/
    /*{# run climbs, its card's right edge is the top it turns past, its plot's #}*/
    /*{# right edge the floor its curl keeps clear of, and its rows alternate #}*/
    /*{# up and down as columns alternate left and right. #}*/
    function offChartPlan(svg, chartEl, only) {
        const els = only ? [only] : Array.prototype.slice.call(chartEl.querySelectorAll(OFF_CHART));
        const right = els.length > 0 && els[0].getAttribute('data-dbt-off-chart-run') === 'right';
        const bars = els.map(function (el) {
            const box = rootBox(svg, el);
            const ctm = el.getScreenCTM();
            const toRoot = (right ? ctm.a : ctm.d) / box.scale;
            /*{# The canvas outline knocked out of the bar's edges: the bar shows #}*/
            /*{# half of it narrower on each side, and its tear half of it deeper. #}*/
            const edge = parseFloat(el.getAttribute('data-dbt-off-chart-edge')) * toRoot;
            const length = parseFloat(el.getAttribute('data-dbt-off-chart')) * toRoot;
            const plot = parseFloat(el.getAttribute('data-dbt-off-chart-plot')) * toRoot;
            return right ? {
                el: el,
                cx: (box.top + box.bottom) / 2,
                width: box.bottom - box.top - edge,
                base: -box.left,
                cardTop: -box.right,
                plotTop: -box.left - plot,
                length: length,
                view: box.view,
            } : {
                el: el,
                cx: (box.left + box.right) / 2,
                width: box.right - box.left - edge,
                base: box.bottom,
                cardTop: box.top,
                plotTop: box.bottom - plot,
                length: length,
                view: box.view,
            };
        }).sort(function (a, b) { return a.cx - b.cx; });
        if (!bars.length) return [];
        const view = boardOnScreen(svg, bars[0].view);
        const bounds = right
            ? { left: view.y + OFF_CHART_CEILING, right: view.y + view.height - OFF_CHART_CEILING }
            : { left: view.x + OFF_CHART_CEILING, right: view.x + view.width - OFF_CHART_CEILING };
        let ceiling = right ? OFF_CHART_CEILING - view.x - view.width : view.y + OFF_CHART_CEILING;
        /*{# No ceiling at all: every bar runs straight. #}*/
        if (shownShare(chartEl) < OFF_CHART_CARD_SHOWN) ceiling = -Infinity;
        planCurls(bars, bounds, ceiling);
        if (right) {
            bars.forEach(function (bar) {
                bar.horizontal = true;
                bar.cy = bar.cx;
                bar.points = bar.points && bar.points.map(function (p) { return [-p[1], p[0]]; });
            });
        }
        return bars;
    }

    /*{# Sets each bar's `points`: straight where it fits under `ceiling`. #}*/
    /*{# Several curls share one radius where one fits them all, down to the #}*/
    /*{# packed radius. Otherwise each takes its own least curl. They pack #}*/
    /*{# tighter only if that curls bars the usual radius runs off the board, #}*/
    /*{# or keeps clear curls it would cross. #}*/
    function planCurls(bars, bounds, ceiling) {
        bars.forEach(function (bar, i) {
            bar.turn = bars.length === 1
                ? (bar.cx - bounds.left > bounds.right - bar.cx ? -1 : 1)
                : (i < bars.length / 2 ? -1 : 1);
        });
        const straight = function (bar) { return bar.length <= bar.base - ceiling; };
        bars.filter(straight).forEach(function (bar) {
            bar.points = [[bar.cx, bar.base], [bar.cx, bar.base - bar.length]];
        });
        const curling = bars.filter(function (bar) { return !straight(bar); })
            .sort(function (a, b) { return b.length - a.length; });
        if (curling.length > 1 && planShared(bars, curling, bounds, ceiling)) return;
        const each = function (narrowest) {
            return planEach(bars, straight, bounds, ceiling, narrowest);
        };
        const wide = each(OFF_CHART_MIN_RADIUS);
        if (curling.length < 2 || !(wide.offBoard || wide.crossed)) return;
        const packed = each(OFF_CHART_PACKED_RADIUS);
        if (packed.offBoard || (packed.crossed && !wide.offBoard)) each(OFF_CHART_MIN_RADIUS);
    }

    /*{# Each curl takes its own least curl, none tighter than `narrowest` #}*/
    /*{# bar widths. Says whether any had to cross another, or had no curl. #}*/
    function planEach(bars, straight, bounds, ceiling, narrowest) {
        const widest = (bounds.right - bounds.left) / 2;
        const placed = [];
        let offBoard = false;
        let crossed = false;
        /*{# Straight bars first, since they cannot move; then spirals, largest first. #}*/
        bars.slice().sort(function (a, b) {
            return (straight(b) - straight(a)) || (b.length - a.length);
        }).forEach(function (bar) {
            if (straight(bar)) {
                placed.push({ lane: lane(bar, bar.base - bar.length) });
                return;
            }
            const fit = function (top) {
                return CURL_FLOORS.reduce(function (found, floor) {
                    return found || fitCurl(bar, top, bounds, floor, widest, narrowest * bar.width);
                }, null);
            };
            for (let top = ceiling; top < bar.plotTop; top += 4) {
                const spiral = fit(top);
                if (!spiral) continue;
                const clear = placed.every(function (other) { return clearOf(spiral, other); });
                if (!clear) continue;
                placed.push(spiral);
                bar.points = spiral.points;
                return;
            }
            const spiral = fit(ceiling);
            if (!spiral) {
                offBoard = true;
                return;
            }
            crossed = true;
            placed.push(spiral);
            bar.points = spiral.points;
        });
        if (offBoard) {
            bars.forEach(function (bar) {
                bar.points = [[bar.cx, bar.base], [bar.cx, bar.base - bar.length]];
            });
        }
        return { offBoard: offBoard, crossed: crossed };
    }

    /*{# Fades every sibling of the chart and of each of its ancestors up to #}*/
    /*{# the root, except the root's background and the hover layer. #}*/
    function fadeAround(svg, chartEl, faded) {
        let node = chartEl;
        while (node && node !== svg) {
            const parent = node.parentNode;
            Array.prototype.forEach.call(parent.children, function (sibling) {
                if (sibling === node || sibling.classList.contains(OFF_CHART_LAYER)) return;
                if (parent === svg && sibling.tagName.toLowerCase() === 'rect') return;
                faded.push([sibling, sibling.style.opacity]);
                sibling.style.opacity = String(OFF_CHART_FADE);
            });
            node = parent;
        }
    }

    /*{# `only`: the one bar a `reveal: bar` chart draws at true length; #}*/
    /*{# null draws every torn bar of the chart (`reveal: chart`). #}*/
    function showOffChart(svg, state, chartEl, only) {
        if (state.offChart.chart === chartEl && state.offChart.only === only) return;
        clearOffChart(state);
        const layer = svg.querySelector('.' + OFF_CHART_LAYER);
        if (!layer || !chartEl.querySelector(OFF_CHART)) return;
        const units = layer.querySelectorAll('.dbt-off-chart-unit');
        const canvas = chartEl.getAttribute('data-dbt-chart-canvas');
        const plan = offChartPlan(svg, chartEl, only);
        plan.forEach(function (bar, i) {
            if (!bar.points) return;
            paintUnit(svg, chartEl, units[i], bar, canvas, bar.el.getAttribute('fill'));
            state.offChart.shown.push(units[i]);
            state.offChart.spirals.push([bar.el, units[i].children[1], units[i]]);
        });
        const copies = layer.querySelector('.dbt-off-chart-content');
        copies.querySelectorAll('use').forEach(function (use) {
            const node = svg.querySelector(use.getAttribute('href'));
            if (!node || !chartEl.contains(node)) return;
            use.setAttribute('transform', frameOf(svg, node));
            use.removeAttribute('display');
            state.offChart.shown.push(use);
        });
        copies.removeAttribute('display');
        state.offChart.shown.push(copies);
        fadeAround(svg, chartEl, state.offChart.faded);
        state.offChart.chart = chartEl;
        state.offChart.only = only;
        state.offChart.svg = svg;
        state.offChart.plan = plan;
    }

    function pathData(points) {
        return 'M' + points.map(function (p) { return p[0].toFixed(2) + ',' + p[1].toFixed(2); }).join('L');
    }

    /*{# One bar drawn whole along its plan, on its halo, its label copied on #}*/
    /*{# top. The halo starts a little above the base: an end on the bar's #}*/
    /*{# own end shows through its antialiased edge as a seam. #}*/
    function paintUnit(svg, chartEl, unit, bar, canvas, ink) {
        const [halo, path, use] = unit.children;
        const points = bar.points;
        const [from, to] = points;
        const run = Math.hypot(to[0] - from[0], to[1] - from[1]);
        const t = Math.min(2 * OFF_CHART_HALO, run / 2) / run;
        const haloPoints = [[from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t]].concat(points.slice(1));
        [[halo, canvas, bar.width + 2 * OFF_CHART_HALO, haloPoints], [path, ink, bar.width, points]].forEach(function (paint) {
            if (!paint[1]) return;
            paint[0].setAttribute('d', pathData(paint[3]));
            paint[0].setAttribute('stroke', paint[1]);
            paint[0].setAttribute('stroke-width', paint[2].toFixed(2));
        });
        const label = Array.prototype.find.call(chartEl.querySelectorAll(OFF_CHART_LABEL), function (el) {
            const box = rootBox(svg, el);
            return bar.horizontal
                ? Math.abs((box.top + box.bottom) / 2 - bar.cy) <= bar.width / 2
                : Math.abs((box.left + box.right) / 2 - bar.cx) <= bar.width / 2;
        });
        if (label) {
            use.setAttribute('href', '#' + label.id);
            use.setAttribute('transform', frameOf(svg, label));
            use.removeAttribute('display');
        } else {
            use.setAttribute('display', 'none');
        }
        unit.removeAttribute('display');
    }

    /*{# The hovered outlier's unit, drawn again over the lifted content. #}*/
    function showFront(state, target) {
        const svg = state.offChart.svg;
        const chartEl = state.offChart.chart;
        const bar = state.offChart.plan.find(function (b) { return b.el === target; });
        if (!bar || !bar.points) return;
        paintUnit(svg, chartEl, svg.querySelector('.dbt-off-chart-front'), bar, chartEl.getAttribute('data-dbt-chart-canvas'), target.getAttribute('fill'));
    }

    function clearOffChart(state) {
        if (state.offChart.chart) {
            state.offChart.svg.querySelector('.dbt-off-chart-front').setAttribute('display', 'none');
        }
        state.offChart.shown.forEach(function (path) { path.setAttribute('display', 'none'); });
        state.offChart.faded.forEach(function (entry) {
            if (entry[1]) entry[0].style.opacity = entry[1];
            else entry[0].style.removeProperty('opacity');
        });
        state.offChart = { chart: null, only: null, shown: [], faded: [], spirals: [], target: null };
    }

    /*{# A spiral wears its bar's current paint, so it recedes with it. A #}*/
    /*{# hovered outlier's unit moves to the front slot, over the lifted #}*/
    /*{# content; every other unit stays where it is. #}*/
    function syncOffChart(state, hovered) {
        const chartEl = state.offChart.chart;
        if (!chartEl) return;
        state.offChart.spirals.forEach(function (entry) {
            const paint = entry[0].style.getPropertyValue('fill') || entry[0].getAttribute('fill');
            if (entry[1].getAttribute('stroke') !== paint) entry[1].setAttribute('stroke', paint);
        });
        const target = hovered && hovered.matches(OFF_CHART) && chartEl.contains(hovered) ? hovered : null;
        if (target === state.offChart.target) return;
        state.offChart.target = target;
        state.offChart.spirals.forEach(function (entry) {
            if (target && entry[0] === target) entry[2].setAttribute('display', 'none');
            else entry[2].removeAttribute('display');
        });
        if (target) showFront(state, target);
        else state.offChart.svg.querySelector('.dbt-off-chart-front').setAttribute('display', 'none');
    }

    /*{# Bound once, at the board root: each chart is a nested standalone <svg> #}*/
    /*{# whose events bubble up to it. #}*/
    function initializeSvg(svg) {
        if (!svg.matches('[data-dbt-tooltip-style]') || svg.dataset.dbtHoverInitialized === 'true') {
            return;
        }

        svg.dataset.dbtHoverInitialized = 'true';
        useBoard(svg);
        const state = ensureState();
        mountOffChart(svg);
        const offChart = { offChart: { chart: null, only: null, shown: [], faded: [], spirals: [], target: null } };
        offChartStates.set(svg, offChart);
        const on = function (type, handler) {
            svg.addEventListener(type, function (event) {
                useBoard(svg);
                handler(event);
            });
        };

        const track = function (event) {
            const target = event.target;
            /*{# The toolbar's buttons own their own popovers; the snap below #}*/
            /*{# would otherwise hand the cursor to a mark within radius. #}*/
            if (target && target.closest && target.closest('.dbt-chart-toolbar')) {
                if (state.activeMark || state.emphasis.preview) hideTooltip(state);
                return;
            }
            /*{# A "+N more" entry, ahead of every mark: the last x's card, or its list. #}*/
            const more = target && target.closest ? target.closest('[data-dbt-more-series]') : null;
            if (more) {
                const last = lastXMark(more);
                if (last && svg.contains(last)) {
                    if (state.emphasis.preview) hideTooltip(state);
                    if (state.activeMark !== last || state.tooltip.style.display === 'none') showTooltip(state, last, event, svg);
                    else positionTooltip(state, event.clientX, event.clientY);
                    return;
                }
                if (state.activeMark !== more && (state.activeMark || state.emphasis.preview)) hideTooltip(state);
                showMoreSeries(state, more, event);
                return;
            }
            const handle = target && target.closest
                ? seriesHandleAt(target, event.clientX, event.clientY)
                : null;
            if (handle && previewSeries(state, handle)) return;
            if (state.emphasis.preview) hideTooltip(state);
            const labeledTarget = target && target.closest
                ? event.target.closest('[aria-label]')
                : null;
            /*{# A label stands for its mark: crossing onto it changes nothing. #}*/
            const ownLabel = target && target.closest ? target.closest('[data-dbt-category]') : null;
            let mark = (ownLabel && ownerMarkOf(ownLabel))
                || (labeledTarget && isDataMark(labeledTarget) ? labeledTarget : null);

            /*{# A point map's dot answers near it as under it: one with a datum as its mark does, one #}*/
            /*{# without only ringed. #}*/
            const mapped = target && target.closest ? target.closest('.dbt-chart[data-chart-type="point_map"]') : null;
            if (!mark && mapped) {
                const dot = nearestDot(mapped, event.clientX, event.clientY);
                if (dot && isDataMark(dot)) mark = dot;
                else if (dot) {
                    if (state.activeMark !== dot) showDot(state, dot);
                    return;
                }
            }

            /*{# Area paths are aria-hidden because one path represents every #}*/
            /*{# datum; their labeled point siblings carry the correct values. #}*/
            /*{# Layered marks can have the same visible-mark/labeled-sibling split. #}*/
            /*{# Only an area or line reads its datum by x: another unlabeled mark #}*/
            /*{# (a horizontal bar's baseline rule) sits on the datum it belongs to. #}*/
            if (!mark && target && target.closest && target.closest(MARK_GROUP_SELECTOR)) {
                const chart = target.closest('.dbt-chart');
                if (chart) {
                    mark = target.closest('.mark-area, .mark-line')
                        ? markAtCursorX(panelScope(target, chart), event.clientX, event.clientY)
                        : nearestDataMark(chart, event.clientX, event.clientY);
                    /*{# A wedge answers only on itself: a ring's center text stands in its hole. #}*/
                    if (mark && mark.getAttribute('data-dct-role') === 'arc' && !nearWedge(mark, event.clientX, event.clientY)) mark = null;
                }
            }

            /*{# An annotation rule, its label, circle or key entry. It answers only #}*/
            /*{# where no datum does: its hit lines sit under the marks, and the #}*/
            /*{# proximity snap below never takes the cursor off a rule. #}*/
            const ruleTarget = !mark && target && target.closest && target.closest('[data-dbt-annotation-rule]')
                ? ruleAt(event.clientX, event.clientY)
                : null;
            if (ruleTarget && svg.contains(ruleTarget)) {
                if (state.activeMark !== ruleTarget || state.tooltip.style.display === 'none') {
                    showRuleTooltip(state, ruleTarget, event, svg);
                } else {
                    positionTooltip(state, event.clientX, event.clientY);
                }
                return;
            }

            if (!mark && target && target.closest) {
                const chart = target.closest('.dbt-chart');
                if (chart && inConnectedPlot(chart, event.clientX, event.clientY)) {
                    const panel = panelAtPoint(chart, event.clientX, event.clientY);
                    if (panel) mark = markAtCursorX(panel, event.clientX, event.clientY);
                }
            }

            /*{# Cursor inside the chart but on no mark at all -- the gap between #}*/
            /*{# scatter points, the gap between two bars, or beside a line whose #}*/
            /*{# datum target the page scale has shrunk below a comfortable #}*/
            /*{# target. Without this a drag along a bar chart drops the tooltip #}*/
            /*{# in every gap and picks it back up on the next bar, which reads #}*/
            /*{# as flicker rather than as tracking. Bounded, so a mark still #}*/
            /*{# cannot claim the cursor from across the plot. The unbounded branch #}*/
            /*{# above keeps its own behavior: there the cursor IS on a datum #}*/
            /*{# (an area fill) and is only looking for that datum's labeled #}*/
            /*{# sibling, which can legitimately sit far away. #}*/
            /*{#                                                                  #}*/
            /*{# Chart furniture (a legend, a title) never holds a snappable #}*/
            /*{# mark, so skip the sweep entirely rather than pay for it -- a #}*/
            /*{# cheap exit, not a substitute for the panel/radius scoping below. #}*/
            if (!mark && target && target.closest
                && !target.closest('.role-legend') && !target.closest('.role-title')) {
                const chart = target.closest('.dbt-chart');
                if (chart) {
                    /*{# Scoped to the cursor's own panel -- see panelAtPoint(). A #}*/
                    /*{# small-multiples facet packs every panel's marks under one #}*/
                    /*{# shared `.role-scope.cell`, so an unscoped search here would #}*/
                    /*{# snap the cursor into a neighboring panel's mark whenever it #}*/
                    /*{# is within radius, even from the gutter between panels. #}*/
                    const panel = panelAtPoint(chart, event.clientX, event.clientY);
                    if (panel) {
                        mark = markOfLabelAt(panel, event.clientX, event.clientY)
                            || nearestDataMark(panel, event.clientX, event.clientY, HOVER_SNAP_RADIUS_PX, function (el) {
                                return isSnappableMark(el) && (el.getAttribute('data-dct-role') !== 'arc' || nearWedge(el, event.clientX, event.clientY));
                            })
                            || barBetween(panel, event.clientX, event.clientY);
                    }
                }
            }

            if (!mark || !svg.contains(mark)) {
                if (state.activeMark) {
                    hideTooltip(state);
                }
                return;
            }

            if (state.activeMark !== mark || state.tooltip.style.display === 'none') {
                showTooltip(state, mark, event, svg);
            } else {
                positionTooltip(state, event.clientX, event.clientY);
            }
        };

        on('mousemove', function (event) {
            if (!state.pinned) track(event);
        });

        on('mouseleave', function () {
            if (!state.pinned) hideTooltip(state);
        });

        on('mouseover', function (event) {
            const chartEl = event.target && event.target.closest && event.target.closest('.dbt-chart');
            const torn = chartEl && chartEl.querySelector(OFF_CHART);
            /*{# `reveal: bar` draws only the hovered torn bar; `chart` draws all. #}*/
            const only = torn && torn.getAttribute('data-dbt-off-chart-reveal') === 'bar'
                ? event.target.closest(OFF_CHART)
                : null;
            if (torn && (only || torn.getAttribute('data-dbt-off-chart-reveal') !== 'bar')) showOffChart(svg, offChart, chartEl, only);
            else clearOffChart(offChart);
        });

        on('mouseleave', function () {
            clearOffChart(offChart);
        });

        on('mousemove', function () {
            syncOffChart(offChart, state.activeMark);
        });

        on('mousemove', function (event) {
            const chartEl = event.target && event.target.closest && event.target.closest('.dbt-chart');
            if (!chartEl || !window.dbtControls || !chartEl.querySelector(HIDING_ITEM)) return;
            if (hidingItemAt(event.target, event.clientX, event.clientY)) chartEl.style.cursor = 'pointer';
            else chartEl.style.removeProperty('cursor');
        });

        on('click', function (event) {
            if (event.defaultPrevented || event.button !== 0 || !window.dbtControls) return;
            const hit = hidingItemAt(event.target, event.clientX, event.clientY);
            if (!hit) return;
            event.preventDefault();
            clickHidingItem(state, hit.item);
        });

        /*{# Pinning is the lowest-priority click: it waits until every other #}*/
        /*{# handler has run, and a click one of them claimed (preventDefault), #}*/
        /*{# a click on a control or link, or one ending a text selection only #}*/
        /*{# lets a pinned card go. #}*/
        on('click', function (event) {
            if (event.button !== 0) return;
            const target = event.target;
            const control = target && target.closest && target.closest(CLICK_CONTROLS);
            const selection = window.getSelection();
            const selecting = selection !== null && !selection.isCollapsed;
            setTimeout(function () {
                const held = state.pinned ? state.activeMark : null;
                hideTooltip(state);
                if (event.defaultPrevented || control || selecting) return;
                track(event);
                if (!state.activeMark) return;
                if (state.activeMark === held) hideTooltip(state);
                else {
                    pinTooltip(state);
                    focusPinnedSeries(state);
                }
            }, 0);
        });

        on('dblclick', function () {
            if (state.pinned) hideTooltip(state);
        });

        on('keydown', function (event) {
            if (event.repeat || (event.key !== 'Enter' && event.key !== ' ') || !window.dbtControls) return;
            const item = event.target && event.target.closest && event.target.closest(HIDING_ITEM);
            if (!item || !svg.contains(item)) return;
            event.preventDefault();
            clickHidingItem(state, item);
        });
    }

    /*{# ---------------------------------------------------------------- #}*/
    /*{# Chart toolbar. One <g role="toolbar"> per chart at the top-right of #}*/
    /*{# its inner box, so every host puts chart actions in the same corner. #}*/
    /*{# A host fills it through registerChartButton, by slot: info (the #}*/
    /*{# chart's notes; pinned when the chart carries data-chart-notes), #}*/
    /*{# filter (pinned when filters apply to the chart), share (the host's). #}*/
    /*{# A pinned button shows without hover; the rest show on chart hover or #}*/
    /*{# keyboard focus. No registered buttons, no toolbar. Drawn in chart #}*/
    /*{# user space, so it scales with the board and is never re-measured. #}*/
    const CHART_TOOLBAR_SLOTS = ['info', 'filter', 'share'];
    /*{# Glyph and hit target over the tooltip font size. The glyph ends at the #}*/
    /*{# inner box's right edge and rises into the card's top padding, clear of #}*/
    /*{# a title that runs to the same edge; the hit target overhangs it by the #}*/
    /*{# same margin on every side. #}*/
    const TOOLBAR_BUTTON_FONT_RATIO = 1.6;
    const TOOLBAR_ICON_FONT_RATIO = 0.9;
    const TOOLBAR_GAP_FONT_RATIO = 1 / 3;
    const chartButtons = {};

    /*{# button: { id, label(chart) -> string, icon(size, chart) -> <svg>, #}*/
    /*{# applies(chart) -> boolean (optional: false draws none on that chart), #}*/
    /*{# pinned(chart) -> boolean (optional), onActivate(chart, buttonEl, event) }. #}*/
    /*{# Registration after a board mounted adds the button to its toolbars, #}*/
    /*{# so the order the runtime bundle and a host script load in is free. #}*/
    function registerChartButton(button) {
        if (CHART_TOOLBAR_SLOTS.indexOf(button.id) === -1) {
            throw new Error('unknown chart toolbar slot "' + button.id + '"; slots: ' + CHART_TOOLBAR_SLOTS.join(', '));
        }
        if (chartButtons[button.id]) throw new Error('chart toolbar slot "' + button.id + '" is already registered');
        chartButtons[button.id] = button;
        document.querySelectorAll('svg[data-dbt-hover-initialized="true"]').forEach(mountToolbars);
    }

    function buildChartButton(chart, button, size, iconSize) {
        const g = svgNode('g', {
            class: 'dbt-chart-button', 'data-chart-button': button.id,
            role: 'button', tabindex: '0', 'aria-label': button.label(chart), 'aria-expanded': 'false',
        });
        g.appendChild(svgNode('rect', { width: size, height: size, rx: size / 6, fill: 'transparent' }));
        const icon = button.icon(iconSize, chart);
        icon.setAttribute('x', (size - iconSize) / 2);
        icon.setAttribute('y', (size - iconSize) / 2);
        icon.setAttribute('width', iconSize);
        icon.setAttribute('height', iconSize);
        icon.setAttribute('aria-hidden', 'true');
        g.appendChild(icon);
        if (button.pinned && button.pinned(chart)) g.setAttribute('data-pinned', '');
        /*{# The gesture stays here: a host's board click means selection. #}*/
        const activate = function (event) {
            event.preventDefault();
            event.stopPropagation();
            button.onActivate(chart, g, event);
        };
        g.addEventListener('click', activate);
        g.addEventListener('keydown', function (event) {
            if (event.repeat) return;
            if (event.key === 'Enter' || event.key === ' ') activate(event);
        });
        return g;
    }

    function layoutToolbar(chart, toolbar, size, iconSize, gap) {
        const inner = chart.querySelector('.dbt-box-inner');
        const items = toolbar.querySelectorAll('[data-chart-button]');
        items.forEach(function (item, i) { item.setAttribute('transform', 'translate(' + i * (size + gap) + ',0)'); });
        const width = items.length * size + (items.length - 1) * gap;
        const overhang = (size - iconSize) / 2;
        const x = parseFloat(inner.getAttribute('x')) + parseFloat(inner.getAttribute('width')) - width + overhang;
        const top = parseFloat(chart.querySelector('.dbt-box-outer').getAttribute('y'));
        const y = Math.max(top, parseFloat(inner.getAttribute('y')) - iconSize) - overhang;
        toolbar.setAttribute('transform', 'translate(' + x + ',' + y + ')');
    }

    /*{# Idempotent per chart and per slot: a re-mount over an unchanged board #}*/
    /*{# adds nothing, a late registration adds only its own button. #}*/
    function mountToolbars(svg) {
        const slots = CHART_TOOLBAR_SLOTS.filter(function (id) { return chartButtons[id]; });
        if (!slots.length || !svg.matches('[data-dbt-tooltip-style]')) return;
        useBoard(svg);
        const ts = active.tooltipStyle;
        const size = ts.font.size * TOOLBAR_BUTTON_FONT_RATIO;
        const iconSize = ts.font.size * TOOLBAR_ICON_FONT_RATIO;
        svg.querySelectorAll('.dbt-chart').forEach(function (chart) {
            const applying = slots.filter(function (id) {
                return !chartButtons[id].applies || chartButtons[id].applies(chart);
            });
            if (!applying.length) return;
            let toolbar = chart.querySelector(':scope > .dbt-chart-toolbar');
            if (!toolbar) {
                toolbar = svgNode('g', { class: 'dbt-chart-toolbar', role: 'toolbar', 'aria-label': chart.getAttribute('data-chart-title') });
                toolbar.style.setProperty('--dbt-toolbar-ink', ts.label.font.color);
                toolbar.style.setProperty('--dbt-toolbar-bg', ts.background);
                chart.appendChild(toolbar);
            }
            const present = function (id) { return toolbar.querySelector('[data-chart-button="' + id + '"]'); };
            let changed = false;
            applying.forEach(function (id, i) {
                if (present(id)) return;
                const next = applying.slice(i + 1).map(present).filter(Boolean)[0] || null;
                toolbar.insertBefore(buildChartButton(chart, chartButtons[id], size, iconSize), next);
                changed = true;
            });
            if (changed) layoutToolbar(chart, toolbar, size, iconSize, ts.font.size * TOOLBAR_GAP_FONT_RATIO);
        });
    }

    /*{# Hosts that swap boards in place hand the new one here (the controls #}*/
    /*{# runtime's mount() does); a page that loads once binds on ready. #}*/
    /*{# A host that serializes a live board (an SVG download, a PNG copy) #}*/
    /*{# takes picture(): a copy without the runtime's chrome, so the export #}*/
    /*{# stays the picture the render produced. A runtime that keeps part of #}*/
    /*{# the board out of the document (the table runtime's off-page rows) #}*/
    /*{# adds a step that puts it back into the copy. #}*/
    const pictureSteps = [];
    const runtime = window.dbtChartHover = {
        registerChartButton: registerChartButton,
        picture: function (svg) {
            /*{# No hover state means no preview to clear; building one would #}*/
            /*{# need tooltip styles an embed host may not ship. #}*/
            if (window.__dbtChartsChartHoverState) clearHoverEmphasis(window.__dbtChartsChartHoverState);
            if (offChartStates.has(svg)) clearOffChart(offChartStates.get(svg));
            const copy = svg.cloneNode(true);
            copy.querySelectorAll('.dbt-chart-toolbar').forEach(function (el) { el.remove(); });
            copy.querySelectorAll('.' + OFF_CHART_LAYER).forEach(function (el) { el.remove(); });
            copy.querySelectorAll('.dbt-chart').forEach(function (chart) { chart.style.removeProperty('cursor'); });
            copy.querySelectorAll('[' + ARMED + ']').forEach(disarmHidingItem);
            pictureSteps.forEach(function (step) { step(svg, copy); });
            return copy;
        },
        addPictureStep: function (step) { pictureSteps.push(step); },
        mount: function (root) {
            markIndexes = new WeakMap();
            connectedCharts = new WeakMap();
            singleSeriesCharts = new WeakMap();
            const scope = root || document;
            const boards = scope.matches && scope.matches('svg') ? [scope] : [];
            scope.querySelectorAll('svg').forEach(function (svg) { boards.push(svg); });
            boards.forEach(function (svg) {
                initializeSvg(svg);
                mountToolbars(svg);
                armHidingItems(svg);
            });
        }
    };

    if (document.readyState === 'loading') {
        document.addEventListener('DOMContentLoaded', function () { window.dbtChartHover.mount(); }, { once: true });
    } else {
        window.dbtChartHover.mount();
    }

    /*{# A page that inserts boards after load (a poll that swaps HTML in, a #}*/
    /*{# client-side router) needs no call to mount(): added boards are found #}*/
    /*{# here. Only a board root is worth a scan -- the tooltip and toolbars #}*/
    /*{# this runtime inserts carry svgs of their own. A runtime replaced on #}*/
    /*{# window stops watching. #}*/
    const page = window;
    const watcher = new MutationObserver(function (records) {
        if (page.dbtChartHover !== runtime) {
            watcher.disconnect();
            return;
        }
        records.forEach(function (record) {
            record.addedNodes.forEach(function (node) {
                if (node.nodeType === 1 && (node.matches('[data-dbt-tooltip-style]') || node.querySelector('[data-dbt-tooltip-style]'))) {
                    runtime.mount(node);
                }
            });
        });
    });
    watcher.observe(document.documentElement, { childList: true, subtree: true });
})();
