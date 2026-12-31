/*{# The one reveal card: plain text a board holds but does not paint. It serves
   a table cell the engine cut to its column (the whole text on the cell as
   `data-dbt-full`), a column header's description, and a chart's `notes:`
   behind the info button of its toolbar. Hovering (or focusing) the anchor
   shows the card under it; the pointer can move onto the card, which then
   offers "Open", and a click pins it in place as a popover whose text can be
   selected and copied. Escape, a click outside or its close button dismisses
   it. The card is page chrome, outside the board, so no click on a cell
   changes meaning. Bound once on the document, so it serves every board on
   the page, a re-rendered one included. #}*/
(function() {
    if (window.dbtRevealCard) return;

    /*{# How long the card waits for the pointer to cross from its anchor to it. #}*/
    var LEAVE_GRACE_MS = 100;
    var GAP = 4;
    var INFO_BUTTON = '[data-chart-button="info"]';
    /*{# The anchors that are buttons: they pin, take focus back and carry a name. #}*/
    var CONTROL = '[data-dbt-column-info], ' + INFO_BUTTON;

    var card = null;
    var text = null;
    var name = null;
    var open = null;
    var anchorEl = null;
    var pinned = false;
    /*{# Shown by focus: the pointer leaving does not take it away. Focus handed #}*/
    /*{# back to a closed button does not count. #}*/
    var heldByFocus = false;
    var hideTimer = null;

    /*{# A cell in a linked row is inert to the pointer so a click reaches the #}*/
    /*{# row band; the band sits in the same row group, so the cell under the #}*/
    /*{# pointer is found by its box. #}*/
    function anchorAt(event) {
        var target = event.target;
        if (!(target instanceof Element)) return null;
        var control = target.closest(CONTROL);
        if (control) return control;
        var direct = target.closest('text[data-dbt-full]');
        if (direct) return direct;
        var row = target.closest('.dbt-table-row');
        if (!row) return null;
        var cells = row.querySelectorAll('text[data-dbt-full]');
        for (var i = 0; i < cells.length; i++) {
            var box = cells[i].getBoundingClientRect();
            if (event.clientX >= box.left && event.clientX <= box.right
                && event.clientY >= box.top && event.clientY <= box.bottom) {
                return cells[i];
            }
        }
        return null;
    }

    function ensureCard() {
        if (card && card.isConnected) return card;
        card = document.createElement('div');
        card.className = 'dbt-reveal-card';
        card.setAttribute('role', 'tooltip');
        card.id = 'dbt-reveal-card';
        name = document.createElement('div');
        name.className = 'dbt-reveal-card-name';
        text = document.createElement('div');
        text.className = 'dbt-reveal-card-text';
        open = document.createElement('span');
        open.className = 'dbt-reveal-card-open';
        open.setAttribute('aria-hidden', 'true');
        open.textContent = 'Open';
        var close = document.createElement('button');
        close.type = 'button';
        close.className = 'dbt-reveal-card-close';
        close.setAttribute('aria-label', 'Close');
        close.textContent = '×';
        close.addEventListener('click', function(event) {
            event.stopPropagation();
            if (anchorEl.matches(CONTROL)) anchorEl.focus();
            hide();
        });
        card.appendChild(name);
        card.appendChild(text);
        card.appendChild(open);
        card.appendChild(close);
        card.addEventListener('mouseenter', function() {
            cancelHide();
            if (pinned) return;
            /*{# Restart the hint's fade on every entry. #}*/
            card.classList.remove('dbt-reveal-card-hot');
            void card.offsetWidth;
            card.classList.add('dbt-reveal-card-hot');
        });
        card.addEventListener('mouseleave', pointerLeft);
        card.addEventListener('click', function() {
            if (!pinned) pin();
        });
        document.body.appendChild(card);
        return card;
    }

    /*{# The card takes the theme of the board it reveals, read off the board #}*/
    /*{# root the hover runtime reads too (data-dbt-tooltip-style), so it #}*/
    /*{# matches the board's chart tooltips; boards on one page may differ. #}*/
    function applyTheme(el, cell) {
        var root = cell.closest('[data-dbt-tooltip-style]');
        if (!root) throw new Error('reveal card: anchor outside a board root');
        var ts = JSON.parse(root.getAttribute('data-dbt-tooltip-style'));
        var pad = ts.padding;
        var vars = {
            '--dbt-tip-bg': ts.background,
            '--dbt-tip-fg': ts.value.font.color,
            '--dbt-tip-font': root.getAttribute('data-dbt-font-family'),
            '--dbt-tip-size': ts.font.size + 'px',
            '--dbt-tip-line': String(ts.lineHeight),
            '--dbt-tip-pad': pad.top + 'px ' + pad.right + 'px ' + pad.bottom + 'px ' + pad.left + 'px',
            '--dbt-tip-border': ts.border.width + 'px solid ' + ts.border.color,
            '--dbt-tip-radius': ts.border.radius + 'px',
            '--dbt-tip-shadow': ts.shadow.visible ? '0 10px 25px rgba(15, 23, 42, 0.25)' : 'none',
        };
        for (var name in vars) el.style.setProperty(name, vars[name]);
        /*{# Notes are prose at the chart tooltip's width; a cut value keeps the card's own wider cap. #}*/
        if (cell.matches(INFO_BUTTON)) el.style.setProperty('--dbt-tip-max-width', ts.maxWidth + 'px');
        else el.style.removeProperty('--dbt-tip-max-width');
    }

    /*{# What a control's card defines: its column, or its chart when the chart has a title to read. #}*/
    function nameOf(el) {
        if (el.matches(INFO_BUTTON)) {
            var chart = el.closest('.dbt-chart');
            return titled(chart) ? chart.getAttribute('data-chart-title') : '';
        }
        return el.getAttribute('data-dbt-column-name') ?? '';
    }

    function textOf(el) {
        /*{# A YAML block scalar ends in a newline the card would draw as a blank line. #}*/
        if (el.matches(INFO_BUTTON)) return el.closest('.dbt-chart').getAttribute('data-chart-notes').trim();
        return el.getAttribute('data-dbt-full') ?? el.getAttribute('data-dbt-column-description');
    }

    function show(anchor) {
        var el = ensureCard();
        applyTheme(el, anchor);
        if (anchorEl && anchorEl !== anchor) release();
        anchorEl = anchor;
        heldByFocus = false;
        cancelHide();
        text.textContent = textOf(anchor);
        /*{# A definition is headed by what it defines, and its control is what pins it. #}*/
        name.textContent = nameOf(anchor);
        name.hidden = !name.textContent;
        open.hidden = anchor.matches(CONTROL);
        anchor.setAttribute('aria-describedby', el.id);
        if (anchor.matches(CONTROL)) anchor.setAttribute('aria-expanded', 'true');
        el.setAttribute('aria-label', anchor.matches(CONTROL) ? anchor.getAttribute('aria-label') : 'Full cell value');
        el.classList.remove('dbt-reveal-card-hot');
        el.style.display = 'block';
        el.style.left = '0px';
        el.style.top = '0px';
        var rect = anchor.getBoundingClientRect();
        /*{# A column definition opens above its mark, clear of the column; a cut #}*/
        /*{# value opens below its cell. A chart's notes open below the button, #}*/
        /*{# hung back over their own chart, clear of its neighbors. Each flips #}*/
        /*{# only when it has no room. #}*/
        var width = el.getBoundingClientRect().width;
        var left = anchor.matches(INFO_BUTTON) ? rect.right - width : rect.left;
        el.style.left = Math.max(GAP, Math.min(left, window.innerWidth - width - GAP)) + 'px';
        /*{# Measured where it will sit: near the viewport's edge the text wraps taller. #}*/
        var box = el.getBoundingClientRect();
        var above = rect.top - GAP - box.height;
        var below = rect.bottom + GAP;
        var top = anchor.hasAttribute('data-dbt-column-info')
            ? (above >= GAP ? above : below)
            : (below + box.height > window.innerHeight ? above : below);
        el.style.top = Math.max(GAP, top) + 'px';
    }

    /*{# An untitled chart is named by its id (or an inline chart's "@" path), which #}*/
    /*{# is no name to read out; a drawn title or label stamp says it has one. #}*/
    function titled(chart) {
        var title = chart.getAttribute('data-chart-title');
        return title.charAt(0) !== '@' && (title !== chart.getAttribute('data-chart-id')
            || !!chart.querySelector('[data-authored-kind="title"], [data-authored-kind="label"]'));
    }

    function release() {
        anchorEl.removeAttribute('aria-describedby');
        if (anchorEl.matches(CONTROL)) anchorEl.setAttribute('aria-expanded', 'false');
    }

    function pin() {
        pinned = true;
        card.classList.remove('dbt-reveal-card-hot');
        card.classList.add('dbt-reveal-card-pinned');
        card.setAttribute('role', 'dialog');
    }

    function hide() {
        cancelHide();
        if (!card) return;
        pinned = false;
        if (anchorEl) release();
        anchorEl = null;
        card.style.display = 'none';
        card.classList.remove('dbt-reveal-card-pinned', 'dbt-reveal-card-hot');
        card.setAttribute('role', 'tooltip');
    }

    /*{# A control's click: pin its card, or put it away when already pinned. #}*/
    function toggle(control) {
        if (anchorEl === control && pinned) hide();
        else { show(control); pin(); }
    }

    function cancelHide() {
        clearTimeout(hideTimer);
        hideTimer = null;
    }

    /*{# The grace runs from the moment the pointer leaves; moving on does not #}*/
    /*{# restart it. #}*/
    function pointerLeft() {
        if (anchorEl && !pinned && !heldByFocus && hideTimer === null) hideTimer = setTimeout(hide, LEAVE_GRACE_MS);
    }

    document.addEventListener('mousemove', function(event) {
        if (pinned || (card && card.contains(event.target))) return;
        var found = anchorAt(event);
        if (!found) pointerLeft();
        else if (found !== anchorEl) show(found);
        else cancelHide();
    });
    /*{# Out of the window there is no more mousemove to notice it. #}*/
    document.addEventListener('mouseout', function(event) {
        if (!event.relatedTarget) pointerLeft();
    });
    document.addEventListener('focusin', function(event) {
        if (!pinned && event.target instanceof Element && event.target.matches(CONTROL)) {
            show(event.target);
            heldByFocus = true;
        }
    });
    document.addEventListener('focusout', function(event) {
        if (!pinned && anchorEl === event.target && !(card.contains(event.relatedTarget))) hide();
    });
    document.addEventListener('mousedown', function(event) {
        if (pinned && !card.contains(event.target) && !anchorEl.contains(event.target)) hide();
    }, true);
    document.addEventListener('keydown', function(event) {
        if (event.key === 'Escape' && anchorEl) {
            /*{# A card only hovered leaves the key to the rest of the page. #}*/
            if (pinned || card.contains(document.activeElement) || anchorEl === document.activeElement) {
                event.preventDefault();
                event.stopPropagation();
            }
            if (anchorEl.matches(CONTROL) && card.contains(document.activeElement)) anchorEl.focus();
            hide();
        }
    }, true);
    /*{# The card is fixed to the viewport, so it leaves with its anchor on a #}*/
    /*{# scroll; scrolling inside the card itself keeps it. #}*/
    document.addEventListener('scroll', function(event) {
        if (anchorEl && !(event.target instanceof Node && card.contains(event.target))) hide();
    }, true);

    // Source Serif 4's lowercase i at weight 600 (SIL OFL 1.1), outlined so the
    // mark needs no loaded font: height 1, centered on the origin.
    var INFO_I = 'M-0.176 0.5V0.428L-0.031 0.414H0.04L0.184 0.428V0.5ZM-0.082 0.5Q-0.081 0.459 -0.081 0.409Q-0.081 0.359 -0.08 0.306Q-0.08 0.253 -0.08 0.208V0.138Q-0.08 0.088 -0.08 0.048Q-0.081 0.007 -0.082 -0.036L-0.184 -0.041V-0.107L0.049 -0.181L0.093 -0.174L0.09 0.003V0.208Q0.09 0.253 0.091 0.306Q0.091 0.359 0.091 0.409Q0.091 0.459 0.093 0.5ZM0.001 -0.299Q-0.043 -0.299 -0.073 -0.328Q-0.102 -0.356 -0.102 -0.4Q-0.102 -0.442 -0.073 -0.471Q-0.043 -0.5 0.001 -0.5Q0.046 -0.5 0.076 -0.471Q0.106 -0.442 0.106 -0.4Q0.106 -0.357 0.076 -0.328Q0.046 -0.299 0.001 -0.299Z';

    // Draws into a box `size` on a side; `.dbt-info-mark` styles the states.
    function infoGlyph(size) {
        var ns = 'http://www.w3.org/2000/svg';
        var stroke = Math.max(0.7, size * 0.08);
        function part(tag, name, attrs) {
            var el = document.createElementNS(ns, tag);
            el.setAttribute('class', name);
            el.setAttribute('aria-hidden', 'true');
            for (var key in attrs) el.setAttribute(key, attrs[key]);
            return el;
        }
        var center = { cx: size / 2, cy: size / 2 };
        return [
            part('circle', 'dbt-info-ring', Object.assign({ r: (size - stroke) / 2, 'stroke-width': stroke }, center)),
            part('path', 'dbt-info-i', { d: INFO_I, transform: 'translate(' + size / 2 + ',' + size / 2 + ') scale(' + size * 0.6 + ')' }),
            part('circle', 'dbt-info-focus', Object.assign({ r: size / 2 + 1.5 }, center)),
        ];
    }

    function themeMark(mark, from) {
        var root = from.closest('[data-dbt-tooltip-style]');
        if (!root) throw new Error('info mark outside a board root');
        mark.style.setProperty('--dbt-info-ink', root.getAttribute('data-dbt-muted-color'));
        mark.style.setProperty('--dbt-info-canvas', root.getAttribute('data-dbt-page-background'));
    }

    function infoIcon(size, chart) {
        var svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
        svg.setAttribute('viewBox', '0 0 ' + size + ' ' + size);
        // The focus ring lies outside the glyph's box.
        svg.setAttribute('overflow', 'visible');
        themeMark(svg, chart);
        infoGlyph(size).forEach(function(part) { svg.appendChild(part); });
        return svg;
    }

    function mount(root) {
        root.querySelectorAll('[data-dbt-column-description]:not([data-dbt-column-info])').forEach(function(header) {
            if (!header.getAttribute('data-dbt-column-description') || header.querySelector('[data-dbt-column-info]')) return;
            var info = document.createElementNS('http://www.w3.org/2000/svg', 'g');
            var size = Number(header.getAttribute('data-dbt-column-info-size'));
            info.setAttribute('data-dbt-column-info', '');
            info.setAttribute('data-dbt-column-description', header.getAttribute('data-dbt-column-description'));
            info.setAttribute('role', 'button');
            info.setAttribute('tabindex', '0');
            var columnName = header.getAttribute('data-dbt-column-name');
            info.setAttribute('data-dbt-column-name', columnName);
            info.setAttribute('aria-label', 'About ' + columnName);
            info.setAttribute('aria-expanded', 'false');
            info.setAttribute('class', 'dbt-info-mark');
            themeMark(info, header);
            info.setAttribute('transform', 'translate(' + header.getAttribute('data-dbt-column-info-x') + ',' + header.getAttribute('data-dbt-column-info-y') + ')');
            infoGlyph(size).forEach(function(part) { info.appendChild(part); });
            header.appendChild(info);
            info.addEventListener('click', function(event) {
                event.preventDefault();
                event.stopPropagation();
                toggle(info);
            });
            info.addEventListener('keydown', function(event) {
                if (event.key === 'Enter' || event.key === ' ') {
                    event.preventDefault();
                    event.stopPropagation();
                    info.dispatchEvent(new MouseEvent('click', { bubbles: true }));
                }
            });
        });
    }

    window.dbtChartHover.addPictureStep(function(svg, copy) {
        copy.querySelectorAll('[data-dbt-column-info]').forEach(function(info) { info.remove(); });
    });
    /*{# The toolbar's `info` slot: a chart with `notes:` reads them here. #}*/
    window.dbtChartHover.registerChartButton({
        id: 'info',
        label: function(chart) {
            return 'About ' + (titled(chart) ? chart.getAttribute('data-chart-title') : 'this chart');
        },
        icon: infoIcon,
        applies: function(chart) { return chart.hasAttribute('data-chart-notes'); },
        pinned: function() { return true; },
        onActivate: function(chart, button) { toggle(button); },
    });
    window.dbtRevealCard = { show: show, pin: pin, hide: hide, mount: mount, titled: titled };
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', function() { mount(document); }, { once: true });
    else mount(document);
})();
