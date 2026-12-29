//! Policy over values extracted from HTTP request parts.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("request_rules_spec.rs");

/// Resolve the optional REST query override using the store's default.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures page_limit_rule(requested, default, result)))]
pub fn page_limit<T: Copy>(requested: Option<T>, default: T) -> T {
    match requested {
        Some(limit) => limit,
        None => default,
    }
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
        if !((b'0'..=b'9').contains(&byte) || (b'a'..=b'f').contains(&byte)) {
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

#[cfg(not(any(test, verus_keep_ghost)))]
impl axum::response::IntoResponse for IdempotencyProblem {
    // formal: core — Carry the exact refusal metadata into its problem document. | request_rules::IdempotencyProblem::metadata
    fn into_response(self) -> axum::response::Response {
        let (status, slug, code, detail) = self.metadata();
        let status = axum::http::StatusCode::from_u16(status).expect("reviewed problem status");
        let body = crate::rest::problem_document(status, slug, detail, code);
        crate::rest::problem_response(status, body)
    }
}
