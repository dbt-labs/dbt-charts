/*{# The variable-control runtime. Ships with the host, never with the artifact.

   The server draws every control into the board SVG, so this script adds no
   markup: it binds behavior to elements that are already there. That is what
   keeps interactive surfaces out of the board's scaled coordinate system — a
   `position: fixed` element inside a transformed ancestor inherits the
   transform, so anything laid *over* a board comes out at the board's scale.

   A committed value rewrites the URL and asks for a fresh render, so controls
   only work where a server can serve one — `dct serve`, Cloud, the Playground.
   Those hosts inject this script and the controls stylesheet into their page.

   This script handles:
   - Binding the drawn controls of each board on the page (mount)
   - Variable change events (updateVariable function)
   - URL parameter updates
   - Chart loading states
   - Parent frame communication (for playground/suite embedding)
   - Variable hover highlighting

   The two transient exceptions to "no markup" — a select's popover and the
   native input a text field lifts — are page-level, native-size, and torn down
   when they close, which is why they can be HTML at all.

   Note: Chart menus are handled by Suite's JavaScript (init.js), not here. #}*/
(function() {
    /*{# Document-level listeners bind once per page. Binding is separately
       idempotent (per-control data-dbt-bound), so a host re-running this script
       after a board swap binds the new controls without double-binding these. #}*/
    var _documentWired = window.__dfVariablesInitialized === true;
    window.__dfVariablesInitialized = true;

    function setVariableIfMissing(vars, name, value) {
        if (Object.prototype.hasOwnProperty.call(vars, name)) {
            return;
        }
        vars[name] = value;
    }

    window.__dfMarkChartLoading = function(chart) {
        /*{# Namespaced: a host stylesheet may own a bare `loading` (DaisyUI's #}*/
        /*{# masks the element into its own spinner, which blanks the chart). #}*/
        var currentClass = chart.getAttribute('class') || '';
        if (currentClass.indexOf('dbt-chart-loading') === -1) {
            chart.setAttribute('class', currentClass + (currentClass ? ' ' : '') + 'dbt-chart-loading');
        }

        if (!chart.querySelector('.dbt-chart-spinner')) {
            var spinner = document.createElementNS('http://www.w3.org/2000/svg', 'g');
            spinner.setAttribute('class', 'dbt-chart-spinner');
            /*{# Never getBBox(): this runs per chart in a loop, and each layout read forces a full-page layout. #}*/
            var centerX = parseFloat(chart.getAttribute('data-chart-width')) / 2;
            var centerY = parseFloat(chart.getAttribute('data-chart-height')) / 2;
            spinner.appendChild(loadingGlyph(centerX, centerY));
            chart.appendChild(spinner);
        }
    };

    function markDependentChartsLoading(name) {
        var charts = document.querySelectorAll('[data-var-' + name + ']');
        for (var i = 0; i < charts.length; i++) {
            window.__dfMarkChartLoading(charts[i]);
        }
    }

    /*{# The tab bar's rule is one path: a line along the bar that steps around #}*/
    /*{# the active tab. Along the bar it has six stops -- start, the two that #}*/
    /*{# open the step, the two that close it, end -- so moving the step to #}*/
    /*{# another tab shifts the opening pair and shifts-and-resizes the closing. #}*/
    function movedTabRule(d, vertical, shift, grow) {
        var along = vertical ? { M: 1, V: 0, A: 6 } : { M: 0, H: 0, A: 5 };
        var stop = 0;
        return d.replace(/([MHVA])([^MHVA]*)/g, function(_, command, rest) {
            var args = rest.trim().split(/[\s,]+/).map(Number);
            var at = along[command];
            if (at !== undefined) {
                if (stop === 1 || stop === 2) args[at] += shift;
                if (stop === 3 || stop === 4) args[at] += shift + grow;
                args[at] = parseFloat(args[at].toFixed(3));
                stop++;
            }
            return command + ' ' + args.join(' ') + ' ';
        }).trim();
    }

    function tabCell(tab, vertical) {
        var at = /translate\(\s*([-\d.]+)[\s,]+([-\d.]+)/.exec(tab.getAttribute('transform'));
        var box = tab.querySelector('.dbt-box-outer');
        return {
            start: parseFloat(at[vertical ? 2 : 1]),
            size: parseFloat(box.getAttribute(vertical ? 'height' : 'width'))
        };
    }

    /*{# Shows a tab click as taken before the render that answers it lands. #}*/
    /*{# The drawn state is kept on the tablist itself: it dies with the board #}*/
    /*{# that is replaced. #}*/
    var TAB_INK = ['fill', 'font-weight'];
    /*{# An underline or pill mark is a rect: it moves and resizes along the bar. #}*/
    var TAB_MARK_RECT = ['x', 'y', 'width', 'height'];
    var TAB_PANE_GLYPH_DROP = 96;
    function showTabSwitch(tab) {
        var list = tab.closest('[role="tablist"]');
        var tabs = Array.prototype.slice.call(list.querySelectorAll('[role="tab"]'));
        var mark = list.querySelector(':scope > [data-dbt-tab-mark]');
        var folder = mark.getAttribute('data-dbt-tab-mark') === 'folder';
        /*{# The open pane's background, drawn up into its tab. The pane is #}*/
        /*{# blanked below, and the clicked tab's own is not known yet. #}*/
        var fill = list.querySelector(':scope > path:not([stroke])');
        if (fill) fill.setAttribute('visibility', 'hidden');
        if (!list.__dbtDrawnTabs) {
            var drawnMark = folder
                ? mark.getAttribute('d')
                : TAB_MARK_RECT.map(function(attr) { return mark.getAttribute(attr); });
            var drawn = tabs.map(function(each) {
                var text = each.querySelector('text');
                return [each.getAttribute('aria-selected')].concat(TAB_INK.map(function(attr) {
                    return text.getAttribute(attr);
                }));
            });
            list.__dbtDrawnTabs = function() {
                if (folder) mark.setAttribute('d', drawnMark);
                else TAB_MARK_RECT.forEach(function(attr, i) { mark.setAttribute(attr, drawnMark[i]); });
                if (fill) fill.removeAttribute('visibility');
                tabs.forEach(function(each, i) {
                    each.setAttribute('aria-selected', drawn[i][0]);
                    TAB_INK.forEach(function(attr, j) {
                        each.querySelector('text').setAttribute(attr, drawn[i][j + 1]);
                    });
                });
                delete list.__dbtDrawnTabs;
            };
        }
        var active = list.querySelector('[role="tab"][aria-selected="true"]');
        var vertical = list.getAttribute('aria-orientation') === 'vertical';
        var from = tabCell(active, vertical);
        var to = tabCell(tab, vertical);
        var shift = to.start - from.start;
        var grow = to.size - from.size;
        if (folder) {
            mark.setAttribute('d', movedTabRule(mark.getAttribute('d'), vertical, shift, grow));
        } else {
            var along = vertical ? ['y', 'height'] : ['x', 'width'];
            mark.setAttribute(along[0], parseFloat(mark.getAttribute(along[0])) + shift);
            mark.setAttribute(along[1], parseFloat(mark.getAttribute(along[1])) + grow);
        }
        active.setAttribute('aria-selected', 'false');
        tab.setAttribute('aria-selected', 'true');
        TAB_INK.forEach(function(attr) {
            var activeText = active.querySelector('text');
            var tabText = tab.querySelector('text');
            /*{# On a fill the active label wears the ink that reads on it; the #}*/
            /*{# clicked tab is bare, and takes the bar's. #}*/
            var ink = (attr === 'fill' && fill && fill.getAttribute('data-bar-ink'))
                || activeText.getAttribute(attr);
            activeText.setAttribute(attr, tabText.getAttribute(attr));
            tabText.setAttribute(attr, ink);
        });
        /*{# The pane follows the bar, or the inset group that holds only the bar. #}*/
        /*{# A tab whose content is hidden draws no pane. #}*/
        var holder = list.parentNode;
        var pane = list.nextElementSibling
            || (holder.childElementCount === 1 ? holder.nextElementSibling : null);
        if (!pane) return;
        if (!pane.classList.contains('dbt-tab-pane-loading')) {
            var box = pane.getBBox();
            var spinner = document.createElementNS('http://www.w3.org/2000/svg', 'g');
            spinner.setAttribute('class', 'dbt-chart-spinner');
            /*{# Near the tabs, so a tall pane's glyph is not below the fold. #}*/
            spinner.appendChild(loadingGlyph(
                box.x + box.width / 2, box.y + Math.min(box.height / 2, TAB_PANE_GLYPH_DROP)));
            pane.appendChild(spinner);
            pane.classList.add('dbt-tab-pane-loading');
        }
    }

    /*{# A navigation that starts and never commits (Escape, the browser's #}*/
    /*{# Stop, a 204, a download response) fires neither `unload` nor #}*/
    /*{# `pageshow` -- no predicate can see it coming, only this document #}*/
    /*{# staying alive can prove it happened. One capture-phase, one-shot #}*/
    /*{# pair answers that: the next `pointerdown` or `keydown` anywhere means #}*/
    /*{# this document is still here, so whatever navigation was pending did #}*/
    /*{# not replace it. No timers -- the next interaction is the signal. #}*/
    var _navGuardArmed = false;
    function _onDocumentStillAlive() {
        /*{# Self-removing: whichever eval's `window.__dfClearChartLoading` #}*/
        /*{# is current by the time this fires, this exact pair comes off. #}*/
        _navGuardArmed = false;
        document.removeEventListener('pointerdown', _onDocumentStillAlive, true);
        document.removeEventListener('keydown', _onDocumentStillAlive, true);
        window.__dfClearChartLoading();
    }
    function _armNavigationCancelGuard() {
        if (_navGuardArmed) return;
        _navGuardArmed = true;
        document.addEventListener('pointerdown', _onDocumentStillAlive, true);
        document.addEventListener('keydown', _onDocumentStillAlive, true);
    }
    function _dropNavigationCancelGuard() {
        if (!_navGuardArmed) return;
        _navGuardArmed = false;
        document.removeEventListener('pointerdown', _onDocumentStillAlive, true);
        document.removeEventListener('keydown', _onDocumentStillAlive, true);
    }

    /*{# The loading state ends when the board is replaced -- or when the host #}*/
    /*{# knows it will not be: a failed commit keeps the old board on screen, #}*/
    /*{# and a board left dimmed and inert under a failure bar is a lie. #}*/
    window.__dfClearChartLoading = function() {
        _dropNavigationCancelGuard();
        document.querySelectorAll('.dbt-chart-loading').forEach(function(chart) {
            chart.setAttribute('class', chart.getAttribute('class')
                .split(/\s+/).filter(function(c) { return c && c !== 'dbt-chart-loading'; }).join(' '));
        });
        document.querySelectorAll('.dbt-chart-spinner').forEach(function(s) { s.remove(); });
        document.querySelectorAll('[role="tablist"]').forEach(function(list) {
            if (list.__dbtDrawnTabs) list.__dbtDrawnTabs();
        });
        document.querySelectorAll('.dbt-tab-pane-loading').forEach(function(pane) {
            pane.classList.remove('dbt-tab-pane-loading');
        });
        document.documentElement.classList.remove('dbt-page-loading');
    };

    /*{# A back/forward-cache restore resurrects the exact DOM the user #}*/
    /*{# navigated away from, mark and all -- the page never reloaded, so #}*/
    /*{# nothing else clears it. `event.persisted` is bfcache's own signal #}*/
    /*{# for that; an ordinary load fires `pageshow` too, unpersisted, and #}*/
    /*{# must not disturb a mark a script just applied. #}*/
    if (!_documentWired) window.addEventListener('pageshow', function(event) {
        if (event.persisted) window.__dfClearChartLoading();
    });

    /*{# The turning glyph. A host that has a loading icon of its own marks it #}*/
    /*{# `data-dbt-loading-icon` and the board turns the same one, so the chart #}*/
    /*{# and the chrome agree; with no host icon (dct serve) it is a plain ring. #}*/
    /*{# rotate() turns about the SVG origin unless the box and origin are the #}*/
    /*{# element's own -- without those the glyph orbits the board instead. #}*/
    /*{# The host icon's paths are lifted into a <g>, never a nested <svg>: a #}*/
    /*{# CSS transform on an inner <svg> element corrupts the board's paint. #}*/
    var LOADING_GLYPH_SIZE = 24;
    var LOADING_GLYPH_PAINT = ['fill', 'stroke', 'stroke-width', 'stroke-linecap', 'stroke-linejoin'];
    function loadingGlyph(centerX, centerY) {
        var svgNS = 'http://www.w3.org/2000/svg';
        var hostIcon = document.querySelector('svg[data-dbt-loading-icon]');
        var glyph;
        if (hostIcon) {
            glyph = document.createElementNS(svgNS, 'g');
            LOADING_GLYPH_PAINT.forEach(function(attr) {
                if (hostIcon.hasAttribute(attr)) glyph.setAttribute(attr, hostIcon.getAttribute(attr));
            });
            for (var i = 0; i < hostIcon.children.length; i++) {
                glyph.appendChild(hostIcon.children[i].cloneNode(true));
            }
        } else {
            glyph = document.createElementNS(svgNS, 'circle');
            glyph.setAttribute('cx', LOADING_GLYPH_SIZE / 2);
            glyph.setAttribute('cy', LOADING_GLYPH_SIZE / 2);
            glyph.setAttribute('r', LOADING_GLYPH_SIZE / 2 - 1);
            glyph.setAttribute('fill', 'none');
            glyph.setAttribute('stroke', 'currentColor');
            glyph.setAttribute('stroke-width', '2');
            glyph.setAttribute('stroke-dasharray', '20 60');
        }
        glyph.style.transformBox = 'fill-box';
        glyph.style.transformOrigin = 'center';
        glyph.style.animation = 'dbt-spin 0.8s linear infinite';
        /*{# Position on an outer group: the animation owns the glyph's own transform. #}*/
        var placed = document.createElementNS(svgNS, 'g');
        placed.setAttribute('transform', 'translate('
            + (centerX - LOADING_GLYPH_SIZE / 2) + ',' + (centerY - LOADING_GLYPH_SIZE / 2) + ')');
        placed.appendChild(glyph);
        return placed;
    }

    /*{# The drawn control publishes the committed value, and the render is the #}*/
    /*{# only thing that has written it — so between a commit and the re-render #}*/
    /*{# that answers it, the attribute still holds the OLD value. Any reader in #}*/
    /*{# that window (getAllVariableValues, below) sees the value the user just #}*/
    /*{# replaced. Write it back at the moment of commit so the published state #}*/
    /*{# and the committed state never disagree, and every reader stays a reader. #}*/
    /*{# A variable can draw several controls (a fold's open strip and folded #}*/
    /*{# menu, each nested board that lists it), so each copy is written. #}*/
    function publishCommitted(name, value) {
        document.querySelectorAll(
            '[data-dbt-variable="' + (window.CSS && CSS.escape ? CSS.escape(name) : name) + '"]'
        ).forEach(function(el) { _publishTo(el, value); });
    }

    function _publishTo(el, value) {
        if (el.getAttribute('data-dbt-input') === 'checkbox') {
            el.setAttribute('data-dbt-checked', value ? 'true' : 'false');
        }
        /*{# Same emptiness test the URL branch uses, so a cleared control reads #}*/
        /*{# back as unset. `false` is not one: it is the value an unticked #}*/
        /*{# checkbox commits, and publishing "" for it hides that from a host. #}*/
        var empty = value === '';
        /*{# A list is published as JSON: that is the shape a host reads back #}*/
        /*{# (getAllVariableValues), and the URL is the only place it repeats. #}*/
        el.setAttribute('data-dbt-value',
            empty ? '' : Array.isArray(value) ? JSON.stringify(value) : String(value));
    }

    /*{# A framed board's host is its parent frame, unless the board's own #}*/
    /*{# document is the host — one whose parent speaks no dbt messages — #}*/
    /*{# which registers __dfCommitFramedVariables to take the commits. #}*/
    /*{# Using '*' is safe here because: #}*/
    /*{# 1. Iframe content is generated by us (not user input) #}*/
    /*{# 2. Parent checks message.type before processing #}*/
    /*{# 3. Blob URLs have null origin, so specific origin targeting doesn't work #}*/
    function commitToFrameHost(vars) {
        if (typeof window.__dfCommitFramedVariables === 'function') {
            window.__dfCommitFramedVariables(vars);
            return;
        }
        window.parent.postMessage({
            type: 'dbt-variable-change',
            variables: vars
        }, '*');
    }

    /*{# The view param of every chart that holds one, by param: the engine #}*/
    /*{# stamps it and its value on the chart. A view is no drawn control, so a #}*/
    /*{# host that replaces its whole variable state would otherwise lose it. #}*/
    function activeLegendViews(root) {
        var views = {};
        root.querySelectorAll('[data-dbt-legend-view]').forEach(function(chart) {
            views[chart.getAttribute('data-dbt-legend-view')] = JSON.parse(chart.getAttribute('data-dbt-legend-active'));
        });
        return views;
    }

    /*{# Only a control navigation on this board can carry earlier choices.
       Downloads and links to other boards must not become a control's base. #}*/
    var _controlNavigationURL = null;
    var _pendingNavigation = null;
    function clearVariableNavigation() {
        _controlNavigationURL = null;
        _pendingNavigation = null;
    }
    if (!_documentWired && window.navigation) {
        window.navigation.addEventListener('navigate', function(event) {
            _pendingNavigation = event.destination.url === _controlNavigationURL
                && event.downloadRequest === null && !event.hashChange ? event : null;
            _controlNavigationURL = null;
        });
        window.navigation.addEventListener('navigatesuccess', clearVariableNavigation);
        window.addEventListener('pagehide', clearVariableNavigation);
    }
    function variableUrl() {
        var current = new URL(window.location);
        if (_pendingNavigation && !_pendingNavigation.signal.aborted) {
            var pending = new URL(_pendingNavigation.destination.url);
            if (pending.origin === current.origin && pending.pathname === current.pathname) return pending;
        }
        return current;
    }

    /*{# Commit one or more variables in a single URL rewrite, frame-host #}*/
    /*{# message, or navigation. `changes` maps name to value; a null value is #}*/
    /*{# "the default". #}*/
    function updateVariables(changes) {
        var names = Object.keys(changes);
        /*{# Mark dependent charts as loading. The state ends when the host #}*/
        /*{# replaces the board (swap, or the navigation below) or clears it on #}*/
        /*{# a failed render (__dfClearChartLoading) -- never on a timer. #}*/
        names.forEach(function(name) {
            markDependentChartsLoading(name);
            /*{# The default is unknown here, so there is nothing to publish; #}*/
            /*{# the next render redraws the control with it. #}*/
            if (changes[name] !== null) publishCommitted(name, changes[name]);
        });

        /*{# Update URL. Absent and empty are different states and the server #}*/
        /*{# keeps them apart: no param means "the default", `?name=` means "no #}*/
        /*{# value" — the All row, a cleared text field, an emptied list. So '' #}*/
        /*{# is *set*, not deleted: deleting it collapsed the two, and on any #}*/
        /*{# control with a default, All put the default straight back. Only #}*/
        /*{# null deletes. `false` is a value too — a checkbox's other one. #}*/
        var url = variableUrl();
        names.forEach(function(name) {
            var value = changes[name];
            url.searchParams.delete(name);
            if (Array.isArray(value)) {
                /*{# A list is a repeated key — `?region=west&region=east`, the way #}*/
                /*{# a form sends a <select multiple> — so a link is hand-writable #}*/
                /*{# and each member is its own param. An empty list is one #}*/
                /*{# explicit empty, the same spelling every other empty uses. #}*/
                if (!value.length) url.searchParams.append(name, '');
                value.forEach(function(member) { url.searchParams.append(name, String(member)); });
            } else if (value !== null) {
                url.searchParams.set(name, String(value));
            }
        });

        /*{# Notify the frame host (suite/playground) or reload (standalone) #}*/
        if (window.parent !== window) {
            /*{# The changed params take their pending value below, not the one #}*/
            /*{# the chart was drawn with. #}*/
            var views = activeLegendViews(document);
            names.forEach(function(name) { delete views[name]; });
            var vars = Object.assign(views, getAllVariableValues());
            /*{# publishCommitted has already written each value's attribute, #}*/
            /*{# so a drawn control reports the new value. A variable with no #}*/
            /*{# drawn control (hidden: true) has nothing to read, and the #}*/
            /*{# pending commit is its only source. A null overrides the drawn #}*/
            /*{# value, which still holds the one being replaced. #}*/
            names.forEach(function(name) {
                if (changes[name] === null) vars[name] = null;
                else setVariableIfMissing(vars, name, changes[name]);
            });
            commitToFrameHost(vars);
        } else if (typeof window.__dfHandleVariableUpdate === 'function') {
            /*{# Suite registers this hook to re-render in place (no page reload). #}*/
            window.__dfHandleVariableUpdate(url);
        } else {
            /*{# Plain dct serve: full page reload. Save scroll so #}*/
            /*{# restoreScrollIfSaved can put it back after the new page renders. #}*/
            try {
                sessionStorage.setItem('__dfScrollY_' + window.location.pathname, String(window.scrollY));
                sessionStorage.setItem(_MENU_OPEN_KEY + window.location.pathname, JSON.stringify(_openMenus()));
            } catch (e) { /*{# sessionStorage may be unavailable #}*/ }
            document.documentElement.classList.add('dbt-page-loading');
            _armNavigationCancelGuard();
            _controlNavigationURL = url.href;
            window.location.href = url.toString();
        }
    }

    function updateVariable(name, value) {
        var changes = {};
        changes[name] = value;
        updateVariables(changes);
    }

    /*{# Exposed for the inline handlers the control templates carry #}*/
    /*{# (onchange="updateVariable(...)"). #}*/
    window.updateVariable = updateVariable;

    var _popoverInstances = [];

    /*{# A host swaps boards in and out; a popover built for a control that is #}*/
    /*{# no longer in the document would otherwise sit on document.body forever, #}*/
    /*{# and its instance would keep answering the outside-click and Esc #}*/
    /*{# handlers. Both go when the control does. #}*/
    /*{# Menus open when a render lands. A host replaces the board's nodes, so #}*/
    /*{# the menu hanging off the old trigger is dropped with it — and a #}*/
    /*{# multiselect, which exists for picking several, shut on the first pick. #}*/
    /*{# The name is kept, with the view the menu was showing — its search, #}*/
    /*{# sort, and selected-only toggle — and mount() opens that menu again on #}*/
    /*{# the new trigger. #}*/
    var _reopenAfterMount = {};
    var _MENU_OPEN_KEY = '__dfMenuView_';

    function _keepOpenMenu(menus, inst) {
        menus[inst.menuKey] = inst.view ? inst.view() : null;
    }

    /*{# A variable a nested board lists draws more than one control: its menu #}*/
    /*{# is kept by name and which of them it is, in document order. #}*/
    function _menuKey(trigger) {
        var name = trigger.getAttribute('data-dbt-variable');
        var drawn = document.querySelectorAll(
            '[data-dbt-variable="' + (window.CSS && CSS.escape ? CSS.escape(name) : name) + '"]'
        );
        return name + '#' + Array.prototype.indexOf.call(drawn, trigger);
    }

    function _openMenus() {
        var menus = {};
        _popoverInstances.forEach(function(inst) {
            if (inst.isOpen()) _keepOpenMenu(menus, inst);
        });
        return menus;
    }

    function _dropDetachedPopovers() {
        _popoverInstances = _popoverInstances.filter(function(inst) {
            if (inst.trigger.isConnected) return true;
            if (inst.isOpen()) _keepOpenMenu(_reopenAfterMount, inst);
            if (inst.popover && inst.popover.parentNode) inst.popover.remove();
            return false;
        });
    }

    function _reopenMenus() {
        try {
            var key = _MENU_OPEN_KEY + window.location.pathname;
            var saved = sessionStorage.getItem(key);
            if (saved !== null) {
                sessionStorage.removeItem(key);
                Object.assign(_reopenAfterMount, JSON.parse(saved));
            }
        } catch (e) { /*{# sessionStorage may be unavailable #}*/ }
        var menus = _reopenAfterMount;
        _reopenAfterMount = {};
        _popoverInstances.forEach(function(inst) {
            /*{# A variable may be named `constructor`; `in` would find it on every object. #}*/
            if (Object.prototype.hasOwnProperty.call(menus, inst.menuKey) && !inst.isOpen()) {
                inst.open(menus[inst.menuKey]);
            }
        });
    }

    /*{# Same story for a lifted native input. Being page-level is the whole #}*/
    /*{# point — that is what keeps it out of the board's scaled coordinate #}*/
    /*{# system — but it also means removing the board does not remove it, so #}*/
    /*{# it would float over whatever the host swaps in next. Dismissing rather #}*/
    /*{# than removing matters: its own teardown must not read a commit out of #}*/
    /*{# a board swap and navigate the page on the way down. #}*/
    function _dropOrphanedOverlays() {
        document.querySelectorAll('.dbt-variable-overlay').forEach(function(overlay) {
            if (overlay.__dbtOwner && !overlay.__dbtOwner.isConnected) {
                overlay.__dbtDismiss();
            }
        });
    }

    /*{# The click that opens a popover no longer stops here — a host reads its #}*/
    /*{# own meaning off it, which is how Cloud selects the variable. But a host #}*/
    /*{# may also *answer* it synchronously with a click of its own: Cloud opens #}*/
    /*{# the Design panel by clicking the sidebar tab, and that click bubbles #}*/
    /*{# back to the document handler below with a target outside every popover. #}*/
    /*{# Dismissing on it would close the dropdown the user just opened, on the #}*/
    /*{# first click only. So a popover is not dismissible in the turn that #}*/
    /*{# opened it: a real click away is a second gesture, and a second gesture #}*/
    /*{# is always a later task. #}*/
    var _openingTurn = false;

    function _registerPopover(inst) {
        inst.menuKey = _menuKey(inst.trigger);
        _popoverInstances.push(inst);
        inst.trigger.addEventListener('click', function() {
            _openingTurn = true;
            setTimeout(function() { _openingTurn = false; }, 0);
            _popoverInstances.forEach(function(other) {
                if (other !== inst) other.close();
            });
        });
    }

    /*{# An open popover is dismissible from outside itself, or it is a trap: it #}*/
    /*{# is page-level and fixed, so it sits over the board until its own trigger #}*/
    /*{# is found again — and a multiselect deliberately stays open through option #}*/
    /*{# clicks, so it has no self-closing path at all. These also complete the #}*/
    /*{# ARIA combobox contract the drawn controls advertise (role + aria-expanded). #}*/
    function _closeOpenPopovers(except) {
        _popoverInstances.forEach(function(inst) {
            if (inst !== except && inst.isOpen()) inst.close();
        });
    }

    /*{# Focus is granted here, once, for every drawn control — never inside a #}*/
    /*{# binding. Clicking an SVG <g> does not focus it the way clicking an input #}*/
    /*{# does, and granting it per binding meant any control that skipped the #}*/
    /*{# helper (or a future one) silently kept the ring on whatever was operated #}*/
    /*{# last, pointing at one control while another's menu stood open. On #}*/
    /*{# pointerdown, not click: that is when a browser grants focus, so a lifted #}*/
    /*{# text overlay blurs with this control as its relatedTarget and commits #}*/
    /*{# itself away instead of sitting behind the new menu. The label run is #}*/
    /*{# the authoring handle, not the value surface — a host answers that press #}*/
    /*{# by revealing YAML, so the control must not take the caret from it. #}*/
    if (!_documentWired) document.addEventListener('pointerdown', function(event) {
        if (!event.target.closest) return;
        var control = event.target.closest('[data-dbt-variable]');
        if (!control || !control.focus) return;
        if (control.getAttribute('data-dbt-enabled') === 'false') return;
        var run = event.target.closest('[data-authored-kind="label"]');
        if (run && control.contains(run)) return;
        control.focus();
    });

    if (!_documentWired) {
        document.addEventListener('click', function(event) {
            if (_openingTurn) return;
            var inside = _popoverInstances.filter(function(inst) {
                return inst.popover.contains(event.target)
                    || inst.trigger.contains(event.target);
            })[0];
            /*{# The trigger's own handler toggles it; closing it here too would #}*/
            /*{# reopen-and-close on a single click. #}*/
            _closeOpenPopovers(inside);
        });
        document.addEventListener('keydown', function(event) {
            if (event.key !== 'Escape') return;
            var open = _popoverInstances.filter(function(inst) { return inst.isOpen(); });
            if (!open.length) return;
            /*{# Spent on the popover: a host must not also act on it (the link #}*/
            /*{# modal would close). #}*/
            event.preventDefault();
            /*{# Focus goes back to the control that opened it — Esc in a combobox #}*/
            /*{# returns you where you were, it does not drop you at the page top. #}*/
            open.forEach(function(inst) { inst.close(); });
            if (open[0].trigger.focus) open[0].trigger.focus();
        });
    }

    /*{# A paginator button on a live board names the variable it drives; the #}*/
    /*{# server writes no onclick into the SVG. A static export's button names #}*/
    /*{# only its target page, so this leaves it alone. #}*/
    if (!_documentWired) document.addEventListener('click', function(event) {
        if (!event.target.closest) return;
        var button = event.target.closest('[data-dbt-page-var]');
        if (!button) return;
        updateVariable(button.getAttribute('data-dbt-page-var'), button.getAttribute('data-dbt-page-target'));
    });

    /*{# A modal link opens the target board chrome-less (?_embed) in the #}*/
    /*{# shared link modal (link_modal.js), created on first use. #}*/
    var _inLinkModal = window.parent !== window
        && window.name === 'dbt-link-modal'; /*{# link_modal.js FRAME_NAME #}*/
    var _linkModal = null;

    function _openLinkModal(path, from, how) {
        if (!_linkModal) {
            _linkModal = window.dbtLinkModal.create(function(href) {
                var url = new URL(window.location.origin + href);
                url.searchParams.set('_embed', '');
                return url.href;
            }, function(href) {
                return window.location.origin + href;
            });
        }
        _linkModal.open(path, from, how);
    }

    /*{# The root-relative path a link names on this origin, or null: an #}*/
    /*{# in-page anchor, another origin, or a `//` path a URL parser reads as #}*/
    /*{# another host. A blob URL has no hierarchy to resolve against. #}*/
    function _boardPath(href) {
        if (/^\/(?!\/)/.test(href)) return href;
        if (href.charAt(0) === '#') return null;
        var base = window.location.protocol === 'blob:'
            ? window.location.origin + '/' : window.location.href;
        var target;
        try { target = new URL(href, base); } catch (e) { return null; }
        if (!/^https?:$/.test(target.protocol) || target.origin !== window.location.origin
            || target.pathname.indexOf('//') === 0) {
            return null;
        }
        return target.pathname + target.search + target.hash;
    }

    /*{# Escape inside the modal's board never reaches the host's dialog. #}*/
    if (!_documentWired && _inLinkModal) document.addEventListener('keydown', function(event) {
        if (event.key === 'Escape' && !event.defaultPrevented) {
            window.parent.postMessage({ type: 'dbt-modal-escape' }, '*');
        }
    });

    /*{# ── Intercept clicks on SVG <a href="?..."> links ──────────────────────── #}*/
    /*{# Blob URL iframes can't navigate to query-string URLs, so we parse the #}*/
    /*{# params ourselves and send a single postMessage with the merged variable #}*/
    /*{# snapshot instead of navigating. #}*/
    if (!_documentWired) document.addEventListener('click', function(event) {
        var link = event.target.closest('a[href], a[data-dbt-segment]');
        if (!link) return;
        if (!link.ownerSVGElement && link.namespaceURI !== 'http://www.w3.org/2000/svg') return;
        var href = link.getAttribute('href');
        var segment = link.getAttribute('data-dbt-segment');
        if (!href && segment === null) return;
        href = href || '?';
        if (href.charAt(0) !== '?') {
            /*{# The mark has no clearing path outside a board swap, a failed- #}*/
            /*{# render host clear, or the bfcache restore below -- so it must #}*/
            /*{# not be applied to a click that will not replace this document. #}*/
            /*{# `.target` on an SVGAElement is an SVGAnimatedString, not a #}*/
            /*{# plain string -- the attribute is the only portable read. #}*/
            var linkTarget = link.getAttribute('target');
            var openIn = link.getAttribute('data-dbt-link-open');
            /*{# A framed board's own tab would resolve the board path against #}*/
            /*{# the frame (a blob URL in the playground): its host opens it. #}*/
            var framedTab = openIn === 'new_tab' && window.parent !== window;
            if (
                event.defaultPrevented ||
                event.button !== 0 ||
                event.metaKey ||
                event.ctrlKey ||
                event.shiftKey ||
                event.altKey ||
                (linkTarget && linkTarget !== '_self' && !framedTab) ||
                link.hasAttribute('download')
            ) {
                return;
            }
            /*{# A modal link keeps its real href, so a modified click above still #}*/
            /*{# opens a tab and a host without this script still navigates. #}*/
            var isModalLink = openIn === 'modal' || openIn === 'preview';
            if (window.parent !== window) {
                /*{# A framed board never loads a board itself (a blob frame can't #}*/
                /*{# resolve a relative URL; the host owns the modal). Inside the #}*/
                /*{# modal, another site opens a tab: most refuse to be framed. #}*/
                var framedPath = _boardPath(href);
                if (framedPath !== null) {
                    event.preventDefault();
                    /*{# The mark's box, in this frame's viewport: the host grows #}*/
                    /*{# the modal out of it. #}*/
                    var mark = link.getBoundingClientRect();
                    window.parent.postMessage({
                        type: framedTab ? 'dbt-board-open-tab'
                            : isModalLink ? 'dbt-board-open-modal' : 'dbt-board-navigate',
                        href: framedPath,
                        open: openIn,
                        rect: { left: mark.left, top: mark.top, width: mark.width, height: mark.height }
                    }, '*');
                    return;
                }
                /*{# Another site: the browser opens the tab itself. #}*/
                if (framedTab) return;
                if (_inLinkModal && /^https?:\/\//i.test(href)) {
                    event.preventDefault();
                    window.open(href, '_blank', 'noopener,noreferrer');
                    return;
                }
            } else if (isModalLink) {
                /*{# Another origin can't be framed; it gets a tab instead. #}*/
                var modalPath = _boardPath(href);
                event.preventDefault();
                if (modalPath !== null) {
                    _openLinkModal(modalPath, link.getBoundingClientRect(), openIn);
                } else {
                    window.open(new URL(href, window.location.href).href, '_blank', 'noopener,noreferrer');
                }
                return;
            }
            /*{# `board_links.py`'s passthrough prefixes (mailto:, #, an editor #}*/
            /*{# deeplink, ...) reach the browser unrewritten, and none of them #}*/
            /*{# unload the document -- only an http(s) navigation to a #}*/
            /*{# different document does. #}*/
            var willReplaceDocument;
            try {
                var target = new URL(href, window.location.href);
                willReplaceDocument = (target.protocol === 'http:' || target.protocol === 'https:')
                    && target.href.split('#')[0] !== window.location.href.split('#')[0];
            } catch (e) {
                willReplaceDocument = false;
            }
            if (!willReplaceDocument) return;
            var group = link.closest('[data-chart-id]');
            if (group) {
                window.__dfMarkChartLoading(group);
                _armNavigationCancelGuard();
            }
            return;
        }
        var inIframe = window.parent !== window;
        var hasHook = typeof window.__dfHandleVariableUpdate === 'function';
        var params = new URLSearchParams(href.slice(1));
        if (!params.toString() && segment === null) {
            if (inIframe || hasHook) event.preventDefault();
            return;
        }

        /*{# With no host to answer it, a modified click opens the tab elsewhere and this page stays. #}*/
        var leavesPage = inIframe || hasHook || !(event.metaKey || event.ctrlKey || event.shiftKey);
        /*{# A retained row's clear link describes its drawn selection, not
           a choice whose native navigation is still waiting for a response. #}*/
        if (leavesPage && segment !== null) {
            var control = link.closest('[data-dbt-variable]');
            var name = control.getAttribute('data-dbt-variable');
            var selected = control.getAttribute('data-dbt-value');
            if (!inIframe && !hasHook) {
                params = variableUrl().searchParams;
                if (params.has(name)) selected = params.get(name);
            }
            if (!link.hasAttribute('href') && selected === segment) return;
            var value = selected === segment
                && control.getAttribute('data-dbt-can-unset') === 'true' ? '' : segment;
            params.set(name, value);
            link.setAttribute('href', '?' + params.toString());
            if (inIframe || hasHook) publishCommitted(name, value);
        }
        var isTab = link.getAttribute('role') === 'tab' && leavesPage;
        if (isTab) showTabSwitch(link);

        if (!inIframe && !hasHook) {
            if (leavesPage) _controlNavigationURL = new URL(link.getAttribute('href'), window.location).href;
            if (isTab) _armNavigationCancelGuard();
            /*{# Standalone dct serve: let the browser navigate, but save scroll #}*/
            /*{# first so restoreScrollIfSaved() can recover position after reload. #}*/
            try {
                sessionStorage.setItem('__dfScrollY_' + window.location.pathname, String(window.scrollY));
            } catch (e) { /*{# sessionStorage may be unavailable #}*/ }
            return; /*{# browser follows the link naturally #}*/
        }

        event.preventDefault();
        var vars = getAllVariableValues();
        var tabUrl = inIframe ? null : new URL(window.location);
        params.forEach(function(value, name) {
            markDependentChartsLoading(name);
            vars[name] = value;
            if (tabUrl) { tabUrl.searchParams.set(name, value); }
        });
        if (inIframe) {
            commitToFrameHost(vars);
        } else {
            window.__dfHandleVariableUpdate(tabUrl);
        }
    });

    /*{# Collect all variable values from form controls #}*/
    /*{# The board's committed variable state, read off the drawn controls. #}*/
    /*{# Each publishes `data-dbt-value` in the form the query path uses, so #}*/
    /*{# there is nothing to infer from a widget's DOM shape any more — which is #}*/
    /*{# what the per-class ladder this replaced was doing. #}*/
    function getAllVariableValues() {
        var allVars = {};
        document.querySelectorAll('[data-dbt-variable]').forEach(function(el) {
            var name = el.getAttribute('data-dbt-variable');
            var raw = el.getAttribute('data-dbt-value') || '';
            var input = el.getAttribute('data-dbt-input');
            if (input === 'checkbox') {
                allVars[name] = el.getAttribute('data-dbt-checked') === 'true';
            } else if (input === 'multiselect' || input === 'daterange') {
                /*{# List-valued: published as JSON so a member may contain any #}*/
                /*{# delimiter. A malformed value is empty, never a raw string #}*/
                /*{# the query path would filter on literally. A daterange preset #}*/
                /*{# id is the one string value. #}*/
                try {
                    var parsed = JSON.parse(raw);
                    allVars[name] = Array.isArray(parsed) ? parsed : [];
                } catch (e) {
                    allVars[name] = input === 'daterange' && raw ? raw : [];
                }
            } else if (input === 'number' || input === 'slider') {
                allVars[name] = raw === '' ? null : parseFloat(raw);
            } else {
                allVars[name] = raw;
            }
        });
        return allVars;
    }

    /*{# The server dropped these values because their refreshed options no #}*/
    /*{# longer hold them; out of the URL, the next commit cannot carry them back. #}*/
    function dropStaleParams(el) {
        var url = new URL(window.location);
        JSON.parse(el.getAttribute('data-dbt-dropped')).forEach(function(name) {
            url.searchParams.delete(name);
        });
        if (url.href !== window.location.href) history.replaceState(history.state, '', url);
    }

    /*{# Restore scroll position saved before a standalone page reload (dct serve). #}*/
    function restoreScrollIfSaved() {
        try {
            var key = '__dfScrollY_' + window.location.pathname;
            var saved = sessionStorage.getItem(key);
            if (saved !== null) {
                sessionStorage.removeItem(key);
                window.scrollTo(0, parseInt(saved, 10));
            }
        } catch (e) { /*{# sessionStorage may be unavailable #}*/ }
    }

    /*{# Hovering a control outlines the charts it filters. Re-anchored to the #}*/
    /*{# drawn control, which names its variable directly — the wrapper-then- #}*/
    /*{# inner-input lookup this replaced was reading the deleted layer's markup. #}*/
    function setupVariableHoverHighlighting(root) {
        var controls = root.querySelectorAll('[data-dbt-variable]');
        for (var i = 0; i < controls.length; i++) {
            var control = controls[i];
            var varName = control.getAttribute('data-dbt-variable');
            if (!varName) continue;

            control.addEventListener('mouseenter', function(vName) {
                return function() {
                    var charts = document.querySelectorAll('[data-var-' + vName + ']');
                    for (var j = 0; j < charts.length; j++) {
                        var chart = charts[j];

                        /*{# Use transparent overlay for highlighting (cleaner than offset rects) #}*/
                        var existingOverlay = chart.querySelector('.dbt-chart-highlight-overlay');
                        if (!existingOverlay) {
                            try {
                                /*{# Use allocated dimensions from data attributes (set by renderer) #}*/
                                var chartWidth = parseFloat(chart.getAttribute('data-chart-width')) || 0;
                                var chartHeight = parseFloat(chart.getAttribute('data-chart-height')) || 0;

                                /*{# Fallback to getBBox if data attributes not available #}*/
                                if (chartWidth === 0 || chartHeight === 0) {
                                    var bbox = chart.getBBox ? chart.getBBox() : null;
                                    if (bbox) {
                                        chartWidth = bbox.width;
                                        chartHeight = bbox.height;
                                    }
                                }

                                if (chartWidth > 0 && chartHeight > 0) {
                                    /*{# Create overlay rect that covers entire chart area #}*/
                                    var overlay = document.createElementNS('http://www.w3.org/2000/svg', 'rect');
                                    overlay.setAttribute('class', 'dbt-chart-highlight-overlay');
                                    overlay.setAttribute('x', '0');
                                    overlay.setAttribute('y', '0');
                                    overlay.setAttribute('width', chartWidth);
                                    overlay.setAttribute('height', chartHeight);
                                    overlay.setAttribute('rx', '4'); /*{# Slight rounding #}*/
                                    /*{# Insert at end so it's on top (but pointer-events: none allows interaction) #}*/
                                    chart.appendChild(overlay);
                                }
                            } catch (e) {
                                /*{# Dimension calculation may fail, ignore silently #}*/
                            }
                        }
                    }
                };
            }(varName));

            control.addEventListener('mouseleave', function(vName) {
                return function() {
                    var charts = document.querySelectorAll('[data-var-' + vName + ']');
                    for (var j = 0; j < charts.length; j++) {
                        var chart = charts[j];

                        /*{# Remove highlight overlay #}*/
                        var highlightOverlay = chart.querySelector('.dbt-chart-highlight-overlay');
                        if (highlightOverlay) {
                            highlightOverlay.remove();
                        }
                    }
                };
            }(varName));
        }
    }

    /*{# ── Popover placement ──────────────────────────────────────────────────── #}*/

    /*{# A popover is page-level and viewport-positioned while open: it must not #}*/
    /*{# sit inside the board, because a fixed element under a scaled ancestor #}*/
    /*{# inherits that scale and the menu would shrink with the board. #}*/
    function _floatPopover(popover) {
        popover.style.position = 'fixed';
    }

    /*{# Drop the inline position so the stylesheet governs the closed popover. #}*/
    function _unfloatPopover(popover) {
        popover.style.position = '';
        popover.style.top = '';
        popover.style.left = '';
    }

    /*{# A drawn control is `<g>[label][field]`, and the <g> is the tab stop and #}*/
    /*{# the combobox — so its client rect spans the label too. The menu belongs #}*/
    /*{# under the field the user clicked, so anchor off the field box the render #}*/
    /*{# already marks. Controls without one (nothing today) fall back to the #}*/
    /*{# group rather than losing their placement. #}*/
    function _anchorBoxOf(trigger) {
        return trigger.querySelector('[data-dbt-field]') || trigger;
    }

    /*{# Position from the anchor's viewport coords, flipping to a right-edge #}*/
    /*{# anchor when a left anchor would overflow. getBoundingClientRect() on an #}*/
    /*{# SVG element returns its on-screen box, so this works against a drawn #}*/
    /*{# control unchanged. #}*/
    function _positionPopoverFixed(trigger, popover) {
        var rect = _anchorBoxOf(trigger).getBoundingClientRect();
        popover.style.top = (rect.bottom + 6) + 'px';
        var popoverWidth = popover.getBoundingClientRect().width;
        var margin = 8;
        if (rect.left + popoverWidth > window.innerWidth - margin) {
            popover.style.left = Math.max(margin, rect.right - popoverWidth) + 'px';
        } else {
            popover.style.left = rect.left + 'px';
        }
    }

    /*{# A fixed element does not follow its anchor, so every open one — a #}*/
    /*{# popover, or the native input lifted over a text field — is re-placed #}*/
    /*{# on scroll and resize. One mechanism for everything that floats. #}*/
    function _repositionOpenPopovers() {
        _popoverInstances.forEach(function(inst) {
            if (inst.isOpen()) _positionPopoverFixed(inst.trigger, inst.popover);
        });
        document.querySelectorAll('.dbt-variable-overlay').forEach(function(overlay) {
            if (overlay.__dbtPlace) overlay.__dbtPlace();
        });
    }

    /*{# ── Binding ────────────────────────────────────────────────────────────── #}*/

    /*{# The server draws every control into the board SVG and publishes each #}*/
    /*{# one's identity, resolved widget, and box. Nothing here lays anything #}*/
    /*{# out: a board is a fixed-viewBox SVG the host stretches to fit, so any #}*/
    /*{# element positioned over it is measured in page pixels while the space #}*/
    /*{# reserved for it was measured in board units — the two move in opposite #}*/
    /*{# directions as the board scales. Binding behavior to what is already #}*/
    /*{# drawn is what makes that whole class of bug unreachable. #}*/

    /*{# ARIA role per resolved widget. A drawn control is a <g>, which carries #}*/
    /*{# no semantics of its own — a screen reader gets whatever we declare and #}*/
    /*{# nothing more, so an unmapped widget is a control nobody can operate. #}*/
    var _ROLE_BY_INPUT = {
        select: 'combobox',
        multiselect: 'combobox',
        radio: 'combobox',
        checkbox: 'checkbox',
        date: 'button',
        datepicker: 'button',
        daterange: 'button',
        slider: 'slider',
        text: 'textbox',
        input: 'textbox',
        textarea: 'textbox',
        number: 'spinbutton'
    };

    function _controlLabel(el) {
        var text = el.querySelector('text');
        return text ? text.textContent.replace(/:$/, '') : '';
    }

    /*{# A control is the one drawn thing whose primary gesture is *using* it, #}*/
    /*{# so a host has nowhere to mean "select this variable" unless some part #}*/
    /*{# of it is not a value surface. The renderer tags the label run — the #}*/
    /*{# one part of a control that is not a value — and every pointer gesture #}*/
    /*{# declines it, so selecting a variable or renaming its label never rides #}*/
    /*{# on top of a filter change. An untagged label means no handle at all #}*/
    /*{# (imported board), and then the whole control is value surface again. #}*/
    /*{# Keyboard is unsplit: the control is one tab stop, Enter operates it. #}*/
    function _onValueGesture(el, handler) {
        el.addEventListener('click', function(e) {
            var run = e.target.closest('[data-authored-kind="label"]');
            if (run && el.contains(run)) return;
            handler(e);
        });
    }

    /*{# Checkbox commits in place: no overlay, no popover, nothing to position. #}*/
    /*{# Build a select popover at page level from the options the render #}*/
    /*{# published. Page-level is the whole point: a popover inside the board #}*/
    /*{# would inherit the board's scale, and a fixed element under a scaled #}*/
    /*{# ancestor inherits that scale too — menus would shrink with the board. #}*/
    /*{# At rest we are in board coordinates; on interaction, viewport ones. #}*/
    /*{# The committed selection as a list, however it was published: a JSON #}*/
    /*{# list, a bare scalar from a URL written before the control was a list, #}*/
    /*{# or '' for nothing. This is the one source the rows are lit from. #}*/
    function _committedList(el) {
        var raw = el.getAttribute('data-dbt-value') || '';
        if (raw === '') return [];
        var parsed;
        try { parsed = JSON.parse(raw); } catch (e) { return [raw]; }
        if (!Array.isArray(parsed)) return [raw];
        /*{# Options are text, so a typed member reads as the option it names: #}*/
        /*{# true as "true" or "True", and 1.0, which JSON reads as 1, as "1.0". #}*/
        var named = new Map();
        if (parsed.some(function(v) { return typeof v === 'number' || typeof v === 'boolean'; })) {
            _parseOptions(el, 'data-dbt-options').forEach(function(o) {
                var word = o.toLowerCase();
                named.set(word === 'true' || word === 'false' ? word === 'true' : Number(o), o);
            });
        }
        return parsed.map(function(v) { return named.has(v) ? named.get(v) : v; });
    }

    /*{# Every row lit from `chosen` and nothing else — the unset row exactly #}*/
    /*{# when nothing is chosen, a member exactly when it is. Rows never toggle #}*/
    /*{# themselves: state that lives in the DOM is state that drifts, and it #}*/
    /*{# did — "All" and a member lit at once. #}*/
    function _reflectSelection(popover, chosen) {
        popover.querySelectorAll('.dbt-select-option').forEach(function(row) {
            var lit = row.hasAttribute('data-unset')
                ? !chosen.length
                : chosen.indexOf(row.getAttribute('data-value')) !== -1;
            row.setAttribute('aria-selected', lit ? 'true' : 'false');
        });
    }

    /*{# The menu's height shows nine rows, so ten is the first list that scrolls. #}*/
    var _SEARCH_MIN_OPTIONS = 10;

    /*{# A number inside a value sorts by its value, so "Team 9" precedes #}*/
    /*{# "Team 10"; case and accents do not split the alphabet in two. #}*/
    var _OPTION_COLLATOR = new Intl.Collator(undefined, {numeric: true, sensitivity: 'base'});
    var _SORT_WORDS = {
        '': 'clear_sort',
        'asc': 'sort_text_ascending',
        'desc': 'sort_text_descending',
        'count-desc': 'sort_count_descending',
        'count-asc': 'sort_count_ascending'
    };

    /*{# A menu draws at most this many member rows. A column-bound control #}*/
    /*{# can carry every distinct id in a table, and a row per value held the #}*/
    /*{# main thread for minutes; the search still reaches every value. #}*/
    var _SELECT_ROW_LIMIT = 200;

    /*{# The server writes these attributes as JSON; one that does not parse #}*/
    /*{# is a render bug, so it throws rather than drawing an empty menu. #}*/
    function _parseOptions(el, attr) {
        var raw = el.getAttribute(attr);
        return raw ? JSON.parse(raw) : [];
    }

    /*{# What a value reads as: its label when the options carry labels, else #}*/
    /*{# the value. Only text drawn goes through it; what is committed, matched #}*/
    /*{# or keyed on stays the value. #}*/
    function _optionText(el) {
        var labels = _parseOptions(el, 'data-dbt-option-labels');
        var byValue = new Map();
        _parseOptions(el, 'data-dbt-options').forEach(function(v, i) {
            if (i < labels.length) byValue.set(String(v), labels[i]);
        });
        return function(value) {
            var text = String(value);
            return byValue.has(text) ? byValue.get(text) : text;
        };
    }

    /*{# The card, the unset row, and the search bar; member rows are drawn #}*/
    /*{# by the binding, a bounded window at a time. #}*/
    function _buildSelectPopover(el, values) {
        var canUnset = el.getAttribute('data-dbt-can-unset') === 'true';
        /*{# An empty option list is still openable when the control can be #}*/
        /*{# returned to unset — that row is the whole menu. #}*/
        if (!values.length && !canUnset) return null;

        var popover = document.createElement('div');
        /*{# Both classes: .dbt-popover is the card — display:none included — and #}*/
        /*{# .dbt-select-popover only modifies it. Setting the modifier alone #}*/
        /*{# leaves every select's options rendered, unstyled, on the page. #}*/
        popover.className = 'dbt-popover dbt-select-popover';
        /*{# The card holds the search; a listbox may hold only options. #}*/
        var list = document.createElement('div');
        list.className = 'dbt-select-list';
        list.setAttribute('role', 'listbox');
        /*{# On the listbox, where ARIA puts it — and where the stylesheet reads #}*/
        /*{# it to draw a checkbox on every member row: the one cue that tells a #}*/
        /*{# multi from a single before anything is clicked. #}*/
        if (el.getAttribute('data-dbt-input') === 'multiselect') {
            list.setAttribute('aria-multiselectable', 'true');
        }

        /*{# A no-default, non-required control offers its way back to unset. #}*/
        /*{# Without this row the user can filter and never unfilter, since a #}*/
        /*{# commit's delete-the-param branch is unreachable from the UI. #}*/
        if (canUnset) {
            var clear = document.createElement('div');
            clear.className = 'dbt-select-option dbt-select-unset';
            clear.setAttribute('role', 'option');
            /*{# Marked by attribute, not by the class: the class is the row's #}*/
            /*{# appearance and this is what it *is* — the way back to unset. #}*/
            clear.setAttribute('data-unset', 'true');
            clear.setAttribute('data-value', '');
            /*{# No `|| 'All'` fallback: the server emits this attribute on #}*/
            /*{# every can_unset control, and can_unset is the only branch that #}*/
            /*{# builds this row. A default here would silently diverge from #}*/
            /*{# read_only_unset_label the day that label changes. #}*/
            clear.textContent = el.getAttribute('data-dbt-unset-label');
            list.appendChild(clear);
        }

        /*{# A list long enough to scroll is long enough to lose a value in, so #}*/
        /*{# it gets the search, a sort beside it, and — on a multiselect, whose #}*/
        /*{# ticks scatter through the list — a footer toggle to only them. #}*/
        var only = null;
        if (values.length >= _SEARCH_MIN_OPTIONS) {
            var words = _words(el);
            var bar = document.createElement('div');
            bar.className = 'dbt-select-bar';
            var search = document.createElement('input');
            search.type = 'search';
            search.className = 'dbt-select-search';
            search.placeholder = words.search;
            search.setAttribute('aria-label', words.search_values);
            var sort = document.createElement('button');
            sort.type = 'button';
            sort.className = 'dbt-select-sort';
            /*{# A multiselect's pills and search share one wrapping field; the #}*/
            /*{# sort sits beside it, so it never wraps onto a line of its own. #}*/
            if (el.getAttribute('data-dbt-input') === 'multiselect') {
                var field = document.createElement('div');
                field.className = 'dbt-select-field';
                field.appendChild(search);
                bar.appendChild(field);
            } else {
                bar.appendChild(search);
            }
            bar.appendChild(sort);
            popover.appendChild(bar);
            if (el.getAttribute('data-dbt-input') === 'multiselect') {
                only = document.createElement('button');
                only.type = 'button';
                only.className = 'dbt-select-only';
            }
        }
        popover.appendChild(list);
        if (values.length > _SELECT_ROW_LIMIT) {
            /*{# Outside the listbox, which may hold only options. #}*/
            var note = document.createElement('div');
            note.className = 'dbt-select-truncated';
            note.hidden = true;
            popover.appendChild(note);
        }
        if (only) popover.appendChild(only);
        document.body.appendChild(popover);
        return popover;
    }

    var _SVG_NS = 'http://www.w3.org/2000/svg';
    /*{# Pill geometry in board units: label inset, the x's slot at the right #}*/
    /*{# end, the space between pills, and the narrowest cut pill worth drawing. #}*/
    var _PILL_PAD = 6;
    var _PILL_X = 12;
    var _PILL_GAP = 4;
    var _PILL_MIN = 40;

    function _svg(tag, attrs, parent) {
        var node = document.createElementNS(_SVG_NS, tag);
        Object.keys(attrs).forEach(function(k) { node.setAttribute(k, attrs[k]); });
        parent.appendChild(node);
        return node;
    }

    /*{# A multiselect's values as pills inside the field the board drew, in #}*/
    /*{# place of its summary text. The field never changes size — the board's #}*/
    /*{# layout is built on it — so pills pack from the value's left edge to the #}*/
    /*{# arrow: whole ones while they fit, then one cut to fill what is left, #}*/
    /*{# then "+N" for the rest. Only a live page draws them: an export keeps #}*/
    /*{# the summary the render wrote. #}*/
    function _drawPills(el, chosen, words) {
        var shown = _optionText(el);
        var field = el.querySelector('[data-dbt-field]');
        var drawn = _drawnValueText(el, field);
        var old = el.querySelector('.dbt-select-pills');
        if (old) old.remove();
        /*{# Like _drawCommitted: no drawn value, nothing to draw over. #}*/
        if (!drawn) return;
        if (!chosen.length) {
            drawn.removeAttribute('visibility');
            return;
        }
        drawn.setAttribute('visibility', 'hidden');
        var arrow = el.querySelector('[data-dbt-ornament="arrow"]');
        var left = parseFloat(drawn.getAttribute('x'));
        var right = parseFloat(/M\s*([\d.]+)/.exec(arrow.getAttribute('d'))[1]) - _PILL_GAP - 2;
        var top = parseFloat(field.getAttribute('y')) + 6;
        var height = parseFloat(field.getAttribute('height')) - 12;
        var font = {
            y: drawn.getAttribute('y'),
            'font-size': drawn.getAttribute('font-size'),
            'font-family': drawn.getAttribute('font-family') || 'inherit'
        };
        var group = _svg('g', {'class': 'dbt-select-pills'}, el);
        var probe = _svg('text', font, group);
        function measure(text) {
            probe.textContent = text;
            return probe.getComputedTextLength();
        }
        /*{# The longest prefix that fits with its ellipsis. #}*/
        function cut(text, room) {
            if (measure(text) <= room) return text;
            var lo = 0, hi = text.length;
            while (lo < hi) {
                var mid = Math.ceil((lo + hi) / 2);
                if (measure(text.slice(0, mid) + '…') <= room) lo = mid; else hi = mid - 1;
            }
            return text.slice(0, lo) + '…';
        }
        function badge(n) { return n ? measure('+' + n) + 2 * _PILL_PAD + _PILL_GAP : 0; }
        function pill(x, width, label, value) {
            var g = _svg('g', {'class': value === null ? 'dbt-select-pill dbt-select-pill-more' : 'dbt-select-pill'}, group);
            _svg('rect', {x: x, y: top, width: width, height: height, rx: 3}, g);
            var text = _svg('text', Object.assign({x: x + _PILL_PAD}, font), g);
            text.textContent = label;
            if (value === null) return;
            g.setAttribute('data-value', value);
            var cx = x + width - _PILL_X / 2 - 1, cy = top + height / 2, r = 2.5;
            /*{# A pointer shortcut: the menu's pill buttons are the keyboard's way. #}*/
            var close = _svg('g', {'class': 'dbt-select-pill-x', 'aria-hidden': 'true'}, g);
            _svg('rect', {x: x + width - _PILL_X - 2, y: top, width: _PILL_X + 2, height: height}, close);
            _svg('path', {d: 'M' + (cx - r) + ' ' + (cy - r) + ' L' + (cx + r) + ' ' + (cy + r)
                + ' M' + (cx + r) + ' ' + (cy - r) + ' L' + (cx - r) + ' ' + (cy + r)}, close);
        }
        var x = left;
        var fitted = 0;
        for (var i = 0; i < chosen.length; i++) {
            var value = String(chosen[i]);
            var label = shown(value);
            var room = right - x - badge(chosen.length - i - 1);
            var whole = measure(label) + _PILL_PAD + _PILL_X;
            if (whole <= room) {
                pill(x, whole, label, value);
            } else if (room >= _PILL_MIN || (!fitted && room > _PILL_PAD + _PILL_X)) {
                pill(x, room, cut(label, room - _PILL_PAD - _PILL_X), value);
                x += room + _PILL_GAP;
                fitted++;
                break;
            } else {
                break;
            }
            x += whole + _PILL_GAP;
            fitted++;
        }
        if (fitted < chosen.length) {
            pill(x, measure('+' + (chosen.length - fitted)) + 2 * _PILL_PAD, '+' + (chosen.length - fitted), null);
        }
        probe.remove();
    }

    /*{# Select / multiselect: open the page-level popover anchored off the #}*/
    /*{# drawn control's client rect. getBoundingClientRect() on an SVG element #}*/
    /*{# returns its on-screen box, so the existing positioning machinery works #}*/
    /*{# against SVG unchanged. #}*/
    function _bindSelect(el, name) {
        var values = _parseOptions(el, 'data-dbt-options');
        var shown = _optionText(el);
        var texts = values.map(shown);
        /*{# [count, text] per value, aligned with the values, when the options #}*/
        /*{# carry counts: the number is what a count sort compares, the text is #}*/
        /*{# what the row draws, already in the board's format. #}*/
        var counts = _parseOptions(el, 'data-dbt-option-counts');
        var popover = _buildSelectPopover(el, values);
        if (!popover) {
            /*{# Nothing to open — an option query that returned empty, and no #}*/
            /*{# unset row either. Withdraw the affordances rather than leave a #}*/
            /*{# tab stop announced as a combobox that does nothing. #}*/
            el.removeAttribute('tabindex');
            el.removeAttribute('role');
            return;
        }

        var search = popover.querySelector('.dbt-select-search');
        var list = popover.querySelector('.dbt-select-list');
        var sortButton = popover.querySelector('.dbt-select-sort');
        var only = popover.querySelector('.dbt-select-only');
        var note = popover.querySelector('.dbt-select-truncated');
        var words = _words(el);
        var multi = el.getAttribute('data-dbt-input') === 'multiselect';
        var field = popover.querySelector('.dbt-select-field');
        var sorted = '';
        /*{# One click moves to the next order; a menu with counts adds its two #}*/
        /*{# count orders after the text ones. '' is the order they came in. #}*/
        var sortCycle = counts.length
            ? ['', 'asc', 'desc', 'count-desc', 'count-asc'] : ['', 'asc', 'desc'];
        var selectedOnly = false;
        var chosen = _committedList(el);
        var lowered = texts.map(function(text) { return text.toLowerCase(); });
        /*{# Value indexes in the current sort; '' is the order they came in. #}*/
        var ordered = values.map(function(_, i) { return i; });
        /*{# A row is built the first time it is drawn, then reused. #}*/
        var rows = [];

        function rowFor(i) {
            if (rows[i]) return rows[i];
            var opt = document.createElement('div');
            opt.className = 'dbt-select-option';
            opt.setAttribute('role', 'option');
            opt.setAttribute('data-value', values[i]);
            opt.id = 'dbt-opt-' + name + '-' + i;
            if (counts.length) {
                var label = document.createElement('span');
                label.className = 'dbt-select-label';
                label.textContent = texts[i];
                var count = document.createElement('span');
                count.className = 'dbt-select-count';
                count.textContent = counts[i][1];
                opt.classList.add('dbt-select-counted');
                opt.append(label, count);
                opt.setAttribute('data-count', counts[i][0]);
            } else {
                opt.textContent = texts[i];
            }
            rows[i] = opt;
            return opt;
        }

        /*{# Draws the first rows that match the search and the selected-only #}*/
        /*{# view, in the current sort, and says how many more match. The unset #}*/
        /*{# row is not a value, so neither filter ever hides the way out. #}*/
        /*{# Unticking the last member leaves the selected-only view nothing to #}*/
        /*{# show, so it ends with it. #}*/
        function narrow() {
            var needle = search ? search.value.toLowerCase() : '';
            var ticked = new Set(chosen.map(String));
            var nTicked = 0;
            values.forEach(function(v) { if (ticked.has(String(v))) nTicked++; });
            if (!nTicked) selectedOnly = false;
            var drawn = [];
            var matched = 0;
            ordered.forEach(function(i) {
                if (lowered[i].indexOf(needle) === -1) return;
                if (selectedOnly && !ticked.has(String(values[i]))) return;
                matched++;
                if (drawn.length < _SELECT_ROW_LIMIT) drawn.push(rowFor(i));
            });
            list.querySelectorAll('.dbt-select-option:not([data-unset])').forEach(function(row) {
                row.remove();
            });
            drawn.forEach(function(row) { list.appendChild(row); });
            _reflectSelection(popover, chosen);
            if (note) {
                note.hidden = matched <= _SELECT_ROW_LIMIT;
                note.textContent = _fill(words.options_truncated, {
                    shown: drawn.length.toLocaleString(), total: matched.toLocaleString()
                });
            }
            if (only) {
                only.hidden = !nTicked;
                only.textContent = selectedOnly
                    ? words.show_all : _fill(words.show_only_selected, {n: nTicked});
            }
        }

        /*{# The sort is stable, so values a count sort ties keep their order. #}*/
        function order(how) {
            if (how === sorted) return;
            sorted = how;
            ordered = values.map(function(_, i) { return i; });
            if (how) {
                var byCount = how === 'count-asc' || how === 'count-desc';
                ordered.sort(function(a, b) {
                    var by = byCount
                        ? counts[a][0] - counts[b][0]
                        : _OPTION_COLLATOR.compare(texts[a], texts[b]);
                    return how === 'desc' || how === 'count-desc' ? -by : by;
                });
            }
            narrow();
            markSort();
        }

        /*{# The button shows the order in force and is named for the one a #}*/
        /*{# click applies. #}*/
        function nextSort() { return sortCycle[(sortCycle.indexOf(sorted) + 1) % sortCycle.length]; }
        function markSort() {
            var label = words[_SORT_WORDS[nextSort()]];
            sortButton.setAttribute('data-sort', sorted);
            sortButton.setAttribute('aria-label', label);
            sortButton.title = label;
        }

        narrow();
        if (sortButton) markSort();

        function view() {
            return {query: search ? search.value : '', sort: sorted, only: selectedOnly};
        }

        function isOpen() { return popover.classList.contains('dbt-popover-open'); }
        function open(saved) {
            _floatPopover(popover);
            popover.classList.add('dbt-popover-open');
            if (search) {
                /*{# Held at no less than the drawn rows' width, nor the field it #}*/
                /*{# opens from: rows do not wrap, so the card would otherwise #}*/
                /*{# shrink and shift under the caret on each key. A floor, not a #}*/
                /*{# width: a menu reopened as the page loads is measured before #}*/
                /*{# the web font arrives, and has to grow when it does. #}*/
                narrow();
                popover.style.minWidth = Math.ceil(Math.max(popover.getBoundingClientRect().width,
                    _anchorBoxOf(el).getBoundingClientRect().width)) + 'px';
                if (saved) {
                    search.value = saved.query;
                    selectedOnly = saved.only;
                    order(saved.sort);
                    narrow();
                }
            }
            _positionPopoverFixed(el, popover);
            el.setAttribute('aria-expanded', 'true');
            if (search) search.focus();
        }
        function close() {
            popover.classList.remove('dbt-popover-open');
            _unfloatPopover(popover);
            el.setAttribute('aria-expanded', 'false');
            if (search) {
                search.value = '';
                selectedOnly = false;
                order('');
                narrow();
                popover.style.minWidth = '';
            }
        }
        el.setAttribute('aria-expanded', 'false');
        /*{# The click keeps bubbling: a host draws its own meaning on a board #}*/
        /*{# click — Cloud selects the authored element under it — and a control #}*/
        /*{# that swallows the event is the one thing on the board it cannot #}*/
        /*{# see. The outside-click handler below already spares the trigger it #}*/
        /*{# came from, so nothing here needs stopPropagation to stay open. #}*/
        _onValueGesture(el, function(e) {
            var pillX = e.target.closest('.dbt-select-pill-x');
            if (pillX) {
                remove(pillX.parentNode.getAttribute('data-value'));
                return;
            }
            if (isOpen()) close(); else open();
        });
        el.addEventListener('keydown', function(e) {
            if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); open(); }
        });
        if (search) {
            search.addEventListener('input', narrow);
            search.addEventListener('keydown', function(e) {
                if (e.key === 'Backspace' && multi && !search.value) {
                    var last = _committedList(el).pop();
                    if (last === undefined) return;
                    e.preventDefault();
                    remove(last);
                    return;
                }
                if (e.key !== 'Enter' || !search.value) return;
                e.preventDefault();
                var first = popover.querySelector('.dbt-select-option:not([hidden]):not([data-unset])');
                if (first) first.click();
            });
            sortButton.addEventListener('click', function() {
                order(nextSort());
                search.focus();
            });
        }
        if (only) {
            only.addEventListener('click', function() {
                selectedOnly = !selectedOnly;
                narrow();
                search.focus();
            });
        }
        /*{# A multiselect commits a list, so it toggles members and stays open; #}*/
        /*{# a select commits one value and closes. Binding both as "pick one" #}*/
        /*{# silently narrowed every multiselect to its first choice. #}*/
        popover.addEventListener('click', function(e) {
            var chipX = e.target.closest('.dbt-select-chip-x');
            if (chipX) {
                remove(chipX.parentNode.getAttribute('data-value'));
                search.focus();
                return;
            }
            var opt = e.target.closest('.dbt-select-option');
            if (!opt) return;
            if (!multi) {
                close();
                _drawCommitted(el, opt.hasAttribute('data-unset')
                    ? el.getAttribute('data-dbt-unset-label') : shown(opt.getAttribute('data-value')));
                updateVariable(name, opt.getAttribute('data-value'));
                return;
            }
            var value = opt.getAttribute('data-value');
            var committed = _committedList(el);
            /*{# The unset row is the way out, so it closes; a member toggles and #}*/
            /*{# stays open for the next pick. #}*/
            commit(opt.hasAttribute('data-unset') ? []
                : committed.indexOf(value) === -1 ? committed.concat([value])
                : committed.filter(function(v) { return v !== value; }),
                opt.hasAttribute('data-unset'));
        });

        /*{# Every change to a multiselect — a row, a pill's x, Backspace — lands #}*/
        /*{# here. Empty commits '' either way: one spelling of "nothing", which #}*/
        /*{# the server reads as the empty list. #}*/
        function commit(nextChosen, closing) {
            /*{# A required control with no default has no legal empty state: #}*/
            /*{# committing one renders the next page with no board, and so no #}*/
            /*{# control to get back from. Refuse — nothing has changed yet. #}*/
            if (!nextChosen.length && el.getAttribute('data-dbt-can-unset') !== 'true') return;
            chosen = nextChosen;
            narrow();
            if (closing) close();
            else if (isOpen() && search) search.focus();
            /*{# The render's own summary, ahead of it: the count, then the first tick. #}*/
            /*{# The render also cuts it to the field; this draws it whole meanwhile. #}*/
            _drawCommitted(el, chosen.length > 1
                ? _fill(words.selection_summary, {first: shown(chosen[0]), n: chosen.length})
                : chosen.length ? shown(chosen[0]) : el.getAttribute('data-dbt-unset-label'));
            _drawPills(el, chosen, words);
            if (field) chips(chosen);
            updateVariable(name, chosen.length ? chosen : '');
        }

        function remove(value) {
            commit(_committedList(el).filter(function(v) { return String(v) !== value; }), false);
        }

        /*{# The open field's pills, in the order they were picked, before the #}*/
        /*{# search: the field wraps them and the menu grows down, never wider. #}*/
        function chips(chosen) {
            field.querySelectorAll('.dbt-select-chip').forEach(function(chip) { chip.remove(); });
            chosen.forEach(function(v) {
                var chip = document.createElement('span');
                chip.className = 'dbt-select-chip';
                chip.setAttribute('data-value', v);
                var label = document.createElement('span');
                label.className = 'dbt-select-chip-label';
                label.textContent = shown(v);
                label.title = shown(v);
                var x = document.createElement('button');
                x.type = 'button';
                x.className = 'dbt-select-chip-x';
                x.setAttribute('aria-label', _fill(words.remove_value, {value: shown(v)}));
                chip.append(label, x);
                field.insertBefore(chip, search);
            });
        }

        if (multi) {
            _drawPills(el, _committedList(el), words);
            if (field) chips(_committedList(el));
            /*{# Pills are measured in the board's font; one that arrives after #}*/
            /*{# this measured the fallback, so they are packed again. #}*/
            if (document.fonts) {
                document.fonts.ready.then(function() {
                    if (el.isConnected) _drawPills(el, _committedList(el), words);
                });
            }
        }
        _registerPopover({trigger: el, popover: popover, isOpen: isOpen, open: open, close: close, view: view});
    }

    /*{# The value the chrome drew for a field: the text placed at or past the #}*/
    /*{# field's own x, which is what place() sizes the lifted input from too. #}*/
    function _drawnValueText(el, field) {
        var drawnX = field && parseFloat(field.getAttribute('x'));
        if (!(drawnX >= 0)) return null;
        /*{# A label above its field shares the field's x; its baseline sits above the field. #}*/
        var drawnY = parseFloat(field.getAttribute('y'));
        return Array.prototype.filter.call(el.querySelectorAll('text'), function(t) {
            return parseFloat(t.getAttribute('x')) >= drawnX
                && parseFloat(t.getAttribute('y')) > drawnY;
        })[0] || null;
    }

    /*{# Draw what was committed now: the render that carries it is a round #}*/
    /*{# trip away, and until it lands the drawing would still read the value #}*/
    /*{# the user just replaced — a menu closed on a pick and still showing #}*/
    /*{# the old one while the charts spin. The text is the caption the render #}*/
    /*{# will draw, so the swap changes nothing the eye can see. #}*/
    function _drawCommitted(el, text) {
        var drawn = _drawnValueText(el, el.querySelector('[data-dbt-field]'));
        if (drawn) drawn.textContent = text;
    }

    function _numberBounds(el) {
        function read(attr) {
            var v = parseFloat(el.getAttribute('data-dbt-' + attr));
            return isNaN(v) ? null : v;
        }
        return {min: read('min'), max: read('max'), step: read('step')};
    }

    function _constrainNumber(text, bounds) {
        if (text === '') return text;
        var v = parseFloat(text);
        if (isNaN(v)) return text;
        if (bounds.min !== null && v < bounds.min) v = bounds.min;
        if (bounds.max !== null && v > bounds.max) v = bounds.max;
        if (bounds.step > 0) {
            var base = bounds.min !== null ? bounds.min : 0;
            v = base + Math.round((v - base) / bounds.step) * bounds.step;
            if (bounds.max !== null && v > bounds.max) v -= bounds.step;
            v = parseFloat(v.toFixed(6));
        }
        return String(v);
    }

    /*{# Text entry lifts to a native input rather than being drawn. A caret, #}*/
    /*{# selection, IME, and a mobile keyboard are not things to reimplement in #}*/
    /*{# SVG. The overlay is page-level and native-size — the same rule the #}*/
    /*{# menus follow — so it never inherits the board's scale, and it is #}*/
    /*{# transient, so nothing persistent is positioned against a scaled board. #}*/
    function _bindTextEntry(el, name, inputType) {
        function lift() {
            if (document.querySelector('.dbt-variable-overlay')) return;
            var field = el.querySelector('[data-dbt-field]');

            var input = document.createElement('input');
            input.className = 'dbt-variable-overlay';
            /*{# On the page, outside the strip: it takes the strip's ink by copy. #}*/
            var strip = el.closest('[data-dbt-variables]');
            if (strip) copyCustomProperties(strip, input);
            input.type = inputType === 'number' ? 'number' : 'text';
            input.value = el.getAttribute('data-dbt-value') || '';
            var hint = el.getAttribute('data-dbt-placeholder');
            if (hint) input.placeholder = hint;
            /*{# The authored bounds ride on the group; the native input gets #}*/
            /*{# them for its spinner and validity, and commit() enforces them, #}*/
            /*{# since typing past a bound is something a number input allows. #}*/
            var bounds = _numberBounds(el);
            if (inputType === 'number') {
                ['min', 'max', 'step'].forEach(function(key) {
                    if (bounds[key] !== null) input[key] = String(bounds[key]);
                });
            }
            input.style.position = 'fixed';
            /*{# Painted as the field it covers, not as the page around the #}*/
            /*{# board: the field's own fill, and the ink a value is drawn in #}*/
            /*{# (published apart, since an emptied field draws its hint in the #}*/
            /*{# placeholder's). The drawn value hides while the input is up, so #}*/
            /*{# a transparent field shows the canvas under it, not two texts. #}*/
            input.style.background = field.getAttribute('fill');
            input.style.color = el.getAttribute('data-dbt-ink');
            var drawn = _drawnValueText(el, field);
            drawn.setAttribute('visibility', 'hidden');
            /*{# Placed from the field's client rect, and re-placed from it on #}*/
            /*{# every scroll and resize (_repositionOpenPopovers): a fixed #}*/
            /*{# element does not move with the document, so without that the #}*/
            /*{# field slid away under a scroll and the caret stayed behind, #}*/
            /*{# floating over whatever chart had scrolled up beneath it. #}*/
            function place() {
                var fieldRect = (field || el).getBoundingClientRect();
                input.style.left = fieldRect.left + 'px';
                input.style.top = fieldRect.top + 'px';
                input.style.width = fieldRect.width + 'px';
                input.style.height = fieldRect.height + 'px';
                /*{# Corners, type and inset from the drawing it covers, not from #}*/
                /*{# page tokens: those are page pixels, and the drawing is board #}*/
                /*{# units scaled to fit — so a 13px input over a board at 1.7x #}*/
                /*{# shrank the text the moment it was clicked. Everything here #}*/
                /*{# is scaled by the ratio the box itself was. #}*/
                var drawnWidth = field && parseFloat(field.getAttribute('width'));
                if (!(drawnWidth > 0)) return;
                var scale = fieldRect.width / drawnWidth;
                var rx = parseFloat(field.getAttribute('rx'));
                if (rx > 0) input.style.borderRadius = (rx * scale) + 'px';
                var drawnX = parseFloat(field.getAttribute('x'));
                var valueText = _drawnValueText(el, field);
                if (!valueText) return;
                var fontSize = parseFloat(valueText.getAttribute('font-size'));
                if (fontSize > 0) input.style.fontSize = (fontSize * scale) + 'px';
                var family = valueText.getAttribute('font-family');
                if (family) input.style.fontFamily = family;
                var inset = parseFloat(valueText.getAttribute('x')) - drawnX;
                if (inset >= 0) input.style.padding = '0 ' + (inset * scale) + 'px';
            }
            place();
            input.__dbtPlace = place;
            document.body.appendChild(input);
            /*{# While the input is up, the ring stays on the drawn field beneath #}*/
            /*{# it — the same rule, the same box, as a focused drawn control. #}*/
            /*{# The group cannot be :focus while its overlay is, so this marker #}*/
            /*{# is what the stylesheet reads in its place. #}*/
            el.setAttribute('data-dbt-active', '');
            input.focus();
            input.select();

            /*{# The popover's rule, for the control that has no popover. This #}*/
            /*{# click is still bubbling, and a host answers it synchronously — #}*/
            /*{# Cloud reveals the path in its code editor, which focuses the #}*/
            /*{# editor. That blurs this input, and a blur is how it commits and #}*/
            /*{# removes itself, so the field would vanish inside the click that #}*/
            /*{# opened it and a text variable would be untypable in Cloud. The #}*/
            /*{# user clicked the control: in this turn the caret is theirs. A #}*/
            /*{# real click away is a second gesture and still commits below. #}*/
            var liftTurn = true;
            setTimeout(function() { liftTurn = false; }, 0);

            var done = false;
            /*{# `keepCaret` is false when the blur came from another control #}*/
            /*{# taking focus: handing it back here would drag the ring off the #}*/
            /*{# control the user just clicked and onto this one. Enter and #}*/
            /*{# Escape end the edit with nowhere else to be, so those keep it. #}*/
            function commit(save, keepCaret) {
                if (done) return;
                done = true;
                var next = input.value;
                if (inputType === 'number') next = _constrainNumber(next, bounds);
                input.remove();
                el.removeAttribute('data-dbt-active');
                drawn.removeAttribute('visibility');
                if (keepCaret && el.focus) el.focus();
                if (save && next !== (el.getAttribute('data-dbt-value') || '')) {
                    _drawCommitted(el, next || hint || '');
                    updateVariable(name, next);
                }
            }
            input.__dbtOwner = el;
            input.__dbtDismiss = function() {
                done = true;
                input.remove();
                el.removeAttribute('data-dbt-active');
                drawn.removeAttribute('visibility');
            };
            input.addEventListener('blur', function(e) {
                /*{# A blur with somewhere to go is another control claiming the #}*/
                /*{# caret; one without is a click on nothing, and the control #}*/
                /*{# this input covers is where focus belongs. #}*/
                var elsewhere = !!e.relatedTarget;
                /*{# The liftTurn grace below is for the *host* focusing its own #}*/
                /*{# UI on the way in. Another drawn control is not that: it is #}*/
                /*{# the user moving on, and reclaiming the caret from it would #}*/
                /*{# leave this input mounted behind the menu they just opened. #}*/
                var toAnotherControl = elsewhere
                    && e.relatedTarget.closest
                    && e.relatedTarget.closest('[data-dbt-variable]')
                    && e.relatedTarget.closest('[data-dbt-variable]') !== el;
                if (!liftTurn || done || toAnotherControl) { commit(true, !elsewhere); return; }
                /*{# The host's own focus call is mid-flight — it blurs this #}*/
                /*{# input on its way in, so focusing back from inside the blur #}*/
                /*{# loses the race and it lands there anyway. Take the caret in #}*/
                /*{# the next turn, once that call has finished. #}*/
                setTimeout(function() { if (!done) input.focus(); }, 0);
            });
            input.addEventListener('keydown', function(e) {
                if (e.key === 'Enter') { e.preventDefault(); commit(true, true); }
                else if (e.key === 'Escape') { e.preventDefault(); commit(false, true); }
            });
        }
        _onValueGesture(el, lift);
        el.addEventListener('keydown', function(e) {
            if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); lift(); }
        });
    }

    /*{# Slider commits in SVG: the track is drawn, so the pointer math happens #}*/
    /*{# in the board's own coordinates and nothing is overlaid at all. #}*/
    function _bindSlider(el, name) {
        var track = el.querySelector('[data-dbt-ornament="slider"]');
        if (!track) return;

        /*{# The drawn track is too thin to aim at, and the thumb takes no #}*/
        /*{# events: this band around it is what a pointer actually lands on. #}*/
        var grip = document.createElementNS('http://www.w3.org/2000/svg', 'rect');
        grip.setAttribute('x', track.getAttribute('x'));
        grip.setAttribute('y', parseFloat(track.getAttribute('y')) - 8);
        grip.setAttribute('width', track.getAttribute('width'));
        grip.setAttribute('height', parseFloat(track.getAttribute('height')) + 16);
        grip.setAttribute('fill', 'transparent');
        track.after(grip);

        function bounds() {
            var min = parseFloat(el.getAttribute('data-dbt-min'));
            var max = parseFloat(el.getAttribute('data-dbt-max'));
            var step = parseFloat(el.getAttribute('data-dbt-step'));
            if (isNaN(min) || isNaN(max) || max <= min) return null;
            return {min: min, max: max, step: (isNaN(step) || step <= 0) ? 1 : step};
        }

        /*{# Trim the float noise a fractional step introduces, without #}*/
        /*{# inventing precision the step does not have. #}*/
        function tidy(value) { return parseFloat(value.toFixed(6)); }

        /*{# On the track, not the group: the label sits left of the track, so a #}*/
        /*{# click there maps to a negative fraction, clamps to 0, and silently #}*/
        /*{# re-filters the board to the slider's minimum. Only the track is a #}*/
        /*{# position the user meant to pick. Keys stay on the group, which is #}*/
        /*{# what holds focus. #}*/
        function valueAt(clientX) {
            var b = bounds();
            if (!b) return null;
            var rect = track.getBoundingClientRect();
            if (!rect.width) return null;
            var fraction = Math.min(Math.max((clientX - rect.left) / rect.width, 0), 1);
            var raw = b.min + Math.round((fraction * (b.max - b.min)) / b.step) * b.step;
            return tidy(Math.min(Math.max(raw, b.min), b.max));
        }

        /*{# The track's own drawn x/width, so a position lands in board units #}*/
        /*{# — the client rect is in page pixels and the board scales. #}*/
        function xAt(value) {
            var b = bounds();
            var x = parseFloat(track.getAttribute('x'));
            var w = parseFloat(track.getAttribute('width'));
            if (!b || isNaN(x) || isNaN(w)) return null;
            return x + w * ((value - b.min) / (b.max - b.min));
        }

        /*{# Move the drawn thumb and its value while the pointer is down. The #}*/
        /*{# commit is a board re-render, so doing one per pointermove would be #}*/
        /*{# a render storm — the drawing follows locally and the value commits #}*/
        /*{# on release. #}*/
        var thumb = el.querySelector('[data-dbt-ornament="slider-thumb"]');
        var readout = el.querySelector('[data-dbt-ornament="slider-value"]');
        function previewAt(value) {
            var cx = xAt(value);
            if (cx === null) return;
            if (thumb) thumb.setAttribute('cx', cx);
            if (readout) readout.textContent = String(value);
        }

        /*{# A hovering pointer reads the value it would pick, in a tip over #}*/
        /*{# the thumb's spot: the readout beside the track keeps the committed #}*/
        /*{# value until a press moves the thumb. HTML on the body rather than #}*/
        /*{# SVG in the strip, which sits at the board's top edge and would clip #}*/
        /*{# anything drawn above it. Styled as the board's chart tooltips are. #}*/
        var tip = null;
        function showTip(value) {
            var cx = xAt(value);
            if (cx === null) return;
            if (!tip) {
                /*{# A control in a mounted menu finds the board's root through its strip. #}*/
                var holder = el.closest('[data-dbt-variables]');
                var root = ((holder && holder.__dbtSource) || el).closest('[data-dbt-tooltip-style]');
                var ts = JSON.parse(root.dataset.dbtTooltipStyle);
                tip = document.createElement('div');
                tip.className = 'dbt-slider-tip';
                tip.setAttribute('data-dbt-ornament', 'slider-tip');
                tip.setAttribute('role', 'tooltip');
                tip.style.background = ts.background;
                tip.style.color = ts.value.font.color;
                tip.style.border = ts.border.width + 'px solid ' + ts.border.color;
                tip.style.borderRadius = ts.border.radius + 'px';
                tip.style.fontSize = ts.font.size + 'px';
                tip.style.fontFamily = root.dataset.dbtFontFamily;
                tip.style.padding = ts.padding.top + 'px ' + ts.padding.right + 'px ' + ts.padding.bottom + 'px ' + ts.padding.left + 'px';
                tip.style.lineHeight = String(ts.lineHeight);
                /*{# chart_interactivity.js's styleTooltip draws the same shadow. #}*/
                tip.style.boxShadow = ts.shadow.visible ? '0 10px 25px rgba(15, 23, 42, 0.25)' : 'none';
                tip.style.display = 'block';
                document.body.appendChild(tip);
            }
            tip.textContent = String(value);
            /*{# Board units to page pixels through the track's own scale. #}*/
            var rect = track.getBoundingClientRect();
            var scale = rect.width / parseFloat(track.getAttribute('width'));
            var left = rect.left + (cx - parseFloat(track.getAttribute('x'))) * scale;
            tip.style.left = (left - tip.offsetWidth / 2) + 'px';
            /*{# Below the track when the frame has no room above it — an #}*/
            /*{# embedded board can start at the very top of its frame. #}*/
            var above = rect.top - 10 * scale - tip.offsetHeight;
            tip.style.top = (above < 0 ? rect.bottom + 10 * scale : above) + 'px';
        }
        /*{# Removed, not hidden: a commit redraws the board and binds a new #}*/
        /*{# slider, so a kept tip would be orphaned on the body. #}*/
        function hideTip() {
            if (tip) tip.remove();
            tip = null;
        }

        /*{# Pointer events rather than click: a slider you cannot drag reads as #}*/
        /*{# broken, and `click` alone gave no drag at all. Capture keeps the #}*/
        /*{# gesture on the slider once it starts, so leaving it mid-drag keeps #}*/
        /*{# sliding instead of dropping the pointer. #}*/
        var dragging = false;
        el.addEventListener('pointerdown', function(e) {
            if (e.target !== grip && e.target !== track) return;
            var value = valueAt(e.clientX);
            if (value === null) return;
            dragging = true;
            if (e.target.setPointerCapture && e.pointerId !== undefined) {
                try { e.target.setPointerCapture(e.pointerId); } catch (err) { /*{# unsupported #}*/ }
            }
            previewAt(value);
            showTip(value);
        });
        el.addEventListener('pointermove', function(e) {
            if (!dragging && e.target !== grip && e.target !== track) return;
            var value = valueAt(e.clientX);
            if (value === null) return;
            if (dragging) previewAt(value);
            showTip(value);
        });
        grip.addEventListener('pointerleave', function() { if (!dragging) hideTip(); });
        function release(e) {
            if (!dragging) return;
            dragging = false;
            hideTip();
            var value = valueAt(e.clientX);
            if (value !== null) updateVariable(name, value);
        }
        el.addEventListener('pointerup', release);
        el.addEventListener('pointercancel', function() {
            dragging = false;
            hideTip();
            var committed = parseFloat(el.getAttribute('data-dbt-value'));
            if (!isNaN(committed)) previewAt(committed);
        });

        el.addEventListener('keydown', function(e) {
            var b = bounds();
            var current = parseFloat(el.getAttribute('data-dbt-value'));
            if (!b || isNaN(current)) return;
            var next = null;
            if (e.key === 'ArrowRight' || e.key === 'ArrowUp') next = current + b.step;
            else if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') next = current - b.step;
            else if (e.key === 'Home') next = b.min;
            else if (e.key === 'End') next = b.max;
            if (next === null) return;
            e.preventDefault();
            updateVariable(name, tidy(Math.min(Math.max(next, b.min), b.max)));
        });
    }

    /*{# ── Daterange preset + calendar machinery ──────────────────────────── #}*/

    /*{# The words this runtime prints come from the board's language, which the #}*/
    /*{# strip carries as `data-dbt-language` (a JSON object keyed by word); the #}*/
    /*{# page cannot fetch the catalog. Stored renders without the attribute are English: #}*/
    /*{# they get the English slice controls_english.js ships. #}*/
    /*{# A word the strip does not carry is English (controls_english.js): a #}*/
    /*{# stored render carries its own release's words, and the runtime is #}*/
    /*{# always current, so it can ask for a word that render predates. #}*/
    function _words(node) {
        var strip = node.closest('[data-dbt-variables]');
        var raw = strip && strip.getAttribute('data-dbt-language');
        return Object.assign({}, window.dbtControlsEnglish, raw ? JSON.parse(raw) : {});
    }

    /*{# The month grid and its range picking are calendar.js's, shared with #}*/
    /*{# the table runtime's date filter. #}*/
    var _cal = window.dbtCalendar;
    var toISO = _cal.toISO;
    var fromISO = _cal.fromISO;
    var _fill = _cal.fill;

    /*{# The captions the render draws for a committed date and date range, #}*/
    /*{# from the same words and short month names it uses, so a pick reads #}*/
    /*{# the same before and after the render that carries it lands. #}*/
    function _dateLabel(d, words, locale) {
        return _fill(words.date, {
            day: d.getDate(), month: locale.shortMonths[d.getMonth()], year: d.getFullYear()
        });
    }

    function _rangeLabel(s, e, words, locale) {
        if (s.getTime() === e.getTime()) return _dateLabel(s, words, locale);
        if (s.getFullYear() === e.getFullYear() && s.getMonth() === e.getMonth()) {
            return _fill(words.range_same_month, {
                start_day: s.getDate(), end_day: e.getDate(),
                month: locale.shortMonths[s.getMonth()], year: s.getFullYear()
            });
        }
        var start = s.getFullYear() === e.getFullYear()
            ? _fill(words.date_no_year, {day: s.getDate(), month: locale.shortMonths[s.getMonth()]})
            : _dateLabel(s, words, locale);
        return _fill(words.range, {start: start, end: _dateLabel(e, words, locale)});
    }

    /*{# Each published group followed by a divider, then 'custom'. A preset #}*/
    /*{# arrives with its label; 'custom' is a word of the language. #}*/
    function buildRail(railEl, words, groups, onPick) {
        railEl.innerHTML = '';
        function button(id, label) {
            var btn = document.createElement('button');
            btn.type = 'button';
            btn.textContent = label;
            btn.dataset.preset = id;
            btn.addEventListener('click', function() { onPick(id); });
            railEl.appendChild(btn);
        }
        groups.forEach(function(group) {
            group.forEach(function(p) { button(p.id, p.label); });
            var div = document.createElement('div');
            div.className = 'dbt-preset-divider';
            railEl.appendChild(div);
        });
        button('custom', words.custom);
    }

    function markRailActive(railEl, presetId) {
        railEl.querySelectorAll('button').forEach(function(b) {
            b.classList.toggle('dbt-preset-active', b.dataset.preset === presetId);
        });
    }

    /*{# Build the daterange popover once at bind time and append to document.body. #}*/
    /*{# Follows _buildSelectPopover: page-level, never inside the board. #}*/
    /*{# Returns the popover element; the calendar state lives in the closure. #}*/
    function _bindDateRange(el, name) {
        var words = _words(el);
        var canUnset = el.getAttribute('data-dbt-can-unset') === 'true';

        /*{# Each preset's [start, end] as the render resolved it. #}*/
        var presetGroups = JSON.parse(el.getAttribute('data-dbt-presets') || '[]');
        var presetRanges = {};
        var presetLabels = {};
        presetGroups.forEach(function(group) {
            group.forEach(function(p) { presetRanges[p.id] = p.range; presetLabels[p.id] = p.label; });
        });
        var locale = JSON.parse(el.getAttribute('data-dbt-time-locale'));
        /*{# A committed preset the menu leaves out still seeds the calendar. #}*/
        var offMenu = JSON.parse(el.getAttribute('data-dbt-preset-off-menu') || 'null');
        if (offMenu) presetRanges[offMenu.id] = offMenu.range;

        var active = null;   /*{# rail entry: a preset id, 'custom', or null #}*/

        var popover = document.createElement('div');
        popover.className = 'dbt-popover dbt-daterange-popover';

        var rail = document.createElement('div');
        rail.className = 'dbt-preset-rail';
        popover.appendChild(rail);

        var calEl = document.createElement('div');
        calEl.className = 'dbt-calendar-area';
        calEl.setAttribute('data-dbt-time-locale', el.getAttribute('data-dbt-time-locale'));
        popover.appendChild(calEl);

        document.body.appendChild(popover);

        /*{# Lingering-popover pattern: auto-commit on second pick; Apply only #}*/
        /*{# closes. Clear is gated on canUnset — a required control must never #}*/
        /*{# offer a path to the empty state. #}*/
        function footer(range) {
            var foot = document.createElement('div');
            foot.className = 'dbt-cal-footer';
            /*{# `all_time` is a value with neither end, so the range alone can't tell. #}*/
            if (canUnset && (range[0] !== null || range[1] !== null || presetRanges[active])) {
                var clearAction = document.createElement('button');
                clearAction.type = 'button';
                clearAction.className = 'dbt-cal-action';
                clearAction.setAttribute('data-action', 'clear');
                clearAction.textContent = words.clear;
                foot.appendChild(clearAction);
            }
            var applyAction = document.createElement('button');
            applyAction.type = 'button';
            applyAction.className = 'dbt-cal-action dbt-cal-action-primary';
            applyAction.setAttribute('data-action', 'apply');
            applyAction.textContent = words.apply;
            foot.appendChild(applyAction);
            foot.addEventListener('click', function(e) {
                var btn = e.target.closest('[data-action]');
                if (!btn) return;
                var action = btn.getAttribute('data-action');
                if (action === 'clear') {
                    /*{# Terminal, like a select's All row: closed before the #}*/
                    /*{# commit, so the menu is not open when the render lands #}*/
                    /*{# and does not come back with it. open() re-seeds the #}*/
                    /*{# calendar from the committed value, so nothing to reset. #}*/
                    close();
                    _drawCommitted(el, el.getAttribute('data-dbt-unset-label'));
                    updateVariable(name, '');
                } else if (action === 'apply') {
                    close();
                }
            });
            return foot;
        }

        var picker = _cal.rangePicker(calEl, words, {
            onPick: function(range) {
                if (range[0] && range[1]) {
                    active = 'custom';
                    _drawCommitted(el, _rangeLabel(range[0], range[1], words, locale));
                    updateVariable(name, [toISO(range[0]), toISO(range[1])]);
                } else {
                    active = null;
                }
            },
            footer: footer,
            afterBuild: function() { markRailActive(rail, active); },
        });

        function isOpen() { return popover.classList.contains('dbt-popover-open'); }
        function open() {
            /*{# Re-seed every open so a commit from elsewhere (publishCommitted #}*/
            /*{# writes back data-dbt-value) is reflected in the popover's state. #}*/
            var raw = el.getAttribute('data-dbt-value') || '';
            var range = [null, null];
            active = null;
            var parsed = null;
            try { parsed = JSON.parse(raw); } catch (ex) {}
            if (!Array.isArray(parsed) && presetRanges[raw]) {
                active = raw;
                parsed = presetRanges[raw];
            }
            if (Array.isArray(parsed) && parsed.length === 2) {
                /*{# One set end is a value too (the chip reads From/Until), #}*/
                /*{# so either end alone seeds the calendar. #}*/
                range = [fromISO(String(parsed[0])), fromISO(String(parsed[1]))];
                if (!active && range[0] && range[1]) active = 'custom';
            }
            picker.show(range);
            _floatPopover(popover);
            popover.classList.add('dbt-popover-open');
            _positionPopoverFixed(el, popover);
            el.setAttribute('aria-expanded', 'true');
        }
        function close() {
            popover.classList.remove('dbt-popover-open');
            _unfloatPopover(popover);
            el.setAttribute('aria-expanded', 'false');
        }
        el.setAttribute('aria-expanded', 'false');
        /*{# Bubbles, for the reason the select's trigger does. #}*/
        _onValueGesture(el, function() {
            if (isOpen()) close(); else open();
        });
        el.addEventListener('keydown', function(e) {
            if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); open(); }
        });

        /*{# DOM rebuilds inside the popover (a day pick, month nav) replace cells, #}*/
        /*{# making the just-clicked node a detached orphan. Without stopPropagation #}*/
        /*{# the document outside-click handler sees the click land on a node whose #}*/
        /*{# trigger.contains(target) is false and closes the popover. #}*/
        popover.addEventListener('click', function(e) { e.stopPropagation(); });

        buildRail(rail, words, presetGroups, function(id) {
            /*{# 'custom' only highlights: the days are picked on the calendar. #}*/
            if (id === 'custom') {
                active = id;
                markRailActive(rail, active);
                return;
            }
            /*{# A preset is terminal, closed before the commit as Clear is. #}*/
            close();
            _drawCommitted(el, presetLabels[id]);
            updateVariable(name, id);
        });

        _registerPopover({trigger: el, popover: popover, isOpen: isOpen, open: open, close: close});
    }

    /*{# Single-date popover: daterange's own calendar in one-endpoint mode. No #}*/
    /*{# preset rail (a preset like "Last 7 days" names a range, not a day) and #}*/
    /*{# no Apply — there is only one endpoint to pick, so a click commits and #}*/
    /*{# closes immediately rather than waiting for a second gesture. #}*/
    function _bindDate(el, name) {
        var words = _words(el);
        var locale = JSON.parse(el.getAttribute('data-dbt-time-locale'));
        var canUnset = el.getAttribute('data-dbt-can-unset') === 'true';

        var selected  = null;
        var viewMonth = new Date();

        var popover = document.createElement('div');
        popover.className = 'dbt-popover';

        var calEl = document.createElement('div');
        calEl.className = 'dbt-calendar-area';
        calEl.setAttribute('data-dbt-time-locale', el.getAttribute('data-dbt-time-locale'));
        popover.appendChild(calEl);

        document.body.appendChild(popover);

        function isOpen() { return popover.classList.contains('dbt-popover-open'); }
        function open() {
            /*{# Re-seed every open so a commit from elsewhere (publishCommitted #}*/
            /*{# writes back data-dbt-value) is reflected in the popover's state. #}*/
            var raw = el.getAttribute('data-dbt-value') || '';
            selected = fromISO(raw);
            viewMonth = selected ? new Date(selected.getFullYear(), selected.getMonth(), 1) : new Date();
            rebuildCalendar();
            _floatPopover(popover);
            popover.classList.add('dbt-popover-open');
            _positionPopoverFixed(el, popover);
            el.setAttribute('aria-expanded', 'true');
        }
        function close() {
            popover.classList.remove('dbt-popover-open');
            _unfloatPopover(popover);
            el.setAttribute('aria-expanded', 'false');
        }
        el.setAttribute('aria-expanded', 'false');
        _onValueGesture(el, function() {
            if (isOpen()) close(); else open();
        });
        el.addEventListener('keydown', function(e) {
            if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); open(); }
        });

        /*{# Same reason as _bindDateRange: a month-nav or day-pick rebuild #}*/
        /*{# replaces the clicked node, and without this the document #}*/
        /*{# outside-click handler would see the click land outside the trigger #}*/
        /*{# and close the popover it just landed in. #}*/
        popover.addEventListener('click', function(e) { e.stopPropagation(); });

        function rebuildCalendar() {
            _cal.grid(calEl, words, viewMonth,
                function(dt) { pickDay(dt.getTime()); },
                function(newMonth) { viewMonth = newMonth; rebuildCalendar(); }
            );

            if (selected) {
                var picked = calEl.querySelector('[data-day="' + selected.getTime() + '"]');
                if (picked) picked.classList.add('dbt-selected');
            }

            /*{# Today always renders, unlike Clear (gated on canUnset) — do #}*/
            /*{# not add that gate here, a required field still needs a way #}*/
            /*{# to reach today. No Apply: a single day commits on its own #}*/
            /*{# click, there is no second endpoint to wait for. #}*/
            var footer = document.createElement('div');
            footer.className = 'dbt-cal-footer';
            if (canUnset && selected !== null) {
                var clearAction = document.createElement('button');
                clearAction.type = 'button';
                clearAction.className = 'dbt-cal-action';
                clearAction.setAttribute('data-action', 'clear');
                clearAction.textContent = words.clear;
                footer.appendChild(clearAction);
            }
            var todayAction = document.createElement('button');
            todayAction.type = 'button';
            todayAction.className = 'dbt-cal-action';
            todayAction.setAttribute('data-action', 'today');
            todayAction.textContent = words.today;
            footer.appendChild(todayAction);
            footer.addEventListener('click', function(e) {
                var action = e.target.closest('[data-action]');
                if (!action) return;
                if (action.getAttribute('data-action') === 'clear') {
                    close();
                    _drawCommitted(el, el.getAttribute('data-dbt-unset-label'));
                    updateVariable(name, '');
                } else if (action.getAttribute('data-action') === 'today') {
                    pickDay(_cal.startOfToday().getTime());
                }
            });
            calEl.appendChild(footer);
        }

        function pickDay(timestamp) {
            var dt = new Date(timestamp);
            selected = dt;
            close();
            _drawCommitted(el, _dateLabel(dt, words, locale));
            updateVariable(name, toISO(dt));
        }

        _registerPopover({trigger: el, popover: popover, isOpen: isOpen, open: open, close: close});
    }

    function _bindCheckbox(el, name) {
        function toggle() {
            var checked = el.getAttribute('data-dbt-checked') === 'true';
            updateVariable(name, !checked);
        }
        _onValueGesture(el, toggle);
        el.addEventListener('keydown', function(e) {
            if (e.key === ' ' || e.key === 'Enter') { e.preventDefault(); toggle(); }
        });
    }

    /*{# A button row is a radio group of links; clicking already works, this adds the #}*/
    /*{# keyboard. Arrows only move focus: a selection re-renders the board. #}*/
    function _bindButtons(el) {
        var segments = Array.prototype.slice.call(el.querySelectorAll('[data-dbt-segment]'));
        if (!segments.length) return;
        var start = segments.filter(function(s) {
            return s.getAttribute('aria-checked') === 'true';
        })[0] || segments[0];
        segments.forEach(function(segment) {
            segment.setAttribute('tabindex', segment === start ? '0' : '-1');
        });
        el.addEventListener('keydown', function(e) {
            var at = segments.indexOf(document.activeElement);
            if (at < 0) return;
            var step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
            if (step !== undefined) {
                e.preventDefault();
                var next = segments[(at + step + segments.length) % segments.length];
                segments.forEach(function(segment) {
                    segment.setAttribute('tabindex', segment === next ? '0' : '-1');
                });
                next.focus();
            } else if (e.key === ' ' || e.key === 'Enter') {
                e.preventDefault();
                segments[at].dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }));
            }
        });
    }

    /*{# Give one drawn control its semantics and its handlers. Returns whether #}*/
    /*{# it was newly bound, so mount() can report real work. #}*/
    function bindControl(el) {
        if (el.hasAttribute('data-dbt-bound')) return false;
        var name = el.getAttribute('data-dbt-variable');
        if (!name) return false;
        var input = el.getAttribute('data-dbt-input') || '';

        el.setAttribute('data-dbt-bound', 'true');
        /*{# A control the author gated off gets its semantics but no handlers #}*/
        /*{# and no tab stop: announcing it operable when it is not is worse #}*/
        /*{# than leaving it out of the tab order. #}*/
        if (el.getAttribute('data-dbt-enabled') === 'false') {
            el.setAttribute('aria-disabled', 'true');
            el.setAttribute('role', _ROLE_BY_INPUT[input] || 'button');
            return true;
        }
        if (el.getAttribute('data-dbt-form') === 'buttons') {
            el.setAttribute('role', 'radiogroup');
            /*{# A timespan button row draws no label, so only the control's own text counts. #}*/
            var own = el.querySelector(':scope > text');
            if (own) el.setAttribute('aria-label', own.textContent.replace(/:$/, ''));
            _bindButtons(el);
            return true;
        }
        el.setAttribute('tabindex', '0');
        el.setAttribute('role', _ROLE_BY_INPUT[input] || 'button');
        if (input === 'checkbox') {
            el.setAttribute('aria-checked', el.getAttribute('data-dbt-checked') || 'false');
        }
        var label = _controlLabel(el);
        if (label) el.setAttribute('aria-label', label);

        if (input === 'checkbox') _bindCheckbox(el, name);
        else if (input === 'select' || input === 'multiselect' || input === 'radio') {
            _bindSelect(el, name);
        } else if (input === 'daterange') _bindDateRange(el, name);
        else if (input === 'date' || input === 'datepicker') _bindDate(el, name);
        else if (input === 'slider') _bindSlider(el, name);
        else if (input === 'text' || input === 'input' || input === 'textarea'
                 || input === 'number') {
            _bindTextEntry(el, name, input);
        }

        return true;
    }

    /*{# The reset item commits the default for every control drawn in its #}*/
    /*{# strip and drops the legend view of every chart on its board. Hidden #}*/
    /*{# variables are not drawn there, and they carry link context the #}*/
    /*{# viewer cannot see, so they keep their values. #}*/
    function bindReset(el) {
        if (el.hasAttribute('data-dbt-bound')) return;
        el.setAttribute('data-dbt-bound', 'true');
        el.setAttribute('role', 'button');
        el.setAttribute('aria-label', el.textContent.trim());
        /*{# Every filter is at its default: nothing to undo, so no tab stop. #}*/
        if (el.getAttribute('data-dbt-enabled') === 'false') {
            el.setAttribute('aria-disabled', 'true');
            return;
        }
        el.setAttribute('tabindex', '0');
        function reset() { _clearAll(el.closest('[data-dbt-variables]'), el.closest('[data-dbt-board]')); }
        el.addEventListener('click', reset);
        el.addEventListener('keydown', function(e) {
            if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); reset(); }
        });
    }

    /*{# ── Two folded forms, which look nothing alike ──
       A float board draws nothing: the board carries the hidden menu of every
       filter and the words the chip is built from. This builds the chip as HTML
       in a lane fixed at its section's content right edge, level with the
       title's first line, so it is the UI's size whatever the board's scale
       and sticks while its section scrolls past: "Reset all" (when something is set) and the
       Filters button. The lane takes no click itself. The menu is a child of the
       button's bar, so it travels with the button; opening it moves the drawn
       menu into its own <svg> at scale 1, and it reflows to fewer columns where
       the room is narrow. Every other board folds its strip to a read-only
       readout and one caret at its right end: no button, no menu, no hover. #}*/

    var SVG_NS = 'http://www.w3.org/2000/svg';
    var DEFAULT_INSET = 8;
    var FLOAT_STACK_GAP = 8;
    var HOVER_OPEN_MS = 150;
    var HOVER_CLOSE_MS = 300;
    var CHEVRON_UP_PATH = 'm18 15-6-6-6 6';
    var CHEVRON_DOWN_PATH = 'm6 9 6 6 6-6';
    var HIDDEN_FORM = '[data-dbt-fold-alt][display="none"], [data-dbt-variables][display="none"]';
    var _foldUnits = [];
    var FILTERS_ICON_PATH = 'M10 5H3M12 19H3M14 3v4M16 17v4M21 12h-9M21 19h-5M21 5h-7M8 10v4M8 12H3';
    var _filterStrips = [];
    var _filterWired = false;
    var _filterResize = null;

    function _store(key, value) {
        try {
            if (value === null) sessionStorage.removeItem(key);
            else sessionStorage.setItem(key, value);
        } catch (e) { /*{# sessionStorage may be unavailable #}*/ }
    }

    function _stored(key) {
        try { return sessionStorage.getItem(key); } catch (e) { return null; }
    }

    /*{# The host's keep-out margins at the chip's sides, as custom properties on #}*/
    /*{# the board container (or any ancestor, as `:root`). #}*/
    function floatInsets(board) {
        var style = getComputedStyle(board);
        var insets = {};
        ['right', 'left'].forEach(function(side) {
            var value = parseFloat(style.getPropertyValue('--dbt-float-inset-' + side));
            insets[side] = isNaN(value) ? DEFAULT_INSET : value;
        });
        return insets;
    }

    /*{# Where the host's pinned chrome (a fixed or sticky header or toolbar over #}*/
    /*{# the board) ends, in window pixels from its top: `--dbt-chrome-bottom` on #}*/
    /*{# the board or an ancestor. A host with no pinned chrome sets nothing, and #}*/
    /*{# a header that scrolls away with the page needs nothing: the board's own #}*/
    /*{# top already sits below it. #}*/
    function chromeBottom(board) {
        var value = parseFloat(getComputedStyle(board).getPropertyValue('--dbt-chrome-bottom'));
        return isNaN(value) ? 0 : value;
    }

    function scrollerOf(el) {
        var view = el.ownerDocument.defaultView;
        for (var node = el.parentElement; node && node !== el.ownerDocument.body; node = node.parentElement) {
            if (/(auto|scroll|overlay)/.test(view.getComputedStyle(node).overflowY)) return node;
        }
        return null;
    }

    function _within(area, other) {
        return {
            left: Math.max(area.left, other.left),
            top: Math.max(area.top, other.top),
            right: Math.min(area.right, other.right),
            bottom: Math.min(area.bottom, other.bottom)
        };
    }

    /*{# The part of the page a floating element may use, in viewport pixels: #}*/
    /*{# the scrolling container's visible box, never past the window. A board in #}*/
    /*{# an iframe sized to it (the Playground's preview) is scrolled by the #}*/
    /*{# page around the frame, so only the part of the frame that page shows #}*/
    /*{# counts; a frame from another origin has no frameElement and is its own #}*/
    /*{# window. #}*/
    function visibleArea(scroller, view) {
        view = view || window;
        var root = view.document.documentElement;
        var area = { left: 0, top: 0, right: root.clientWidth, bottom: root.clientHeight };
        if (scroller) {
            var rect = scroller.getBoundingClientRect();
            var left = rect.left + scroller.clientLeft;
            var top = rect.top + scroller.clientTop;
            area = _within(area, { left: left, top: top, right: left + scroller.clientWidth, bottom: top + scroller.clientHeight });
        }
        var frame = view.frameElement;
        if (!frame) return area;
        var outer = visibleArea(scrollerOf(frame), frame.ownerDocument.defaultView);
        var box = frame.getBoundingClientRect();
        return _within(area, {
            left: outer.left - box.left, top: outer.top - box.top,
            right: outer.right - box.left, bottom: outer.bottom - box.top
        });
    }

    function copyCustomProperties(from, to) {
        for (var i = 0; i < from.style.length; i++) {
            var name = from.style[i];
            if (name.indexOf('--') === 0) to.style.setProperty(name, from.style.getPropertyValue(name));
        }
    }

    /*{# Drop what belongs to a strip a re-render replaced: its lane and the #}*/
    /*{# observers on it. Returns the strips still in the document. #}*/
    function _dropOrphanedFilterParts() {
        var kept = _filterStrips.filter(function(ctl) { return ctl.strip.isConnected; });
        var keptUnits = _foldUnits.filter(function(unit) { return unit.start.isConnected; });
        var dropped = _filterStrips.filter(function(ctl) { return kept.indexOf(ctl) < 0; });
        dropped.forEach(function(ctl) {
            clearTimeout(ctl.openTimer);
            clearTimeout(ctl.closeTimer);
            ctl.lane.remove();
            _filterResize.unobserve(ctl.bar);
        });
        var droppedUnits = _foldUnits.filter(function(unit) { return keptUnits.indexOf(unit) < 0; });
        droppedUnits.forEach(function(unit) {
            unit.button.remove();
            if (unit.reset) unit.reset.remove();
        });
        dropped.concat(droppedUnits).forEach(function(part) {
            var shared = kept.concat(keptUnits).some(function(other) { return other.board === part.board; });
            if (!shared) _filterResize.unobserve(part.board);
        });
        dropped.forEach(function(ctl) {
            if (ctl.scroller && !kept.some(function(other) { return other.scroller === ctl.scroller; })) {
                _filterResize.unobserve(ctl.scroller);
            }
        });
        _filterStrips = kept;
        _foldUnits = keptUnits;
        return _filterStrips;
    }

    function _icon(path) {
        var icon = document.createElementNS(SVG_NS, 'svg');
        icon.setAttribute('viewBox', '0 0 24 24');
        icon.setAttribute('aria-hidden', 'true');
        var shape = document.createElementNS(SVG_NS, 'path');
        shape.setAttribute('d', path);
        icon.appendChild(shape);
        return icon;
    }

    /*{# ── Folding ──
       Every board with a filter and no float position draws both forms, the open
       strip and the folded bar; the one not shown sits in a wrapper with display
       none, its controls inert copies. One caret at the strip's right end swaps
       them: it shows one form and hides the other, moves everything under the
       filters by the difference of the two heights, and grows or shrinks the
       board's svg (and the boards around it) to match. #}*/
    function _numberAttr(el, name) { return parseFloat(el.getAttribute(name)); }

    function _foldUnit(start) {
        if (start.__dbtFold) return start.__dbtFold;
        var svg = start.ownerSVGElement;
        var wrapper = Array.prototype.find.call(svg.querySelectorAll('[data-dbt-fold-alt]'), function(group) {
            return group.ownerSVGElement === svg;
        });
        var forms = {};
        forms[start.getAttribute('data-dbt-fold-start')] = start;
        forms[wrapper.getAttribute('data-dbt-fold-alt')] = wrapper;
        var board = start.closest('[data-dbt-board]');
        var folded = forms.folded.hasAttribute('data-dbt-strip-key') ? forms.folded : forms.folded.querySelector('[data-dbt-strip-key]');
        var button = document.createElement('button');
        button.type = 'button';
        button.className = 'dbt-filter-fold';
        button.appendChild(_icon(CHEVRON_UP_PATH));
        button.style.color = forms.open.querySelector('text').getAttribute('fill');
        button.style.fontFamily = board.querySelector('[data-dbt-font-family]').getAttribute('data-dbt-font-family');
        /*{# A `block` strip's toggle says "Filters" and how many are set: the engine #}*/
        /*{# measured its room for those words, and draws the same ones in both forms. #}*/
        var words = start.querySelector('[data-dbt-variables-box]').getAttribute('data-dbt-fold-slot-text');
        if (words !== null) {
            button.classList.add('dbt-filter-fold-labeled');
            button.appendChild(document.createTextNode(words));
            copyCustomProperties(folded, button);
        }
        board.appendChild(button);
        /*{# "Reset all" is the chip lane's own text action, pinned left of the caret #}*/
        /*{# on the open grid only; the engine marks it set when a filter differs. #}*/
        var openStrip = forms.open.hasAttribute('data-dbt-variables') ? forms.open : forms.open.querySelector('[data-dbt-variables]');
        var reset = null;
        if (openStrip.hasAttribute('data-dbt-reset-all-text')) {
            reset = document.createElement('button');
            reset.type = 'button';
            reset.className = 'dbt-filter-reset-all dbt-filter-fold-reset';
            reset.textContent = openStrip.getAttribute('data-dbt-reset-all-text');
            reset.style.color = button.style.color;
            reset.style.fontFamily = button.style.fontFamily;
            reset.addEventListener('click', function() { _clearAll(forms.open, board); });
            board.appendChild(reset);
        }
        var unit = {
            svg: svg, start: start, forms: forms, board: board, button: button, reset: reset,
            resetSet: openStrip.hasAttribute('data-dbt-reset-all-set'),
            fontSize: parseFloat(forms.open.querySelector('text').getAttribute('font-size')),
            home: start.getAttribute('data-dbt-fold-start'),
            shown: start.getAttribute('data-dbt-fold-start'),
            words: { open: start.getAttribute('data-dbt-fold-text'), folded: start.getAttribute('data-dbt-unfold-text') },
            heights: {
                open: _numberAttr(start, 'data-dbt-fold-open-height'),
                folded: _numberAttr(start, 'data-dbt-fold-folded-height')
            },
            /*{# Everything laid out under the filters: the layout, and under a #}*/
            /*{# inline band the board's text too. #}*/
            below: Array.prototype.filter.call(svg.querySelectorAll('[data-dbt-below-variables]'), function(group) {
                return group.ownerSVGElement === svg;
            }),
            offset: 0,
            storeKey: 'dbt-fold:' + location.pathname + ':' + folded.getAttribute('data-dbt-strip-key')
        };
        button.addEventListener('click', function() { _setFold(unit, unit.shown === 'open' ? 'folded' : 'open'); });
        start.__dbtFold = unit;
        _foldUnits.push(unit);
        _wireFilters();
        _filterResize.observe(board);
        /*{# A redraw (a filter changed) starts every strip from its start form; #}*/
        /*{# the reader's own choice is put back before anything is placed. #}*/
        var chosen = _stored(unit.storeKey);
        if (chosen !== null) _setFold(unit, chosen);
        _paintFold(unit);
        _placeFold(unit);
        return unit;
    }

    /*{# The caret points the way the strip would go: up to fold an open one, #}*/
    /*{# down to unfold a folded one. #}*/
    function _paintFold(unit) {
        unit.button.firstChild.firstChild.setAttribute('d', unit.shown === 'open' ? CHEVRON_UP_PATH : CHEVRON_DOWN_PATH);
        unit.button.setAttribute('aria-label', unit.words[unit.shown]);
        unit.button.setAttribute('title', unit.words[unit.shown]);
        unit.button.setAttribute('aria-expanded', unit.shown === 'open' ? 'true' : 'false');
        if (unit.reset) unit.reset.hidden = unit.shown !== 'open' || !unit.resetSet;
    }

    /*{# `dy` more (or less) room for the board a swap changed: its own svg, the #}*/
    /*{# rects drawn under it, and the footer a live page lets ride its bottom edge #}*/
    /*{# (as a growing table's does, so the two add up). The group the swap #}*/
    /*{# translates carries its own rects. A nested board then hands the rest to the #}*/
    /*{# table runtime's walk, which lays the layouts around it out again and grows #}*/
    /*{# the boards it sits in. #}*/
    function _growBoard(unit, dy) {
        var svg = unit.svg;
        svg.setAttribute('height', String(Number(svg.getAttribute('height')) + dy));
        var view = svg.getAttribute('viewBox').split(/[\s,]+/).map(Number);
        view[3] += dy;
        svg.setAttribute('viewBox', view.join(' '));
        function own(el) { return el.closest('[data-dbt-flow-box]') === svg; }
        svg.querySelectorAll('[data-dbt-flow-bg]').forEach(function(rect) {
            if (own(rect) && !unit.below.some(function(group) { return group.contains(rect); })) rect.setAttribute('height', String(Number(rect.getAttribute('height')) + dy));
        });
        svg.querySelectorAll('[data-dbt-flow-follow]').forEach(function(el) {
            if (!own(el)) return;
            el.__followDy = (el.__followDy || 0) + dy;
            el.setAttribute('transform', 'translate(0, ' + el.__followDy + ')');
        });
        if (svg.ownerSVGElement) window.dbtTableRuntime.reflow(svg.parentElement, dy);
    }

    function _setFold(unit, to) {
        if (unit.shown === to) return;
        unit.forms[unit.shown].setAttribute('display', 'none');
        unit.forms[to].removeAttribute('display');
        unit.shown = to;
        _store(unit.storeKey, to === unit.home ? null : to);
        _bindIn(unit.forms[to]);
        var offset = unit.heights[to] - unit.heights[unit.home];
        unit.below.forEach(function(group) {
            if (offset) group.setAttribute('transform', 'translate(0 ' + offset + ')');
            else group.removeAttribute('transform');
        });
        _growBoard(unit, offset - unit.offset);
        unit.offset = offset;
        _paintFold(unit);
        _placeAllFilters();
    }

    /*{# The caret sits in the square the engine kept free at the shown form's #}*/
    /*{# right end (`data-dbt-fold-slot-*`, in the strip's own units); the board's #}*/
    /*{# scale reaches it as the Filters button's does. "Reset all" ends at the #}*/
    /*{# engine's `data-dbt-reset-all-x`, on the caret's row. #}*/
    function _placeFold(unit) {
        var origin = unit.board.getBoundingClientRect();
        var slot = unit.forms[unit.shown].querySelector('[data-dbt-variables-box]');
        var box = slot.getBoundingClientRect();
        var scale = _boardScale(unit.start);
        unit.button.style.setProperty('--dbt-filter-scale', String(scale));
        unit.button.style.left = (box.left - origin.left + _numberAttr(slot, 'data-dbt-fold-slot-x') * scale) + 'px';
        unit.button.style.top = (box.top - origin.top + _numberAttr(slot, 'data-dbt-fold-slot-y') * scale) + 'px';
        unit.button.style.width = _numberAttr(slot, 'data-dbt-fold-slot-width') * scale + 'px';
        unit.button.style.height = _numberAttr(slot, 'data-dbt-fold-slot-size') * scale + 'px';
        if (unit.reset && unit.shown === 'open') {
            unit.reset.style.left = (box.left - origin.left + _numberAttr(slot, 'data-dbt-reset-all-x') * scale) + 'px';
            unit.reset.style.top = unit.button.style.top;
            unit.reset.style.height = unit.button.style.height;
            if (unit.fontSize) unit.reset.style.fontSize = unit.fontSize * scale + 'px';
        }
    }

    /*{# Every control the strip holds back to its default (a folded strip's are #}*/
    /*{# in its menu), and any chart view the viewer set. #}*/
    function _clearAll(root, board) {
        var changes = {};
        root.querySelectorAll('[data-dbt-variable]').forEach(function(control) {
            changes[control.getAttribute('data-dbt-variable')] = null;
        });
        Object.keys(activeLegendViews(board)).forEach(function(param) {
            changes[param] = null;
        });
        updateVariables(changes);
    }

    /*{# One filter's reset cross. It sits inside the control it resets, whose #}*/
    /*{# own click would open its menu, so the press stops here. #}*/
    function bindVariableReset(el) {
        if (el.hasAttribute('data-dbt-bound')) return;
        el.setAttribute('data-dbt-bound', 'true');
        el.setAttribute('tabindex', '0');
        function reset(e) {
            e.stopPropagation();
            updateVariables({ [el.getAttribute('data-dbt-variable-reset')]: null });
        }
        el.addEventListener('click', reset);
        el.addEventListener('pointerdown', function(e) { e.stopPropagation(); });
        el.addEventListener('keydown', function(e) {
            if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); reset(e); }
        });
    }

    /*{# The menu's columns for `room` pixels: the drawn count, fewer where it #}*/
    /*{# does not fit, never below one. #}*/
    function _menuColumns(ctl, room) {
        var columns = ctl.columns;
        while (columns > 1 && 2 * ctl.pad + columns * ctl.cellWidth + (columns - 1) * ctl.gapX > room) columns--;
        return columns;
    }

    /*{# Cells flowed into `columns`; returns the menu's size in pixels. #}*/
    function _flowMenu(ctl, columns) {
        var rows = Math.ceil(ctl.cells.length / columns);
        ctl.cells.forEach(function(cell, i) {
            var x = (i % columns) * (ctl.cellWidth + ctl.gapX);
            var y = Math.floor(i / columns) * (ctl.cellHeight + ctl.gapY);
            cell.setAttribute('transform', 'translate(' + x + ' ' + y + ')');
        });
        var top = ctl.tabHeight + ctl.pad;
        ctl.panel.querySelector('[data-dbt-panel-content]').setAttribute(
            'transform', 'translate(' + ctl.pad + ' ' + top + ')');
        return {
            width: 2 * ctl.pad + columns * ctl.cellWidth + (columns - 1) * ctl.gapX,
            height: top + ctl.pad + rows * ctl.cellHeight + (rows - 1) * ctl.gapY
        };
    }

    /*{# The one outline: the tab is the button's own rectangle, pill-round at #}*/
    /*{# the top, and the body grows out below it, wider to the left. The join #}*/
    /*{# is a concave arc of the chip's own corner radius, so the chip's side #}*/
    /*{# curves down into the drawer's top edge. The tab shares the body's right #}*/
    /*{# edge; a tab too close to the body's left edge to curve spans it. The #}*/
    /*{# path runs half its 1px stroke inside the box, where the closed button's #}*/
    /*{# border is drawn, so opening never moves the tab's edge. #}*/
    function _outlinePath(width, height, tabWidth, tabHeight, radius) {
        var h = 0.5;
        var tabR = tabHeight / 2 - h;
        var r = Math.max(0, Math.min(radius, tabHeight / 2) - h);
        var left = h, right = width - h, bottom = height - h, tabBottom = tabHeight - h;
        var x = width - tabWidth + h;
        if (x - left < r + tabR) x = left;
        var arc = function(sweep, ax, ay, rr) { return 'A' + rr + ' ' + rr + ' 0 0 ' + sweep + ' ' + ax + ' ' + ay; };
        var path = 'M' + (x + tabR) + ' ' + h + 'H' + (right - tabR) + arc(1, right, h + tabR, tabR)
            + 'V' + (bottom - r) + arc(1, right - r, bottom, r)
            + 'H' + (left + r) + arc(1, left, bottom - r, r);
        if (x === left) return path + 'V' + (h + tabR) + arc(1, left + tabR, h, tabR) + 'Z';
        return path + 'V' + (tabBottom + r) + arc(1, left + r, tabBottom, r)
            + 'H' + (x - tabR) + arc(0, x, tabBottom - tabR, tabR)
            + 'V' + (h + tabR) + arc(1, x + tabR, h, tabR) + 'Z';
    }

    /*{# The menu opens inside the button's own bar, so it is anchored to the #}*/
    /*{# button, not the board: whatever carries the bar (the page, then CSS #}*/
    /*{# sticky) carries the open menu too. #}*/
    function _mountOverlay(ctl) {
        var overlay = document.createElementNS(SVG_NS, 'svg');
        overlay.setAttribute('class', 'dbt-interactive dbt-filter-overlay');
        overlay.setAttribute('role', 'dialog');
        overlay.setAttribute('aria-label', ctl.label);
        /*{# The menu is a tab and a body, not the box around them: the empty #}*/
        /*{# corner beside the tab lets clicks through to the board. #}*/
        overlay.style.pointerEvents = 'none';
        copyCustomProperties(ctl.strip, overlay);
        /*{# The menu keeps the strip's identity, so what looks a control up #}*/
        /*{# through its strip (words, Cloud's editor) finds it here too. #}*/
        var holder = document.createElementNS(SVG_NS, 'g');
        Array.prototype.forEach.call(ctl.strip.attributes, function(attribute) {
            holder.setAttribute(attribute.name, attribute.value);
        });
        holder.__dbtSource = ctl.strip;
        holder.appendChild(ctl.panel);
        ctl.panel.setAttribute('visibility', 'visible');
        overlay.appendChild(holder);
        ctl.button.after(overlay);
        ctl.overlay = overlay;
    }

    function _unmountOverlay(ctl) {
        ctl.panel.setAttribute('visibility', 'hidden');
        ctl.strip.appendChild(ctl.panel);
        ctl.overlay.remove();
        ctl.overlay = null;
    }

    /*{# Always full size: the room left of the button decides how many columns #}*/
    /*{# the menu has, never how large it is drawn. #}*/
    function _placeOverlay(ctl) {
        var insets = floatInsets(ctl.board);
        var area = visibleArea(ctl.scroller);
        var bar = ctl.bar.getBoundingClientRect();
        var size = _flowMenu(ctl, _menuColumns(ctl, bar.right - area.left - insets.left));
        ctl.overlay.setAttribute('viewBox', '0 0 ' + size.width + ' ' + size.height);
        /*{# Inline, so a host rule sizing the board's svg (width: 100%, or the #}*/
        /*{# Playground's max-width: 100%, which caps it at the chip) never reaches it. #}*/
        ctl.overlay.style.width = size.width + 'px';
        ctl.overlay.style.maxWidth = 'none';
        ctl.overlay.style.height = size.height + 'px';
        ctl.panel.querySelector('[data-dbt-panel-outline]').setAttribute(
            'd', _outlinePath(size.width, size.height, bar.width, ctl.tabHeight, ctl.radius));
    }

    /*{# The one place the state changes: closed or open. #}*/
    function _setState(ctl, state, kept) {
        clearTimeout(ctl.openTimer);
        clearTimeout(ctl.closeTimer);
        ctl.state = state;
        ctl.kept = state === 'open' && !!kept;
        if (state === 'closed' && ctl.overlay) _unmountOverlay(ctl);
        if (state === 'open' && !ctl.overlay) _mountOverlay(ctl);
        ctl.button.setAttribute('aria-expanded', state === 'open' ? 'true' : 'false');
        ctl.lane.toggleAttribute('data-dbt-open', state === 'open');
        _store(ctl.storeKey, ctl.kept ? 'open' : 'closed');
        _placeAllFilters();
    }

    /*{# The chip: a lane fixed at the window's edge that never takes a click. #}*/
    /*{# It holds Reset all (when something is set) as plain text, then the bar #}*/
    /*{# holding the Filters button alone. #}*/
    function _buildBar(ctl) {
        var lane = document.createElement('div');
        lane.className = 'dbt-filter-lane';
        copyCustomProperties(ctl.strip, lane);
        lane.style.fontFamily = ctl.board.querySelector('[data-dbt-font-family]').getAttribute('data-dbt-font-family');
        var bar = document.createElement('div');
        bar.className = 'dbt-filter-bar';
        ctl.resetAll = null;
        if (ctl.set) {
            var text = ctl.strip.getAttribute('data-dbt-reset-all-text');
            var resetAll = document.createElement('button');
            resetAll.type = 'button';
            resetAll.className = 'dbt-filter-reset-all';
            resetAll.textContent = text;
            resetAll.style.height = ctl.tabHeight + 'px';
            resetAll.addEventListener('click', function() { _clearAll(ctl.panel, ctl.board); });
            lane.appendChild(resetAll);
            ctl.resetAll = resetAll;
        }
        var button = document.createElement('button');
        button.type = 'button';
        button.className = 'dbt-filter-button';
        button.setAttribute('aria-haspopup', 'dialog');
        button.setAttribute('aria-expanded', 'false');
        button.style.height = ctl.tabHeight + 'px';
        button.textContent = ctl.set ? ctl.label + ' · ' + ctl.set : ctl.label;
        button.insertBefore(_icon(FILTERS_ICON_PATH), button.firstChild);
        bar.appendChild(button);
        lane.appendChild(bar);
        document.body.appendChild(lane);
        ctl.lane = lane;
        ctl.bar = bar;
        ctl.button = button;
    }

    /*{# The board's own svg is the one whose size sets the scale. #}*/
    function _boardScale(strip) {
        var svg = strip.ownerSVGElement;
        while (svg.ownerSVGElement) svg = svg.ownerSVGElement;
        var box = (svg.getAttribute('viewBox') || '').split(/[\s,]+/);
        var units = parseFloat(box[2]) || parseFloat(svg.getAttribute('width'));
        var shown = svg.getBoundingClientRect().width;
        return units && shown ? shown / units : 1;
    }

    /*{# A chip sits at its section's content right edge, its middle on the middle #}*/
    /*{# of the section's title's first line (the engine's float anchor). It sticks #}*/
    /*{# the inset below the top of what the reader sees (the window or scrolling #}*/
    /*{# container, and below the host's pinned chrome) while its section scrolls #}*/
    /*{# past, rides the section's bottom edge out, and is not drawn while the #}*/
    /*{# section is off screen. Chips that would overlap stack down, an outer #}*/
    /*{# section's above an inner one's. It is fixed and sized in the UI's own #}*/
    /*{# pixels, so it never follows the board's scale. #}*/
    function _pinFilters() {
        var placed = [];
        _filterStrips.slice().sort(function(a, b) {
            return a.scope.contains(b.scope) ? -1 : b.scope.contains(a.scope) ? 1 : 0;
        }).forEach(function(ctl) {
            var insets = floatInsets(ctl.board);
            var area = visibleArea(ctl.scroller);
            var section = ctl.scope.getBoundingClientRect();
            var anchor = ctl.anchor.getBoundingClientRect();
            var floor = Math.max(area.top, chromeBottom(ctl.board));
            var right = Math.min(anchor.right, area.right - insets.right);
            var width = ctl.lane.offsetWidth;
            var top = Math.max(floor + DEFAULT_INSET, (anchor.top + anchor.bottom - ctl.tabHeight) / 2);
            placed.forEach(function(other) {
                if (right - width < other.right && right > other.left && top < other.bottom + FLOAT_STACK_GAP) {
                    top = Math.max(top, other.bottom + FLOAT_STACK_GAP);
                }
            });
            top = Math.min(top, section.bottom - ctl.tabHeight - DEFAULT_INSET);
            var hidden = section.bottom <= floor || section.top >= area.bottom;
            ctl.lane.style.top = top + 'px';
            ctl.lane.style.right = (document.documentElement.clientWidth - right) + 'px';
            ctl.lane.style.visibility = hidden ? 'hidden' : '';
            if (!hidden) placed.push({ left: right - width, right: right, bottom: top + ctl.tabHeight });
        });
    }

    function _placeAllFilters() {
        _dropOrphanedFilterParts().forEach(function(ctl) {
            if (ctl.overlay) _placeOverlay(ctl);
        });
        _pinFilters();
        _foldUnits.forEach(_placeFold);
    }

    /*{# Document-level listeners bind once per page, to the newest copy of this #}*/
    /*{# script: an older copy's are canceled with its AbortController. #}*/
    function _wireFilters() {
        if (_filterWired) return;
        _filterWired = true;
        if (window.__dbtFilterAbort) window.__dbtFilterAbort.abort();
        var wiring = window.__dbtFilterAbort = new AbortController();
        var signal = wiring.signal;
        document.addEventListener('click', function(event) {
            var target = event.target;
            if (!target.isConnected || target.closest('.dbt-popover, .dbt-variable-overlay')) return;
            _filterStrips.forEach(function(ctl) {
                if (ctl.state !== 'open' || ctl.lane.contains(target)) return;
                _setState(ctl, 'closed');
            });
        }, { signal: signal });
        /*{# An Escape a menu already spent (it closed that menu) is not ours. #}*/
        document.addEventListener('keydown', function(event) {
            if (event.key !== 'Escape' || event.defaultPrevented) return;
            _filterStrips.forEach(function(ctl) {
                if (ctl.state !== 'open') return;
                _setState(ctl, 'closed');
                ctl.button.focus({ preventScroll: true });
            });
        }, { signal: signal });
        window.addEventListener('resize', _placeAllFilters, { signal: signal });
        /*{# A scroller that moves with the page moves its corner. #}*/
        window.addEventListener('scroll', _pinFilters, { signal: signal, capture: true, passive: true });
        if (window.frameElement) {
            var outer = window.frameElement.ownerDocument.defaultView;
            outer.addEventListener('scroll', _pinFilters, { signal: signal, capture: true, passive: true });
            outer.addEventListener('resize', _pinFilters, { signal: signal });
        }
        _filterResize = new ResizeObserver(_placeAllFilters);
        signal.addEventListener('abort', function() { _filterResize.disconnect(); });
    }

    /*{# A strip is a Filters button the runtime adds beside its drawn values. #}*/
    /*{# A click opens its menu and keeps it open (a click again closes). A #}*/
    /*{# mouse or pen resting on the button opens it after a beat, and leaving #}*/
    /*{# the button and the menu closes it unless a click kept it; a touch #}*/
    /*{# never hovers. The state is kept in the tab, so the re-render a commit #}*/
    /*{# causes comes back open. #}*/
    function bindStrip(panel) {
        var strip = panel.closest('[data-dbt-variables]');
        if (strip.hasAttribute('data-dbt-bound')) return;
        strip.setAttribute('data-dbt-bound', 'true');
        var board = strip.closest('[data-dbt-board]');
        var ctl = {
            strip: strip, panel: panel, board: board, overlay: null, lane: null, bar: null, button: null,
            state: 'closed', kept: false, openTimer: 0, closeTimer: 0,
            scope: strip.closest('svg'),
            anchor: strip.querySelector('[data-dbt-float-anchor]'),
            startOpen: strip.getAttribute('data-dbt-float-start') === 'open',
            cells: Array.prototype.slice.call(panel.querySelectorAll('[data-dbt-cell]')),
            set: _numberAttr(strip, 'data-dbt-set-count'),
            label: strip.getAttribute('data-dbt-section-name'),
            pad: _numberAttr(panel, 'data-dbt-panel-pad'),
            cellWidth: _numberAttr(panel, 'data-dbt-panel-cell-width'),
            cellHeight: _numberAttr(panel, 'data-dbt-panel-cell-height'),
            gapX: _numberAttr(panel, 'data-dbt-panel-gap-x'),
            gapY: _numberAttr(panel, 'data-dbt-panel-gap-y'),
            columns: _numberAttr(panel, 'data-dbt-panel-columns'),
            tabHeight: _numberAttr(panel, 'data-dbt-panel-tab-height'),
            radius: _numberAttr(panel, 'data-dbt-panel-radius'),
            scroller: scrollerOf(board),
            storeKey: 'dbt-filters:' + location.pathname + ':' + strip.getAttribute('data-dbt-strip-key')
        };
        strip.__dbtCtl = ctl;
        _wireFilters();
        _buildBar(ctl);
        _filterStrips.push(ctl);
        _filterResize.observe(board);
        _filterResize.observe(ctl.bar);
        if (ctl.scroller) _filterResize.observe(ctl.scroller);

        ctl.button.addEventListener('click', function() {
            if (ctl.state === 'open' && ctl.kept) _setState(ctl, 'closed');
            else _setState(ctl, 'open', true);
        });
        function hovers(event) { return event.pointerType !== 'touch'; }
        ctl.button.addEventListener('pointerenter', function(event) {
            if (!hovers(event)) return;
            clearTimeout(ctl.closeTimer);
            if (ctl.state === 'closed') ctl.openTimer = setTimeout(function() { _setState(ctl, 'open', false); }, HOVER_OPEN_MS);
        });
        ctl.button.addEventListener('pointerleave', function() { clearTimeout(ctl.openTimer); });
        ctl.bar.addEventListener('pointerenter', function(event) { if (hovers(event)) clearTimeout(ctl.closeTimer); });
        ctl.bar.addEventListener('pointerleave', function(event) {
            if (!hovers(event)) return;
            clearTimeout(ctl.openTimer);
            if (ctl.state === 'open' && !ctl.kept) ctl.closeTimer = setTimeout(function() { _setState(ctl, 'closed'); }, HOVER_CLOSE_MS);
        });

        _placeAllFilters();
        /*{# What the reader last chose in this tab wins; a board that starts open #}*/
        /*{# opens like a click-kept menu. #}*/
        var stored = _stored(ctl.storeKey);
        if (stored === 'open' || (stored === null && ctl.startOpen)) _setState(ctl, 'open', true);
    }

    /*{# Bind the controls under `root` that a reader can reach: a form a swap #}*/
    /*{# has not shown holds inert copies, and binds when it is shown. #}*/
    function _bindIn(root) {
        var bound = 0;
        function reachable(el) { return !el.closest(HIDDEN_FORM); }
        Array.prototype.filter.call(root.querySelectorAll('[data-dbt-variable]'), reachable).forEach(function(el) {
            if (bindControl(el)) bound++;
        });
        Array.prototype.filter.call(root.querySelectorAll('[data-dbt-reset]'), reachable).forEach(bindReset);
        Array.prototype.filter.call(root.querySelectorAll('[data-dbt-variable-reset]'), reachable).forEach(bindVariableReset);
        Array.prototype.filter.call(root.querySelectorAll('[data-dbt-panel]'), reachable).forEach(bindStrip);
        return bound;
    }

    /*{# Bind every drawn control under `root` (default: the document). #}*/
    /*{# Idempotent — a host re-binds after swapping in a freshly rendered board, #}*/
    /*{# and already-bound controls are skipped. Returns how many were newly #}*/
    /*{# bound, so a caller can tell a real mount from a no-op. #}*/
    function mount(root) {
        var scope = root || document;
        var bound = 0;
        _dropOrphanedFilterParts();
        _dropDetachedPopovers();
        _dropOrphanedOverlays();
        /*{# A host hands us the container it just swapped a board into, and that #}*/
        /*{# container often *is* the board — querySelectorAll never matches its #}*/
        /*{# own root, so Cloud bound nothing at all. #}*/
        var boards = Array.prototype.slice.call(
            scope.querySelectorAll('[data-dbt-board]')
        );
        if (scope.matches && scope.matches('[data-dbt-board]')) boards.unshift(scope);
        boards.forEach(function(board) {
            board.querySelectorAll('[data-dbt-fold-start]').forEach(_foldUnit);
            board.querySelectorAll('[data-dbt-dropped]').forEach(dropStaleParams);
            bound += _bindIn(board);
            /*{# The affordance switch: a stylesheet rule under this class #}*/
            /*{# outranks the render's stroke="none" presentation attribute. #}*/
            /*{# Stroke takes no part in SVG layout, so drawing the borders #}*/
            /*{# cannot move anything — which is why this is a class and not a #}*/
            /*{# re-render. #}*/
            /*{# Both gated on the class: bindControl skips bound controls, but #}*/
            /*{# the hover wiring had no such guard, so a re-mount over an #}*/
            /*{# unchanged board stacked a second listener pair on every control. #}*/
            if (board.querySelector('[data-dbt-variable]')
                && !board.classList.contains('dbt-interactive')) {
                board.classList.add('dbt-interactive');
                setupVariableHoverHighlighting(board);
            }
        });
        _reopenMenus();
        /*{# The hover and table runtimes ship ahead of this one in the same #}*/
        /*{# bundle; a swapped-in board needs binding there too, and a host calls one mount. #}*/
        window.dbtChartHover.mount(scope);
        window.dbtTableRuntime.mount(scope);
        return bound;
    }

    /*{# No resize wiring: a scaled board moves its controls with it, because #}*/
    /*{# they are drawn in the same document. Only an open popover still tracks #}*/
    /*{# the viewport (_repositionOpenPopovers), since a fixed element does not #}*/
    /*{# follow its anchor on its own. #}*/

    if (!_documentWired) {
        window.addEventListener('scroll', _repositionOpenPopovers, true);
        window.addEventListener('resize', _repositionOpenPopovers);
    }

    /*{# Hosts call window.dbtControls.mount(container) after swapping in a board. #}*/
    window.dbtControls = { mount: mount, update: updateVariable };

    if (document.readyState === 'loading') {
        document.addEventListener('DOMContentLoaded', function() {
            mount(document);
            restoreScrollIfSaved();
        });
    } else {
        mount(document);
        restoreScrollIfSaved();
    }
})();
