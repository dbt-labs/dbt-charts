/*{# The status is not read: a board with failed charts answers 500 and is still a board to paint. #}*/
(function() {
    var inflight = null;

    function showError(message) {
        var bar = document.querySelector('.dbt-reload-error');
        if (!bar) {
            bar = document.createElement('div');
            bar.className = 'dbt-reload-error';
            bar.setAttribute('role', 'alert');
            document.body.appendChild(bar);
        }
        bar.textContent = message;
    }

    function errorText(doc, status) {
        var cards = doc.querySelectorAll('.errors .error');
        if (!cards.length) return 'Reload failed: HTTP ' + status;
        return Array.prototype.map.call(cards, function(card) {
            var heading = card.querySelector('h1');
            var detail = card.querySelector('p');
            return (heading ? heading.textContent.trim() : '') + (detail ? ': ' + detail.textContent.trim() : '');
        }).join('\n');
    }

    function copyInner(doc, selector, property) {
        var from = doc.querySelector(selector);
        var to = document.querySelector(selector);
        if (from && to) to[property] = from[property];
    }

    function paint(doc, status) {
        var board = doc.querySelector('[data-dbt-board]');
        if (!board) {
            window.__dfClearChartLoading();
            showError(errorText(doc, status));
            return;
        }
        var bar = document.querySelector('.dbt-reload-error');
        if (bar) bar.remove();
        document.title = doc.title;
        copyInner(doc, '[data-dbt-page-style]', 'textContent');
        copyInner(doc, '[data-dbt-nav-theme]', 'textContent');
        copyInner(doc, '.dbt-sidebar-list', 'innerHTML');
        var nav = document.querySelector('.dbt-nav');
        var freshNav = doc.querySelector('.dbt-nav');
        if (nav && freshNav) nav.setAttribute('data-dbt-content-left', freshNav.getAttribute('data-dbt-content-left'));
        window.dbtSwapBoard(document.querySelector('[data-dbt-board]'), board.innerHTML);
    }

    function repaint() {
        if (!document.querySelector('[data-dbt-board]')) {
            location.reload();
            return;
        }
        if (inflight) inflight.abort();
        var request = inflight = new AbortController();
        document.querySelectorAll('[data-chart-id]').forEach(function(chart) {
            window.__dfMarkChartLoading(chart);
        });
        fetch(location.href, { signal: request.signal })
            .then(function(response) {
                return response.text().then(function(text) {
                    if (inflight !== request) return;
                    paint(new DOMParser().parseFromString(text, 'text/html'), response.status);
                });
            })
            .catch(function(error) {
                if (inflight !== request) return;
                window.__dfClearChartLoading();
                showError('Reload failed: ' + error.message);
            });
    }

    new EventSource('/__livereload').onmessage = repaint;
})();
