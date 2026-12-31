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
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn exact_id_range(bytes: Seq<u8>, start: int, end: int)
            requires
                0 <= start <= end <= bytes.len(),
                start == bytes.len() || !request_whitespace(bytes[start]),
                end == start || !request_whitespace(bytes[end - 1]),
                forall|i: int| 0 <= i < start || end <= i < bytes.len() ==> request_whitespace(#[trigger] bytes[i]),
            ensures
                forall|a: int, b: int| #[trigger] padded_id(bytes, a, b) ==> a == start && b == end,
        {
            assert forall|a: int, b: int| #[trigger] padded_id(bytes, a, b)
                implies a == start && b == end by {
                let id = bytes.subrange(a, b);
                assert(request_id_byte(0, id[0]));
                assert(request_id_byte(35, id[35]));
                assert(!request_whitespace(bytes[a]));
                assert(!request_whitespace(bytes[b - 1]));
                assert(start <= a && b <= end);
                assert(a == start && b == end);
            }
        }

        exact_id_range(bytes@, start as int, end as int);
    }
    if canonical_request_id(id) {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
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
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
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

/// Subscription caller checks planned before looking up an outside-Sandbox key.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SubscriptionCallerPlan<'a> {
    Allow,
    Refuse,
    CheckOutside(&'a str, &'a str),
}

/// Require a person or check the exact direct key for a configured subscription service.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_caller_rule(
    configured, requested, person, key_id, digest, result
)))]
pub fn subscription_caller_plan<'a>(
    configured: &str,
    requested: &str,
    person: bool,
    key_id: Option<&'a str>,
    digest: Option<&'a str>,
) -> SubscriptionCallerPlan<'a> {
    if configured != requested || person {
        return SubscriptionCallerPlan::Allow;
    }
    match (key_id, digest) {
        (Some(id), Some(digest)) if !id.is_empty() && !digest.is_empty() => {
            SubscriptionCallerPlan::CheckOutside(id, digest)
        }
        _ => SubscriptionCallerPlan::Refuse,
    }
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

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures method_member_rule(name@, methods@, result)))]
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
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures entry_navigation_rule(navigate, destination, purpose, speculative, result)))]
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
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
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
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn entry_timestamp_extension(digits: Seq<u8>, end: int)
                requires 0 < end <= digits.len(),
                ensures crate::creation_key::decimal_day_value(digits.take(end))
                    == 10 * crate::creation_key::decimal_day_value(digits.take(end - 1))
                        + (digits[end - 1] as int - b'0'),
            {
                let next = digits.take(end);
                vstd::assert_seqs_equal!(next.drop_last() == digits.take(end - 1));
                assert(next.last() == digits[end - 1]);
                reveal_with_fuel(crate::creation_key::decimal_day_value, 2);
            }

            entry_timestamp_extension(digits@, end as int + 1);
        }
        if next > u64::MAX as u128 {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                if entry_timestamp_text(bytes@) {
                    proof fn entry_timestamp_overflow_extension(digits: Seq<u8>, end: int)
                        requires 0 < end <= digits.len(),
                        ensures crate::creation_key::decimal_day_value(digits.take(end))
                            == 10 * crate::creation_key::decimal_day_value(digits.take(end - 1))
                                + (digits[end - 1] as int - b'0'),
                    {
                        let next = digits.take(end);
                        vstd::assert_seqs_equal!(next.drop_last() == digits.take(end - 1));
                        assert(next.last() == digits[end - 1]);
                        reveal_with_fuel(crate::creation_key::decimal_day_value, 2);
                    }

                    proof fn entry_timestamp_prefix_bound(digits: Seq<u8>, prefix: int, end: int)
                        requires
                            0 <= prefix <= end <= digits.len(),
                            0 <= crate::creation_key::decimal_day_value(digits.take(prefix)),
                            forall|i: int| 0 <= i < digits.len() ==> b'0' <= #[trigger] digits[i] <= b'9',
                        ensures crate::creation_key::decimal_day_value(digits.take(prefix))
                            <= crate::creation_key::decimal_day_value(digits.take(end)),
                        decreases end - prefix,
                    {
                        if prefix < end {
                            entry_timestamp_prefix_bound(digits, prefix, end - 1);
                            entry_timestamp_overflow_extension(digits, end);
                            assert(b'0' <= digits[end - 1]);
                        }
                    }

                    entry_timestamp_prefix_bound(digits@, end as int + 1, digits.len() as int);
                    vstd::assert_seqs_equal!(digits@.take(digits.len() as int) == digits@);
                }
            }
            return None;
        }
        value = next as u64;
        end += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        vstd::assert_seqs_equal!(digits@.take(end as int) == digits@);
    }
    Some(value)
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
