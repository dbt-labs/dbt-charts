"""`dct serve` serves boards under `/charts/`, as they are stored in the project.

The server's own routes (`/health`, `/templates`, `/docs`, ...) keep the root, so
no board name can collide with them. A root URL that names a board redirects to
its `/charts/` URL.
"""

from __future__ import annotations

from collections.abc import Callable, Iterator
from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.serve.server import create_server

_BOARD = """\
title: {title}
{extra}queries:
  q:
    type: values
    rows:
      - {{n: 1}}
charts:
  t:
    query: q
    type: table
rows:
  - t
"""


def _board(title: str, extra: str = "") -> str:
    return _BOARD.format(title=title, extra=extra)


@pytest.fixture
def project_dir(tmp_path: Path) -> Path:
    charts = tmp_path / "charts"
    (charts / "reports").mkdir(parents=True)
    (charts / "health.yml").write_text(_board("Health Records"))
    (charts / "sales.yml").write_text(
        _board("Sales Board", "aliases:\n  - /old-sales/\n")
    )
    (charts / "reports" / "q1.yml").write_text(_board("Quarter One"))
    pkg = tmp_path / "dbt_packages" / "pkg_a" / "charts"
    pkg.mkdir(parents=True)
    (pkg / "overview.yml").write_text(_board("Package Overview"))
    return tmp_path


@pytest.fixture
def client(
    project_dir: Path, local_project: Callable[..., FilesystemProject]
) -> Iterator[TestClient]:
    with TestClient(
        create_server(local_project(project_dir)),
        raise_server_exceptions=False,
        follow_redirects=False,
    ) as client:
        yield client


def test_a_board_named_like_a_server_route_is_served_under_charts(
    client: TestClient,
) -> None:
    board = client.get("/charts/health/")

    assert board.status_code == 200
    assert "Health Records" in board.text
    assert client.get("/health").json()["service"] == "dbt-charts-server"


@pytest.mark.parametrize(
    ("legacy", "served"),
    [
        ("/health/", "/charts/health/"),
        ("/sales/", "/charts/sales/"),
        ("/reports/", "/charts/reports/"),
        ("/reports/q1/", "/charts/reports/q1/"),
        ("/pkg_a/overview/", "/charts/pkg_a/overview/"),
        ("/sales.svg", "/charts/sales.svg"),
        ("/sales.yaml", "/charts/sales.yaml"),
        ("/", "/charts/"),
    ],
)
def test_a_root_url_naming_a_board_redirects_to_its_charts_url(
    client: TestClient, legacy: str, served: str
) -> None:
    response = client.get(legacy)

    assert response.status_code == 301
    assert response.headers["location"] == served


def test_the_redirect_keeps_the_query_string(client: TestClient) -> None:
    response = client.get("/sales/?region=West")

    assert response.headers["location"] == "/charts/sales/?region=West"


def test_a_root_url_naming_nothing_is_not_found(client: TestClient) -> None:
    assert client.get("/nope/").status_code == 404
    assert client.get("/charts/nope/").status_code == 404


def test_an_alias_redirects_to_the_charts_url(client: TestClient) -> None:
    response = client.get("/old-sales/")

    assert response.status_code == 302
    assert response.headers["location"] == "/charts/sales/"


def test_the_listing_links_boards_under_charts(client: TestClient) -> None:
    page = client.get("/charts/").text

    assert 'href="/charts/health"' in page
    assert 'href="/charts/reports/"' in page
    assert 'href="/charts/pkg_a/"' in page
    assert 'href="/health"' not in page


def test_a_board_page_links_its_neighbors_under_charts(client: TestClient) -> None:
    page = client.get("/charts/sales/").text

    assert 'href="/charts/health"' in page
    assert 'href="/sales"' not in page


def test_a_package_board_is_served_under_charts(client: TestClient) -> None:
    board = client.get("/charts/pkg_a/overview/")

    assert board.status_code == 200
    assert "Package Overview" in board.text


@pytest.mark.parametrize(
    ("link", "target"),
    [
        ("/charts/data/", "/data/"),
        ("/charts/data/db/main/orders/", "/data/db/main/orders/"),
        ("/charts/inspect/model/?model=fct_orders", "/inspect/model/?model=fct_orders"),
        ("/charts/old-sales/", "/charts/sales/"),
    ],
)
def test_a_board_link_to_a_built_in_view_or_an_alias_reaches_it(
    client: TestClient, link: str, target: str
) -> None:
    """Board links are written against the board root, so a link to a built-in
    view or an alias arrives under /charts/ and is sent on to where it lives."""
    response = client.get(link)

    assert response.status_code == 302
    assert response.headers["location"] == target
