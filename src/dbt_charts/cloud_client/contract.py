"""The Cloud setup API's wire contract — one definition in the source tree.

Cloud's ``/api/`` views serialize their responses through these models and the
``dct cloud`` client parses them back, so a response shape cannot change on the
server without the type the CLI reads changing in the same commit. That is why
this lives in the ``dbt-charts`` package rather than in ``apps/cloud``: the
monorepo lets Cloud import the client's types, never the reverse.

One definition keeps the *source tree* honest; it says nothing about the
wire. The ``dct`` parsing Cloud's answers is a PyPI install that lags the
deployed server, so every model here ignores fields it has never heard of —
``ContractModel`` says why. That is forward tolerance of an older client, not
a compatibility shim: no old shape or alias is kept, and removing or renaming
a response field still breaks every installed ``dct``, deliberately.

The OAuth device-grant models and the ``login``/``whoami`` result shapes are
not shared with Cloud's views: those are what the CLI reads from the
authorization server, or emits itself, and no Cloud view serializes them.

Nothing here may import ``dbt_charts.core`` or Django. These are transport
shapes — they carry no board semantics and run on the CLI's side of the wire,
where neither exists.

**Auth-failure shape.** ``ErrorCode`` encodes the decision this API pins for
every token surface after it:

- a missing or unusable credential is ``UNAUTHENTICATED`` (401);
- a credential whose *scope* does not cover the operation is
  ``INSUFFICIENT_SCOPE`` (403) and names the scope, because the refusal is a
  fact about the token alone — it is decided before any resource is looked up,
  so it identifies no org and enumerates nothing;
- every resource the caller may not see is ``NOT_FOUND`` (404), whether or not
  it exists. Org slugs are company names; a 403/404 split on them would hand any
  token holder a map of every org in the deployment.
"""

from __future__ import annotations

import enum
from datetime import date, datetime
from typing import Any, Literal

from pydantic import BaseModel, ConfigDict, Field


class ContractModel(BaseModel):
    """Base of every shape in this module: an unknown field is ignored.

    Cloud deploys continuously and the ``dct`` parsing its answers is
    whatever the user last installed, so a field this client has never heard
    of is a newer Cloud, not bad input -- and must not become a parse error
    that kills every verb until they upgrade. Nothing here is a request body
    (those are plain dicts the server's forms validate), so ``extra="forbid"``
    would catch nothing on this side of the wire; a typo'd kwarg where the
    server *builds* one of these is pyright's to catch, not pydantic's.
    """

    model_config = ConfigDict(extra="ignore")


class ErrorCode(enum.StrEnum):
    """The machine-readable half of every error response."""

    UNAUTHENTICATED = "unauthenticated"
    INSUFFICIENT_SCOPE = "insufficient_scope"
    NOT_FOUND = "not_found"
    INVALID_REQUEST = "invalid_request"
    VALIDATION_FAILED = "validation_failed"
    CONFLICT = "conflict"
    CONNECTION_TEST_FAILED = "connection_test_failed"
    # Distinct from CONNECTION_TEST_FAILED: a create that hits this keeps the
    # row it saved, where a real failure discards it (connections/service.py).
    CONNECTION_TEST_INCONCLUSIVE = "connection_test_inconclusive"
    # A comment the server refused: an empty or oversized body, or a quote that
    # is not in the owner's text. `field_errors` names the field.
    COMMENT_REJECTED = "comment_rejected"
    UNAVAILABLE = "unavailable"
    RATE_LIMITED = "rate_limited"


class ApiError(ContractModel):
    """The one error body every endpoint returns."""

    code: ErrorCode = Field(description="Machine-readable failure kind.")
    message: str = Field(description="Human-readable failure summary.")
    field_errors: dict[str, list[str]] = Field(
        default_factory=dict,
        description="Per-field messages, keyed by request field name.",
    )


# --- OAuth device grant (RFC 8628) and discovery (RFC 8414) ----------------
#
# These three carry wire shapes a server we don't own defines -- Cloud's OAuth
# toolkit, not this package's API -- and name only the fields this client reads.


class AuthorizationServerMetadata(ContractModel):
    """The RFC 8414 document a host publishes its OAuth endpoints in."""

    token_endpoint: str = Field(description="Where to poll for a device token.")
    revocation_endpoint: str = Field(description="Where to revoke a token.")
    device_authorization_endpoint: str = Field(
        description="Where to start a device login."
    )


class DeviceAuthorization(ContractModel):
    """The answer to starting a device login: a code to show, one to poll with."""

    device_code: str = Field(
        description="The code this client polls the token endpoint with."
    )
    user_code: str = Field(
        description="The code the user types at the verification URI."
    )
    verification_uri: str = Field(description="Where the user approves the login.")
    verification_uri_complete: str | None = Field(
        default=None, description="verification_uri with the user_code pre-filled."
    )
    expires_in: int = Field(description="Seconds until device_code stops being valid.")
    interval: int = Field(default=5, description="Minimum seconds between polls.")


class OAuthToken(ContractModel):
    """The answer to a successful token request: the device grant's poll or a
    refresh grant."""

    access_token: str = Field(description="The bearer token to store.")
    refresh_token: str = Field(description="Renews access_token; rotates on use.")
    token_type: str = Field(description="Always `Bearer`.")
    expires_in: int | None = Field(default=None, description="Seconds until expiry.")
    scope: str = Field(default="", description="Scopes actually granted.")


class LoginResult(ContractModel):
    """What `dct cloud login` reports on success. Never the token."""

    host: str = Field(description="The Cloud deployment now signed in to.")
    organizations: list[OrgSummary] = Field(
        default_factory=list, description="Organizations the new token can reach."
    )


class DeviceLoginStarted(ContractModel):
    """What `dct cloud login --start` reports: the approval URL, never a
    token -- the device grant hasn't been approved yet."""

    host: str = Field(description="The Cloud deployment this login is against.")
    verification_uri: str = Field(description="Where the user approves the login.")
    verification_uri_complete: str | None = Field(
        default=None, description="verification_uri with the user_code pre-filled."
    )
    user_code: str = Field(
        description="The code the user types at the verification URI."
    )
    expires_in: int = Field(description="Seconds until the code stops being valid.")


class ProjectConnectStarted(ContractModel):
    """A GitHub connect that has begun but has no project yet.

    Cloud answers with it when a client asks for a connect URL naming a
    repository, and `dct cloud project connect github --start` reports it.
    """

    org: str = Field(description="The org this connect is against.")
    url: str = Field(
        description=(
            "Where a person authorizes GitHub and installs the GitHub App."
            " Always a working URL, including when `picked` is set and no"
            " browser step is needed."
        )
    )
    picked: str | None = Field(
        default=None,
        description=(
            "owner/name of the repository already verified for this connect;"
            " null while a browser step is still needed."
        ),
    )


class WhoAmI(ContractModel):
    """What `dct cloud whoami` reports."""

    host: str = Field(description="The Cloud deployment in use.")
    credential_source: Literal["env", "config"] = Field(
        description="Whether the token came from DCT_CLOUD_TOKEN or the config file."
    )
    organizations: list[OrgSummary] = Field(
        default_factory=list, description="Organizations this credential can reach."
    )


class OrgSummary(ContractModel):
    """One organization, as the caller sees it."""

    slug: str = Field(description="URL-safe organization identifier.")
    name: str = Field(description="Display name.")
    role: str = Field(description="The caller's membership role in this org.")


class OrgList(ContractModel):
    organizations: list[OrgSummary] = Field(
        default_factory=list, description="Organizations the caller belongs to."
    )


class MemberSummary(ContractModel):
    """One organization member."""

    email: str = Field(description="The member's account email.")
    name: str = Field(description="Display name; empty if never set.")
    role: str = Field(description="Membership role.")
    joined_at: datetime = Field(description="When the membership was created.")


class MemberList(ContractModel):
    members: list[MemberSummary] = Field(
        default_factory=list, description="The organization's members."
    )


class MemberRoleFailure(ContractModel):
    """A member a bulk role change left as they were."""

    email: str = Field(description="The member's account email.")
    error: str = Field(description="Why the change did not land.")


class MemberRoleChanges(ContractModel):
    """What `dct cloud member role-all` reports."""

    selected: list[str] = Field(
        default_factory=list, description="Emails of the members holding the role."
    )
    changed: list[str] = Field(
        default_factory=list, description="Emails whose role changed."
    )
    skipped: list[str] = Field(
        default_factory=list,
        description="Emails with nothing to change: the caller's own, or a member"
        " removed since the list was read.",
    )
    failed: list[MemberRoleFailure] = Field(
        default_factory=list, description="Members who could not be changed."
    )


class InviteResult(ContractModel):
    """The answer to inviting one address."""

    email: str = Field(description="The invited address.")
    role: str = Field(description="Role the invitation confers on acceptance.")
    already_member: bool = Field(
        description="True if the address already belongs to the organization."
    )


class InvitationSummary(ContractModel):
    """One pending invitation."""

    email: str = Field(description="The invited address.")
    role: str = Field(description="Role the invitation confers on acceptance.")
    created_at: datetime = Field(description="When the invitation was created.")
    expires_at: datetime = Field(
        description="When the invitation stops being redeemable."
    )


class InvitationList(ContractModel):
    invitations: list[InvitationSummary] = Field(
        default_factory=list, description="Pending invitations."
    )


class ServiceAccountSummary(ContractModel):
    """One service account: a machine identity in one organization."""

    slug: str = Field(description="The service account's address within the org.")
    name: str = Field(description="Display name.")
    email: str = Field(
        description="The bot member's address; grant it access like any member."
    )
    role: str = Field(description="Organization role the account holds.")
    scopes: list[str] = Field(
        description="Scopes its newest token carries; empty once it has none."
    )
    expires_at: datetime | None = Field(
        description="When its newest token expires; null once expired tokens are"
        " cleared. `rotate` issues a new one."
    )
    created_at: datetime = Field(description="When the account was created.")
    created_by: str = Field(
        description="Email of the admin who created it; empty once that account is gone."
    )


class ServiceAccountList(ContractModel):
    service_accounts: list[ServiceAccountSummary] = Field(
        default_factory=list, description="The organization's service accounts."
    )


class ServiceAccountToken(ContractModel):
    """A service account and its freshly issued token, shown once."""

    service_account: ServiceAccountSummary
    token: str = Field(
        description="The bearer token. Set it as DCT_CLOUD_TOKEN; it is never shown again."
    )


class DeleteResult(ContractModel):
    """The answer to deleting a resource."""

    deleted: bool = Field(description="Whether this call deleted the resource.")
    message: str = Field(description="What happened, in one line.")


class GrantSummary(ContractModel):
    """One live connector session against an organization."""

    grant_id: str = Field(description="The grant's id.")
    user_email: str = Field(description="The account that consented.")
    application_name: str = Field(description="The OAuth client this grant authorizes.")
    scopes: list[str] = Field(description="Scopes consented for this client.")
    created_at: datetime = Field(description="When this grant was recorded.")


class GrantList(ContractModel):
    grants: list[GrantSummary] = Field(
        default_factory=list, description="Live connector grants in this organization."
    )


class GrantRevokeResult(ContractModel):
    """The answer to revoking a connector grant."""

    revoked: bool = Field(description="Whether this call revoked the grant.")
    self_revoked: bool = Field(
        description=(
            "True when the revoked grant also authorized the credential making"
            " this very call — that credential dies with it."
        )
    )
    other_organizations_affected_count: int = Field(
        default=0,
        description=(
            "How many OTHER organizations this revoke also disconnected — the"
            " client shares one credential per (user, application), so"
            " revoking one grant kills every sibling grant for the same pair."
            " Always accurate, regardless of which of those organizations the"
            " caller can see."
        ),
    )
    other_organizations_affected: list[str] = Field(
        default_factory=list,
        description=(
            "Names of the affected organizations the CALLER administers —"
            " never a full roster: naming an organization the caller has no"
            " admin relationship with would disclose its existence to them."
            " May be shorter than `other_organizations_affected_count`."
        ),
    )
    message: str = Field(description="What happened, in one line.")


class BoardSummary(ContractModel):
    """One board's render state, for the read-only board listing."""

    slug: str = Field(description="URL-safe board identifier.")
    title: str = Field(description="Board title.")
    render_status: str = Field(
        description=(
            "`ready`, `errored` (rendered, but some charts came back as error "
            "cards), `warning` (last render failed), `blocked` (a source this "
            "board names maps to a connection that has not passed its last "
            "test, so no render of this board can hold real data; a board "
            "naming no source is judged against every source its project "
            "maps), or `not_rendered`. "
            "`blocked` outranks the render-derived values: a render over a "
            "credential that never worked describes the credential."
        )
    )
    error: str = Field(
        default="",
        description=(
            "Why this board is not serving correct content — the failed "
            "render's text under `warning`, the first chart diagnostic under "
            "`errored`, and under `blocked` the source plus, for a connection "
            "this token may list, its slug, whether it failed its last test "
            "or has never been tested, and the `dct cloud connection test` "
            "command. Never the warehouse driver's own error text: run that "
            "command to see it. Empty otherwise."
        ),
    )
    rendered_at: datetime | None = Field(
        default=None,
        description=(
            "When this board's most recent complete render finished. Null "
            "for a board with no complete render. A Cloud older than this "
            "field omits the key entirely, which the CLI reports as unknown "
            "rather than as no-render; `--json` cannot tell the two apart."
        ),
    )
    commit: str | None = Field(
        default=None,
        description=(
            "Full SHA of the commit whose tree that render read the board "
            "from, in Cloud's own copy of the repository -- on a project "
            "edited in Cloud that is a dbt Charts branch commit, not one the "
            "caller has locally. It advances when the board's own content "
            "changes, not on every commit: a board a push did not touch is "
            "not normally re-rendered, so it keeps the commit it was last "
            "rendered from (a board whose query results have their own TTL "
            "re-renders on that schedule, and moves it). "
            "Null for a board with no complete render, and for a render made "
            "before Cloud recorded the commit; never guessed after the fact. "
            "A Cloud older than this field omits the key entirely. "
            "`dct cloud boards` prints the 7-character prefix."
        ),
    )
    url: str = Field(description="Where to view this board.")


class BoardList(ContractModel):
    boards: list[BoardSummary] = Field(
        default_factory=list, description="Boards visible to the caller."
    )


#: Response header of the eval export: how many boards with pairs to export
#: were left out because the caller may not view them.
EVAL_SKIPPED_BOARDS_HEADER = "X-Dct-Skipped-Boards"


class EvalRecord(ContractModel):
    """One line of a project's eval set: a question and the SQL that answers it.

    The export is JSON Lines, one of these per line, in field order. The
    answer key of an eval: it is never written into the project the agent
    under test reads.
    """

    question: str = Field(description="The question, as the reviewer left it.")
    sql: str = Field(
        description=(
            "The SQL template as authored on the board, Jinja included; "
            "`variables` holds what it binds by default."
        )
    )
    dialect: str | None = Field(
        description=(
            "SQL dialect of `source`. Null when the source's type names none "
            "(a file source, or a dbt profile whose dialect lives in the profile)."
        )
    )
    source: str | None = Field(
        description=(
            "The source the query runs on after inheritance: its own, the "
            "board's, or the folder's. Null when it names none."
        )
    )
    variables: dict[str, Any] = Field(  # type-state: explicit_any — authored defaults
        description="The board's variables at their defaults, typed as a render binds them."
    )
    board_path: str = Field(description="The board file, relative to the project.")
    query_name: str = Field(
        description="The key under `queries:`, or `charts/<chart_id>` for inline SQL."
    )
    question_origin: str = Field(
        description=(
            "Who wrote the question: `authored` by the reviewer, `generated` "
            "and left as is, or `edited` (generated, then rewritten)."
        )
    )
    approved_by: str | None = Field(
        description=(
            "Email of the approver. Null when the pair is unapproved, and when "
            "the approver's account has since been deleted."
        )
    )
    approved_at: date | None = Field(
        description=(
            "Day (UTC) the SQL was approved at `sql_digest`. Null exactly when "
            "the query is unreviewed or changed since its approval; such pairs "
            "appear only when unapproved pairs were asked for."
        )
    )
    sql_digest: str = Field(
        description=(
            "Digest of `sql` with comments and whitespace runs normalized: the "
            "value an approval is pinned to. A different digest for the same "
            "board and query later means this pair has gone stale."
        )
    )

    def jsonl(self) -> str:
        """This record as its line of the export, newline included."""
        return self.model_dump_json() + "\n"


class ProjectSummary(ContractModel):
    """One connected project."""

    slug: str = Field(description="URL-safe project identifier.")
    name: str = Field(description="Display name.")
    repo_label: str = Field(
        description="Credential-free label for the repo the boards come from."
    )
    repo_url: str | None = Field(
        default=None,
        description=(
            "Browser URL of the repo, credential-free; null for a managed "
            "dbt_charts repo or a host Cloud cannot link to."
        ),
    )
    trunk_branch: str = Field(description="Repository branch Cloud pulls from.")
    work_branch: str = Field(
        description="dbt Charts branch, where Cloud commits edits."
    )
    git_subdirectory: str = Field(
        description="Path to the dbt project inside the repo; empty for the root."
    )
    unmapped_source_count: int | None = Field(
        description=(
            "Declared sources with no connection behind them yet; null when "
            "config_error is set, or while the project's first sync has not "
            "finished, because the count is then unknown. This listing "
            "carries no stage, so the field itself has to say so."
        )
    )
    git_host: str | None = Field(
        default=None,
        description=(
            "Where the repo lives: github, gitlab, bitbucket, other for any "
            "plain git URL, or dbt_charts for a project with no remote, whose "
            "repo is Cloud's own. ``None`` means this Cloud predates the deploy that "
            "added this field and does not report it yet."
        ),
    )
    git_auth: str | None = Field(
        default=None,
        description=(
            "How Cloud authenticates to the repo: app (the GitHub App), "
            "token, or none for a dbt_charts project. ``None`` means this Cloud predates the deploy that added "
            "this field and does not report it yet."
        ),
    )
    config_error: str | None = Field(
        default=None,
        description=(
            "Why Cloud could not read this project's dbt_charts.yml, when it "
            "could not — the unmapped count beside it is null, not zero."
        ),
    )


class ProjectList(ContractModel):
    projects: list[ProjectSummary] = Field(
        default_factory=list, description="Projects in the organization."
    )


class ConnectionSummary(ContractModel):
    """One warehouse connection. Carries no credential material, ever."""

    slug: str = Field(description="URL-safe connection identifier.")
    name: str = Field(description="Display name.")
    connection_type: str = Field(description="Warehouse kind, e.g. bigquery.")
    identity: str | None = Field(
        description=(
            "The principal the warehouse sees this connection as, and so the one "
            "to grant access to: a BigQuery service-account email, a Snowflake or "
            "Postgres user, a Databricks service principal's application id. Null "
            "when the credential names no principal (a personal access token, a "
            "DuckDB file)."
        )
    )
    is_active: bool = Field(description="Whether boards may use this connection.")
    last_test_success: bool | None = Field(
        default=None, description="Result of the most recent test; null if untested."
    )
    last_test_error: str = Field(
        default="", description="Failure text from the most recent test."
    )


class ConnectionList(ContractModel):
    connections: list[ConnectionSummary] = Field(
        default_factory=list, description="Connections the caller may use."
    )


class ConnectionTestResult(ContractModel):
    """The outcome of asking Cloud to reach a warehouse."""

    success: bool = Field(description="Whether the warehouse answered.")
    message: str = Field(
        description="Authored, classified failure copy (or the host guard's own"
        " message); empty on success."
    )
    connection: ConnectionSummary = Field(description="The connection that was tested.")


class SourceSummary(ContractModel):
    """One `sources:` name declared by the project's dbt_charts.yml."""

    name: str = Field(description="Source name as boards reference it.")
    connection_slug: str | None = Field(
        default=None, description="Connection backing this source; null if unmapped."
    )
    schema_override: str = Field(
        default="", description="Schema this source resolves against, when overridden."
    )
    is_default: bool = Field(description="Whether boards use this source by default.")


class SourceList(ContractModel):
    sources: list[SourceSummary] = Field(
        default_factory=list, description="The project's declared sources."
    )
    unmapped_count: int = Field(description="How many have no connection yet.")
    file_sources: list[str] = Field(
        default_factory=list,
        description=(
            "Sources Cloud resolves from the repo itself — the csv/json/parquet "
            "entries of dbt_charts.yml. They appear in no `sources` entry and "
            "never in `unmapped_count`: the files are in the branch Cloud "
            "already synced, so there is nothing to map them to."
        ),
    )


class DbtRoot(ContractModel):
    """A dbt project root discovered in a picked repository."""

    path: str = Field(description="Folder holding dbt_project.yml; empty for the root.")
    is_dct: bool = Field(description="Whether the folder also declares dbt_charts.yml.")


# The two values a project-create request may send for ``dbt_root_choice``
# instead of a discovered ``DbtRoot.path``. They are wire vocabulary, not an
# implementation detail of either end: the browser form posts them from a radio
# group and the CLI posts them from its flags, and the same server-side form
# reads both. Defined here so a rename cannot land on one end alone — the sole
# remaining copy is the radio group's own ``value=`` in
# ``templates/projects/_project_create_form_fields.html``, where a template
# cannot import a constant.
DBT_ROOT_REPO_ROOT = "__root__"
DBT_ROOT_OTHER = "__other__"


class RepoPick(ContractModel):
    """The repository verified for a connect, for the CLI to finish a project from.

    A pick exists only once a GitHub user token showed, live, that the caller
    administers the repository.
    """

    repo_id: str = Field(description="Cloud's id for the picked repository.")
    full_name: str = Field(description="owner/name of the picked repository.")
    default_branch: str = Field(description="The repository's own default branch.")
    private: bool = Field(description="Whether the repository is private.")
    picked_at: datetime = Field(description="When the pick was recorded.")
    dbt_roots: list[DbtRoot] = Field(
        default_factory=list, description="dbt project roots found in the repository."
    )


class SyncResult(ContractModel):
    """The answer to "pull this project's repo"."""

    queued: bool = Field(description="Whether this call enqueued a new sync.")
    message: str = Field(description="What happened, in one line.")


class ProjectSettings(ContractModel):
    """A project's settings: the General and Agent settings pages.

    Every field outside ``PROJECT_SETTINGS_READ_ONLY`` is also a key
    ``POST .../settings`` accepts.
    """

    name: str = Field(description="Display name.")
    slug: str = Field(description="URL slug; the old slug keeps redirecting.")
    description: str = Field(description="One-line description.")
    default_theme: str = Field(
        description=(
            "The charts/meta.yml theme every board without its own inherits;"
            " empty for the dbt Charts default."
        )
    )
    default_theme_composed: bool = Field(
        description=(
            "Whether charts/meta.yml composes `extends:` from several entries,"
            " which `default_theme` cannot represent or change."
        )
    )
    honor_agent_instructions: bool = Field(
        description=(
            "Cloud's switch for reading the repo's AGENTS.md, CLAUDE.md and"
            " skills/ folders."
        )
    )
    honor_agent_instructions_off_in_file: str = Field(
        description=(
            "Why the work branch's dbt_charts.yml keeps that switch off, or"
            " empty when it does not."
        )
    )
    agent_instructions_honored: bool = Field(
        description="Whether the agent reads them: the switch, unless the file says no."
    )
    extra_skill_paths: list[str] = Field(
        description="Repo-relative files the agent can load as skills."
    )
    custom_system_prompt: str = Field(
        description="Instructions added to every chat in this project."
    )
    branch_mode: bool = Field(
        description="Whether the work branch advances only by merging reviewed changes."
    )
    allow_self_merge: bool = Field(
        description="Whether, in branch mode, authors may merge their own changes."
    )
    require_linked_author: bool = Field(
        description="Whether a pull request opens only for a member with a linked GitHub account."
    )
    banner_enabled: bool = Field(description="Whether the banner shows.")
    banner_text: str = Field(description="The banner's text.")
    banner_background: str = Field(description="The banner's background, #rrggbb.")
    banner_color: str = Field(description="The banner's text color, #rrggbb.")


PROJECT_SETTINGS_READ_ONLY = frozenset(
    {
        "default_theme_composed",
        "honor_agent_instructions_off_in_file",
        "agent_instructions_honored",
    }
)
PROJECT_SETTINGS_SETTABLE = tuple(
    name
    for name in ProjectSettings.model_fields
    if name not in PROJECT_SETTINGS_READ_ONLY
)


class RenderResult(ContractModel):
    """The answer to "render this project's unrendered boards"."""

    started: int = Field(description="Board renders this call queued.")
    unrendered_remaining: int = Field(
        description=(
            "Boards left unrendered after this call; 0 once the call queued"
            " every unrendered board."
        )
    )
    blocked: str = Field(
        default="",
        description=(
            "Why the first `blocked` board in the listing was not started:"
            " the source it names, and the connection slug plus the `dct"
            " cloud connection test` command when this token may list that"
            " connection. Boards over passing connections or repo file"
            " sources start beside it. Empty when nothing blocks any board,"
            " which is not the same as"
            " everything being rendered: a project whose every board's last"
            " render failed also reports `started: 0` with this empty. Read"
            " `dct cloud status`'s per-project counts for that case."
        ),
    )


class BoardRefreshResult(ContractModel):
    """The answer to "re-render this board with fresh query results"."""

    slug: str = Field(
        description=(
            "The board's canonical slug. Its render is queued, not finished:"
            " `dct cloud boards` shows it landing."
        )
    )


class SetupStage(enum.StrEnum):
    """One step of the org setup state machine, in completion order.

    ``MISSING_PROJECT`` < ``UNSYNCED`` < ``UNTESTED_CONNECTION`` <
    ``UNMAPPED_SOURCES`` < ``MISSING_BOARDS`` < ``UNRENDERED_BOARDS`` <
    ``DONE``. The connection and mapping gates read ``dbt_charts.yml``, which
    exists whether or not a board does, so they come first; a board existing
    is the precondition of boards rendering, so ``MISSING_BOARDS`` sits
    directly before that stage. The "no org yet"
    stage the initiative's spec describes belongs to the ``dct cloud status``
    verb, never to this endpoint: an org-scoped GET cannot express "there is
    no org" (its URL already names one), so ``MISSING_PROJECT`` is the floor
    an org-scoped status can report.
    """

    MISSING_PROJECT = "missing_project"
    UNSYNCED = "unsynced"
    UNTESTED_CONNECTION = "untested_connection"
    UNMAPPED_SOURCES = "unmapped_sources"
    MISSING_BOARDS = "missing_boards"
    UNRENDERED_BOARDS = "unrendered_boards"
    DONE = "done"


class ProjectStatus(ContractModel):
    """One project's own place in the setup state machine.

    ``unrendered_board_count`` counts only boards a render batch would
    actually start (``not_rendered``, no attempt in flight) — a board whose
    last attempt FAILED is not counted, and neither is one already mid-render
    (see ``rendering_board_count``): Cloud retries a failed board on its own
    when its inputs change.
    ``failed_board_count``/``failed_board_slugs`` report those separately:
    they never block ``stage`` from reaching ``DONE`` (nothing left for
    ``dct cloud render`` to start), but they are still an action item — see
    ``OrgStatus.next_step``.

    ``ready_board_count``, ``errored_board_count`` and ``errored_board_slugs``
    are ``None``, not a real count, when Cloud predates the deploy that added
    them — a required-but-absent field on a response that otherwise parses
    is a Cloud deploy one step behind this dct, the mirror case of
    ``ContractModel``'s ``extra="ignore"``. Older fields
    (``board_count``, ``unrendered_board_count``, ``rendering_board_count``,
    ``failed_board_count``, ``failed_board_slugs``) predate this endpoint's
    first release and stay required: any Cloud answering this URL at all
    already sends them. The ``None`` meaning is parse-side only — the Cloud
    producer constructing this model always has a real count and should
    never pass ``None`` for one.
    """

    slug: str = Field(description="URL-safe project identifier.")
    stage: SetupStage = Field(description="This project's own setup stage.")
    synced: bool = Field(
        description="Whether the repository branch has completed a sync."
    )
    unmapped_source_count: int = Field(
        description=(
            "Declared sources with no connection behind them yet. 0 and "
            "meaningless when config_error is set: what the branch declares "
            "is then unknown, not empty."
        )
    )
    config_error: str | None = Field(
        default=None,
        description=(
            "Why Cloud could not read this project's dbt_charts.yml, when it "
            "could not. The source counts beside it are unknown rather than "
            "zero, so the stage is held at unmapped_sources or earlier and "
            "this project can never report done until the file reads."
        ),
    )
    file_sources: list[str] = Field(
        default_factory=list,
        description=(
            "Sources resolved from the repo — the csv/json/parquet entries of "
            "dbt_charts.yml. Never counted in unmapped_source_count and never "
            "a reason this project is not done: they need no connection."
        ),
    )
    board_count: int = Field(
        description=(
            "Boards visible to the caller in this project. A `blocked` board "
            "(see `BoardSummary.render_status`) counts here and in none of "
            "`ready`, `unrendered`, `failed` or `errored` below, since none "
            "of those says anything true about it until the connection its "
            "sources map to passes its test; its siblings over passing "
            "connections keep their own counts. `rendering` is the exception "
            "and can include a blocked board: a render already in flight is "
            "a fact about the queue, not a claim about the board. `stage` and "
            "`next_step` name the test to run."
        )
    )
    ready_board_count: int | None = Field(
        default=None,
        description=(
            "Visible boards whose latest render completed with every chart "
            "clean. Its own count, not board_count "
            "minus the rest — a board already serving a render while a "
            "re-render is in flight is both ready and rendering. ``None`` "
            "means this Cloud predates the deploy that added this count and "
            "does not report it yet — not zero ready boards."
        ),
    )
    unrendered_board_count: int = Field(
        description="Visible, startable boards with no successful render yet."
    )
    rendering_board_count: int = Field(
        description=(
            "Visible boards with a render already in flight (PENDING) and "
            "young enough to trust — neither startable nor failed. While "
            "this is nonzero the stage cannot be DONE: a status read taken "
            "between starting a render and it finishing must not report the "
            "project as finished. A PENDING render older than the pipeline's "
            "own stale-worker bound counts toward failed_board_count "
            "instead, never here — a dead worker must not pin a project at "
            "this stage forever."
        )
    )
    failed_board_count: int = Field(
        description=(
            "Visible boards whose most recent render attempt FAILED, plus "
            "any PENDING render stale enough to presume its worker died."
        )
    )
    failed_board_slugs: list[str] = Field(
        default_factory=list, description="Slugs of the boards counted above."
    )
    errored_board_count: int | None = Field(
        default=None,
        description=(
            "Visible boards whose most recent successful render carried "
            "per-chart errors — the board built, but some or all of its "
            "charts are error cards. Distinct from failed_board_count: that "
            "render produced no board at all, this one produced a broken "
            "one. Neither is startable, so neither moves the stage; both "
            "put a next_step on a DONE org. ``None`` means this Cloud "
            "predates the deploy that added this count and does not report "
            "it yet — not zero errored boards."
        ),
    )
    errored_board_slugs: list[str] | None = Field(
        default=None,
        description=(
            "Slugs of the boards counted above. ``None`` has the same "
            "meaning as errored_board_count being ``None``, not an empty list."
        ),
    )
    serving_branch: str | None = Field(
        default=None,
        description=(
            "The branch board URLs serve. ``None`` means this Cloud predates"
            " the sync fields below and does not report them: unknown, not"
            " absent."
        ),
    )
    last_synced_at: datetime | None = Field(
        default=None,
        description=(
            "When the serving branch last synced; ``None`` is never synced,"
            " or unknown from an older Cloud (``serving_branch`` is ``None``"
            " there too)."
        ),
    )
    synced_commit: str | None = Field(
        default=None,
        description=(
            "The commit the serving branch last synced to; ``None`` from an"
            " older Cloud means unknown."
        ),
    )
    sync_error: str | None = Field(
        default=None,
        description=(
            "The stored error of the serving or trunk branch's last failed"
            " sync; ``None`` is healthy, or unknown from an older Cloud."
        ),
    )
    sync_state: str | None = Field(
        default=None,
        description=(
            "``queued`` (waiting for a worker), ``running``, or ``idle``; a"
            " plain string so a state added later still parses. ``None`` from"
            " an older Cloud means unknown."
        ),
    )
    sync_requested_at: datetime | None = Field(
        default=None,
        description=(
            "When the queued or running sync was requested; ``None`` when"
            " idle, or unknown from an older Cloud."
        ),
    )


class OrgStatus(ContractModel):
    """The agent contract: one org-scoped read of the setup state machine.

    Two concerns, deliberately split:

    - ``stage`` and ``next_step`` are ORG TRUTH — computed from the org's
      full, unfiltered state, never narrowed by which scopes this particular
      caller's credential happens to admit. An org that finished setup is
      ``done`` for every caller, including one whose own token grants no
      ``connections.*`` atom (a bare ``dashboards:read`` token, or this
      endpoint's own minimum scope); reporting a caller-narrowed
      ``untested_connection`` instead would hand back a ``next_step`` the
      caller cannot itself run. ``next_step`` may legitimately name an admin
      act for exactly this reason: it describes what the ORG needs next, not
      what this caller is personally permitted to do about it. Disclosure
      stays coarse either way: a stage name, an instruction, and at most the
      slug of a connection an org project's sources are already mapped to —
      never a connection's type, host, credentials, or test output, and never
      the existence of one no project points at. That one slug is what makes
      ``untested_connection`` actionable: the gate is those specific
      connections passing their test, so an instruction that cannot name them
      is one a client can follow forever without the stage moving.
    - ``connection_count``/``tested_connection_count`` are CALLER-RELATIVE,
      resolved through ``usable_connections`` — the same treatment board
      counts always had. A setup-driving agent normally holds admin scopes,
      so its view is the complete one; a narrower caller (e.g. an org-tier
      Viewer, who holds no ``connections.*`` atom) sees zero here, exactly as
      it would on the connections page — never more. This is purely a
      disclosure limit on the two count fields; it does not feed the stage
      machine.

    ``stage``/``next_step`` are otherwise the org's own answer: the earliest
    incomplete stage across ``projects`` (``SetupStage`` order), so a client
    following ``next_step`` alone always closes the org's actual bottleneck. A
    project's own stage gates on the connections ITS sources are actually
    mapped to, not merely on the org having some tested connection — a
    project mapped to a different, untested connection is not done just
    because a sibling connection passed its test elsewhere in the org.

    ``next_step`` is null only when every project is fully ``DONE`` *and* no
    project has a board that is not serving correct content — one whose
    render failed, or one that rendered carrying per-chart errors. Two cases
    never tell a client to call ``dct cloud render`` when render will not
    touch anything: a project stuck only on failed or errored boards reports
    ``stage: done`` (nothing left a render request would start) with a non-null
    generic ``next_step`` — it says such boards exist and points at
    ``dct cloud boards``; the board paths
    themselves appear only in each project's caller-scoped
    ``failed_board_slugs``, so org-truth advice never names a board the
    caller's ACL hides — and, on the same rule, the untested-connection
    ``next_step`` names only connections this caller can list, falling back
    to a generic pointer at ``dct cloud connections`` when it can list none;
    a project with renders already in flight (``rendering_board_count`` > 0,
    no boards left it could start) reports ``stage: unrendered_boards`` still
    — never ``done`` — with a ``next_step`` that says to poll again, not to
    re-render. A PENDING render whose age exceeds the render pipeline's own
    stale-worker bound is treated as failed for both purposes (it folds into
    ``failed_board_count``, never ``rendering_board_count``), so a dead
    worker cannot pin a project at ``unrendered_boards`` forever.
    """

    stage: SetupStage = Field(
        description="Earliest incomplete stage across all projects, as org truth."
    )
    next_step: str | None = Field(
        default=None,
        description=(
            "What the ORG needs next; null only when every project is done "
            "with no failed or chart-errored boards left. May name an admin "
            "act this caller cannot itself perform."
        ),
    )
    connection_count: int = Field(
        description="Connections in this organization the caller may use."
    )
    tested_connection_count: int = Field(
        description="Of those, how many have a passing last test."
    )
    projects: list[ProjectStatus] = Field(
        default_factory=list, description="Per-project setup state, sorted by slug."
    )


class AccessRow(ContractModel):
    """One explicit board grant: who holds which role where."""

    project: str = Field(description="Project slug.")
    path: str = Field(
        description="Where the grant is bound; blank is the project root."
    )
    principal: str = Field(
        description=(
            "The who, as `access grant --who` takes it: an email, a team slug,"
            " `group:<id>`, or blank for the kind-only principals."
        )
    )
    principal_type: str = Field(
        description="user, group, external_group, all_members, or everyone."
    )
    principal_label: str = Field(description="The who, as the web page reads it.")
    role: str = Field(description="Role key.")
    capability: str = Field(description="What the role conveys, e.g. `Can view`.")
    stops_inheriting: bool = Field(
        description="Whether the path ignores grants on its parent folders."
    )
    effective_capability: str = Field(
        description="What the grant actually conveys when limited; blank if as granted."
    )
    limit_reason: str = Field(description="Why the grant is limited; blank if not.")


class AccessList(ContractModel):
    grants: list[AccessRow] = Field(
        default_factory=list, description="The explicit grants the filters keep."
    )
    boards_covered: int = Field(description="Boards these grants reach.")
    public_count: int = Field(description="Grants to anyone with the link.")


class AccessSource(ContractModel):
    """A grant that reaches the subject."""

    role: str = Field(description="What the grant lets them do, e.g. `Can view`.")
    place: str = Field(description="Where it is bound, e.g. `finance/*`.")
    how: str = Field(description="`directly`, or the wider principal it comes via.")


class AccessCheck(ContractModel):
    """Whether one who can open one path, and why."""

    who: str = Field(description="The subject, as the web page labels it.")
    project: str = Field(description="Project slug.")
    path: str = Field(description="The path asked about; blank is the project root.")
    allowed: bool = Field(description="Whether the subject can open the path.")
    can_edit: bool = Field(description="Whether the subject can also edit it.")
    capability: str = Field(description="The strongest capability, e.g. `Can view`.")
    sources: list[AccessSource] = Field(
        default_factory=list, description="The grants that reach the subject."
    )
    notes: list[str] = Field(
        default_factory=list, description="Plain-language reasons behind the verdict."
    )


class AccessBoard(ContractModel):
    project: str = Field(description="Project slug.")
    board: str = Field(description="Board slug.")
    capability: str = Field(description="What the member can do with it.")


class MemberAccess(ContractModel):
    """One member: profile plus what they can reach."""

    email: str = Field(description="The member's account email.")
    name: str = Field(description="Display name; empty if never set.")
    role: str = Field(description="Membership role.")
    joined_at: datetime = Field(description="When the membership was created.")
    teams: list[str] = Field(description="Slugs of the teams they belong to.")
    identity_groups: list[str] = Field(
        description="Identity groups they belong to, as the web page labels them."
    )
    grants: list[AccessRow] = Field(
        description="Explicit board grants that reach them, directly or via a team."
    )
    boards: list[AccessBoard] = Field(description="Every board they can open.")


class AuditEntry(ContractModel):
    """One authorization change."""

    id: str = Field(description="The event's id.")
    created_at: datetime = Field(description="When it happened.")
    actor: str | None = Field(description="Who did it; null for the system.")
    action: str = Field(description="The kind of change.")
    project: str | None = Field(description="Project slug; null for org-wide changes.")
    summary: str = Field(description="The change in one sentence.")


class AuditList(ContractModel):
    events: list[AuditEntry] = Field(
        default_factory=list, description="Events, newest first."
    )
    next_page: int | None = Field(
        description="Pass as `page` for the next batch; null on the last."
    )


class ActionResult(ContractModel):
    """The answer to a change that has nothing else to return."""

    message: str = Field(description="What happened, in one line.")


class PublicProject(ContractModel):
    slug: str = Field(description="Project slug.")
    allow_public: bool = Field(description="Whether the project's public gate is on.")


class PublicAccess(ContractModel):
    """Both public gates and the grants they let through."""

    org_allow_public: bool = Field(
        description="Whether the organization's public gate is on."
    )
    projects: list[PublicProject] = Field(
        default_factory=list, description="Each project's gate."
    )
    grants: list[AccessRow] = Field(
        default_factory=list, description="Grants to anyone with the link."
    )


class TeamSummary(ContractModel):
    slug: str = Field(description="Team slug.")
    name: str = Field(description="Team name.")
    description: str = Field(description="Team description; empty if none.")
    members: list[str] = Field(description="Emails of the team's members.")


class TeamList(ContractModel):
    teams: list[TeamSummary] = Field(
        default_factory=list, description="The organization's teams."
    )


class RoleSummary(ContractModel):
    key: str = Field(description="Role key, as `--role` takes it.")
    display_name: str = Field(description="Role name as the web pages read it.")
    builtin: bool = Field(description="Whether the role ships with Cloud.")
    entitlements: list[str] = Field(description="What the role allows.")


class RoleList(ContractModel):
    roles: list[RoleSummary] = Field(
        default_factory=list, description="Built-in roles and the org's own."
    )


class IdentityGroupSummary(ContractModel):
    id: str = Field(description="The group's id, as `--who group:<id>` takes it.")
    provider: str = Field(description="The identity provider's issuer.")
    name: str = Field(description="The group as the web pages label it.")
    is_active: bool = Field(description="Whether the group contributes access.")
    member_count: int = Field(description="Synced members.")


class IdentityGroupList(ContractModel):
    groups: list[IdentityGroupSummary] = Field(
        default_factory=list, description="Groups synced from identity providers."
    )


class ConnectionAccessRow(ContractModel):
    """One grant on a connection."""

    principal: str = Field(description="The who, as `--who` takes it.")
    principal_type: str = Field(
        description="user, group, external_group, or all_members."
    )
    principal_label: str = Field(description="The who, as the web page reads it.")
    role: str = Field(description="Role key; blank for the org default's No access.")
    capability: str = Field(description="What the role conveys, e.g. `Can query`.")
    effective_capability: str = Field(
        description="What the grant actually conveys when limited; blank if as granted."
    )
    limit_reason: str = Field(description="Why the grant is limited; blank if not.")


class ConnectionAccessList(ContractModel):
    access: list[ConnectionAccessRow] = Field(
        default_factory=list, description="Everyone with a grant on the connection."
    )


class CommentAnchor(ContractModel):
    """The run of text a thread is about."""

    owner: str = Field(
        description=(
            "What the text belongs to: a chart id, or an authored path "
            "(`title`, `text`, or a nested board's layout path)."
        )
    )
    owner_label: str = Field(
        description="The owner's title or block label when the thread was posted."
    )
    quote: str = Field(
        description=(
            "The quoted text, whitespace collapsed; empty where there is none to "
            "read, as on a whole chart with no title."
        )
    )


class CommentSummary(ContractModel):
    """One comment: a thread's root or a reply."""

    id: str = Field(description="The comment's id.")
    author: str | None = Field(
        description=(
            "The author's account email; null for Wizard and once the account is "
            "deleted."
        )
    )
    author_kind: Literal["member", "wizard"] = Field(
        description="Who wrote it: an organization member, or Wizard."
    )
    body: str = Field(description="Plain text.")
    created_at: datetime = Field(description="When it was posted.")
    edited_at: datetime | None = Field(
        description="When the author last edited the body; null if never."
    )
    wizard_status: Literal["working", "answered", "failed"] | None = Field(
        default=None,
        description=(
            "Where Wizard's reply stands: `working` while the body is still "
            "empty, then `answered` or `failed`; null on a member's comment."
        ),
    )
    change_url: str | None = Field(
        default=None,
        description=(
            "Where to see the change Wizard committed for this reply; null if none."
        ),
    )


class CommentThread(CommentSummary):
    """A thread root with its replies, oldest first."""

    board: str = Field(description="The board's slug.")
    anchor: CommentAnchor = Field(description="The text the thread is about.")
    detached: bool = Field(
        description="The anchor's owner is no longer on the board. Never hidden."
    )
    variables: dict[str, str] = Field(
        description="The board's variable values when the thread was posted."
    )
    branch: str = Field(description="The branch the thread was posted from.")
    review: str | None = Field(
        description="The id of the review the thread was posted from; null if none."
    )
    resolved_at: datetime | None = Field(
        description="When the thread was resolved; null while open."
    )
    resolved_by: str | None = Field(
        description="Email of who resolved it; null while open."
    )
    replies: list[CommentSummary] = Field(description="Replies, oldest first.")


class CommentList(ContractModel):
    threads: list[CommentThread] = Field(
        default_factory=list, description="Threads on the board, newest first."
    )
