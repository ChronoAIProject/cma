//! Rules over the parsed inputs used at authentication boundaries.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The next authentication counter must fit in a signed BSON integer.
// Rule — Increment the custody counter exactly once when the resulting value fits in signed BSON.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures auth_counter_rule(value, next)))]
pub fn increment_auth_counter(value: u64) -> Option<u64> {
    if value < i64::MAX as u64 {
        Some(value + 1)
    } else {
        None
    }
}

/// A login is live only while the expiry is strictly in the future.
// Rule — A stored browser login is live precisely while its expiry is in the future.
#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures browser_expiry_rule(remaining_nanos, live)))]
pub fn browser_expiry_is_live(remaining_nanos: Option<u128>) -> bool {
    match remaining_nanos {
        Some(nanos) => nanos != 0,
        None => false,
    }
}

/// Provider key identifiers have one through 256 bytes in the key alphabet.
// Rule — Provider key identifiers use one through 256 bytes of the documented ASCII alphabet.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == provider_key_id_rule(value.spec_bytes())))]
pub fn valid_provider_key_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty() && bytes.len() <= 256 && valid_identifier_bytes(value)
}

/// Check the identifier alphabet independently of its use's length limit.
// Rule — Every identifier byte is an ASCII letter, digit, hyphen, underscore or period.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == identifier_bytes_rule(value.spec_bytes())))]
pub fn valid_identifier_bytes(value: &str) -> bool {
    value.as_bytes().iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(accepted: bool => ensures accepted == identifier_byte_rule(*byte)))]
        |byte| {
            byte.is_ascii_uppercase()
                || byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || matches!(*byte, b'-' | b'_' | b'.')
        },
    )
}

/// Lexical gate used before looking up an opaque login token.
// Rule — An issued opaque browser token takes exactly 64 ASCII hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == issued_token_rule(value.spec_bytes())))]
pub fn is_issued_token_format(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 64 && bytes.iter().all(is_token_hex_byte)
}

// Rule — A hexadecimal token byte is a digit or a letter A through F in either case.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == token_byte_rule(*byte)))]
pub fn is_token_hex_byte(byte: &u8) -> bool {
    byte.is_ascii_digit() || matches!(*byte, b'A'..=b'F' | b'a'..=b'f')
}

/// A redirect path component is a single nonempty opaque identifier.
// Rule — A redirect identifier is nonempty and uses the permitted URI alphabet without navigation segments.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == redirect_segment_rule(value.spec_bytes())))]
pub fn opaque_path_segment(value: &str) -> bool {
    let bytes = value.as_bytes();
    let dot_segment = match bytes.len() {
        1 => bytes[0] == b'.',
        2 => bytes[0] == b'.' && bytes[1] == b'.',
        _ => false,
    };
    !bytes.is_empty()
        && !dot_segment
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(accepted: bool => ensures accepted == redirect_byte_rule(*byte)))]
            |byte| {
                byte.is_ascii_uppercase()
                    || byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || matches!(*byte, b'-' | b'_' | b'.' | b'~')
            },
        )
}

/// An unconfirmed link gets five failed confirmation attempts.
// Rule — Refuse a new confirmation attempt after five recorded failures.
#[cfg_attr(verus_keep_ghost, verus_spec(available => ensures confirmation_budget_rule(failures, available)))]
pub fn confirmation_budget_available(failures: u8) -> bool {
    failures < 5
}

/// Gateway workers need both workflow capabilities. Audit writes also need
/// the named audit permission.
// Rule — Require both Gateway capabilities and also the separate audit-write permission for an audit request.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures worker_permission_rule(audit, audit_write, manage_bindings, manage_records, allowed)))]
pub fn worker_permissions_allow(
    audit: bool,
    audit_write: bool,
    manage_bindings: bool,
    manage_records: bool,
) -> bool {
    manage_bindings && manage_records && (!audit || audit_write)
}

/// Only one textual Origin header may name an explicitly configured origin.
// Rule — Accept exactly one textual Origin matching a configured origin byte for byte.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == browser_origin_rule(origin, extra_header, configured)))]
pub fn browser_origin_is_allowed(
    origin: Option<&str>,
    extra_header: bool,
    configured: &[String],
) -> bool {
    let Some(origin) = origin else {
        return false;
    };
    !extra_header
        && configured.iter().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(accepted: bool => ensures accepted == origin_name_rule(origin, candidate)))]
            |candidate| candidate.as_str() == origin,
        )
}

/// Independent bearer custody stores expiry to the second. A missing expiry
/// represents a non-expiring credential. Exact Unix epoch is reserved.
// Rule — An optional bearer expiry must be positive whole seconds representable in BSON milliseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == bearer_expiry_rule(expiry)))]
pub fn bearer_expiry_is_storable(expiry: Option<(u64, u32)>) -> bool {
    match expiry {
        Some((seconds, subsecond_nanos)) => {
            seconds > 0 && subsecond_nanos == 0 && seconds <= i64::MAX as u64 / 1000
        }
        None => true,
    }
}

/// Verify the byte lengths of the fields retained with a proxy admission.
// Rule — A retained proxy grant requires a nonempty issuer of at most 2048 bytes and four nonempty authority fields of at most 256 bytes each.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == proxy_grant_length_rule(issuer, service, assertion, subject, incarnation)))]
pub fn proxy_grant_lengths_are_valid(
    issuer: usize,
    service: usize,
    assertion: usize,
    subject: usize,
    incarnation: usize,
) -> bool {
    issuer > 0
        && issuer <= 2048
        && service > 0
        && service <= 256
        && assertion > 0
        && assertion <= 256
        && subject > 0
        && subject <= 256
        && incarnation > 0
        && incarnation <= 256
}

/// Classify the established agent-key namespaces before provider verification.
// Rule — Only the two registered byte prefixes classify a presented credential as an agent key.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures allowed == agent_key_prefix_rule(value.spec_bytes())))]
pub fn is_agent_key(value: &str) -> bool {
    let original = [b'n', b'y', b'x', b'_'];
    let versioned = [b'n', b'y', b'x', b'i', b'd', b'_', b'a', b'g', b'_'];
    value.as_bytes().starts_with(&original) || value.as_bytes().starts_with(&versioned)
}

// Rule — The stored browser login must name the exact requested digest and subject.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures browser_login_identity_rule(stored_id, id, stored_subject, subject, matches)))]
pub fn browser_login_identity_matches(
    stored_id: &[u8; 32],
    id: &[u8; 32],
    stored_subject: &str,
    subject: &str,
) -> bool {
    stored_id == id && stored_subject == subject
}

// Rule — Refresh preserves the exact retained incarnation and may not lose previously held tokens.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures browser_refresh_custody_rule(previous, observed, had_tokens, has_tokens, current)))]
pub fn browser_refresh_custody_matches(
    previous: &str,
    observed: &str,
    had_tokens: bool,
    has_tokens: bool,
) -> bool {
    previous == observed && (!had_tokens || has_tokens)
}

/// Check whether a consumed attempt can complete on the selected callback.
// Rule — An actor-link attempt requires the callback that serves actor links.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures login_callback_scope_rule(allows_actor_links, actor_link_attempt, allowed),
))]
pub fn login_callback_accepts_attempt(allows_actor_links: bool, actor_link_attempt: bool) -> bool {
    allows_actor_links || !actor_link_attempt
}

// Rule — Deployment and credential identifiers in CMA-owned key names use one to 128 identifier bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures local_key_identifier_rule(value.spec_bytes(), valid),
))]
pub fn valid_local_key_identifier(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty() && bytes.len() <= 128 && valid_identifier_bytes(value)
}

// Rule — Key-name rendering receives both original identifiers only when both are valid.
#[cfg_attr(verus_keep_ghost, verus_spec(fields =>
    ensures local_key_name_fields_rule(deployment, id, fields),
))]
pub fn local_key_name_fields<'a>(deployment: &'a str, id: &'a str) -> Option<(&'a str, &'a str)> {
    if valid_local_key_identifier(deployment) && valid_local_key_identifier(id) {
        Some((deployment, id))
    } else {
        None
    }
}

// Rule — Return the exact credential offset only for the matching CMA deployment prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(offset =>
    ensures local_key_name_prefix_rule(name@, deployment@, offset),
))]
pub fn local_key_name_offset(name: &[u8], deployment: &[u8]) -> Option<usize> {
    if name.len() < 5
        || deployment.len() > name.len() - 5
        || name[0] != b'c'
        || name[1] != b'm'
        || name[2] != b'a'
        || name[3] != b':'
        || name[4 + deployment.len()] != b':'
    {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            5 + deployment.len() <= name.len(),
            local_key_prefix_edges(name@, deployment@),
            index <= deployment.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] name@[i + 4] == deployment@[i],
        decreases deployment.len() - index,
    ))]
    while index < deployment.len() {
        if name[4 + index] != deployment[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(name@[index as int + 4] != deployment@[index as int]);
                assert(!(forall|i: int| 0 <= i < deployment@.len()
                    ==> #[trigger] name@[i + 4] == deployment@[i]));
            }
            return None;
        }
        index += 1;
    }
    Some(5 + deployment.len())
}

// Rule — A relay target accepts only the original method and exact address digest.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures relay_target_matches_rule(expected, method, digest, accepted),
))]
pub fn relay_target_matches(
    expected: Option<(&str, &[u8; 32])>,
    method: &str,
    digest: &[u8; 32],
) -> bool {
    match expected {
        Some((expected_method, expected_digest)) => {
            expected_method == method && expected_digest == digest
        }
        None => false,
    }
}

// Rule — Live ingress verification must be younger than the original time budget.
#[cfg_attr(verus_keep_ghost, verus_spec(recent =>
    ensures relay_ingress_age_rule(elapsed_nanos, limit_nanos, recent),
))]
pub fn relay_ingress_recent(elapsed_nanos: u128, limit_nanos: u128) -> bool {
    elapsed_nanos < limit_nanos
}

// Relay signatures use integer Unix seconds. Nine seconds fit the existing ten-second envelope after rounding.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const RELAY_PEER_MAX_NANOS: u64 = 9_000_000_000;

// Rule — A peer claim with an observed expiry must be live and have no more than nine seconds left.
#[cfg_attr(verus_keep_ghost, verus_spec(remaining =>
    ensures relay_peer_remaining_rule(observed_nanos, remaining),
))]
pub fn relay_peer_remaining(observed_nanos: Option<u128>) -> Option<u64> {
    match observed_nanos {
        Some(nanos) if nanos > 0 && nanos <= RELAY_PEER_MAX_NANOS as u128 => Some(nanos as u64),
        _ => None,
    }
}

// Rule — A peer claim carries the shortest of its three live deadlines and the peer age cap.
#[cfg_attr(verus_keep_ghost, verus_spec(remaining =>
    ensures relay_peer_claim_horizon_rule(verification, login, token, remaining),
))]
pub fn relay_peer_claim_horizon(
    verification: Option<u128>,
    login: Option<u128>,
    token: Option<u128>,
) -> Option<u64> {
    let (Some(verification), Some(login), Some(token)) = (verification, login, token) else {
        return None;
    };
    let shortest = verification
        .min(login)
        .min(token)
        .min(RELAY_PEER_MAX_NANOS as u128);
    if shortest == 0 {
        None
    } else {
        Some(shortest as u64)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RelayVerificationKey<'a> {
    pub subject: &'a str,
    pub incarnation: &'a str,
    pub generation: u64,
    pub access: &'a [u8; 32],
    pub expires: Result<u128, u128>,
}

// Rule — Relay subject custody requires the requested subject and the same live credential verification key.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures relay_verification_key_rule(requested, current, captured, accepted),
))]
pub fn relay_verification_key_matches(
    requested: &str,
    current: &RelayVerificationKey<'_>,
    captured: &RelayVerificationKey<'_>,
) -> bool {
    current.subject == requested
        && current.subject == captured.subject
        && current.incarnation == captured.incarnation
        && current.generation == captured.generation
        && current.access == captured.access
        && current.expires == captured.expires
}

// Rule — Peer browser claim handling requires version one and provider authentication mode.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures relay_peer_wire_rule(version, provider, accepted),
))]
pub fn relay_peer_version_allowed(version: u8, provider: bool) -> bool {
    version == 1 && provider
}

// Rule — The presented peer credential must hash to the exact retained digest.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures relay_peer_cookie_rule(expected, observed, accepted),
))]
pub fn relay_peer_digest_matches(expected: &[u8; 32], observed: Option<&[u8; 32]>) -> bool {
    match observed {
        Some(observed) => observed == expected,
        None => false,
    }
}

// Rule — Only a GET request at the exact bound relay target can obtain a peer claim.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures relay_peer_target_rule(bound, method, digest, accepted),
))]
pub fn relay_peer_target_matches(
    bound: Option<(&str, &[u8; 32])>,
    method: &str,
    digest: &[u8; 32],
) -> bool {
    method == "GET" && relay_target_matches(bound, method, digest)
}

// Rule — Reusing relay custody requires the exact originally presented credential, including absence.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures relay_credential_text_rule(retained, presented, accepted),
))]
pub fn relay_credential_text_matches(retained: Option<&str>, presented: Option<&str>) -> bool {
    match (retained, presented) {
        (Some(retained), Some(presented)) => retained == presented,
        (None, None) => true,
        _ => false,
    }
}

// Rule — Worker authentication owns exactly the configured classifier, audit and runtime reader paths.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures worker_route_rule(path, classifier, audit, runtime, matches)))]
pub fn worker_route_matches(path: &str, classifier: &str, audit: &str, runtime: &str) -> bool {
    path == classifier || path == audit || path == runtime
}

// Rule — Select the authentication-required code for the runtime reader or Gateway worker.
#[cfg_attr(verus_keep_ghost, verus_spec(code => ensures worker_auth_required_rule(runtime_reader, code)))]
pub fn worker_auth_required_code(runtime_reader: bool) -> &'static str {
    if runtime_reader {
        "runtime_switch_auth_required"
    } else {
        "worker_classifier_auth_required"
    }
}

// Rule — Only a verified personal assertion with no resource binding can reach the Guild share route check.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures guild_share_assertion_rule(asserted_person, verified_proxy, has_binding, eligible)))]
pub fn guild_share_assertion_eligible(
    asserted_person: bool,
    verified_proxy: bool,
    has_binding: bool,
) -> bool {
    asserted_person && verified_proxy && !has_binding
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkerRequest<'a> {
    pub path: &'a str,
    pub runtime_path: &'a str,
    pub method: &'a str,
    pub has_query: bool,
    pub has_cookie: bool,
    pub has_resource_proof: bool,
    pub has_proxy_proof: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkerIngress {
    RuntimeRead,
    GatewayWrite,
    RefuseRuntimeRead,
    RefuseGatewayWrite,
}

// Rule — Accept only the required method on the selected worker route, with no query or alternate credentials.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures worker_ingress_rule(request, result),
))]
pub fn worker_ingress(request: &WorkerRequest<'_>) -> WorkerIngress {
    let runtime = request.path == request.runtime_path;
    let required = if runtime { "GET" } else { "POST" };
    let allowed = request.method == required
        && !request.has_query
        && !request.has_cookie
        && !request.has_resource_proof
        && !request.has_proxy_proof;
    match (runtime, allowed) {
        (true, true) => WorkerIngress::RuntimeRead,
        (false, true) => WorkerIngress::GatewayWrite,
        (true, false) => WorkerIngress::RefuseRuntimeRead,
        (false, false) => WorkerIngress::RefuseGatewayWrite,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkerVerification<T> {
    Verified(T),
    Forbidden,
    Unavailable,
}

// Rule — Keep only a verified subject and distinguish provider rejection from failure or timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures worker_verification_rule(received, result),
))]
pub fn worker_verification<T, E>(
    received: Result<Result<Option<T>, ()>, E>,
) -> WorkerVerification<T> {
    match received {
        Ok(Ok(Some(subject))) => WorkerVerification::Verified(subject),
        Ok(Ok(None)) => WorkerVerification::Forbidden,
        _ => WorkerVerification::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerTarget {
    RuntimeRead,
    AuditWrite,
    Gateway,
}

// Rule — The admitted runtime route wins; otherwise only the exact audit path authorizes an audit write.
#[cfg_attr(verus_keep_ghost, verus_spec(target =>
    ensures worker_target_rule(runtime_read, path, audit_path, target),
))]
pub fn worker_target(runtime_read: bool, path: &str, audit_path: &str) -> WorkerTarget {
    if runtime_read {
        WorkerTarget::RuntimeRead
    } else if path == audit_path {
        WorkerTarget::AuditWrite
    } else {
        WorkerTarget::Gateway
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkerDispatch<T> {
    Verified(T, WorkerTarget),
    Forbidden(&'static str),
    Unavailable(&'static str),
}

// Rule — Carry the original verified subject and route, or issue the exact refusal for that route.
#[cfg_attr(verus_keep_ghost, verus_spec(dispatch =>
    ensures worker_dispatch_rule(target, received, dispatch),
))]
pub fn worker_dispatch<T, E>(
    target: WorkerTarget,
    received: Result<Result<Option<T>, ()>, E>,
) -> WorkerDispatch<T> {
    let runtime = matches!(target, WorkerTarget::RuntimeRead);
    match worker_verification(received) {
        WorkerVerification::Verified(subject) => WorkerDispatch::Verified(subject, target),
        WorkerVerification::Forbidden => WorkerDispatch::Forbidden(if runtime {
            "runtime_switch_forbidden"
        } else {
            "worker_classifier_forbidden"
        }),
        WorkerVerification::Unavailable => WorkerDispatch::Unavailable(if runtime {
            "runtime_switch_unavailable"
        } else {
            "worker_classifier_unavailable"
        }),
    }
}

// Rule — The local worker credential budget admits at most 16 KiB of original token bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures worker_token_budget_rule(bytes@, allowed),
))]
pub fn worker_token_within_budget(bytes: &[u8]) -> bool {
    bytes.len() <= 16 * 1024
}

// Rule — Return the original middle segment only for a compact token with three nonempty segments.
#[cfg_attr(verus_keep_ghost, verus_spec(payload =>
    ensures worker_compact_payload_rule(parts@, payload),
))]
pub fn worker_compact_payload<'a>(parts: &[&'a str]) -> Option<&'a str> {
    if parts.len() != 3 || parts[0].is_empty() || parts[1].is_empty() || parts[2].is_empty() {
        None
    } else {
        Some(parts[1])
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkerClaims<'a> {
    pub service: Option<bool>,
    pub token_type: Option<&'a str>,
    /// The outer option indicates a non-null property; the inner value is its boolean projection.
    pub delegation: Option<Option<bool>>,
    pub restricted_claims: &'a [bool],
    pub subject: Option<&'a str>,
}

// Rule — Admit only the original subject of an unbound, undelegated service access claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures worker_claim_subject_rule(claims, result),
))]
pub fn worker_claim_subject<'a>(claims: &WorkerClaims<'a>) -> Option<&'a str> {
    if !matches!(claims.service, Some(true))
        || !matches!(claims.token_type, Some(tag) if tag == "access")
        || !matches!(claims.delegation, None | Some(Some(false)))
        || claims.restricted_claims.iter().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(present => ensures present == *value))]
            |value: &bool| -> bool { *value },
        )
    {
        return None;
    }
    let subject = claims.subject?;
    if subject.as_bytes().len() > 256 {
        return None;
    }
    let mut chars = subject.chars();
    let first = chars.next()?;
    let last = chars.next_back().unwrap_or(first);
    if first.is_whitespace() || last.is_whitespace() {
        return None;
    }
    Some(subject)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkerProviderAction {
    Discover,
    Verify,
    Unavailable,
}

// Rule — Discover only in provider mode and verify only after discovery shows an introspection endpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures worker_provider_action_rule(provider, discovery, action),
))]
pub fn worker_provider_action(
    provider: bool,
    discovery: Option<Option<&str>>,
) -> WorkerProviderAction {
    match (provider, discovery) {
        (true, None) => WorkerProviderAction::Discover,
        (true, Some(Some(_))) => WorkerProviderAction::Verify,
        _ => WorkerProviderAction::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerProviderError {
    Rejected,
    Unavailable,
}

// Rule — Keep the original provider success; only an explicit rejection counts as absent authority.
#[cfg_attr(verus_keep_ghost, verus_spec(observed =>
    ensures worker_provider_response_rule(received, observed),
))]
pub fn worker_provider_response<T>(received: Result<T, WorkerProviderError>) -> WorkerVerification<T> {
    match received {
        Ok(original) => WorkerVerification::Verified(original),
        Err(WorkerProviderError::Rejected) => WorkerVerification::Forbidden,
        Err(WorkerProviderError::Unavailable) => WorkerVerification::Unavailable,
    }
}

// Rule — Provider authority for a worker requires the exact asserted subject and a present access expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(bound =>
    ensures worker_provider_binding_rule(requested, observed, api_expiry, bound),
))]
pub fn worker_provider_binding<T>(requested: &str, observed: &str, api_expiry: Option<T>) -> bool {
    api_expiry.is_some() && observed == requested
}

// Rule — The configured runtime reader must name the exact requested subject.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures allowed == runtime_reader_subject_rule(bound, requested),
))]
pub fn runtime_reader_subject_matches(bound: &str, requested: &str) -> bool {
    bound == requested
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerAudience<'a> {
    Text(&'a str),
    List(&'a [Option<&'a str>]),
    Missing,
}

// Rule — Match a configured nonempty audience, rejecting any non-string member of an audience list.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures allowed == runtime_reader_audience_rule(audience, expected),
))]
pub fn runtime_reader_audience_matches(audience: WorkerAudience<'_>, expected: &str) -> bool {
    if expected.is_empty() {
        return false;
    }
    match audience {
        WorkerAudience::Text(aud) => aud == expected,
        WorkerAudience::List(audiences) => {
            audiences.iter().all(
                #[cfg_attr(verus_keep_ghost, verus_spec(present => ensures present == (audience is Some)))]
                |audience: &Option<&str>| -> bool { audience.is_some() },
            ) && audiences.iter().any(
                #[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures matches == (audience is Some
                    && audience->Some_0@ == expected@)))]
                |audience: &Option<&str>| -> bool {
                    match audience {
                        Some(value) => *value == expected,
                        None => false,
                    }
                },
            )
        }
        WorkerAudience::Missing => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CreationRefusalHeaders {
    pub evidence_name: &'static str,
    pub evidence_value: &'static str,
    pub cache_control: &'static str,
}

// Rule — On an enabled POST to a configured creation path, emit the supplied evidence header followed by no-store.
#[cfg_attr(verus_keep_ghost, verus_spec(headers => ensures creation_refusal_headers_rule(enabled, method, path, creation_paths, evidence_name, evidence_value, headers)))]
pub fn creation_refusal_headers(
    enabled: bool,
    method: &str,
    path: &str,
    creation_paths: &[&str],
    evidence_name: &'static str,
    evidence_value: &'static str,
) -> Option<CreationRefusalHeaders> {
    if enabled
        && method == "POST"
        && creation_paths.iter().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(matches: bool => ensures matches == (path@ =~= (*candidate)@)))]
            |candidate: &&str| *candidate == path,
        )
    {
        Some(CreationRefusalHeaders {
            evidence_name,
            evidence_value,
            cache_control: "no-store",
        })
    } else {
        None
    }
}
