//! Policy over values extracted from HTTP request parts.

use cma_types::{
    resource_access::ResourceActor, ActivityQuery, Authorization, Caller, CoreError, SubjectId,
    DEFAULT_ACTIVITY_LIMIT,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("request_rules_spec.rs");

// Ordinary Rust uses the empty macro. The spec include imports Verus's macro
// explicitly, which takes precedence over this glob in proof builds.
mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }

    pub(super) use proof;
}

#[allow(unused_imports)]
use proof_annotations::*;

/// Resolve the optional REST query override using the store's default.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures page_limit_rule(requested, default, result)))]
pub fn page_limit<T: Copy>(requested: Option<T>, default: T) -> T {
    match requested {
        Some(limit) => limit,
        None => default,
    }
}

/// Both profile listings default to 100. The admin listing also rejects an empty cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_page_rule(requested, empty_admin_cursor, result)))]
pub fn profile_page_limit(requested: Option<u16>, empty_admin_cursor: bool) -> Option<u16> {
    let limit = page_limit(requested, 100);
    if empty_admin_cursor || !(1..=200).contains(&limit) {
        return None;
    }
    Some(limit)
}

/// Select the cache outcome after checking every supplied validator value.
/// A malformed list takes precedence over a matching tag.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revalidation_rule(malformed, matched, result)))]
pub fn revalidate(malformed: bool, matched: bool) -> bool {
    if malformed {
        return false;
    }
    matched
}

/// A covered creation key is only accepted for its exact request class.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures covered_key_rule(
    covered, post, collection, query_present, backend_present, result
)))]
pub fn key_allowed(
    covered: bool,
    post: bool,
    collection: bool,
    query_present: bool,
    backend_present: bool,
) -> bool {
    !covered || (post && collection && !query_present && backend_present)
}

/// Return the legacy operator header grammar (1–128 visible ASCII bytes).
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operator_key_rule(bytes@, result)))]
pub fn operator_key_valid(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 128 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(),
            forall|i: int| 0 <= i < index ==> 33 <= #[trigger] bytes@[i] <= 126,
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        if !(0x21..=0x7e).contains(&bytes[index]) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
/// A refusal specific to operation-key handling.
pub enum IdempotencyProblem {
    Missing,
    Invalid,
    Pending,
    RecoveryRequired,
    Reused,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl IdempotencyProblem {
    /// The status and exact problem metadata for a refused operation key.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_problem_rule(self, result)))]
    pub fn metadata(self) -> (u16, &'static str, &'static str, &'static str) {
        match self {
            Self::Missing => (
                400,
                "missing-idempotency-key",
                "missing_idempotency_key",
                "This operation requires an Idempotency-Key header.",
            ),
            Self::Invalid => (
                400,
                "invalid-idempotency-key",
                "invalid_idempotency_key",
                "Idempotency-Key must contain between 1 and 255 visible ASCII bytes.",
            ),
            Self::Pending => (
                409,
                "idempotency-in-flight",
                "idempotency_in_flight",
                "An operation with this Idempotency-Key is still in progress. Retry shortly.",
            ),
            Self::RecoveryRequired => (
                409,
                "idempotency-recovery-required",
                "idempotency_recovery_required",
                "The previous execution ended without a replay receipt. This Idempotency-Key remains fenced unless the original execution records its exact result; manual review of durable state is required.",
            ),
            Self::Reused => (
                422,
                "idempotency-key-reused",
                "idempotency_key_reused",
                "This Idempotency-Key already names a different request.",
            ),
        }
    }
}

/// Preserve one optional header field and reject repeated fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures idempotency_fields_rule(first, repeated, result)))]
pub fn idempotency_header(
    first: Option<&[u8]>,
    repeated: bool,
) -> Result<Option<&[u8]>, IdempotencyProblem> {
    match first {
        None => Ok(None),
        Some(_) if repeated => Err(IdempotencyProblem::Invalid),
        Some(bytes) => Ok(Some(bytes)),
    }
}

/// Require the admitted key for operations that cannot run without one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures required_key_rule(key, result)))]
pub fn require_idempotency_key<T>(key: Option<T>) -> Result<T, IdempotencyProblem> {
    match key {
        Some(key) => Ok(key),
        None => Err(IdempotencyProblem::Missing),
    }
}

/// Keep private thought fragments within the personal read audience.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_audience_rule(thought, personal_owner, result)))]
pub fn live_event_allowed(thought: bool, personal_owner: bool) -> bool {
    !thought || personal_owner
}

/// Apply the desktop origin rule to the extracted request facts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_origin_rule(count, allowed_origin, has_cookie, result)))]
pub fn desktop_origin_allowed(count: usize, allowed_origin: bool, has_cookie: bool) -> bool {
    if count == 0 {
        !has_cookie
    } else {
        count == 1 && allowed_origin
    }
}

/// Require the existing profile-read capability from either supported role.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_reader_rule(manages_profiles, uses_sandboxes, result)))]
pub fn profile_reader_allowed(manages_profiles: bool, uses_sandboxes: bool) -> bool {
    manages_profiles || uses_sandboxes
}

/// Expose a revision to its owner or through the active public profile view.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_visibility_rule(
    is_owner, uses_sandboxes, public, retired, result
)))]
pub fn profile_revision_visible(
    is_owner: bool,
    uses_sandboxes: bool,
    public: bool,
    retired: bool,
) -> bool {
    is_owner || (uses_sandboxes && public && !retired)
}

/// Retain owner-session authority only for a request with no other auth method.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_session_rule(other_auth, authority, result)))]
pub fn owner_session_authority<T: Copy>(other_auth: bool, authority: Option<T>) -> Option<T> {
    if other_auth {
        None
    } else {
        authority
    }
}

/// Whether the deletion service may check the supplied owner evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AccountDeletionAuthority<T> {
    Refused,
    CheckOwner(Option<T>),
}

/// Reject binding-key requests and pass through all other owner evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures account_deletion_authority_rule(
    binding_key, evidence, result
)))]
pub fn account_deletion_authority<T>(
    binding_key: bool,
    evidence: Option<T>,
) -> AccountDeletionAuthority<T> {
    if binding_key {
        AccountDeletionAuthority::Refused
    } else {
        AccountDeletionAuthority::CheckOwner(evidence)
    }
}

/// A request that cannot proceed to the account deletion service.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AccountDeletionAdmissionError<E> {
    OwnerSessionRequired,
    Key(IdempotencyProblem),
    Body(E),
}

/// Select the first REST refusal or retain the exact inputs for the service.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures account_deletion_admission_rule(
    binding_key, evidence, key, body, result
)))]
pub fn plan_account_deletion<A, B, E>(
    binding_key: bool,
    evidence: Option<A>,
    key: Result<String, IdempotencyProblem>,
    body: Result<B, E>,
) -> Result<(Option<A>, String, B), AccountDeletionAdmissionError<E>> {
    let AccountDeletionAuthority::CheckOwner(evidence) =
        account_deletion_authority(binding_key, evidence)
    else {
        return Err(AccountDeletionAdmissionError::OwnerSessionRequired);
    };
    let key = match key {
        Ok(key) => key,
        Err(error) => return Err(AccountDeletionAdmissionError::Key(error)),
    };
    match body {
        Ok(body) => Ok((evidence, key, body)),
        Err(error) => Err(AccountDeletionAdmissionError::Body(error)),
    }
}

/// Require the exact acknowledgement token, including its case and whitespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures account_deletion_acknowledgement_rule(
    supplied, result
)))]
pub fn account_deletion_acknowledged(supplied: Option<&[u8]>) -> bool {
    match supplied {
        Some(value) => crate::entity_tag_equal(value, b"irreversible"),
        None => false,
    }
}

/// Account deletion failures classified for HTTP rendering.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AccountDeletionRefusal {
    RecoveryRequired,
    Unavailable,
    AcknowledgementRequired,
    RequiresOwnerSession,
    NotFound,
    InProgress,
    InvalidIdempotencyKey,
    Invalid,
    Conflict,
    StaleFence,
    Store,
}

/// Select status, slug, code and public detail for an account deletion refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures account_deletion_problem_rule(refusal, result)))]
pub fn account_deletion_problem_metadata(
    refusal: AccountDeletionRefusal,
) -> (u16, &'static str, &'static str, &'static str) {
    use AccountDeletionRefusal::*;

    match refusal {
        RecoveryRequired => (
            409,
            "idempotency-recovery-required",
            "idempotency_recovery_required",
            "Replay this request with the same Idempotency-Key to reconcile its durable acceptance.",
        ),
        Unavailable => (
            503,
            "account-deletion-unavailable",
            "account_deletion_unavailable",
            "Account deletion is not enabled.",
        ),
        AcknowledgementRequired => (
            422,
            "account-deletion-acknowledgement-required",
            "account_deletion_acknowledgement_required",
            "Acknowledge irreversible deletion before requesting it.",
        ),
        RequiresOwnerSession => (
            403,
            "account-deletion-requires-owner-session",
            "account_deletion_requires_owner_session",
            "Account deletion requires a verified human owner session.",
        ),
        NotFound => (
            404,
            "account-deletion-not-found",
            "account_deletion_not_found",
            "No account deletion request exists.",
        ),
        InProgress => (
            403,
            "account-deletion-in-progress",
            "account_deletion_in_progress",
            "Account deletion is in progress.",
        ),
        InvalidIdempotencyKey => IdempotencyProblem::Invalid.metadata(),
        Invalid | Conflict | StaleFence | Store => (
            503,
            "store-failed",
            "store_failed",
            "Account deletion state is temporarily unavailable.",
        ),
    }
}

/// The credential custody class supplied by the authenticated resource context.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ResourceCredentialClass {
    Retained,
    Delegated,
    Binding,
    Independent,
    IdentityProxy,
    RequestBoundRead,
}

/// Require matching, valid personal authority before redeeming a runtime grant.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_redemption_rule(
    caller_matches, principal_valid, source, actor, result
)))]
pub fn owner_redemption_allowed(
    caller_matches: bool,
    principal_valid: bool,
    source: ResourceCredentialClass,
    actor: &ResourceActor,
) -> bool {
    caller_matches
        && principal_valid
        && matches!(source, ResourceCredentialClass::Retained | ResourceCredentialClass::Independent)
        && matches!(actor, ResourceActor::Human { .. } | ResourceActor::Api { delegation_id: None, .. })
}

/// Require recovery authority that is not confined to a binding or a single read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_credential_rule(
    binding_auth, source, result
)))]
pub fn recovery_credential_allowed(
    binding_auth: bool,
    source: Option<ResourceCredentialClass>,
) -> bool {
    !binding_auth
        && !matches!(
            source,
            Some(ResourceCredentialClass::Binding | ResourceCredentialClass::RequestBoundRead)
        )
}

/// The optional recovery credential deadline has already expired.
#[derive(Debug)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RecoveryDeadlineExpired;

/// Refuse a reached deadline or retain the exact optional upper bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_deadline_rule(deadline, result)))]
pub fn retain_recovery_deadline<T>(
    deadline: Option<(T, bool)>,
) -> Result<Option<T>, RecoveryDeadlineExpired> {
    match deadline {
        Some((_, true)) => Err(RecoveryDeadlineExpired),
        Some((deadline, false)) => Ok(Some(deadline)),
        None => Ok(None),
    }
}

/// Authorize an admission command and retain its service and parsed body.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admin_admission_command_rule(
    authority, service, body, unavailable, invalid, result
)))]
pub fn plan_admin_admission_command<S, T>(
    authority: Result<(), CoreError>,
    service: Option<S>,
    body: Option<T>,
    unavailable: &str,
    invalid: &str,
) -> Result<(S, T), CoreError> {
    match (authority, service, body) {
        (Err(refusal), _, _) => Err(refusal),
        (Ok(()), None, _) => Err(CoreError::RuntimeUnavailable(unavailable.to_owned())),
        (Ok(()), Some(_), None) => Err(CoreError::InvalidRequest(invalid.to_owned())),
        (Ok(()), Some(service), Some(body)) => Ok((service, body)),
    }
}

/// Use every activity filter when identifying a page, ignoring only its size and cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_filter_query_rule(query, result)))]
pub fn activity_filter_query(mut query: ActivityQuery) -> ActivityQuery {
    query.limit = DEFAULT_ACTIVITY_LIMIT;
    query.cursor = None;
    query
}

/// Cursor evidence before checking it against the current activity filters.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ActivityCursor<'a> {
    Legacy,
    Versioned { binding: &'a [u8], position_start: usize },
    Malformed,
}

/// Read the exact binding and position boundary of a versioned activity cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_cursor_evidence_rule(cursor@, result)))]
pub fn activity_cursor_evidence(cursor: &[u8]) -> ActivityCursor<'_> {
    if cursor.len() < 3 || cursor[0] != b'v' || cursor[1] != b'2' || cursor[2] != b':' {
        return ActivityCursor::Legacy;
    }
    let mut end = 3;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 3 <= end <= cursor.len(),
            activity_cursor_versioned(cursor@),
            forall|i: int| 3 <= i < end ==> #[trigger] cursor@[i] != b':',
        decreases cursor.len() - end
    ))]
    while end < cursor.len() {
        if cursor[end] == b':' {
            return ActivityCursor::Versioned {
                binding: &cursor[3..end],
                position_start: end + 1,
            };
        }
        end += 1;
    }
    ActivityCursor::Malformed
}

/// Select the original cursor position only when the current activity query permits it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_cursor_position_rule(
    *query, filter@, evidence, result
)))]
pub fn activity_cursor_position(
    query: &ActivityQuery,
    filter: &[u8],
    evidence: ActivityCursor<'_>,
) -> Option<usize> {
    match evidence {
        ActivityCursor::Versioned { binding, position_start }
            if crate::entity_tag_equal(binding, filter) => Some(position_start),
        ActivityCursor::Legacy
            if !query.requests_only
                && query.channel.is_none()
                && query.result.is_none()
                && query.recorded_from.is_none()
                && query.recorded_before.is_none() =>
        {
            Some(0)
        }
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_NATIVE_ENDPOINT_BYTES: usize = 2_048;

/// The numeric address parsed from the URL's host.
#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NativeEndpointIp {
    V4([u8; 4]),
    V6([u8; 16]),
}

/// Parsed URL fields used to validate a configured native-tool endpoint.
#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeEndpointFacts<'a> {
    pub normalized: &'a [u8],
    pub host: Option<&'a str>,
    pub host_ip: Option<NativeEndpointIp>,
    pub scheme: &'a str,
    pub username: &'a str,
    pub password: Option<&'a str>,
    pub query: Option<&'a str>,
    pub fragment: Option<&'a str>,
    pub port: Option<u16>,
}

/// Require a canonical, bounded HTTPS endpoint or a local HTTP endpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_endpoint_rule(endpoint@, facts, result)))]
pub fn native_endpoint_allowed(endpoint: &[u8], facts: NativeEndpointFacts<'_>) -> bool {
    // RFC 1122 §3.2.1.3 reserves 127/8; RFC 4291 §2.5.3 defines ::1.
    let loopback = match facts.host_ip {
        Some(NativeEndpointIp::V4(octets)) => octets[0] == 127,
        Some(NativeEndpointIp::V6(octets)) => {
            let expected: &[u8] = &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
            let accepted = crate::entity_tag_equal(&octets, expected);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(expected@ =~= seq![0u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
                assert(accepted == native_endpoint_loopback(Some(NativeEndpointIp::V6(octets))));
            }
            accepted
        }
        None => false,
    };
    endpoint.len() <= MAX_NATIVE_ENDPOINT_BYTES
        && crate::entity_tag_equal(endpoint, facts.normalized)
        && facts.host.is_some()
        && (facts.scheme == "https" || (facts.scheme == "http" && loopback))
        && facts.username.is_empty()
        && facts.password.is_none()
        && facts.query.is_none()
        && facts.fragment.is_none()
        // IANA reserves transport port 0. See RFC 6335 §6.
        && !matches!(facts.port, Some(0))
}

/// Preserve a completed command's result and use the supplied refusal on timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_command_result_rule(
    timed, unavailable, result
)))]
pub fn recovery_command_result<T, E, Timeout>(
    timed: Result<Result<T, E>, Timeout>,
    unavailable: E,
) -> Result<T, E> {
    match timed {
        Ok(command) => command,
        Err(_) => Err(unavailable),
    }
}

/// Require the body to identify the Agent in the path and have valid recovery evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_request_rule(
    path@, agent@, evidence_valid, result
)))]
pub fn recovery_request_allowed(path: &[u8], agent: &[u8], evidence_valid: bool) -> bool {
    crate::entity_tag_equal(path, agent) && evidence_valid
}

/// Exact request fields used to associate a recovery receipt with its caller's request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecoveryRequestIdentity<'a> {
    pub agent_id: &'a str,
    pub creation_key: &'a str,
    pub creation_fingerprint: &'a str,
    pub failure_seq: u64,
    pub requested_at: &'a str,
}

/// Compare the original request fields before any recovery receipt is released.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_request_identity_rule(
    original, recorded, result
)))]
pub fn same_recovery_request(
    original: RecoveryRequestIdentity<'_>,
    recorded: RecoveryRequestIdentity<'_>,
) -> bool {
    original.agent_id == recorded.agent_id
        && original.creation_key == recorded.creation_key
        && original.creation_fingerprint == recorded.creation_fingerprint
        && original.failure_seq == recorded.failure_seq
        && original.requested_at == recorded.requested_at
}

/// Recovery phases named by the durable work record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecoveryReceiptPhase {
    Admitted,
    Attaching,
    Completed,
    Superseded,
}

/// Retain the exact operation key for the original request before work validation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_receipt_key_rule(
    key, original, recorded, result
)))]
pub fn recovery_receipt_key<T>(
    key: Option<T>,
    original: RecoveryRequestIdentity<'_>,
    recorded: RecoveryRequestIdentity<'_>,
) -> Option<T> {
    if key.is_some() && same_recovery_request(original, recorded) {
        key
    } else {
        None
    }
}

/// Expose the exact ready time only while the work is admitted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_receipt_retry_rule(
    phase, ready_at, result
)))]
pub fn recovery_receipt_retry_at<T>(phase: RecoveryReceiptPhase, ready_at: T) -> Option<T> {
    match phase {
        RecoveryReceiptPhase::Admitted => Some(ready_at),
        _ => None,
    }
}

/// Store commit results without a recorded recovery receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecoveryUnrecordedCommit {
    Unknown,
    KnownAbort,
}

/// Preserve the distinction between uncertain commit and a confirmed abort on the wire.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_unrecorded_commit_rule(
    commit, result
)))]
pub fn recovery_unrecorded_commit(commit: RecoveryUnrecordedCommit) -> (u16, &'static str) {
    match commit {
        RecoveryUnrecordedCommit::Unknown => (202, "unknown"),
        RecoveryUnrecordedCommit::KnownAbort => (409, "known_abort"),
    }
}

/// Public recovery refusal categories, without private provider details.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecoveryRefusal {
    Unauthorized,
    Disabled,
    Unavailable,
    WorkspaceCapacityFull,
    Conflict,
    InvalidEvidence,
    Disposition,
}

/// Select the exact status, problem code and public detail for each recovery refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_problem_rule(refusal, result)))]
pub fn recovery_problem_metadata(refusal: RecoveryRefusal) -> (u16, &'static str, &'static str) {
    use RecoveryRefusal::*;

    match refusal {
        Unauthorized => (
            404,
            "capacity_recovery_unavailable",
            "Agent recovery is unavailable.",
        ),
        Disabled => (
            409,
            "capacity_recovery_disabled",
            "New capacity recovery admission is disabled.",
        ),
        Unavailable => (
            503,
            "capacity_recovery_unavailable",
            "Retry the unchanged original request to reconcile its outcome.",
        ),
        WorkspaceCapacityFull => (
            409,
            "capacity_recovery_workspace_full",
            "Workspace Agent capacity is full. Retry the unchanged original request when a slot is available.",
        ),
        Conflict | InvalidEvidence | Disposition => (
            409,
            "capacity_recovery_conflict",
            "Current recovery prerequisites do not permit this operation.",
        ),
    }
}

/// Let the auth extractor handle an absent caller. A known caller needs personal authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_share_person_rule(
    has_caller, other_auth, session_matches, signed_person_matches, result
)))]
pub fn guild_share_person_allowed(
    has_caller: bool,
    other_auth: bool,
    session_matches: bool,
    signed_person_matches: bool,
) -> bool {
    !has_caller || (!other_auth && (session_matches || signed_person_matches))
}

/// Accept exactly the requested number of lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lower_hex_rule(bytes@, length, result)))]
pub fn lower_hex_bytes(bytes: &[u8], length: usize) -> bool {
    if bytes.len() != length {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(),
            forall|i: int| 0 <= i < index ==> lowercase_hex_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !(byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) {
            return false;
        }
        index += 1;
    }
    true
}

/// Keyed refusals need their raw payload for replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures body_read_rule(is_json, has_key, result)))]
pub fn read_idempotent_body(is_json: bool, has_key: bool) -> bool {
    is_json || has_key
}

/// Resource embed identifiers contain bounded ASCII letters, digits, underscores and dashes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures embed_identifier_rule(bytes@, result)))]
pub fn embed_identifier_valid(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 128 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(),
            forall|i: int| 0 <= i < index ==> embed_identifier_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !(byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')) {
            return false;
        }
        index += 1;
    }
    true
}

/// A public Trigger identifier may also name the navigation cookie.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures public_trigger_rule(id@, result)))]
pub fn public_trigger_id(id: &[u8]) -> bool {
    embed_identifier_valid(id)
        && id.len() >= 4
        && id[0] == b'p'
        && id[1] == b'u'
        && id[2] == b'b'
        && id[3] == b'_'
}

/// Recognize the public Trigger and placement namespaces before using their identifiers.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures entry_ids_rule(public_id@, placement_id@, result)))]
pub fn entry_ids(public_id: &[u8], placement_id: &[u8]) -> bool {
    public_trigger_id(public_id)
        && embed_identifier_valid(placement_id)
        && placement_id.len() >= 4
        && placement_id[0] == b'p'
        && placement_id[1] == b'l'
        && placement_id[2] == b'c'
        && placement_id[3] == b'_'
}

/// A stored attachment ticket is usable only before its expiry and for its exact resource.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ticket_resource_rule(expires_after_now, stored, requested, result)))]
pub fn ticket_redeemable(expires_after_now: bool, stored: &str, requested: &str) -> bool {
    expires_after_now && stored == requested
}

/// Transfer the subject, authorization and claim from the one consumed ticket.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ticket_payload_rule(
    expires_after_now, stored@, requested@, subject, authorization, claim, result
)))]
pub fn ticket_payload<S, A, C>(
    expires_after_now: bool,
    stored: &str,
    requested: &str,
    subject: S,
    authorization: A,
    claim: C,
) -> Option<(S, A, C)> {
    if ticket_redeemable(expires_after_now, stored, requested) {
        Some((subject, authorization, claim))
    } else {
        None
    }
}

/// Equality at expiration and an absent remaining interval both refuse a ticket.
#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures ticket_remaining_live_rule(remaining_ns, live)))]
pub fn ticket_remaining_live(remaining_ns: Option<u128>) -> bool {
    matches!(remaining_ns, Some(nanos) if nanos > 0)
}

/// The facts of the one attachment grant removed from storage.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TakenAttachmentTicket<S, A, C> {
    pub remaining_ns: Option<u128>,
    pub resource: String,
    pub payload: (S, A, C),
}

/// Forward a store refusal and admit only the original payload of a live, matching ticket.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures taken_attachment_ticket_rule(&taken, requested, &result)))]
pub fn redeem_taken_attachment_ticket<S, A, C, E>(
    taken: Result<Option<TakenAttachmentTicket<S, A, C>>, E>,
    requested: &str,
) -> Result<Option<(S, A, C)>, E> {
    match taken {
        Err(error) => Err(error),
        Ok(None) => Ok(None),
        Ok(Some(ticket)) => {
            let (subject, authorization, claim) = ticket.payload;
            Ok(ticket_payload(
                ticket_remaining_live(ticket.remaining_ns),
                ticket.resource.as_str(),
                requested,
                subject,
                authorization,
                claim,
            ))
        }
    }
}

/// Whether deliberate navigation can set a Trigger entry intent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures entry_intent_rule(deliberate, always_review, result)))]
pub fn issue_entry_intent(deliberate: bool, always_review: bool) -> bool {
    deliberate && !always_review
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const ENTRY_INTENT_MAX_AGE: u64 = 600;

/// Treat future timestamps and timestamps older than ten minutes as stale.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures entry_age_rule(now, timestamp, result)))]
pub fn entry_intent_fresh(now: u64, timestamp: u64) -> bool {
    match now.checked_sub(timestamp) {
        Some(age) => age <= ENTRY_INTENT_MAX_AGE,
        None => false,
    }
}

/// Return the Trigger cookie name prefix, secure attribute and lifetime or expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures entry_cookie_rule(https, has_value, result)))]
pub fn entry_cookie_attributes(https: bool, has_value: bool) -> (&'static str, &'static str, u64) {
    let (prefix, secure) = if https {
        ("__Host-", "; Secure")
    } else {
        ("", "")
    };
    let age = if has_value { ENTRY_INTENT_MAX_AGE } else { 0 };
    (prefix, secure, age)
}

/// Outcome evidence for one retained transcript turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ExportTurn<'a> {
    Active,
    Completed(&'a str),
    Failed(&'a str, &'a str),
    Interrupted(&'a str),
}

/// Select the public outcome label, original finish time and known gap marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_turn_rule(outcome, result)))]
pub fn export_turn<'a>(outcome: ExportTurn<'a>) -> (&'static str, Option<&'a str>, bool) {
    match outcome {
        ExportTurn::Active => ("active", None, false),
        ExportTurn::Completed(at) => ("completed", Some(at), false),
        ExportTurn::Failed(at, class) => ("failed", Some(at), class == "conversation_output_gap"),
        ExportTurn::Interrupted(at) => ("interrupted", Some(at), false),
    }
}

/// Encode transcript participants with their public record labels.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_role_rule(owner, result)))]
pub fn export_role(owner: bool) -> &'static str {
    if owner {
        "user"
    } else {
        "assistant"
    }
}

/// Preserve a source continuation only when it is complete and validated.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_continuation_rule(
    agent, turn, after, through, limit, result
)))]
pub fn export_continuation<T>(
    agent: T,
    turn: Option<u64>,
    after: Option<u64>,
    through: Option<u64>,
    limit: u16,
) -> Option<(T, u64, u64, u64, u16)> {
    if !cma_conversation_domain::transcript_page::valid_transcript_page(turn, after, through, limit) {
        return None;
    }
    match (turn, after, through) {
        (Some(turn), Some(after), Some(through)) => Some((agent, turn, after, through, limit)),
        _ => None,
    }
}

/// Include every encoded byte, including the newline, in the one-MiB delivery limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_payload_rule(used, incoming, result)))]
pub fn export_payload_fits(used: usize, incoming: usize) -> bool {
    used <= 1024 * 1024 && incoming <= 1024 * 1024 - used
}

/// Accept an initial transcript request or a complete continuation for the same Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transcript_continuation_rule(
    requested_agent, cursor_agent, bounds, limit, result
)))]
pub fn transcript_continuation(
    requested_agent: &str,
    cursor_agent: Option<&str>,
    bounds: (Option<u64>, Option<u64>, Option<u64>),
    limit: Option<u16>,
) -> bool {
    match bounds {
        (None, None, None) => cursor_agent.is_none(),
        (Some(_), Some(_), Some(_)) if limit.is_some() => match cursor_agent {
            Some(cursor_agent) => cursor_agent == requested_agent,
            None => false,
        },
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkerRequestError {
    AuthenticationRequired,
    InvalidDigest,
}

/// Require service authority before accepting one exact worker digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_input_rule(service, digest, result)))]
pub fn worker_digest_request(
    service: bool,
    digest: Option<&[u8]>,
) -> Result<&[u8], WorkerRequestError> {
    if !service {
        return Err(WorkerRequestError::AuthenticationRequired);
    }
    match digest {
        Some(bytes) if lower_hex_bytes(bytes, 64) => Ok(bytes),
        _ => Err(WorkerRequestError::InvalidDigest),
    }
}

/// Preserve the store's answer only for a completed credential lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_lookup_rule(lookup, result)))]
pub fn worker_lookup_answer<E, T>(lookup: Result<Result<bool, E>, T>) -> Option<bool> {
    match lookup {
        Ok(Ok(known)) => Some(known),
        Ok(Err(_)) | Err(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ExpectedSubjectError {
    Invalid,
    Mismatch,
}

/// Extract the exact encoded subject from one bounded version-1 header field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subject_header_rule(field@, repeated, result)))]
pub fn subject_header(field: &[u8], repeated: bool) -> Option<&[u8]> {
    if repeated
        || field.len() > 4096
        || field.len() < 3
        || field[0] != b'v'
        || field[1] != b'1'
        || field[2] != b'.'
    {
        return None;
    }
    Some(&field[3..field.len()])
}

/// Validate the decoded input before comparing it to the authenticated subject.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_subject_rule(
    subject, authenticated, canonical, result
)))]
pub fn verify_launch_subject(
    subject: &str,
    authenticated: &str,
    canonical: bool,
) -> Result<(), ExpectedSubjectError> {
    if subject.is_empty() || !canonical {
        return Err(ExpectedSubjectError::Invalid);
    }
    if subject != authenticated {
        return Err(ExpectedSubjectError::Mismatch);
    }
    Ok(())
}

/// A versioned creation key must use the bound algorithm and match the expected binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_binding_rule(
    nyxid_wire, binding, expected, result
)))]
pub fn creation_binding_valid(nyxid_wire: bool, binding: &str, expected: &str) -> bool {
    nyxid_wire && binding == expected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const REQUEST_ID_LENGTH: usize = 36;

/// Return the exact request ID between the leading and trailing ASCII whitespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures normalized_id_rule(bytes@, result)))]
pub fn normalized_request_id(bytes: &[u8]) -> Option<&[u8]> {
    let mut start = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= bytes.len(),
            forall|i: int| 0 <= i < start ==> request_whitespace(#[trigger] bytes@[i]),
        decreases bytes.len() - start
    ))]
    while start < bytes.len() && matches!(bytes[start], b' ' | 9 | 10 | 12 | 13) {
        start += 1;
    }
    let mut end = bytes.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= end <= bytes.len(),
            start == bytes.len() || !request_whitespace(bytes@[start as int]),
            forall|i: int| 0 <= i < start ==> request_whitespace(#[trigger] bytes@[i]),
            forall|i: int| end <= i < bytes.len() ==> request_whitespace(#[trigger] bytes@[i]),
        decreases end - start
    ))]
    while end > start && matches!(bytes[end - 1], b' ' | 9 | 10 | 12 | 13) {
        end -= 1;
    }
    let id = &bytes[start..end];
    proof! {
        exact_id_range(bytes@, start as int, end as int);
    }
    if canonical_request_id(id) {
        proof! {
            assert(padded_id(bytes@, start as int, end as int));
        }
        Some(id)
    } else {
        None
    }
}

/// Recognize the lowercase, hyphenated UUID spelling used by request IDs.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures canonical_request_id_rule(bytes@, result)))]
pub fn canonical_request_id(bytes: &[u8]) -> bool {
    if bytes.len() != REQUEST_ID_LENGTH {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= REQUEST_ID_LENGTH, bytes.len() == REQUEST_ID_LENGTH,
            forall|i: int| 0 <= i < index ==> request_id_byte(i, #[trigger] bytes@[i]),
        decreases REQUEST_ID_LENGTH - index
    ))]
    while index < REQUEST_ID_LENGTH {
        let byte = bytes[index];
        let correct = if matches!(index, 8 | 13 | 18 | 23) {
            byte == b'-'
        } else {
            byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
        };
        if !correct {
            return false;
        }
        index += 1;
    }
    true
}

/// Return the ordinary and reserved counts only when the reserve fits the pool.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_split_rule(limit, reserved, result)))]
pub fn capacity_split(limit: usize, reserved: usize) -> Option<(usize, usize)> {
    if reserved > limit {
        return None;
    }
    Some((limit - reserved, reserved))
}

/// Show a separate unpooled request count only for a stricter reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unpooled_reserve_rule(request, unpooled, result)))]
pub fn unpooled_reserve(request: usize, unpooled: usize) -> Option<usize> {
    if unpooled > request {
        Some(unpooled)
    } else {
        None
    }
}

/// Check the decoded origin against the exact configured values.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_header_rule(
    count, origin, allowed@, has_cookie, result
)))]
pub fn desktop_header_allowed(
    count: usize,
    origin: Option<&str>,
    allowed: &[String],
    has_cookie: bool,
) -> bool {
    let Some(decoded) = origin else {
        return desktop_origin_allowed(count, false, has_cookie);
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= allowed.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] allowed@[i])@ != decoded@,
            origin == Some(decoded),
        decreases allowed.len() - index
    ))]
    while index < allowed.len() {
        if allowed[index].as_str() == decoded {
            proof! {
                assert(allowed@[index as int]@ == decoded@);
                assert(origin == Some(decoded));
                assert(exists|i: int| 0 <= i < allowed.len() && (#[trigger] allowed@[i])@ == origin.unwrap()@);
            }
            return desktop_origin_allowed(count, true, has_cookie);
        }
        index += 1;
    }
    desktop_origin_allowed(count, false, has_cookie)
}

/// Select the trusted evidence for an account read, with an owner session taking priority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures account_read_evidence_rule(
    binding, owner, key, result
)))]
pub fn account_read_evidence<T>(binding: bool, owner: Option<T>, key: Option<T>) -> Option<T> {
    if binding {
        return None;
    }
    match owner {
        Some(owner) => Some(owner),
        None => key,
    }
}

/// Require the selected evidence to identify the authenticated account.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures account_read_subject_rule(caller, reader, result)))]
pub fn account_read_matches(caller: &str, reader: Option<&str>) -> bool {
    match reader {
        Some(reader) => caller == reader,
        None => false,
    }
}

/// Let verified, direct personal keys through the Guild owner boundary.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_management_rule(
    caller, binding, session, signed_person, key_id_present, digest_present, result
)))]
pub fn guild_management_allowed(
    caller: Option<&str>,
    binding: bool,
    session: Option<&str>,
    signed_person: Option<&str>,
    key_id_present: bool,
    digest_present: bool,
) -> bool {
    (caller.is_some() && !binding && key_id_present && digest_present)
        || guild_subject_allowed(caller, binding, session, signed_person)
}

/// Attach the exact subscription attribution only to a successful response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_attribution_rule(
    subscription, success, attribution, result
)))]
pub fn subscription_attribution<T>(subscription: bool, success: bool, attribution: T) -> Option<T> {
    if subscription && success {
        Some(attribution)
    } else {
        None
    }
}

/// Select audit attribution and disclose a key ID only to the local digest computation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures management_audit_rule(
    safe, success, agent_key, signed, key_id, result
)))]
pub fn management_audit<T>(
    safe: bool,
    success: bool,
    agent_key: bool,
    signed: bool,
    key_id: Option<T>,
) -> Option<(&'static str, Option<T>)> {
    if safe || !success {
        return None;
    }
    if agent_key {
        Some(("agent_key", key_id))
    } else if signed {
        Some(("signed_person", None))
    } else {
        Some(("owner", None))
    }
}

/// The two forms of personal authority must each name the authenticated subject.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_subject_rule(
    caller, other_auth, session, signed_person, result
)))]
pub fn guild_subject_allowed(
    caller: Option<&str>,
    other_auth: bool,
    session: Option<&str>,
    signed_person: Option<&str>,
) -> bool {
    let Some(subject) = caller else {
        return guild_share_person_allowed(false, other_auth, false, false);
    };
    let matching_session = match session {
        Some(id) => id == subject,
        None => false,
    };
    let matching_person = match signed_person {
        Some(id) => id == subject,
        None => false,
    };
    guild_share_person_allowed(true, other_auth, matching_session, matching_person)
}

/// Compare the actual owner and reader identifiers before exposing a revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revision_reader_rule(
    owner@, reader@, uses_sandboxes, public, retired, result
)))]
pub fn revision_reader_allowed(
    owner: &str,
    reader: &str,
    uses_sandboxes: bool,
    public: bool,
    retired: bool,
) -> bool {
    profile_revision_visible(owner == reader, uses_sandboxes, public, retired)
}

/// Retain a path precisely when the focused contract names it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures selected_path_rule(path@, operations@, result)))]
pub fn selected_path<T>(path: &str, operations: &[(&str, T)]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= operations.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] operations@[i]).0@ != path@,
        decreases operations.len() - index
    ))]
    while index < operations.len() {
        if operations[index].0 == path {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == named_method(name@, methods@)))]
pub fn contains_method(name: &str, methods: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= methods.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] methods@[i])@ != name@,
        decreases methods.len() - index
    ))]
    while index < methods.len() {
        if methods[index] == name {
            return true;
        }
        index += 1;
    }
    false
}

/// Keep path metadata and only the selected verbs.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures path_item_rule(key@, verbs@, selected@, result)))]
pub fn keep_path_item(key: &str, verbs: &[&str], selected: &[&str]) -> bool {
    !contains_method(key, verbs) || contains_method(key, selected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkerAnswer {
    KnownWorker,
    Unknown,
    Refused {
        status: u16,
        code: &'static str,
        detail: &'static str,
    },
}

/// A failed or timed-out lookup is never evidence of an unknown credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_answer_rule(lookup, result)))]
pub fn worker_answer<E, T>(lookup: Result<Result<bool, E>, T>) -> WorkerAnswer {
    match worker_lookup_answer(lookup) {
        Some(true) => WorkerAnswer::KnownWorker,
        Some(false) => WorkerAnswer::Unknown,
        None => WorkerAnswer::Refused {
            status: 503,
            code: "worker_classifier_unavailable",
            detail: "Worker credential classification is temporarily unavailable.",
        },
    }
}

/// Map the request refusal before any credential lookup takes place.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_refusal_rule(error, result)))]
pub fn worker_refusal(error: WorkerRequestError) -> (u16, &'static str, &'static str) {
    match error {
        WorkerRequestError::AuthenticationRequired => (
            401,
            "worker_classifier_auth_required",
            "Gateway machine service authentication is required.",
        ),
        WorkerRequestError::InvalidDigest => (
            400,
            "worker_classifier_invalid_digest",
            "Supply exactly one lowercase 64-character SHA-256 digest.",
        ),
    }
}

/// Map a launch subject refusal to its fixed public problem.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_problem_rule(error, result)))]
pub fn launch_subject_problem(
    error: ExpectedSubjectError,
) -> (u16, &'static str, &'static str, &'static str) {
    match error {
        ExpectedSubjectError::Invalid => (
            400,
            "command-subject-condition-invalid",
            "A single canonical expected command account is required.",
            "command_subject_condition_invalid",
        ),
        ExpectedSubjectError::Mismatch => (
            409,
            "command-subject-mismatch",
            "Sign in with the same CMA account that made this request. The original request remains unresolved.",
            "command_subject_mismatch",
        ),
    }
}

/// Require exactly one occurrence of a specified browser request header.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures single_header_rule(first, repeated, expected@, result)))]
pub fn single_header(first: Option<&[u8]>, repeated: bool, expected: &[u8]) -> bool {
    match first {
        Some(value) => !repeated && crate::entity_tag_equal(value, expected),
        None => false,
    }
}

/// Classify the browser navigation before issuing an entry intent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == (
    navigate && destination && !purpose && !speculative
)))]
pub fn entry_navigation(
    navigate: bool,
    destination: bool,
    purpose: bool,
    speculative: bool,
) -> bool {
    navigate && destination && !purpose && !speculative
}

/// The entry cookie is consumed only by a request from the configured origin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures entry_origin_rule(origin, site, result)))]
pub fn entry_origin(origin: bool, site: Option<&[u8]>) -> bool {
    origin
        && match site {
            Some(value) => crate::entity_tag_equal(value, b"same-origin"),
            None => true,
        }
}

/// Split the timestamp and placement at the first dot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures entry_cookie_value_rule(bytes@, result)))]
pub fn entry_cookie_value(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] != b'.',
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        if bytes[index] == b'.' {
            return Some((&bytes[..index], &bytes[index + 1..]));
        }
        index += 1;
    }
    None
}

/// Parse the unsigned decimal timestamp accepted in a Trigger entry cookie.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures entry_timestamp_rule(bytes@, result)))]
pub fn parse_entry_timestamp(bytes: &[u8]) -> Option<u64> {
    let digits = if !bytes.is_empty() && bytes[0] == b'+' {
        &bytes[1..]
    } else {
        bytes
    };
    if digits.is_empty() {
        return None;
    }
    let mut end = 0;
    let mut value = 0u64;
    proof! {
        reveal_with_fuel(crate::creation_key::decimal_day_value, 1);
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant digits@ == entry_timestamp_digits(bytes@),
            0 < digits.len(),
            end <= digits.len(),
            value as int == crate::creation_key::decimal_day_value(digits@.take(end as int)),
            forall|i: int| 0 <= i < end ==> b'0' <= #[trigger] digits@[i] <= b'9',
        decreases digits.len() - end
    ))]
    while end < digits.len() {
        let digit = digits[end];
        if !digit.is_ascii_digit() {
            return None;
        }
        let next = value as u128 * 10 + (digit - b'0') as u128;
        proof! {
            entry_timestamp_extension(digits@, end as int + 1);
        }
        if next > u64::MAX as u128 {
            proof! {
                if entry_timestamp_text(bytes@) {
                    entry_timestamp_prefix_bound(digits@, end as int + 1, digits.len() as int);
                    vstd::assert_seqs_equal!(digits@.take(digits.len() as int) == digits@);
                }
            }
            return None;
        }
        value = next as u64;
        end += 1;
    }
    proof! {
        vstd::assert_seqs_equal!(digits@.take(end as int) == digits@);
    }
    Some(value)
}

/// Bind the verified subject to the supplied authority or default to no grants.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures verified_caller_rule(subject, authorization, result)))]
pub fn bind_verified_caller(subject: SubjectId, authorization: Option<Authorization>) -> Caller {
    let authorization = match authorization {
        Some(authorization) => authorization,
        None => Authorization::none(),
    };
    Caller::new(subject, authorization)
}

/// Resolve a caller only when middleware established a subject.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resolved_caller_rule(subject, authorization, result)))]
pub fn resolve_verified_caller(
    subject: Option<SubjectId>,
    authorization: Option<Authorization>,
) -> Option<Caller> {
    let subject = subject?;
    Some(bind_verified_caller(subject, authorization))
}

/// Release a resource context only when the principal is valid and the caller agrees.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures verified_resource_context_rule(
    context, principal_valid, caller_matches, result
)))]
pub fn verify_resource_context<T>(
    context: T,
    principal_valid: bool,
    caller_matches: bool,
) -> Option<T> {
    if !principal_valid || !caller_matches {
        return None;
    }
    Some(context)
}

/// Preserve the exact placement bytes only for a fresh entry cookie with valid identifiers.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures entry_placement_rule(
    public_id@, timestamp@, placement@, now, result
)))]
pub fn entry_cookie_placement<'a>(
    public_id: &[u8],
    timestamp: &[u8],
    placement: &'a [u8],
    now: u64,
) -> Option<&'a [u8]> {
    let timestamp = parse_entry_timestamp(timestamp)?;
    if entry_intent_fresh(now, timestamp) && entry_ids(public_id, placement) {
        Some(placement)
    } else {
        None
    }
}

/// Return the value of the first cookie with this exact name in an ASCII field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures entry_cookie_selection_rule(
    field@, name@, result
)))]
pub fn first_named_entry_cookie<'a>(field: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    let mut start = 0;
    let mut end = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= end <= field.len(),
            start == 0 || field@[start as int - 1] == b';',
            forall|i: int| start <= i < end ==> #[trigger] field@[i] != b';',
            forall|a: int, b: int| 0 <= a <= b < start
                && #[trigger] entry_cookie_segment(field@, a, b)
                ==> !entry_cookie_has_name(field@.subrange(a, b), name@),
        decreases field.len() - end
    ))]
    loop {
        if end == field.len() || field[end] == b';' {
            proof! {
                let field = field@;
                let start = start as int;
                let end = end as int;
                assert forall|a: int, b: int| #[trigger] entry_cookie_segment(field, a, b) && start <= b <= end
                    implies a == start && b == end by {
                    if b < end {
                        assert(field[b] != b';');
                    }
                    if a < start {
                        assert(field[start - 1] != b';');
                    }
                    if start < a {
                        assert(field[a - 1] != b';');
                    }
                }
            }
            let selected = named_entry_cookie_member(&field[start..end], name);
            if selected.is_some() {
                proof! {
                    assert(entry_cookie_segment(field@, start as int, end as int));
                    assert forall|a: int, b: int| #[trigger] entry_cookie_segment(field@, a, b)
                        && a < start implies !entry_cookie_has_name(field@.subrange(a, b), name@) by {
                        if b >= start {
                            assert(field@[start as int - 1] == b';');
                        }
                    }
                }
                return selected;
            }
            proof! {
                assert forall|a: int, b: int| #[trigger] entry_cookie_segment(field@, a, b)
                    && b <= end implies !entry_cookie_has_name(field@.subrange(a, b), name@) by {
                    if b >= start {
                        assert(a == start && b == end);
                    }
                }
            }
            if end == field.len() {
                return None;
            }
            start = end + 1;
        }
        end += 1;
    }
}

/// Return a cookie member's exact value when its name matches.
#[doc(hidden)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures entry_cookie_member_rule(member@, name@, result)))]
pub fn named_entry_cookie_member<'a>(member: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    let leading = crate::trim_ows_start(member);
    let body = crate::trim_ows_end(leading);
    proof! {
        let member = member@;
        let leading = leading@;
        let body = body@;
        assert(entry_cookie_trim(member, body));
        assert forall|trimmed: Seq<u8>| #[trigger] entry_cookie_trim(member, trimmed)
            implies trimmed == body by {
            let candidate = choose|candidate: Seq<u8>| crate::leading_ows_rule(member, candidate)
                && crate::trailing_ows_rule(candidate, trimmed);
            let p = (member.len() - leading.len()) as int;
            let q = (member.len() - candidate.len()) as int;
            if p < q {
                assert(member[p] == leading[0]);
                assert(member.subrange(0, q)[p] == member[p]);
                assert(crate::ows(member[p]));
            }
            if q < p {
                assert(member[q] == candidate[0]);
                assert(member.subrange(0, p)[q] == member[q]);
                assert(crate::ows(member[q]));
            }
            assert(candidate == leading);
            let s = body.len() as int;
            let t = trimmed.len() as int;
            if s < t {
                assert(leading[t - 1] == trimmed[t - 1]);
                assert(leading.subrange(s, leading.len() as int)[t - 1 - s] == leading[t - 1]);
                assert(crate::ows(leading[t - 1]));
            }
            if t < s {
                assert(leading[s - 1] == body[s - 1]);
                assert(leading.subrange(t, leading.len() as int)[s - 1 - t] == leading[s - 1]);
                assert(crate::ows(leading[s - 1]));
            }
        }
    }
    let length = name.len();
    if length >= body.len() || body[length] != b'=' {
        return None;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= length == name.len() < body.len(), body@[length as int] == b'=',
            crate::leading_ows_rule(member@, leading@),
            crate::trailing_ows_rule(leading@, body@),
            forall|trimmed: Seq<u8>| #[trigger] entry_cookie_trim(member@, trimmed) ==> trimmed == body@,
            forall|j: int| 0 <= j < i ==> #[trigger] body@[j] == name@[j],
            forall|j: int| 0 <= j < i ==> #[trigger] name@[j] != b'=',
        decreases length - i
    ))]
    while i < length {
        let expected = name[i];
        if body[i] != expected || expected == b'=' {
            return None;
        }
        proof! {
            assert(body@[i as int] == name@[i as int] && name@[i as int] != b'=');
            assert forall|j: int| 0 <= j <= i implies #[trigger] body@[j] == name@[j] by {}
            assert forall|j: int| 0 <= j <= i implies #[trigger] name@[j] != b'=' by {}
        }
        i += 1;
    }
    let value = &body[length + 1..body.len()];
    proof! {
        assert(body@ =~= name@ + seq![b'='] + value@);
        assert(forall|j: int| 0 <= j < name@.len() ==> #[trigger] name@[j] != b'=');
        assert(entry_cookie_trim(member@, body@));
        assert(entry_cookie_member_value(member@, name@, value@));
        assert(entry_cookie_has_name(member@, name@));
    }
    Some(value)
}

/// The retired Image Manager capability refuses the exact edge probe.
#[cfg_attr(verus_keep_ghost, verus_spec(refused => ensures retired_image_edge_rule(query, refused)))]
pub fn retired_image_edge_probe(query: Option<&str>) -> bool {
    query == Some("edge")
}

/// Preserve the bounded HTTP method labels used by request metrics.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures http_observation_method_rule(method, label)))]
pub fn http_observation_method(method: &str) -> &'static str {
    if method == "GET" {
        "GET"
    } else if method == "POST" {
        "POST"
    } else if method == "PUT" {
        "PUT"
    } else if method == "PATCH" {
        "PATCH"
    } else if method == "DELETE" {
        "DELETE"
    } else if method == "HEAD" {
        "HEAD"
    } else if method == "OPTIONS" {
        "OPTIONS"
    } else {
        "OTHER"
    }
}

/// Observe only a GET on the retained event context route.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retained_context_route_rule(method, route, allowed)))]
pub fn retained_context_route(method: &str, route: &str) -> bool {
    method == "GET"
        && route == "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}/events/{event_id}"
}

/// Select offered correlation bytes only for a single exact lowercase hexadecimal value.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures diagnostic_correlation_rule(first, second, selected)))]
pub fn diagnostic_correlation<'a>(
    first: Option<&'a [u8]>,
    second: Option<&[u8]>,
) -> Option<&'a [u8]> {
    match first {
        Some(bytes) if lower_hex_bytes(bytes, 32) && second.is_none() => Some(bytes),
        _ => None,
    }
}
