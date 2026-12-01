<!-- openapi-operations:start -->

### Account deletion

| Operation | Behavior |
|---|---|
<!-- contract-operations:account-deletion -->

### Legal consent

The deployment operator publishes at most one current version of its terms and
privacy notice. Without one, both operations answer 404 `legal_terms_not_configured`.

| Operation | Behavior |
|---|---|
<!-- contract-operations:legal-consent -->

### Event Worker Profiles

These owner-scoped resources compose three published CMA profile revisions into
one full, immutable gateway configuration. All operations require
`manage_own_profiles`. Creation uses `Idempotency-Key`; updates and retirement
compare `expected_revision`. Repeating an identical successful update recovers
that revision; conflicting edits return 409. Retirement preserves revisions and
existing Bot snapshots. The `profile` field contains the complete
`EventWorkerProfile`; `source` records the three CMA references and authoring text.

| Operation | Behavior |
|---|---|
<!-- contract-operations:event-worker-profiles -->


### Bots

Creation optionally accepts `sandbox_profile:{id,revision}` and
`workspace_profile:{id,revision}` alongside the required Agent `profile`.
Explicit environment profiles must be personally owned and published; an omitted
reference pins the corresponding platform default. Bot responses expose all three
pinned references. Alternatively, supply `event_worker_profile:{id,revision}`
and the three matching source references to pin a saved full worker configuration.
The Bot retains that snapshot even if the worker is later edited or retired.
Reusing a creation key with different environment references
returns 409, including changing an omitted default into an explicit reference.

| Operation | Behavior |
|---|---|
<!-- contract-operations:bots -->

### Resource access and share management

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:resource-access-and-share-management -->

### Administration

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:administration -->

All admission endpoints require `ConfigurePlatform`. `AdmissionView` is
`{revision, operator_stop, last_change, writes_available}`; GET returns
`AdmissionReadView`, which also includes `history`: at most 20 immutable
`AdmissionChange` records, newest first. Each change retains revision, Unix
`at`, actor, reason, `old_stop` and `new_stop`. Control, activity and immutable
history are written in one transaction; no-op requests add no records.
The control revision is independent of platform settings. Stop/resume bodies are
`{reason, expected_revision}`. Reasons contain 1–512 UTF-8 bytes, nonblank and
without control characters. Already stopped returns the first writer's current
stop, even for an old expected revision. Resume must name the current stop's
revision; stale writes return 409 `admission_control_conflict`. A closed write
gate returns 503 `admission_control_writes_unavailable`; reading and enforcing
stored control always remain active.

Fresh admissions while stopped return 503 `admission_paused` with
`Retry-After: 60` and the fixed public guidance, "New work is temporarily paused.
Existing work continues." Exact accepted replays and admitted continuations
proceed. The existing spend checks retain their refusal behavior. New subject
registration keeps 503 `registration_closed`, and signup options report
`register_available: false`; existing owners can sign in. See the complete
[admission contract](CMA_Admission_Control.md) and
[operator runbook](CMA_Operations.md#operator-admission-stop).

Warm pool views include `config_sha256`, the immutable image/resources/home/Pod
policy digest. Inventory includes `default_config_sha256` for the current default
configuration (`null` when planning is unavailable). Select the deployment default
by exact digest equality: old and new policies can share image and CPU/memory.
A new policy requires a new creation key; replay and resize retain the original
policy. New native pools use `fsGroupChangePolicy: OnRootMismatch`; historical
pools and retained homes keep their admitted templates.

### Agent profiles

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:agent-profiles -->

### Agents

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:agents -->

`recover-worktree` admits another initial worktree preparation attempt for a
failed Agent that has never become ready. The Agent ID and persistent volume are
preserved; the failed worktree and its evidence remain retained while a fresh
worktree is allocated. This bodyless operation requires the owner with CMA use
authority or a CMA administrator. Reuse the original key after an uncertain
response. HTTP 202 means recovery is admitted, not that preparation is complete.
Ineligible states return HTTP 409 `agent_worktree_recovery_conflict`.

### Agent home files

Paths are relative to the runtime's persistent `/home/` directory. Reading
requires current file-view authority; creating, editing and deleting require
owner authority or an accepted, active typed `view_write` sharing link. Each
operation rechecks access, and protected credential paths remain unavailable.
The mounted home intentionally includes shared Workspace source and Worktree
files; the Agent route is not a per-Agent filesystem grant. Public file operations
exclude supervisor control roots `.cma` and `cma/.cma`, including every private
Agent home and its instructions, credentials, sessions and retained state.
Those roots are omitted from listings and refused for direct reads, downloads,
writes, directory creation and deletion, including deletion of their ancestors.
The runtime also protects its configured state and checkpoint roots if they lie
within the mounted home. Descriptor-relative no-follow and single-link checks
continue to reject symlink/hardlink aliases.

Uploads live at `/home/attachments/{agent_id}/...`. A file route exposes only its
authorized Agent's upload namespace, including to the Sandbox owner; listing
`attachments` filters other Agents, and deleting that common root is refused.
Authorized ordinary Sandbox files, hidden workspace files, versioned edits,
downloads and typed shared writers retain their existing behavior. Trusted
runtime settings/recovery operations still access the selected Agent's managed
home through their separate internal contract; public file routes cannot do so.
Reads, downloads and writes are bounded to 32 MiB. A write's `expected_sha256`
protects an edit against intervening changes; omit it when creating a new file.
Directory creation uses `directory: true`. File operations do not require an
`Idempotency-Key`.

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:agent-home-files -->

`GET /api/v1/agents/{id}/environment` returns a read-only capability observation
under current `view_details` authority. It contains `agent_id`, `policy_revision`,
an opaque nullable `runtime_incarnation`, nullable `revalidate_at`, and the
`files`, `operation_output`, `browser`, `replay`, and `control` features. Each
feature has `state`, `reason`, `scope`, and `writable`. States are `available`,
`unsupported`, `not_enabled`, `forbidden`, and `temporarily_unavailable`.
The observation is not a retained grant; every operation still authorizes its
caller. Responses use the existing private/no-store file-route policy.

Files retain the existing `mounted_home` scope, including `/home/`; this is not
an Agent-private directory. `writable` requires owner authority or an accepted
current typed write link. Recorded output has `agent_turn_history` scope and
requires `view_history`. Browser observations use `agent_browser` scope and
require `view_history`; `writable` remains false. Older runtimes without the
browser protocol report unsupported. Operation record replay uses `view_history`
and `agent_turn_history` scope, with `available`, `operation_records_only` and
`writable: false`; missing authority reports `forbidden`. Replay reuses bounded
Agent events v2 snapshots with `Prefer: cma-tool-output`, durable turn sequences
and opaque cursors. It is a pure history query without execution or recovery;
it contains no historical browser frames. Control reports `available`,
`exclusive_browser_control`, `agent_browser` and `writable: true` only for a
current owner with an enabled browser and verified runtime arbitration.
Unsupported, not enabled, forbidden and unknown states remain explicit. No
runtime address, boot identifier or PTY is exposed.

Browser control uses `GET /api/v1/agents/{id}/browser/control` for current
status/audit or a selected receipt and `POST` on the same route for mutations.
Both pin `runtime_incarnation`, `context_id` and `client_id`. GET optionally
selects an original `operation_id`. POST adds `command` (`acquire`, `input`,
`renew`, `return`), UUID `operation_id`, `expected_revision`, and `lease_token`
except for acquisition. Input additionally contains `{kind:"click",x,y}` within
1280×720, `{kind:"text",text}` up to 1024 UTF-16 units, or a supported editing
key without modifiers. Arbitrary scripts, shortcuts and desktop commands are
not part of this vocabulary. POST bodies are bounded to 16 KiB.

Mutations and selected receipt reads require current owner `manage_sharing`
authority and an independent private UUID in `X-CMA-Browser-Client`; Core binds
that key to the current account/credential. Public client/operation identifiers
do not grant lease recovery. Plain status/audit reads require `view_history` and
never return a token. Successful receipts include `state` (`agent`, `user`,
`unknown`), current `revision`, optional holder/expiry/token, original
`operation_id` and `operation_revision`, fixed `lease_duration_ms:15000`, and at
most 128 metadata-only audit entries with an explicit truncation boundary.
Neither audit nor URLs contain entered text, client keys or lease tokens.

User and native Agent operations share one runtime queue. A successful acquire
fences native input/navigation; return preserves the page and context and admits
native input again. Only explicit renewal extends the monotonic 15-second lease.
Lost responses require querying the original operation or retrying the identical
request, including revision, key and token. Reusing an operation for different
content, expired tokens, competing clients and old incarnations fail closed.
Revoked/offline clients cannot renew; Agent resumption occurs after the last
lease expires and in-flight input settles. Browser restart replaces the context.

Typed errors include `invalid_browser_control` (400), owner/access errors
(401/403/404), `browser_control_unsupported`, `browser_control_not_ready` and
`browser_control_conflict` (409), and `browser_control_unknown` (503). An unknown
outcome authorizes no further input. Audit and receipts are volatile per browser
context, not archival replay. Reader floors and rollback constraints are in
`docs/plans/cma-ui-optimization/17-CONTROL-CONTRACT.md`.

Browser enablement is explicit and owner-only (`manage_sharing` authority):
`PUT /api/v1/agents/{id}/browser` accepts
`{"runtime_incarnation":"<environment observation>","enabled":true}`. False
closes this browser. No browser starts at Sandbox startup, Agent startup or
environment read. The running Agent must already exist; at most one Agent
browser is enabled per Sandbox. Enablement belongs to this runtime incarnation
and is not persisted or automatically replayed after restart. It does not
restart the Agent, create a task, or enable user control. Ticket 16 owns any
Home creation integration. The runtime's private `cma-browser navigate URL`
command operates this same Agent context via its injected Unix socket; the
public API accepts no navigation, script, pointer or keyboard operation.

GET without `observer` reads status without capturing. GET with an observer
identifier (1–64 ASCII letters, digits or hyphens) requests a bounded real frame.
The service scopes that identifier to the caller and credential identity,
authorizes before reading, and revalidates policy and runtime after reading.
`runtime_incarnation` is mandatory; stale runtime identity returns 409. After
the first frame, clients send its opaque UUID `context_id` to fence later reads.
An empty paused, disabled or unsupported observation may withdraw that context;
a different live context cannot replace it. Current unauthorized reads return
403 or undisclosing 404. These fields are correlation values, never access grants.

The live Agent browser observation optionally includes `address`, the current
HTTP(S) origin or `about:blank`. It contains no credentials, path, query or
fragment. This additive field accompanies the existing current-frame response;
it is never a historical screen record. Older runtimes omit it and remain
readable without replacement. The web address bar uses this reported origin and
retains the existing location label when an origin is absent.

`BrowserView` contains Agent/incarnation/context, `state`, a sanitized `location`
(`Blank page`, `Local page` or `Web page`), nullable `frame`, and bounded counters.
It exposes no CDP address, Unix socket, profile path, URL query or credentials.
Frame content is the authorized page image, not a recording or historical replay.
States distinguish `not_enabled`, `unsupported`, `loading`, `ready` (enabled,
without a delivered frame), `live`, `paused`, and `disconnected`. A sandbox
startup failure reports unsupported; it never substitutes a fixture image.
The existing production namespace/security policy must permit Chromium's own
sandbox. The ticket 15 evidence records the current Linux policy blocker.

Each JPEG is 1280×720, at most 262144 decoded bytes, with a strictly increasing
sequence and actual `captured_at`. Captures are at least 1000 ms apart, including
across navigation; no more than 16 image deliveries occur in a rolling second.
There is one cached frame, 16 observer leases of 4000 ms, 32 queued mediator
operations, and a 360000-byte SDK response limit. Existing public file-route
capacity limits apply. `captures` counts real capture attempts returning image
data; `bytes` counts accepted decoded capture bytes, not wire bandwidth. There
is no capture timer when nobody requests observation. Page activity can continue
while observation is hidden or closed; browser CPU/memory do not necessarily
fall to zero. Disablement explicitly ends that page.

DELETE releases only the caller's observer lease; it preserves the page and
context. Web polls at one second while visible, aborts after four seconds, backs
off failures at 2/4/8 seconds, and releases on hiding, closing or scope changes.
Only a decoded frame less than 3000 ms old can display Live. Duplicate, delayed
or older-sequence frames cannot renew freshness or roll the image backward.
Transient failure retains a labeled last frame; permission/runtime loss removes
it. The TypeScript `agentBrowser` and Rust `agent_browser()` APIs implement the
same bounded read/configure/release contract. No request is automatically retried
as an enablement mutation.

Agent event reads opt into recorded output with `tool_output=true`. A tool update
may include `output: {text, truncated}`; `tool_output_reported` contains `call_id`
and `output` without a status. Text is bounded to 16 KiB of valid UTF-8 per
record, with explicit truncation. Absence means output was not reported. Legacy
requests omit output and retain the event cursor through redacted output-only
entries. See [Agent events v2](API_Agent_Events_V2.md) for negotiated snapshots
and tails, and [AG-UI](API_AGUI.md) for the stream projection.

### Agent sharing links

Only the Agent owner manages links and searches the recipient directory.
Redemption requires an authenticated recipient, the link token, and membership
in the configured audience. Public links still require authentication. Link
creation accepts a 32-byte cryptographically random token encoded as 64
lowercase hexadecimal characters; only its SHA-256 digest is retained. Keep the
token in the browser URL fragment and send it in the redemption JSON body.
Revocation is independent for each link and uses `expected_revision`. Links
grant Agent access without granting Sandbox inventory or lifecycle rights.
See [Agent sharing](Agent_Sharing.md) for audience and permission semantics.

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:agent-sharing-links -->

### Agent operations

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:agent-operations -->

### Sandbox allocation usage

All quantities measure allocated resource-time. CPU and RAM accrue while the
runtime is bound; disk accrues while the persistent home remains allocated,
including while paused. Existing Sandboxes report partial lifecycle coverage.
See [Sandbox usage](CMA_Sandbox_Usage.md) for units, authorization, retention,
billing integration and TypeScript examples. Responses are private and no-store.

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:sandbox-allocation-usage -->

### Measured Sandbox usage

These reports expose observed CPU, working-set memory and home filesystem
usage with independent coverage and allocated period quantities. See
[measured usage semantics and rollout](CMA_Sandbox_Metrics.md). Owner routes
require own-usage authority; administrator routes require `ReadAllSandboxes`.
All report, row, chart and owner-search reads reauthorize current access.

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:measured-sandbox-usage -->

### Agent usage

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:agent-usage -->

### Ag-ui

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:ag-ui -->

### Trigger launches

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:trigger-launches -->

### Discovery

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:discovery -->

### Responses

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:responses -->

### Profiles

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:profiles -->

### Profile authoring

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:profile-authoring -->

### Profile marketplace

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:profile-marketplace -->

### Sandbox profiles

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:sandbox-profiles -->

### Agent channel usage

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:agent-channel-usage -->

Channel usage is separate from immutable creation origin. An authorized summary
contains `agent_id` and `channel_usage` with `active`, `has_history`, nullable
`first_used_at` and nullable `last_used_at`. Only current bridge managers receive
`bindings` or can request paginated history. Binding attachment records history
without inventing an accepted external command. History retains actor, time,
reason and before/after binding generations, including reset, rebind and detach.
Current policy, original authority deadline and retained Agent identity are
rechecked after buffering. Public callers cannot write channel facts through
these routes, and channel use grants no additional CMA resource rights.


**Coverage:** `channel-usage` and its history describe the legacy explicit Bridge
usage projection only. Provider binding/conversation admission does not populate
that projection. An empty result does not establish that the Agent was never
associated with a provider, and must not be used as deletion eligibility. Use
`provider-associations` for retained Manager membership; neither route invents
missing event-use history.

The creation inventory also returns the safe `channel_usage` summary on each row.
`channel_active=true|false` and `channel_history=true|false` combine with creation
origin, status and resource scope before pagination. For example, a manual Agent
with `channel_active=false&channel_history=true` retains its manual creation
origin after detachment. Empty filtered pages can have a continuation cursor.
Private binding, actor and external conversation references are absent from
inventory rows and exports.

### Approved Agent artifacts

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:approved-agent-artifacts -->

Publication requires current `manage_sharing` authority and an explicit selected
`{name, media_type, content_base64}` body. No caller owner, actor, filesystem path
or remote URL is accepted. It records immutable bytes and publication audit
under exact retained Agent ancestry. Content must be 1 byte through 1 MiB of
canonical standard base64. Display names contain 1–160 UTF-8 bytes, trimmed,
without controls, slash/backslash or `.`/`..`. Supported types are `text/plain`,
`text/markdown`, `application/json`, `application/pdf`, `application/octet-stream`,
`image/png`, `image/jpeg` and `image/webp`. There are at most 256 artifacts per
Agent. Invalid content returns `invalid_artifact_request` (400); full capacity
returns `artifact_capacity` (429). Keep the same key/body when the result is
uncertain; a changed request under the same key returns `idempotency_key_reused`.

Metadata exposes exactly `id`, `agent_id`, `name`, `media_type`, `size_bytes`,
`sha256` and `created_at`. `view_artifacts` grants access to this explicit registry,
including for narrow Agent readers. It does not add `view_files` or reveal parent
paths/archives. Reads recheck current policy and the original authority after
buffering; revoked/expired access prevents later downloads. Download filenames
in HTTP headers are generated from the content hash, with `nosniff` and
`private, no-store`. SDK downloads return bytes; the web verifies size/hash and
current permission before creating its local file. Previously downloaded copies
cannot be recalled. Sandbox state is persisted by the attached Agent Sandbox
volume; CMA does not expose a Sandbox snapshot archive endpoint.

### Answer deliverables

| Operation | Body | Query | Response |
|---|---|---|---|
<!-- contract-operations:answer-deliverables -->

Selectors are `{kind:"agent_artifact",id}`, `{kind:"document",id,revision}` or
`{kind:"live_file",path}`. The descriptor validates the resource's own access and
actual version, returning its Agent, selector, safe name, media type, exact byte
count and lowercase SHA-256. It does not mutate, publish or grant sharing.
Published artifacts and document sources retain their existing 1 MiB limits;
live files retain the filesystem's 32 MiB limit and home-relative path rules.

The marker is `<!--cma-deliverable:v1:<base64url-without-padding JSON reference>-->`.
Only a standalone unindented marker outside code fences in the final recorded
nonempty Assistant message of a completed turn is eligible. The server derives
Agent, turn and `event:<sequence>` answer identity from that immutable log, rather
than trusting an answer identity supplied in a marker. At most 32 distinct
references survive stable deduplication; the same resource may be explicitly
referenced in another answer but is never implicitly inherited. Marker payloads
are at most 4096 encoded bytes. Ordinary file names and code spans are not parsed.

Lists return `{agent_id,answer_id,turn_sequence,items}`. Single-item reads return
the same identity fields with `item`. Each item has `{id,reference,status}`.
Status is `ready`, `unchecked`, `changed`, `version_changed`, `missing`, `denied`,
`not_ready`, `too_large` or `unavailable`. Lists use immutable metadata and current
resource authorization. A live file is `unchecked` until download or explicit
`verify=true` checks that selected file's bytes. The stored reference remains the
answer-time evidence even after a file changes. A newer document source reports
`version_changed` and downloads the original source revision when authorized.
Live-file verification and download request at most the reference's byte count
from the runtime (one byte for an empty reference, which must still return zero
bytes). Growth beyond that bound, a smaller file, or changed content returns
`changed` without expanding that read budget. Initial live-path description
retains the 32 MiB cap and its `too_large` refusal.

Each request requires current answer visibility and independent resource access.
Document token links retain `X-CMA-Document-Share-Token` plus authentication.
Reads/downloads use private,no-store, nosniff and no-referrer; downloads are always
opaque attachment bytes with a percent-encoded safe filename and SHA-256 ETag.
Clients must bound buffers, verify size/digest and recheck current authorization
before saving. A narrow conversation share never publishes a private file or
adds file/document permission. Previously downloaded bytes cannot be recalled.

Answer verification targets one committed turn, scanning at most 128 events
after the requested message and 512 events in that turn, with a 4 MiB/15 second
projection bound. Exceeded budgets return 503 without treating the Agent as
missing. Gaps or inconsistent boundaries fail closed. HTTP requests
have a 30 second deadline. No list or per-card authorization rebuilds the full
conversation, and listing does not download file bodies. See
[Agent Manager](API_Agent_Manager.md#files-settings-and-access) for client usage.

### Sandboxes

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:sandboxes -->

The read-only `runtime-recovery` assessment returns a fixed `disposition` and
`admission_enabled`, which describes the deployment gate rather than eligibility.
GET never schedules recovery. The explicit owner POST repeats stronger native and
history proof and requires consent, the reviewed revision and an original request
key. See [Same-image retained recovery](CMA_Retained_Recovery.md) for supported
states, refusal categories, atomic admission and rollback qualification.

`runtime-update` accepts `{ "target_version": "<exact image reference>" }`
with `Idempotency-Key` from the Sandbox owner. Use the owner detail's
`runtime_update.latest_version`, or its retained `target_version` when retrying a
failed update. A failed update stalled at reopening conversations whose retained
target is no longer the latest is recovered onto the latest runtime instead.
HTTP 202 records the request; follow `runtime_update.state` on
Sandbox reads until completion. Busy Agents defer the update until idle, and
eligible managed Sandboxes retain their original home and conversations. Stale
or conflicting targets return 409; replay an uncertain request with its original
body and key.

Operators with `ControlAnySandbox` can queue the same update across owners using
`POST /api/v1/admin/sandboxes/{id}/runtime-update` with that request body. This
operator endpoint does not require an idempotency key: retrying the same pending
target leaves the request unchanged. It validates the configured latest target
or an already pinned retry target and audits the actual operator, Sandbox owner,
and admitted target. After a stalled reopen is recovered onto the latest runtime,
its former target returns 409. Queueing does not interrupt current work; the existing idle checks
and transaction fencing retain the original PVC and conversation identities.
Operator Sandbox detail exposes `runtime_update` with the pinned target, current
state, and completion or failure metadata. The owner endpoint still hides
other owners' Sandboxes, including from operators.

Sandbox inventory is personal by default. `organization=<canonical ID>` selects
current organization ownership and whole-Sandbox grants. `shared=true` selects the
deduplicated union of incoming whole-Sandbox grants across current organizations,
excluding the caller's own personal resources before pagination. The two selectors
are mutually exclusive. Narrow Agent grants never reveal parent rows or counts.
Every aggregate page requires complete current membership discovery and checks
policy, evidence lifetime and hidden lookahead after count reads. Dependency
failure refuses the result without partial rows or a stale continuation. Both
SDKs expose this scope through their accessible Sandbox list method.

### Workspaces

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:workspaces -->

`recover-prepare` admits another preparation attempt for the same failed Workspace;
HTTP 202 confirms admission, not readiness. The Workspace must never have reached
Ready, have no resolved commit, Agents, Worktrees, pending preparation or active
lease, and retain an Active, idle parent Sandbox. Its original identity, source,
path, profile and data remain bound to the recovery. The owner needs
`UseOwnSandboxes`; an operator with `ControlAnySandbox` may also admit recovery,
with the actual operator retained as the requester.

The command has no body and requires a valid `Idempotency-Key`. Repeating the same
key replays its result. A new key is eligible only after a previous attempt has
failed terminally; it cannot bypass active or uncertain work. Missing or invalid
keys return 400, unauthenticated callers 401, and insufficient capability 403.
Missing or foreign Workspaces return 404. Ineligible state returns 409 with
`workspace_prepare_recovery_conflict`; unavailable storage returns 503. Read the
original Workspace to observe eventual preparation success or failure.

### Service connections

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:service-connections -->

### Triggers

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:triggers -->

Trigger deletion removes unpublished drafts and archives previously published
Triggers. Archived records disappear from owner reads/listing and refuse new
Launches; already-admitted Launches retain their frozen revisions and resources.
The exact successful deletion command remains replayable with its original key.

### Trigger placements

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:trigger-placements -->

### Workspace profiles

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:workspace-profiles -->

### Worktrees

| Operation | Body / Key | Query | Response |
|---|---|---|---|
<!-- contract-operations:worktrees -->



### Personal document Artifacts

Persistent documents are independent of their originating Agent, Workspace and Sandbox. `/api/v1/documents` is an authenticated per-user registry backed by majority-durable Mongo metadata in `cma_document_artifacts`; immutable Markdown sources live in the configured S3-backed object service. Agent/Sandbox deletion does not delete documents. List/search reads bounded metadata projections and never reads source objects or history/receipt payloads.

All writes require `Idempotency-Key`. Every metadata change increments `revision`; only title/source edits advance `source_revision` and add an immutable source revision. Owner title/source edits, grant/link changes and comment removal carry `expected_revision`. Stale revisions return 409; retries with the original key replay without repeating effects; different bodies under the same key return 409. Create replay returns current document metadata. Comments use a policy-fenced CAS with bounded retry and may anchor a specific source revision. Owner can remove any comment; a currently authorized commenter can remove their own.

Owner may grant `read` or `comment` to explicit authenticated subjects, or create authenticated token links. The browser generates a CSPRNG 256-bit token (64 lowercase hex), retains it only in the URL fragment and submits it as `X-CMA-Document-Share-Token`; the backend retains only SHA-256. Authentication is required in addition to the token. Links do not make documents searchable. Revocation is checked again after bounded source download, before bytes are returned. Document responses use private,no-store; nosniff; no-referrer. Ordinary `origin_agent_id` is an informational label and grants no runtime publishing authority.

Runtime MCP `publish_document` and `update_document` derive owner/Agent from confirmed runtime capability; no arbitrary owner field is accepted. Runtime update can change only verified runtime-authored documents for the current Agent/owner. The private runtime author field is separate from caller-supplied origin labels. Full runtime/conversation identity is checked again immediately before metadata commit after object upload, and replay requires current capability. Documents remain owner-accessible even if the originating runtime is removed.

Limits: UTF8 Markdown 1 MiB, title 240 bytes, search 160 bytes, comments 8 KiB; page 1–50 (default 25); source revisions 256; direct grants 128; links 32; comments 256; retained receipts 1024; serialized metadata 12 MiB. Sources are content-addressed by server-derived owner/document/digest keys; callers never select storage locations. A failed metadata CAS may leave an unreachable immutable source object; no document metadata or source is lost. There is no document deletion endpoint in this increment.

Errors:400 invalid_document_request/missing_idempotency_key/invalid_idempotency_key/invalid_json;401 not_authenticated;404 document_not_found conceals unavailable authority;409 document_revision_conflict/idempotency_key_reused;413 invalid_json size;415 json_content_type_required;422 invalid_json shape;429 document_capacity;503 document_unavailable.

| Operation | Behavior |
|---|---|
<!-- contract-operations:personal-document-artifacts -->

SDK surfaces: TypeScript `client.documents`; Rust `client.documents()`. Both expose list/create/read/update/source/revisions/shares/grant/revoke/links/createLink(create_link)/revokeLink(revoke_link)/comments/comment/removeComment(remove_comment). TypeScript also exposes `quota`. Read/comment options accept an explicit share token only in the header. Create and update refusals may include `limit_reasons` alongside their existing status and code.



<!-- contract-operations:agent-preferences -->

<!-- contract-operations:additional-operations -->
<!-- openapi-operations:end -->
