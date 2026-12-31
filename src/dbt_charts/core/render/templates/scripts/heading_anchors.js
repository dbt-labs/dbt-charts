/*{# Same-page links to a board's headings. A heading carries its name as
   `data-anchor`, not an id: the board is inlined in pages with ids of their
   own, which a heading's words must not take. The browser finds only ids, so
   this takes the page to the heading the URL's hash names when the page loads,
   when the hash changes, and when a link to it inside a board is clicked. A
   hash that names no heading is left to the browser. Bound once on the
   document, so it serves every board on the page; a host that swaps a board in
   later calls `go()` itself. #}*/
(function() {
    if (window.dbtHeadingAnchors) return;

    /*{# The name is on the heading's text, which has no margin of its own. #}*/
    var MARGIN = '24px';

    function heading(hash) {
        var name = hash.slice(1);
        try {
            name = decodeURIComponent(name);
        } catch (e) {
            /*{# A malformed escape names a heading as written. #}*/
        }
        return name ? document.querySelector('svg [data-anchor="' + CSS.escape(name) + '"]') : null;
    }

    /*{# Whether `hash` (the URL's, by default) named a heading to go to. #}*/
    function go(hash) {
        var el = heading(hash === undefined ? window.location.hash : hash);
        if (!el) return false;
        el.style.scrollMarginTop = MARGIN;
        el.scrollIntoView();
        return true;
    }

    window.addEventListener('hashchange', function() { go(); });

    /*{# A second click on the same link changes no hash, so the click itself goes. #}*/
    document.addEventListener('click', function(event) {
        if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
        if (!(event.target instanceof Element)) return;
        var link = event.target.closest('a[href]');
        if (!link || !link.ownerSVGElement) return;
        var href = link.getAttribute('href');
        if (href.charAt(0) === '#') go(href);
    });

    window.dbtHeadingAnchors = { go: go };

    if (document.readyState === 'loading') {
        document.addEventListener('DOMContentLoaded', function() { go(); });
    } else {
        go();
    }
})();
