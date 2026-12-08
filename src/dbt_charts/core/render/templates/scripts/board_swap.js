/*{# Hosts with chrome that measures the board listen for `dbt-board-swapped`. #}*/
(function() {
    window.dbtSwapBoard = function(container, html) {
        container.innerHTML = html;
        window.dbtControls.mount(container);
        container.dispatchEvent(new CustomEvent('dbt-board-swapped', { bubbles: true }));
    };
})();
