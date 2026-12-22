"""The HTTP client behind ``dct cloud`` — one method per Cloud setup endpoint.

Every method sends a bearer-authenticated JSON request under the deployment's
``/api/`` prefix and parses the answer with the model in ``contract.py`` that
the server serialized it from, so a shape can only change on both sides at
once. Nothing here decides anything: a refusal is the server's, verbatim, and
a body that is not the contract is an error rather than a best guess.

Imports nothing from ``dbt_charts.core`` and nothing from Django — this runs on
the CLI's side of the wire, where neither exists.
"""

from __future__ import annotations

import time
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from typing import Any, TypeVar
from urllib.parse import quote

import httpx
from pydantic import BaseModel, ValidationError

from dbt_charts.cloud_client.config import (
    TOKEN_ENV_VAR,
    CloudConfig,
    config_lock,
    config_path,
    credential_source,
    read_config,
    rejected_fields,
    save_config,
)
from dbt_charts.cloud_client.contract import (
    EVAL_SKIPPED_BOARDS_HEADER,
    AccessCheck,
    AccessList,
    ActionResult,
    ApiError,
    AuditEntry,
    AuditList,
    AuthorizationServerMetadata,
    BoardList,
    BoardRefreshResult,
    CommentList,
    CommentThread,
    ConnectionAccessList,
    ConnectionList,
    ConnectionTestResult,
    DeleteResult,
    DeviceAuthorization,
    ErrorCode,
    EvalRecord,
    GrantList,
    GrantRevokeResult,
    IdentityGroupList,
    InvitationList,
    InviteResult,
    MemberAccess,
    MemberList,
    MemberRoleChanges,
    MemberRoleFailure,
    MemberSummary,
    OAuthToken,
    OrgList,
    OrgStatus,
    OrgSummary,
    ProjectConnectStarted,
    ProjectList,
    ProjectSettings,
    ProjectSummary,
    PublicAccess,
    RenderResult,
    RepoPick,
    RoleList,
    RoleSummary,
    ServiceAccountList,
    ServiceAccountToken,
    SourceList,
    SyncResult,
    TeamList,
    TeamSummary,
)
from dbt_charts.cloud_client.errors import (
    ApiFailed,
    CloudError,
    CloudTooOld,
    CredentialMissing,
    DeviceLoginFailed,
    InvalidCredential,
    InvalidPathSegment,
    PickTimedOut,
    SessionExpired,
    SkewDirection,
    SourcesNotBindable,
    TransportFailed,
    UnexpectedResponse,
)

M = TypeVar("M", bound=BaseModel)

DEFAULT_TIMEOUT_SECONDS = 30.0
# How long `project connect` waits for the browser hop, and how often it looks.
PICK_WAIT_SECONDS = 300.0
PICK_POLL_SECONDS = 3.0
# The floor wait_for_pick clamps a caller-supplied poll interval to — below
# this is a poll rate no legitimate wait needs, and it protects against a
# --poll-interval close to zero hammering the API.
MIN_POLL_INTERVAL_SECONDS = 1.0

# The seeded public client `dct cloud login` authenticates as -- no secret,
# ever: the device grant's whole point is a client that can't hold one.
CLIENT_ID = "dct"
# What `dct cloud login` requests. Every verb the CLI can reach needs some
# atom of this, and the device grant asks once, up front, rather than
# escalating scope per verb.
DEVICE_LOGIN_SCOPE: str = "dashboards:read dashboards:refresh orgs:admin projects:admin connections:admin comments:read comments:write"
# What `dct cloud service-accounts create` asks for when no --scope is given:
# the sync, render and project verbs (`projects:admin`) and reading boards back.
# Deliberately not DEVICE_LOGIN_SCOPE: widening a person's login must not widen
# every long-lived CI token, and `orgs:admin`/`connections:admin` are asked for
# with --scope only when a job needs them.
SERVICE_ACCOUNT_SCOPE: str = "dashboards:read projects:admin"
DEVICE_GRANT_TYPE = "urn:ietf:params:oauth:grant-type:device_code"
DISCOVERY_PATH = "/.well-known/oauth-authorization-server"
# RFC 8628's own backoff: a `slow_down` response widens the poll interval by
# this many seconds, not to a server-chosen value.
SLOW_DOWN_BACKOFF_SECONDS = 5.0
# Statuses that answer for the credential or the caller, not for one member, so
# the next member in a batch would get the same answer.
BATCH_ENDING = frozenset({401, 403, 429})


@dataclass(frozen=True)
class EvalExport:
    """An eval set off the wire: the JSON Lines body, untouched, so what a
    person saves is byte for byte what the API served."""

    jsonl: bytes
    skipped_boards: int


@dataclass(frozen=True)
class GitHubConnectBegun:
    """Where a GitHub connect stands once begun: ``picked`` is the repository
    already verified (no browser step needed), else ``url`` is where a person
    authorizes GitHub. ``notes`` are lines for the user about how it got here."""

    url: str
    picked: str | None
    notes: list[str]


_BROWSER_INSTEAD_NOTE = "Continuing with a browser step instead."
_TOO_OLD_NOTE = (
    "This deployment predates naming the repository in the connect call, so"
    " you will pick it in the browser."
)


def _seg(value: str) -> str:
    """One URL path segment from user input (a slug, an email). httpx resolves
    dot segments and splits on ``?``/``#`` before sending, so any of them would
    send the request to another endpoint."""
    if value in {".", ".."}:
        raise InvalidPathSegment(value)
    return quote(value, safe="")


def _board_path(org: str, project: str, board: str, *rest: str) -> str:
    """A route under one board. A board path keeps its slashes (each part is
    still one checked segment); the names and ids after it are single
    segments."""
    board_path = "/".join(_seg(part) for part in board.split("/"))
    return "/".join(
        [
            f"/orgs/{_seg(org)}/projects/{_seg(project)}/boards/{board_path}",
            *map(_seg, rest),
        ]
    )


class CloudClient:
    """A session against one dbt charts Cloud deployment."""

    def __init__(
        self,
        host: str,
        token: str,
        transport: httpx.BaseTransport | None = None,
        timeout: float = DEFAULT_TIMEOUT_SECONDS,
        refresh: Callable[[str], str] | None = None,
    ) -> None:
        """``refresh`` maps the token a 401 rejected to a working one; without
        it a 401 is a plain failure."""
        if not token:
            raise CredentialMissing(config_path(), TOKEN_ENV_VAR)
        # A control character here becomes an illegal HTTP header byte on
        # send -- httpx/httpcore's own error for that quotes the raw header
        # (the bearer token) back verbatim. CloudConfig already strips a
        # trailing newline (the common case); anything left is rejected
        # outright rather than guessed at, before it ever reaches the network.
        if any(ord(char) < 0x20 for char in token):
            raise InvalidCredential(config_path())
        self.host = host.rstrip("/")
        self._token = token
        self._refresh = refresh
        self._http = httpx.Client(
            base_url=f"{self.host}/api",
            headers={
                "Authorization": f"Bearer {token}",
                "Accept": "application/json",
            },
            timeout=timeout,
            transport=transport,
        )

    def __enter__(self) -> CloudClient:
        return self

    def __exit__(self, *exc_info: object) -> None:
        self._http.close()

    def connect_url(self, org_slug: str) -> str:
        """Where a user completes the GitHub install and repo pick for *org_slug*.

        ``landing=terminal`` is unconditional: every caller of this client
        finishes the project itself from the pick, so the browser must land on
        a page that says "go back to your terminal", not on the New Project
        form that would create a second project against the same repo.
        """
        return f"{self.host}/{org_slug}/github/connect/?landing=terminal"

    # --- organizations -----------------------------------------------------

    def list_orgs(self) -> OrgList:
        return self._request("GET", "/orgs", OrgList)

    def create_org(self, name: str, slug: str) -> OrgSummary:
        return self._request(
            "POST", "/orgs", OrgSummary, payload={"name": name, "slug": slug}
        )

    def org_status(self, org: str) -> OrgStatus:
        return self._request("GET", f"/orgs/{_seg(org)}/status", OrgStatus)

    def delete_org(self, org: str) -> DeleteResult:
        return self._request("DELETE", f"/orgs/{_seg(org)}", DeleteResult)

    # --- members and invitations --------------------------------------------

    def list_members(self, org: str) -> MemberList:
        return self._request("GET", f"/orgs/{_seg(org)}/members", MemberList)

    def invite_member(
        self, org: str, email: str, role: str | None = None
    ) -> InviteResult:
        return self._request(
            "POST",
            f"/orgs/{_seg(org)}/members",
            InviteResult,
            payload={"emails": email, **({"role": role} if role else {})},
        )

    def remove_member(self, org: str, email: str) -> DeleteResult:
        return self._request(
            "DELETE", f"/orgs/{_seg(org)}/members/{_seg(email)}", DeleteResult
        )

    def set_member_role(self, org: str, email: str, role: str) -> MemberSummary:
        return self._request(
            "POST",
            f"/orgs/{_seg(org)}/members/{_seg(email)}/role",
            MemberSummary,
            payload={"role": role},
        )

    def member_emails_with_role(self, org: str, role: str) -> list[str]:
        return [m.email for m in self.list_members(org).members if m.role == role]

    def set_member_roles(
        self, org: str, emails: list[str], role: str
    ) -> MemberRoleChanges:
        """One request per member, so one refusal leaves the rest to go through.

        A 404 is nothing to change: the API answers it for the caller's own row
        and for a member removed since the list was read. A failure that is not
        an answer about this member, such as a lost connection or a dead token,
        would repeat for everyone left, so it ends the batch and is reported
        against each of them. Rerunning the same selection picks up whoever
        still holds the old role.
        """
        changes = MemberRoleChanges(selected=emails)
        for index, email in enumerate(emails):
            try:
                self.set_member_role(org, email, role)
            except CloudError as exc:
                if not isinstance(exc, ApiFailed) or exc.status_code in BATCH_ENDING:
                    changes.failed.extend(
                        MemberRoleFailure(email=left, error=str(exc))
                        for left in emails[index:]
                    )
                    break
                if exc.status_code == 404:
                    changes.skipped.append(email)
                else:
                    changes.failed.append(
                        MemberRoleFailure(email=email, error=str(exc))
                    )
            else:
                changes.changed.append(email)
        return changes

    def list_service_accounts(self, org: str) -> ServiceAccountList:
        return self._request(
            "GET", f"/orgs/{_seg(org)}/service-accounts", ServiceAccountList
        )

    def create_service_account(
        self,
        org: str,
        *,
        name: str,
        role: str,
        scopes: list[str],
        expires_in_days: int,
    ) -> ServiceAccountToken:
        return self._request(
            "POST",
            f"/orgs/{_seg(org)}/service-accounts",
            ServiceAccountToken,
            payload={
                "name": name,
                "role": role,
                "scope": scopes,
                "expires_in_days": expires_in_days,
            },
        )

    def rotate_service_account(
        self,
        org: str,
        slug: str,
        *,
        scopes: list[str] | None,
        expires_in_days: int,
    ) -> ServiceAccountToken:
        """``scopes=None`` keeps the scopes the account's newest token carries."""
        if scopes is None:
            current = {
                a.slug: a for a in self.list_service_accounts(org).service_accounts
            }
            if slug not in current:
                raise ApiFailed(
                    404,
                    ApiError(
                        code=ErrorCode.NOT_FOUND,
                        message=f"No service account {slug!r}.",
                    ),
                )
            scopes = current[slug].scopes
            if not scopes:
                raise ApiFailed(
                    400,
                    ApiError(
                        code=ErrorCode.INVALID_REQUEST,
                        message=f"{slug!r} holds no token to copy scopes from;"
                        " pass --scope.",
                    ),
                )
        return self._request(
            "POST",
            f"/orgs/{_seg(org)}/service-accounts/{_seg(slug)}/token",
            ServiceAccountToken,
            payload={"scope": scopes, "expires_in_days": expires_in_days},
        )

    def delete_service_account(self, org: str, slug: str) -> DeleteResult:
        return self._request(
            "DELETE", f"/orgs/{_seg(org)}/service-accounts/{_seg(slug)}", DeleteResult
        )

    def list_invitations(self, org: str) -> InvitationList:
        return self._request("GET", f"/orgs/{_seg(org)}/invitations", InvitationList)

    def revoke_invitation(self, org: str, email: str) -> DeleteResult:
        return self._request(
            "DELETE", f"/orgs/{_seg(org)}/invitations/{_seg(email)}", DeleteResult
        )

    def resend_invitation(self, org: str, email: str) -> InviteResult:
        return self._request(
            "POST", f"/orgs/{_seg(org)}/invitations/{_seg(email)}/resend", InviteResult
        )

    # --- connector grants ----------------------------------------------------

    def list_grants(self, org: str) -> GrantList:
        return self._request("GET", f"/orgs/{_seg(org)}/grants", GrantList)

    def revoke_grant(self, org: str, grant_id: str) -> GrantRevokeResult:
        return self._request(
            "DELETE", f"/orgs/{_seg(org)}/grants/{_seg(grant_id)}", GrantRevokeResult
        )

    # --- access and audit ----------------------------------------------------

    def list_access(self, org: str, filters: dict[str, str]) -> AccessList:
        """Explicit board grants; ``filters`` are the Grants page's query
        parameters, blanks already dropped."""
        return self._request(
            "GET", f"/orgs/{_seg(org)}/access", AccessList, params=filters
        )

    def check_access(self, org: str, who: str, project: str, path: str) -> AccessCheck:
        return self._request(
            "GET",
            f"/orgs/{_seg(org)}/access/check",
            AccessCheck,
            params={"who": who, "project": project, "path": path},
        )

    def change_access(
        self, org: str, action: str, fields: dict[str, str]
    ) -> ActionResult:
        """A path write: ``grant`` (blank ``action``), or revoke, remove-here,
        restore, inherit, stop-inheriting, general."""
        path = f"/orgs/{_seg(org)}/access" + (f"/{action}" if action else "")
        return self._request("POST", path, ActionResult, payload=fields)

    def list_public(self, org: str) -> PublicAccess:
        return self._request("GET", f"/orgs/{_seg(org)}/public", PublicAccess)

    def set_public(self, org: str, project: str | None, *, allow: bool) -> ActionResult:
        """Flip the org's public gate, or ``project``'s when one is named."""
        path = f"/orgs/{_seg(org)}/public"
        if project is not None:
            path = f"/orgs/{_seg(org)}/projects/{_seg(project)}/public"
        return self._request("POST", path, ActionResult, payload={"allow": allow})

    def list_teams(self, org: str) -> TeamList:
        return self._request("GET", f"/orgs/{_seg(org)}/teams", TeamList)

    def create_team(self, org: str, name: str, description: str) -> TeamSummary:
        return self._request(
            "POST",
            f"/orgs/{_seg(org)}/teams",
            TeamSummary,
            payload={"name": name, "description": description},
        )

    def delete_team(self, org: str, team: str) -> DeleteResult:
        return self._request(
            "DELETE", f"/orgs/{_seg(org)}/teams/{_seg(team)}", DeleteResult
        )

    def change_team_member(
        self, org: str, team: str, email: str, *, add: bool
    ) -> ActionResult:
        return self._request(
            "POST" if add else "DELETE",
            f"/orgs/{_seg(org)}/teams/{_seg(team)}/members/{_seg(email)}",
            ActionResult,
        )

    def list_roles(self, org: str) -> RoleList:
        return self._request("GET", f"/orgs/{_seg(org)}/roles", RoleList)

    def create_role(
        self, org: str, key: str, display_name: str, entitlements: list[str]
    ) -> RoleSummary:
        return self._request(
            "POST",
            f"/orgs/{_seg(org)}/roles",
            RoleSummary,
            payload={
                "key": key,
                "display_name": display_name,
                "entitlements": entitlements,
            },
        )

    def edit_role(
        self, org: str, key: str, display_name: str, entitlements: list[str]
    ) -> RoleSummary:
        return self._request(
            "POST",
            f"/orgs/{_seg(org)}/roles/{_seg(key)}",
            RoleSummary,
            payload={"display_name": display_name, "entitlements": entitlements},
        )

    def archive_role(self, org: str, key: str) -> DeleteResult:
        return self._request(
            "DELETE", f"/orgs/{_seg(org)}/roles/{_seg(key)}", DeleteResult
        )

    def list_identity_groups(
        self, org: str, filters: dict[str, str]
    ) -> IdentityGroupList:
        return self._request(
            "GET",
            f"/orgs/{_seg(org)}/identity/groups",
            IdentityGroupList,
            params=filters,
        )

    def list_connection_access(self, org: str, connection: str) -> ConnectionAccessList:
        return self._request(
            "GET",
            f"/orgs/{_seg(org)}/connections/{_seg(connection)}/access",
            ConnectionAccessList,
        )

    def change_connection_access(
        self, org: str, connection: str, action: str, fields: dict[str, str]
    ) -> ActionResult:
        """Grant (blank ``action``) or ``revoke`` a connection grant."""
        path = f"/orgs/{_seg(org)}/connections/{_seg(connection)}/access"
        return self._request(
            "POST",
            path + (f"/{action}" if action else ""),
            ActionResult,
            payload=fields,
        )

    def show_member(self, org: str, email: str) -> MemberAccess:
        return self._request(
            "GET", f"/orgs/{_seg(org)}/members/{_seg(email)}", MemberAccess
        )

    def list_audit(self, org: str, filters: dict[str, str]) -> AuditList:
        """One page of the audit trail; ``filters`` are the audit query
        parameters (``page`` included), blanks already dropped."""
        return self._request(
            "GET", f"/orgs/{_seg(org)}/audit", AuditList, params=filters
        )

    def export_audit(self, org: str, filters: dict[str, str]) -> list[AuditEntry]:
        """Every audit event matching ``filters``, following all pages."""
        events: list[AuditEntry] = []
        page: int | None = 1
        while page is not None:
            batch = self.list_audit(
                org, {**filters, "page": str(page), "page_size": "500"}
            )
            events += batch.events
            page = batch.next_page
        return events

    # --- projects ----------------------------------------------------------

    def list_projects(self, org: str) -> ProjectList:
        return self._request("GET", f"/orgs/{_seg(org)}/projects", ProjectList)

    def create_project(
        self,
        org: str,
        name: str,
        slug: str,
        git_remote_url: str,
        trunk_branch: str,
        git_subdirectory: str,
        git_host: str,
        *,
        git_username: str = "",
        git_password: str = "",
    ) -> ProjectSummary:
        """Token hosts pass their token as ``git_password``; for ``other``,
        blank username/password means an anonymous repo."""
        return self._request(
            "POST",
            f"/orgs/{_seg(org)}/projects",
            ProjectSummary,
            payload={
                "name": name,
                "slug": slug,
                "git_remote_url": git_remote_url,
                "git_host": git_host,
                "trunk_branch": trunk_branch,
                "git_subdirectory": git_subdirectory,
                "git_username": git_username,
                "git_password": git_password,
            },
        )

    def create_project_from_pick(
        self,
        org: str,
        name: str,
        slug: str,
        trunk_branch: str,
        dbt_root_choice: str,
        git_subdirectory: str,
    ) -> ProjectSummary:
        """Finish the project the browser hop picked a repository for."""
        return self._request(
            "POST",
            f"/orgs/{_seg(org)}/projects/from-pick",
            ProjectSummary,
            payload={
                "name": name,
                "slug": slug,
                "trunk_branch": trunk_branch,
                "dbt_root_choice": dbt_root_choice,
                "git_subdirectory": git_subdirectory,
            },
        )

    def project_settings(self, org: str, project: str) -> ProjectSettings:
        return self._request(
            "GET",
            f"/orgs/{_seg(org)}/projects/{_seg(project)}/settings",
            ProjectSettings,
        )

    def set_project_settings(
        self, org: str, project: str, changes: dict[str, Any]
    ) -> ProjectSettings:
        """Change the named settings; the answer is every setting after it."""
        return self._request(
            "POST",
            f"/orgs/{_seg(org)}/projects/{_seg(project)}/settings",
            ProjectSettings,
            changes,
        )

    def sync_project(self, org: str, project: str) -> SyncResult:
        return self._request(
            "POST", f"/orgs/{_seg(org)}/projects/{_seg(project)}/sync", SyncResult
        )

    def render_project(self, org: str, project: str, *, force: bool) -> RenderResult:
        """``force`` re-renders every board (``render/all``, a project-admin
        act); otherwise only boards with no render yet start."""
        path = f"/orgs/{_seg(org)}/projects/{_seg(project)}/render"
        return self._request("POST", path + "/all" if force else path, RenderResult)

    def refresh_board(self, org: str, project: str, board: str) -> BoardRefreshResult:
        return self._post_new_route(
            _board_path(org, project, board, "refresh"), BoardRefreshResult, {}
        )

    def delete_project(self, org: str, project: str) -> DeleteResult:
        return self._request(
            "DELETE", f"/orgs/{_seg(org)}/projects/{_seg(project)}", DeleteResult
        )

    def scaffold_project(self, org: str, project: str) -> SyncResult:
        return self._request(
            "POST", f"/orgs/{_seg(org)}/projects/{_seg(project)}/scaffold", SyncResult
        )

    def list_boards(self, org: str, project: str) -> BoardList:
        return self._request(
            "GET", f"/orgs/{_seg(org)}/projects/{_seg(project)}/boards", BoardList
        )

    # --- comments ----------------------------------------------------------

    def export_eval(
        self, org: str, project: str, *, include_unapproved: bool
    ) -> EvalExport:
        """The project's eval set, exactly as Cloud wrote it."""
        path = f"/orgs/{_seg(org)}/projects/{_seg(project)}/eval.jsonl"
        try:
            response = self._respond(
                "GET",
                path,
                params={"include_unapproved": "true"} if include_unapproved else None,
            )
        except UnexpectedResponse as exc:
            if exc.status_code == 404:
                raise CloudTooOld(self.host, f"/api{path}") from exc
            raise
        try:
            for line in response.content.splitlines():
                EvalRecord.model_validate_json(line)
            skipped = int(response.headers[EVAL_SKIPPED_BOARDS_HEADER])
        except (ValidationError, KeyError, ValueError) as exc:
            raise UnexpectedResponse(
                str(response.request.url), response.status_code, str(exc)
            ) from exc
        return EvalExport(jsonl=response.content, skipped_boards=skipped)

    def list_comments(
        self,
        org: str,
        project: str,
        board: str,
        status: str,
        owner: str | None,
        review: str | None,
    ) -> CommentList:
        return self._request(
            "GET",
            _board_path(org, project, board, "comments"),
            CommentList,
            params={
                "status": status,
                **({"owner": owner} if owner else {}),
                **({"review": review} if review else {}),
            },
        )

    def add_comment(
        self,
        org: str,
        project: str,
        board: str,
        owner: str,
        body: str,
        quote: str | None,
        review: str | None,
        mentions: list[str],
    ) -> CommentThread:
        return self._request(
            "POST",
            _board_path(org, project, board, "comments"),
            CommentThread,
            payload={
                "owner": owner,
                "body": body,
                **({} if quote is None else {"quote": quote}),
                **({} if review is None else {"review": review}),
                **({"mentions": mentions} if mentions else {}),
            },
        )

    def reply_comment(
        self,
        org: str,
        project: str,
        board: str,
        thread: str,
        body: str,
        mentions: list[str],
    ) -> CommentThread:
        return self._request(
            "POST",
            _board_path(org, project, board, "comments", thread, "replies"),
            CommentThread,
            payload={"body": body, **({"mentions": mentions} if mentions else {})},
        )

    def edit_comment(
        self,
        org: str,
        project: str,
        board: str,
        comment: str,
        body: str,
        mentions: list[str],
    ) -> CommentThread:
        return self._request(
            "PATCH",
            _board_path(org, project, board, "comments", comment),
            CommentThread,
            payload={"body": body, **({"mentions": mentions} if mentions else {})},
        )

    def resolve_comment(
        self, org: str, project: str, board: str, thread: str
    ) -> CommentThread:
        return self._request(
            "POST",
            _board_path(org, project, board, "comments", thread, "resolve"),
            CommentThread,
        )

    def reopen_comment(
        self, org: str, project: str, board: str, thread: str
    ) -> CommentThread:
        return self._request(
            "POST",
            _board_path(org, project, board, "comments", thread, "reopen"),
            CommentThread,
        )

    # --- the GitHub handoff ------------------------------------------------

    def latest_pick(self, org: str) -> RepoPick:
        """The newest repository this caller picked in the browser for this org.

        404s until there is one — "not yet" and "never" are the same answer, by
        design on the server's side.
        """
        return self._request("GET", f"/orgs/{_seg(org)}/github/pick", RepoPick)

    def prove_pick(self, org: str, full_name: str, github_token: str) -> RepoPick:
        """Record *full_name* as this caller's pick, proven by their GitHub token."""
        return self._post_new_route(
            f"/orgs/{_seg(org)}/github/pick",
            RepoPick,
            {"full_name": full_name, "github_token": github_token},
        )

    def start_connect(self, org: str, full_name: str) -> ProjectConnectStarted:
        """A connect URL that carries the repository to record on return."""
        return self._post_new_route(
            f"/orgs/{_seg(org)}/github/connect",
            ProjectConnectStarted,
            {"full_name": full_name},
        )

    def begin_github_connect(
        self, org: str, full_name: str | None, github_token: str | None
    ) -> GitHubConnectBegun:
        """Begin a GitHub connect in the least-browser way the inputs allow.

        A token and a repo try the proof; a refused proof (validation_failed with no field
        errors) is a note and the connect continues. A repo alone, or a
        deployment without the proof, falls to the connect URL.
        """
        notes: list[str] = []
        too_old = False
        if full_name is not None and github_token is not None:
            try:
                self.prove_pick(org, full_name, github_token)
            except ApiFailed as exc:
                refused = (
                    exc.api_error.code is ErrorCode.VALIDATION_FAILED
                    and not exc.api_error.field_errors
                )
                if not refused:
                    raise
                notes.append(exc.api_error.message)
                notes.append(_BROWSER_INSTEAD_NOTE)
            except CloudTooOld:
                too_old = True
            else:
                return GitHubConnectBegun(
                    url=self.connect_url(org), picked=full_name, notes=notes
                )
        url = self.connect_url(org)
        if full_name is not None:
            try:
                url = self.start_connect(org, full_name).url
            except CloudTooOld:
                too_old = True
        if too_old:
            notes.append(_TOO_OLD_NOTE)
        return GitHubConnectBegun(url=url, picked=None, notes=notes)

    def wait_for_pick(
        self,
        org: str,
        timeout: float = PICK_WAIT_SECONDS,
        interval: float = PICK_POLL_SECONDS,
    ) -> RepoPick:
        """Block until the browser hop lands a pick, or say it never did.

        Bounded and in the foreground: the user is looking at the browser this
        is waiting on, so an unbounded poll would strand them with no output.

        ``interval`` reaches ``time.sleep`` directly; the CLI validates it
        against ``MIN_POLL_INTERVAL_SECONDS`` before a client is ever
        constructed, so no rewrite happens here.
        """
        deadline = time.monotonic() + timeout
        while True:
            try:
                return self.latest_pick(org)
            except ApiFailed as exc:
                if exc.api_error.code is not ErrorCode.NOT_FOUND:
                    raise
            if time.monotonic() >= deadline:
                raise PickTimedOut(self.connect_url(org), timeout)
            time.sleep(interval)

    # --- connections -------------------------------------------------------

    def list_connections(self, org: str) -> ConnectionList:
        return self._request("GET", f"/orgs/{_seg(org)}/connections", ConnectionList)

    def create_connection(
        self,
        org: str,
        connection_type: str,
        fields: dict[str, str],
        binding: tuple[str, Sequence[str]] | None = None,
    ) -> ConnectionTestResult:
        """Create a connection and run its credential check in one call.

        ``fields`` is the warehouse type's own vocabulary — the server's
        per-type form owns which keys are required and says so field by field,
        so there is no second copy of that table here to drift from it.

        ``binding`` is a project slug and the source names to bind to the new
        connection in the same request; take the names from
        ``bindable_sources``, since the server drops any it cannot bind.
        """
        bound: dict[str, object] = {}
        if binding is not None:
            project, names = binding
            bound = {"project_slug": project, "map_sources": list(names)}
        return self._request(
            "POST",
            f"/orgs/{_seg(org)}/connections",
            ConnectionTestResult,
            payload={"connection_type": connection_type, **fields, **bound},
        )

    def test_connection(self, org: str, connection: str) -> ConnectionTestResult:
        return self._request(
            "POST",
            f"/orgs/{_seg(org)}/connections/{_seg(connection)}/test",
            ConnectionTestResult,
        )

    def delete_connection(self, org: str, connection: str) -> DeleteResult:
        return self._request(
            "DELETE", f"/orgs/{_seg(org)}/connections/{_seg(connection)}", DeleteResult
        )

    def refresh_connection_schema(self, org: str, connection: str) -> SyncResult:
        return self._request(
            "POST",
            f"/orgs/{_seg(org)}/connections/{_seg(connection)}/schema-refresh",
            SyncResult,
        )

    # --- sources -----------------------------------------------------------

    def list_sources(self, org: str, project: str) -> SourceList:
        return self._request(
            "GET", f"/orgs/{_seg(org)}/projects/{_seg(project)}/sources", SourceList
        )

    def bindable_sources(
        self, org: str, project: str, names: Sequence[str] | None
    ) -> list[str]:
        """The names a new connection can bind: ``names`` once each is
        confirmed an unmapped source of ``project``, or every unmapped source
        when ``names`` is None. Raises ``SourcesNotBindable`` otherwise."""
        unmapped = [
            source.name
            for source in self.list_sources(org, project).sources
            if source.connection_slug is None
        ]
        if not unmapped:
            raise SourcesNotBindable(
                f"{project} has no unmapped warehouse sources to bind."
            )
        if names is None:
            return unmapped
        unknown = [name for name in names if name not in unmapped]
        if unknown:
            raise SourcesNotBindable(
                f"{', '.join(unknown)} is not an unmapped source of {project}."
                f" Unmapped: {', '.join(unmapped)}."
            )
        return list(dict.fromkeys(names))

    def map_source(
        self,
        org: str,
        project: str,
        name: str,
        connection: str,
        schema_override: str | None,
    ) -> SourceList:
        """Map ``name`` to ``connection``. ``schema_override=None`` omits the
        field entirely so the server preserves whatever override the source
        already has; ``""`` is sent and clears it deliberately -- these are
        not the same request."""
        return self._request(
            "POST",
            f"/orgs/{_seg(org)}/projects/{_seg(project)}/sources",
            SourceList,
            payload={
                "name": name,
                "connection": connection,
                **(
                    {"schema_override": schema_override}
                    if schema_override is not None
                    else {}
                ),
            },
        )

    # --- transport ---------------------------------------------------------

    def _request(
        self,
        method: str,
        path: str,
        model: type[M],
        payload: dict[str, Any] | None = None,
        params: dict[str, str] | None = None,
    ) -> M:
        """One round trip. ``payload`` is an unvalidated JSON body by nature —
        the server's forms are what decide whether its fields are right;
        ``params`` is the query string of a read."""
        response = self._respond(method, path, payload, params)
        try:
            return model.model_validate_json(response.content)
        except ValidationError as exc:
            # JSON that parsed and failed on its fields is a contract the two
            # ends disagree on; a body that is not JSON at all is not Cloud.
            # Every error's own "missing" vs. anything-else type says which
            # side is behind -- see SkewDirection's docstring.
            error_types = {error["type"] for error in exc.errors()}
            if "json_invalid" in error_types:
                skew = None
            elif error_types <= {"missing"}:
                skew = SkewDirection.CLOUD_OLDER
            else:
                skew = SkewDirection.CLOUD_NEWER
            raise UnexpectedResponse(
                str(response.request.url), response.status_code, str(exc), skew=skew
            ) from exc

    def _respond(
        self,
        method: str,
        path: str,
        payload: dict[str, Any] | None = None,
        params: dict[str, str] | None = None,
    ) -> httpx.Response:
        """A successful response, after one credential refresh on a 401."""
        response = self._send(method, path, payload, params)
        if response.status_code == 401 and self._refresh is not None:
            self._token = self._refresh(self._token)
            self._http.headers["Authorization"] = f"Bearer {self._token}"
            response = self._send(method, path, payload, params)
        if response.status_code >= 400:
            raise self._failure(response, str(response.request.url))
        return response

    def _post_new_route(self, path: str, model: type[M], payload: dict[str, Any]) -> M:
        """A POST to an endpoint older deployments lack: their answer is a bare
        404/405, not the API's error body, and that is ``CloudTooOld``."""
        try:
            return self._request("POST", path, model, payload=payload)
        except UnexpectedResponse as exc:
            if exc.status_code in {404, 405}:
                raise CloudTooOld(self.host, f"/api{path}") from exc
            raise

    def _send(
        self,
        method: str,
        path: str,
        payload: dict[str, Any] | None,
        params: dict[str, str] | None,
    ) -> httpx.Response:
        try:
            return self._http.request(method, path, json=payload, params=params)
        except httpx.HTTPError as exc:
            raise TransportFailed(self.host, exc) from exc

    def _failure(
        self, response: httpx.Response, url: str
    ) -> ApiFailed | UnexpectedResponse:
        """The error body as the contract, or the fact that it wasn't one."""
        try:
            return ApiFailed(
                response.status_code, ApiError.model_validate_json(response.content)
            )
        except ValidationError as exc:
            return UnexpectedResponse(url, response.status_code, str(exc))


def client_from_config(
    config: CloudConfig,
    host: str | None = None,
    transport: httpx.BaseTransport | None = None,
) -> CloudClient:
    """A client for the configured deployment.

    Only a config-file login renews itself, and only against the host that
    issued it: a ``DCT_CLOUD_TOKEN`` is the user's to manage and is never
    exchanged or written to disk.
    """
    target = host or config.host
    renews = (
        credential_source() == "config"
        and bool(config.refresh_token)
        and target.rstrip("/") == config.host.rstrip("/")
    )
    return CloudClient(
        host=target,
        token=config.token,
        transport=transport,
        refresh=(
            lambda rejected: refresh_stored_credential(target, rejected, transport)
        )
        if renews
        else None,
    )


def refresh_stored_credential(
    host: str, rejected_token: str, transport: httpx.BaseTransport | None = None
) -> str:
    """The stored login's next bearer token for *host*.

    The refresh token is presented only if the config still holds the rejected
    token; once a peer has rotated it, presenting it again would make Cloud
    revoke the whole token family.
    """
    with config_lock():
        current = read_config()
        # A peer logged out or switched hosts mid-request: its token is not
        # this session's to borrow.
        if not current.token or current.host.rstrip("/") != host.rstrip("/"):
            raise SessionExpired()
        if current.token != rejected_token:
            return current.token
        if not current.refresh_token:
            raise SessionExpired()
        metadata = discover_endpoints(current.host, transport=transport)
        renewed = refresh_access_token(
            metadata.token_endpoint, current.refresh_token, transport=transport
        )
        save_config(
            CloudConfig.model_validate(
                {
                    **current.model_dump(),
                    "token": renewed.access_token,
                    "refresh_token": renewed.refresh_token,
                }
            )
        )
        return renewed.access_token


# --- the OAuth 2.0 device grant (RFC 8628) ----------------------------------
#
# These four run before (or without) a bearer token, so they are free
# functions with their own short-lived httpx.Client rather than CloudClient
# methods -- CloudClient.__init__ refuses to exist without a token, and none
# of these calls sit under the deployment's /api/ prefix.


def discover_endpoints(
    host: str,
    transport: httpx.BaseTransport | None = None,
    timeout: float = DEFAULT_TIMEOUT_SECONDS,
) -> AuthorizationServerMetadata:
    """The RFC 8414 document this host publishes its OAuth endpoints in."""
    host = host.rstrip("/")
    url = f"{host}{DISCOVERY_PATH}"
    with httpx.Client(transport=transport, timeout=timeout) as http:
        try:
            response = http.get(url)
        except httpx.HTTPError as exc:
            raise TransportFailed(host, exc) from exc
    if response.status_code >= 400:
        raise UnexpectedResponse(
            url, response.status_code, "the OAuth discovery document"
        )
    try:
        return AuthorizationServerMetadata.model_validate_json(response.content)
    except ValidationError as exc:
        if rejected_fields(exc) == "device_authorization_endpoint":
            raise DeviceLoginFailed(
                f"{host} does not offer device login: its OAuth discovery document"
                " has no device_authorization_endpoint."
            ) from exc
        raise UnexpectedResponse(
            url, response.status_code, rejected_fields(exc)
        ) from exc


def start_device_login(
    device_authorization_endpoint: str,
    transport: httpx.BaseTransport | None = None,
    timeout: float = DEFAULT_TIMEOUT_SECONDS,
) -> DeviceAuthorization:
    """Begin the device grant: a code to show the user, one to poll with."""
    with httpx.Client(transport=transport, timeout=timeout) as http:
        try:
            response = http.post(
                device_authorization_endpoint,
                data={"client_id": CLIENT_ID, "scope": DEVICE_LOGIN_SCOPE},
            )
        except httpx.HTTPError as exc:
            raise TransportFailed(device_authorization_endpoint, exc) from exc
    if response.status_code >= 400:
        raise _device_login_failure(response, "Cloud refused the device login request")
    try:
        return DeviceAuthorization.model_validate_json(response.content)
    except ValidationError as exc:
        raise UnexpectedResponse(
            device_authorization_endpoint, response.status_code, rejected_fields(exc)
        ) from exc


def poll_device_token(
    token_endpoint: str,
    device_code: str,
    interval: float,
    expires_in: float,
    transport: httpx.BaseTransport | None = None,
    timeout: float = DEFAULT_TIMEOUT_SECONDS,
    sleep: Callable[[float], None] = time.sleep,
    now: Callable[[], float] = time.monotonic,
) -> OAuthToken:
    """Poll until the user approves the login, denies it, or the code expires.

    ``sleep``/``now`` are injectable so a test never actually waits -- a real
    login legitimately blocks for as long as the user takes at the browser.
    """
    deadline = now() + expires_in
    with httpx.Client(transport=transport, timeout=timeout) as http:
        while True:
            sleep(interval)
            if now() >= deadline:
                raise DeviceLoginFailed(
                    "The login code expired before it was approved. Run `dct"
                    " cloud login` again."
                )
            try:
                response = http.post(
                    token_endpoint,
                    data={
                        "grant_type": DEVICE_GRANT_TYPE,
                        "device_code": device_code,
                        "client_id": CLIENT_ID,
                    },
                )
            except httpx.HTTPError as exc:
                raise TransportFailed(token_endpoint, exc) from exc
            if response.status_code < 400:
                try:
                    return OAuthToken.model_validate_json(response.content)
                except ValidationError as exc:
                    # Field names only: pydantic's own text quotes the body,
                    # and this body is the token.
                    raise UnexpectedResponse(
                        token_endpoint, response.status_code, rejected_fields(exc)
                    ) from exc
            error = _oauth_error_code(response)
            if error == "authorization_pending":
                continue
            if error == "slow_down":
                interval += SLOW_DOWN_BACKOFF_SECONDS
                continue
            if error == "access_denied":
                raise DeviceLoginFailed("Login was denied.")
            if error == "expired_token":
                raise DeviceLoginFailed(
                    "The login code expired before it was approved. Run `dct"
                    " cloud login` again."
                )
            raise _device_login_failure(response, "Cloud rejected the login")


def refresh_access_token(
    token_endpoint: str,
    refresh_token: str,
    transport: httpx.BaseTransport | None = None,
    timeout: float = DEFAULT_TIMEOUT_SECONDS,
) -> OAuthToken:
    """The refresh grant: a new access token and the rotated refresh token.

    The old refresh token is spent the moment Cloud answers, so the caller
    must persist the returned pair before doing anything else.
    """
    with httpx.Client(transport=transport, timeout=timeout) as http:
        try:
            response = http.post(
                token_endpoint,
                data={
                    "grant_type": "refresh_token",
                    "refresh_token": refresh_token,
                    "client_id": CLIENT_ID,
                },
            )
        except httpx.HTTPError as exc:
            raise TransportFailed(token_endpoint, exc) from exc
    if response.status_code >= 400:
        if _oauth_error_code(response) == "invalid_grant":
            raise SessionExpired()
        raise UnexpectedResponse(
            token_endpoint, response.status_code, "the OAuth token endpoint"
        )
    try:
        return OAuthToken.model_validate_json(response.content)
    except ValidationError as exc:
        raise UnexpectedResponse(
            token_endpoint, response.status_code, rejected_fields(exc)
        ) from exc


def revoke_token(
    revocation_endpoint: str,
    token: str,
    transport: httpx.BaseTransport | None = None,
    timeout: float = DEFAULT_TIMEOUT_SECONDS,
) -> None:
    """Revoke a token.

    RFC 7009: the endpoint answers 200 for an unknown or already-expired
    token too -- that is success, not a failure to report.
    """
    with httpx.Client(transport=transport, timeout=timeout) as http:
        try:
            response = http.post(
                revocation_endpoint, data={"token": token, "client_id": CLIENT_ID}
            )
        except httpx.HTTPError as exc:
            raise TransportFailed(revocation_endpoint, exc) from exc
    if response.status_code >= 400:
        raise UnexpectedResponse(
            revocation_endpoint,
            response.status_code,
            "the token revocation endpoint",
        )


def _oauth_error_code(response: httpx.Response) -> str:
    """The OAuth `error` field from a failure body; "" if unparseable."""
    try:
        body = response.json()
    except ValueError:
        return ""
    return body.get("error", "") if isinstance(body, dict) else ""


def _device_login_failure(response: httpx.Response, prefix: str) -> DeviceLoginFailed:
    """One line naming what Cloud refused -- never the request body."""
    code = _oauth_error_code(response)
    return DeviceLoginFailed(
        f"{prefix}: {code}" if code else f"{prefix} ({response.status_code})."
    )
