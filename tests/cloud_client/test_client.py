"""The HTTP layer: what it sends, what it parses, and how it fails."""

from __future__ import annotations

import json
from collections.abc import Callable
from urllib.parse import quote

import httpx
import pytest

from dbt_charts.cloud_client.client import CloudClient
from dbt_charts.cloud_client.contract import ErrorCode, OrgSummary, SetupStage
from dbt_charts.cloud_client.errors import (
    ApiFailed,
    CloudTooOld,
    CredentialMissing,
    InvalidCredential,
    InvalidPathSegment,
    SourcesNotBindable,
    TransportFailed,
    UnexpectedResponse,
)

Handler = Callable[[httpx.Request], httpx.Response]


def client(handler: Handler, *, token: str = "t0ken") -> CloudClient:
    return CloudClient(
        host="https://cloud.example",
        token=token,
        transport=httpx.MockTransport(handler),
    )


def test_get_carries_the_bearer_token_and_hits_the_api_prefix() -> None:
    seen: list[httpx.Request] = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        return httpx.Response(200, json={"organizations": []})

    with client(handler) as cloud:
        assert cloud.list_orgs().organizations == []

    assert str(seen[0].url) == "https://cloud.example/api/orgs"
    assert seen[0].headers["authorization"] == "Bearer t0ken"


def test_response_parses_into_the_contract_model() -> None:
    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(
            200,
            json={
                "organizations": [
                    {"slug": "acme-data", "name": "Acme Data", "role": "ADMIN"}
                ]
            },
        )

    with client(handler) as cloud:
        orgs = cloud.list_orgs()

    assert orgs.organizations == [
        OrgSummary(slug="acme-data", name="Acme Data", role="ADMIN")
    ]


def test_create_org_posts_the_form_fields() -> None:
    seen: list[dict[str, str]] = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(json.loads(request.content))
        return httpx.Response(
            201, json={"slug": "acme-data", "name": "Acme Data", "role": "ADMIN"}
        )

    with client(handler) as cloud:
        assert cloud.create_org(name="Acme Data", slug="acme-data").slug == "acme-data"

    assert seen == [{"name": "Acme Data", "slug": "acme-data"}]


def test_status_parses_the_state_machine() -> None:
    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(
            200,
            json={
                "stage": "unmapped_sources",
                "next_step": "Map source `db` to a connection.",
                "connection_count": 1,
                "tested_connection_count": 1,
                "projects": [],
            },
        )

    with client(handler) as cloud:
        status = cloud.org_status("acme-data")

    assert status.stage is SetupStage.UNMAPPED_SOURCES
    assert status.next_step == "Map source `db` to a connection."


def test_a_status_without_the_sync_fields_reads_them_as_unknown() -> None:
    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(
            200,
            json={
                "stage": "done",
                "next_step": None,
                "connection_count": 1,
                "tested_connection_count": 1,
                "projects": [
                    {
                        "slug": "analytics",
                        "stage": "done",
                        "synced": True,
                        "unmapped_source_count": 0,
                        "board_count": 1,
                        "unrendered_board_count": 0,
                        "rendering_board_count": 0,
                        "failed_board_count": 0,
                        "failed_board_slugs": [],
                    }
                ],
            },
        )

    with client(handler) as cloud:
        project = cloud.org_status("acme-data").projects[0]

    assert project.serving_branch is None
    assert project.last_synced_at is None
    assert project.synced_commit is None
    assert project.sync_error is None
    assert project.sync_state is None
    assert project.sync_requested_at is None


def test_api_error_payload_becomes_a_typed_failure() -> None:
    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(
            400,
            json={
                "code": "validation_failed",
                "message": "The request did not validate.",
                "field_errors": {"slug": ["Already taken."]},
            },
        )

    with client(handler) as cloud, pytest.raises(ApiFailed) as caught:
        cloud.create_org(name="Acme", slug="acme")

    failure = caught.value
    assert failure.status_code == 400
    assert failure.api_error.code is ErrorCode.VALIDATION_FAILED
    assert failure.api_error.field_errors == {"slug": ["Already taken."]}
    assert "slug: Already taken." in str(failure)


def test_unreachable_host_names_the_host_and_the_cause() -> None:
    def handler(request: httpx.Request) -> httpx.Response:
        raise httpx.ConnectError("nodename nor servname provided")

    with client(handler) as cloud, pytest.raises(TransportFailed) as caught:
        cloud.list_orgs()

    message = str(caught.value)
    assert "https://cloud.example" in message
    assert "nodename nor servname provided" in message


def test_a_body_that_is_not_the_contract_is_a_loud_failure() -> None:
    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(200, text="<html>maintenance</html>")

    with client(handler) as cloud, pytest.raises(UnexpectedResponse) as caught:
        cloud.list_orgs()

    message = str(caught.value)
    assert "https://cloud.example/api/orgs" in message
    assert "not the dbt charts Cloud API" in message
    assert "upgrade" not in message


def test_json_missing_required_fields_blames_an_older_cloud() -> None:
    """JSON that parsed and then failed only on MISSING fields -- here Cloud
    simply hasn't deployed a field this dct's contract already requires --
    means Cloud is BEHIND this dct, not ahead of it (FR-58). Telling the user
    to "upgrade dbt-charts" here is backwards: upgrading only requires more
    fields Cloud still won't send."""

    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(200, json={"projects": [{"slug": "analytics"}]})

    with client(handler) as cloud, pytest.raises(UnexpectedResponse) as caught:
        cloud.list_projects("acme-data")

    message = str(caught.value)
    assert "Cloud is older than this dct" in message
    assert "upgrade dbt-charts" not in message


def test_json_with_a_wrong_field_type_blames_a_newer_cloud() -> None:
    """A field that parsed but with a type/shape this dct has never seen --
    not merely absent -- means Cloud is AHEAD of this dct, so the upgrade
    advice is the right one here."""

    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(
            200,
            json={
                "stage": "not-a-real-stage",
                "next_step": None,
                "connection_count": 1,
                "tested_connection_count": 1,
                "projects": [],
            },
        )

    with client(handler) as cloud, pytest.raises(UnexpectedResponse) as caught:
        cloud.org_status("acme-data")

    message = str(caught.value)
    assert "Cloud is newer than this dct" in message
    assert "upgrade dbt-charts" in message


def test_an_error_body_that_is_not_the_contract_is_a_loud_failure() -> None:
    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(502, text="<html>bad gateway</html>")

    with client(handler) as cloud, pytest.raises(UnexpectedResponse) as caught:
        cloud.list_orgs()

    message = str(caught.value)
    assert "502" in message
    assert "not the dbt charts Cloud API" in message
    assert "upgrade" not in message


def test_a_field_this_dct_has_never_heard_of_is_ignored() -> None:
    """Cloud deploys continuously; this client is a PyPI install that lags it.
    A response field added after this dct shipped must not stop it reading
    the fields it does know -- at any depth of the body."""

    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(
            200,
            json={
                "projects": [
                    {
                        "slug": "analytics",
                        "name": "Analytics",
                        "repo_label": "acme/analytics",
                        "trunk_branch": "main",
                        "work_branch": "dct",
                        "git_subdirectory": "",
                        "unmapped_source_count": 0,
                        "git_host": "github",
                        "git_auth": "app",
                        "added_in_a_later_release": True,
                    }
                ],
                "also_added_in_a_later_release": {"nested": 1},
            },
        )

    with client(handler) as cloud:
        projects = cloud.list_projects("acme-data").projects

    assert [(p.slug, p.unmapped_source_count) for p in projects] == [("analytics", 0)]


def test_no_token_is_refused_before_any_request() -> None:
    def handler(request: httpx.Request) -> httpx.Response:  # pragma: no cover
        raise AssertionError("must not reach the network without a credential")

    with pytest.raises(CredentialMissing) as caught:
        client(handler, token="")

    assert str(caught.value)


def test_a_token_with_a_control_character_is_refused_before_any_request() -> None:
    """HIGH-1: a token with an embedded newline becomes an illegal HTTP
    header byte -- httpx/httpcore's own error text for that echoes the raw
    header (bearer token included). Reject it here, before it ever reaches
    the network, rather than let it surface via a transport error."""

    def handler(request: httpx.Request) -> httpx.Response:  # pragma: no cover
        raise AssertionError("must not reach the network with a malformed credential")

    with pytest.raises(InvalidCredential) as caught:
        client(handler, token="abc\ndef")

    message = str(caught.value)
    assert "abc" not in message
    assert "def" not in message


def test_transport_failed_never_echoes_a_local_protocol_errors_raw_text() -> None:
    """HIGH-1, defense in depth: even if some other path let a malformed
    header reach the wire, TransportFailed must not interpolate an
    httpx.LocalProtocolError-family cause's own text -- that text is httpx's
    literal illegal header bytes, which is the credential."""
    secret_fragment = "Bearer t0ken-with-a-newline"

    def handler(request: httpx.Request) -> httpx.Response:
        raise httpx.LocalProtocolError(f"Illegal header value b'{secret_fragment}\\n'")

    with client(handler) as cloud, pytest.raises(TransportFailed) as caught:
        cloud.list_orgs()

    message = str(caught.value)
    assert secret_fragment not in message
    assert "https://cloud.example" in message


def test_connection_test_failure_is_the_servers_own_message() -> None:
    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(
            422,
            json={
                "code": "connection_test_failed",
                "message": "Could not reach the warehouse: permission denied.",
                "field_errors": {},
            },
        )

    with client(handler) as cloud, pytest.raises(ApiFailed) as caught:
        cloud.test_connection("acme-data", "acme-bigquery")

    assert caught.value.api_error.code is ErrorCode.CONNECTION_TEST_FAILED
    assert "permission denied" in str(caught.value)


def test_every_verb_targets_its_documented_endpoint() -> None:
    """One call per Wave-1 verb, pinned to method and path."""
    seen: list[tuple[str, str]] = []
    bodies: dict[str, object] = {
        "/api/orgs": {"organizations": []},
        "/api/orgs/acme/projects": {"projects": []},
        "/api/orgs/acme/projects/an/sync": {"queued": True, "message": "Sync queued."},
        "/api/orgs/acme/projects/an/render": {"started": 2, "unrendered_remaining": 0},
        "/api/orgs/acme/projects/an/sources": {"sources": [], "unmapped_count": 0},
        "/api/orgs/acme/connections": {"connections": []},
        "/api/orgs/acme/status": {
            "stage": "done",
            "next_step": None,
            "connection_count": 0,
            "tested_connection_count": 0,
            "projects": [],
        },
        "/api/orgs/acme/github/pick": {
            "repo_id": "1",
            "full_name": "acme/analytics",
            "default_branch": "main",
            "private": False,
            "picked_at": "2026-08-30T00:00:00Z",
            "dbt_roots": [],
        },
    }

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append((request.method, request.url.path))
        return httpx.Response(200, json=bodies[request.url.path])

    with client(handler) as cloud:
        cloud.list_orgs()
        cloud.list_projects("acme")
        cloud.sync_project("acme", "an")
        cloud.render_project("acme", "an", force=False)
        cloud.list_sources("acme", "an")
        cloud.list_connections("acme")
        cloud.org_status("acme")
        cloud.latest_pick("acme")

    assert seen == [
        ("GET", "/api/orgs"),
        ("GET", "/api/orgs/acme/projects"),
        ("POST", "/api/orgs/acme/projects/an/sync"),
        ("POST", "/api/orgs/acme/projects/an/render"),
        ("GET", "/api/orgs/acme/projects/an/sources"),
        ("GET", "/api/orgs/acme/connections"),
        ("GET", "/api/orgs/acme/status"),
        ("GET", "/api/orgs/acme/github/pick"),
    ]


def test_every_wave_2_verb_targets_its_documented_endpoint() -> None:
    """One call per management verb, pinned to method and path."""
    seen: list[tuple[str, str]] = []
    delete_result = {"deleted": True, "message": "ok"}
    sync_result = {"queued": True, "message": "ok"}
    bodies: dict[str, object] = {
        "/api/orgs/acme": delete_result,
        "/api/orgs/acme/members": {"members": []},
        "/api/orgs/acme/members/a@example.com": delete_result,
        "/api/orgs/acme/members/a@example.com/role": {
            "email": "a@example.com",
            "name": "",
            "role": "admin",
            "joined_at": "2026-01-01T00:00:00Z",
        },
        "/api/orgs/acme/invitations": {"invitations": []},
        "/api/orgs/acme/invitations/a@example.com": delete_result,
        "/api/orgs/acme/invitations/a@example.com/resend": {
            "email": "a@example.com",
            "role": "creator",
            "already_member": False,
        },
        "/api/orgs/acme/grants": {"grants": []},
        "/api/orgs/acme/grants/g-1": {
            "revoked": True,
            "self_revoked": False,
            "message": "ok",
        },
        "/api/orgs/acme/projects/an": delete_result,
        "/api/orgs/acme/projects/an/scaffold": sync_result,
        "/api/orgs/acme/projects/an/boards": {"boards": []},
        "/api/orgs/acme/connections/wh": delete_result,
        "/api/orgs/acme/connections/wh/schema-refresh": sync_result,
    }

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append((request.method, request.url.path))
        return httpx.Response(200, json=bodies[request.url.path])

    with client(handler) as cloud:
        cloud.delete_org("acme")
        cloud.list_members("acme")
        cloud.remove_member("acme", "a@example.com")
        cloud.set_member_role("acme", "a@example.com", "admin")
        cloud.list_invitations("acme")
        cloud.revoke_invitation("acme", "a@example.com")
        cloud.resend_invitation("acme", "a@example.com")
        cloud.list_grants("acme")
        cloud.revoke_grant("acme", "g-1")
        cloud.delete_project("acme", "an")
        cloud.scaffold_project("acme", "an")
        cloud.list_boards("acme", "an")
        cloud.delete_connection("acme", "wh")
        cloud.refresh_connection_schema("acme", "wh")

    assert seen == [
        ("DELETE", "/api/orgs/acme"),
        ("GET", "/api/orgs/acme/members"),
        ("DELETE", "/api/orgs/acme/members/a@example.com"),
        ("POST", "/api/orgs/acme/members/a@example.com/role"),
        ("GET", "/api/orgs/acme/invitations"),
        ("DELETE", "/api/orgs/acme/invitations/a@example.com"),
        ("POST", "/api/orgs/acme/invitations/a@example.com/resend"),
        ("GET", "/api/orgs/acme/grants"),
        ("DELETE", "/api/orgs/acme/grants/g-1"),
        ("DELETE", "/api/orgs/acme/projects/an"),
        ("POST", "/api/orgs/acme/projects/an/scaffold"),
        ("GET", "/api/orgs/acme/projects/an/boards"),
        ("DELETE", "/api/orgs/acme/connections/wh"),
        ("POST", "/api/orgs/acme/connections/wh/schema-refresh"),
    ]


def test_invite_member_omits_the_role_field_when_none() -> None:
    seen: list[dict[str, object]] = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(json.loads(request.content))
        return httpx.Response(
            201,
            json={"email": "a@example.com", "role": "creator", "already_member": False},
        )

    with client(handler) as cloud:
        cloud.invite_member("acme", "a@example.com")

    assert seen == [{"emails": "a@example.com"}]


def test_connect_url_declares_the_terminal_landing() -> None:
    """Every ``cloud_client`` caller finishes the project itself from the
    ``RepoPick`` row, so the browser must land on the terminal page after the
    pick, never on the New Project form. The flag is unconditional: drop it and
    a user who presses Create Project makes a duplicate of the CLI's project."""
    with client(lambda request: httpx.Response(200)) as cloud:
        assert (
            cloud.connect_url("acme")
            == "https://cloud.example/acme/github/connect/?landing=terminal"
        )


def test_export_audit_follows_every_page_with_the_filters() -> None:
    seen: list[httpx.Request] = []

    def event(n: int) -> dict[str, object]:
        return {
            "id": str(n),
            "created_at": "2026-10-08T00:00:00Z",
            "actor": None,
            "action": "public_access_changed",
            "project": None,
            "summary": f"event {n}",
        }

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        page = int(request.url.params["page"])
        return httpx.Response(
            200,
            json={"events": [event(page)], "next_page": 2 if page == 1 else None},
        )

    with client(handler) as cloud:
        events = cloud.export_audit("acme", {"actor": "a@x.com"})

    assert [e.id for e in events] == ["1", "2"]
    assert [r.url.params["actor"] for r in seen] == ["a@x.com", "a@x.com"]


@pytest.mark.parametrize("email", ["../../members/x", "a?b@c.com", "a#b@c.com"])
def test_path_segments_from_user_input_cannot_retarget_the_request(
    email: str,
) -> None:
    """httpx collapses dot segments and splits on ``?``/``#`` before sending,
    so an unencoded value in a path would silently hit another endpoint."""
    seen: list[str] = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(request.url.raw_path.decode())
        return httpx.Response(200, json={"message": "ok"})

    client(handler).change_team_member("acme", "t", email, add=False)

    assert seen == [f"/api/orgs/acme/teams/t/members/{quote(email, safe='')}"]


@pytest.mark.parametrize("name", [".", ".."])
def test_a_dot_segment_is_refused_before_any_request(name: str) -> None:
    """httpx resolves a bare ``.`` or ``..`` segment, which encoding leaves
    alone: ``teams/../members/x`` would remove x from the organization."""
    seen: list[httpx.Request] = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        return httpx.Response(200, json={"message": "ok"})

    cloud = client(handler)
    with pytest.raises(InvalidPathSegment, match="is not a name"):
        cloud.change_team_member("acme", name, "a@x.com", add=False)
    with pytest.raises(InvalidPathSegment, match="is not a name"):
        cloud.set_public("acme", name, allow=True)
    assert seen == []


_SOURCES = {
    "sources": [
        {"name": "db", "connection_slug": None, "is_default": True},
        {"name": "events", "connection_slug": None, "is_default": False},
        {"name": "legacy", "connection_slug": "old-wh", "is_default": False},
    ],
    "unmapped_count": 2,
}


def _serving_sources(payload: dict[str, object]) -> Handler:
    def handler(request: httpx.Request) -> httpx.Response:
        assert request.url.path == "/api/orgs/acme-data/projects/analytics/sources"
        return httpx.Response(200, json=payload)

    return handler


def test_bindable_sources_with_no_names_is_every_unmapped_source() -> None:
    with client(_serving_sources(_SOURCES)) as cloud:
        assert cloud.bindable_sources("acme-data", "analytics", None) == [
            "db",
            "events",
        ]


def test_bindable_sources_keeps_named_unmapped_sources_once() -> None:
    with client(_serving_sources(_SOURCES)) as cloud:
        names = cloud.bindable_sources("acme-data", "analytics", ["events", "events"])
    assert names == ["events"]


@pytest.mark.parametrize("name", ["dbb", "legacy"])
def test_bindable_sources_refuses_a_name_the_server_would_drop(name: str) -> None:
    """The server binds only still-unmapped names and drops the rest silently,
    so a typo or an already-mapped source is refused before any create."""
    with (
        client(_serving_sources(_SOURCES)) as cloud,
        pytest.raises(SourcesNotBindable) as caught,
    ):
        cloud.bindable_sources("acme-data", "analytics", ["db", name])
    assert name in str(caught.value)
    assert "db, events" in str(caught.value)


def test_bindable_sources_refuses_a_project_with_nothing_unmapped() -> None:
    mapped = {
        "sources": [{"name": "db", "connection_slug": "wh", "is_default": True}],
        "unmapped_count": 0,
    }
    with (
        client(_serving_sources(mapped)) as cloud,
        pytest.raises(SourcesNotBindable, match="no unmapped"),
    ):
        cloud.bindable_sources("acme-data", "analytics", None)


def test_create_connection_sends_the_binding_only_when_given() -> None:
    seen: list[dict[str, object]] = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(json.loads(request.content))
        return httpx.Response(
            201,
            json={
                "success": True,
                "message": "",
                "connection": {
                    "slug": "wh",
                    "name": "wh",
                    "connection_type": "postgres",
                    "identity": "reader",
                    "is_active": True,
                },
            },
        )

    with client(handler) as cloud:
        cloud.create_connection("acme-data", "postgres", {"host": "db"})
        cloud.create_connection(
            "acme-data", "postgres", {"host": "db"}, ("analytics", ["db"])
        )

    assert seen == [
        {"connection_type": "postgres", "host": "db"},
        {
            "connection_type": "postgres",
            "host": "db",
            "project_slug": "analytics",
            "map_sources": ["db"],
        },
    ]


def test_a_lost_connection_ends_a_bulk_role_change() -> None:
    """The first member is changed, the second drops the connection: nobody
    after it is tried, and each one left is reported rather than lost."""
    posted: list[str] = []

    def handler(request: httpx.Request) -> httpx.Response:
        posted.append(request.url.path)
        if len(posted) == 2:
            raise httpx.ConnectError("connection refused")
        return httpx.Response(
            200,
            json={
                "email": "a@example.com",
                "name": "",
                "role": "creator",
                "joined_at": "2026-01-01T00:00:00Z",
            },
        )

    emails = ["a@example.com", "b@example.com", "c@example.com"]
    with client(handler) as cloud:
        changes = cloud.set_member_roles("acme", emails, "creator")

    assert len(posted) == 2
    assert changes.changed == ["a@example.com"]
    assert [failure.email for failure in changes.failed] == emails[1:]


@pytest.mark.parametrize(
    ("status", "code"),
    [(401, "unauthenticated"), (403, "insufficient_scope"), (429, "rate_limited")],
)
def test_a_refusal_of_the_caller_ends_a_bulk_role_change(
    status: int, code: str
) -> None:
    """The answer is about the token, so the next member would get it too."""
    posted: list[str] = []

    def handler(request: httpx.Request) -> httpx.Response:
        posted.append(request.url.path)
        return httpx.Response(status, json={"code": code, "message": "Token refused."})

    emails = ["a@example.com", "b@example.com"]
    with client(handler) as cloud:
        changes = cloud.set_member_roles("acme", emails, "creator")

    assert len(posted) == 1
    assert [failure.email for failure in changes.failed] == emails


_COMMENT_THREAD = {
    "id": "c-1",
    "author": "a@example.com",
    "author_kind": "member",
    "body": "Is this right?",
    "created_at": "2026-11-08T10:00:00Z",
    "edited_at": None,
    "board": "finance/revenue",
    "anchor": {"owner": "rev", "owner_label": "Revenue", "quote": "Rev"},
    "detached": False,
    "variables": {},
    "branch": "main",
    "review": None,
    "resolved_at": None,
    "resolved_by": None,
    "replies": [],
}


def test_comment_calls_hit_the_board_scoped_routes_with_their_payloads() -> None:
    seen: list[tuple[str, str, str, dict[str, str]]] = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(
            (
                request.method,
                request.url.path,
                request.url.query.decode(),
                json.loads(request.content) if request.content else {},
            )
        )
        body = (
            {"threads": [_COMMENT_THREAD]}
            if request.method == "GET"
            else _COMMENT_THREAD
        )
        return httpx.Response(200, json=body)

    with client(handler) as cloud:
        listed = cloud.list_comments(
            "acme", "an", "finance/revenue", "all", "rev", "r-1"
        )
        cloud.add_comment("acme", "an", "finance/revenue", "rev", "Hi", "Rev", None, [])
        cloud.add_comment(
            "acme", "an", "finance/revenue", "rev", "Hi", None, "r-1", ["user:a@x.com"]
        )
        cloud.add_comment("acme", "an", "finance/revenue", "rev", "Hi", "", None, [])
        cloud.reply_comment("acme", "an", "finance/revenue", "c-1", "Yes", ["team:fin"])
        cloud.edit_comment("acme", "an", "finance/revenue", "c-1", "Yes!", [])
        cloud.resolve_comment("acme", "an", "finance/revenue", "c-1")
        cloud.reopen_comment("acme", "an", "finance/revenue", "c-1")

    base = "/api/orgs/acme/projects/an/boards/finance/revenue/comments"
    assert listed.threads[0].id == "c-1"
    assert seen == [
        ("GET", base, "status=all&owner=rev&review=r-1", {}),
        ("POST", base, "", {"owner": "rev", "body": "Hi", "quote": "Rev"}),
        (
            "POST",
            base,
            "",
            {
                "owner": "rev",
                "body": "Hi",
                "review": "r-1",
                "mentions": ["user:a@x.com"],
            },
        ),
        ("POST", base, "", {"owner": "rev", "body": "Hi", "quote": ""}),
        ("POST", f"{base}/c-1/replies", "", {"body": "Yes", "mentions": ["team:fin"]}),
        ("PATCH", f"{base}/c-1", "", {"body": "Yes!"}),
        ("POST", f"{base}/c-1/resolve", "", {}),
        ("POST", f"{base}/c-1/reopen", "", {}),
    ]


def test_a_board_refresh_keeps_the_board_path() -> None:
    seen: list[tuple[str, str]] = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append((request.method, request.url.path))
        return httpx.Response(200, json={"slug": "finance/revenue"})

    with client(handler) as cloud:
        result = cloud.refresh_board("acme", "an", "finance/revenue")

    assert result.slug == "finance/revenue"
    assert seen == [
        ("POST", "/api/orgs/acme/projects/an/boards/finance/revenue/refresh")
    ]


def test_a_board_refresh_against_an_older_cloud_says_it_predates_the_call() -> None:
    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(404, text="Not Found")

    with client(handler) as cloud, pytest.raises(CloudTooOld):
        cloud.refresh_board("acme", "an", "revenue")


def test_a_board_path_cannot_escape_its_route() -> None:
    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(200, json={"threads": []})

    with client(handler) as cloud, pytest.raises(InvalidPathSegment):
        cloud.list_comments("acme", "an", "finance/../x", "open", None, None)
