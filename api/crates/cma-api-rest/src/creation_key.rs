//! Wire grammar for covered creation keys.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("creation_key_spec.rs");

use crate::lower_hex_bytes;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CreationKeyFields<'a> {
    pub epoch: &'a [u8],
    pub day: &'a [u8],
    pub day_number: u32,
    pub nonce: &'a [u8],
    pub binding: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_key_rule(key@, result)))]
pub fn parse_creation_key(key: &[u8]) -> Option<CreationKeyFields<'_>> {
    if key.len() < 137
        || key.len() > 146
        || key[0] != b'c'
        || key[1] != b'm'
        || key[2] != b'a'
        || key[3] != b'1'
        || key[4] != b'.'
    {
        return None;
    }
    let day_end = key.len() - 98;
    if key[37] != b'.' || key[day_end] != b'.' || key[day_end + 33] != b'.' {
        return None;
    }
    let epoch = &key[5..37];
    let day = &key[38..day_end];
    let nonce = &key[day_end + 1..day_end + 33];
    let binding = &key[day_end + 34..key.len()];
    if !lower_hex_bytes(epoch, 32) || !lower_hex_bytes(nonce, 32) || !lower_hex_bytes(binding, 64) {
        return None;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        vstd::assert_seqs_equal!(key@.take(5) == seq![b'c', b'm', b'a', b'1', b'.']);
        assert(epoch@ == key@.subrange(5, 37));
        assert(day@ == key@.subrange(38, day_end as int));
        assert(nonce@ == key@.subrange(day_end as int + 1, day_end as int + 33));
        assert(binding@ == key@.subrange(day_end as int + 34, key.len() as int));
    }
    let day_number = parse_creation_day(day)?;
    Some(CreationKeyFields {
        epoch,
        day,
        day_number,
        nonce,
        binding,
    })
}

/// A covered key has the v1 wire shape. Its binding is checked separately.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures is_covered_creation_key_rule(key, result)))]
pub fn is_covered_key(key: &str) -> bool {
    parse_creation_key(key.as_bytes()).is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures canonical_day_rule(day@, result)))]
pub fn parse_creation_day(day: &[u8]) -> Option<u32> {
    if day.is_empty() || day.len() > 10 || (day.len() > 1 && day[0] == b'0') {
        return None;
    }
    let mut end = 0;
    let mut value = 0u64;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_with_fuel(decimal_day_value, 2); }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant end <= day.len(),
            0 < day.len() <= 10,
            day.len() == 1 || day@[0] != b'0',
            value as int == decimal_day_value(day@.take(end as int)),
            value < day_places(end as nat),
            forall|i: int| 0 <= i < end ==> b'0' <= #[trigger] day@[i] <= b'9',
        decreases day.len() - end
    ))]
    while end < day.len() {
        let digit = day[end];
        if !digit.is_ascii_digit() {
            return None;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn day_places_bound(places: nat)
                requires places <= 10,
                ensures day_places(places) <= 10_000_000_000,
            {
                reveal_with_fuel(day_places, 12);
            }

            day_places_bound(end as nat);
            let next = day@.take(end as int + 1);
            vstd::assert_seqs_equal!(next.drop_last() == day@.take(end as int));
            assert(next.last() == day@[end as int]);
            reveal_with_fuel(decimal_day_value, 2);
            reveal_with_fuel(day_places, 2);
        }
        value = value * 10 + (digit - b'0') as u64;
        end += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { vstd::assert_seqs_equal!(day@.take(end as int) == day@); }
    if value > u32::MAX as u64 {
        return None;
    }
    Some(value as u32)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentityError {
    Invalid,
    Mismatch,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IdentityFields<'a, Owner, Operation, Algorithm> {
    pub owner: &'a Owner,
    pub deployment: &'a [u8],
    pub operation: Operation,
    pub key: &'a str,
    pub algorithm: Algorithm,
    pub wire_digest: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LookupFacts<'a, 'expected> {
    pub version: u8,
    pub method: &'a str,
    pub path: &'a str,
    pub deployment: &'a [u8],
    pub expected_deployment: &'expected [u8],
    pub wire_digest: &'a [u8],
    pub key: &'a str,
    pub claim_id: Option<&'a [u8]>,
    pub operation_id: Option<&'a [u8]>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lookup_operation_rule(
    facts, owner, algorithm, sandbox, bootstrap, result
)))]
pub fn lookup_operation<'a, Owner, Operation: Copy, Algorithm>(
    facts: LookupFacts<'a, '_>,
    owner: &'a Owner,
    algorithm: Algorithm,
    sandbox: Operation,
    bootstrap: Operation,
) -> Result<IdentityFields<'a, Owner, Operation, Algorithm>, IdentityError> {
    let operation = if facts.path == "/api/v1/sandboxes" && facts.operation_id.is_none() {
        sandbox
    } else if facts.path == "/api/v1/agents" && facts.claim_id.is_none() {
        bootstrap
    } else {
        return Err(IdentityError::Invalid);
    };
    if facts.version != 1
        || facts.method != "POST"
        || !lower_hex_bytes(facts.deployment, 64)
        || !lower_hex_bytes(facts.wire_digest, 64)
        || !cma_types::operation::valid_idempotency_key(facts.key.as_bytes())
    {
        return Err(IdentityError::Invalid);
    }
    if let Some(id) = facts.claim_id {
        if !lower_hex_bytes(id, 32) {
            return Err(IdentityError::Invalid);
        }
    }
    if let Some(id) = facts.operation_id {
        if !lower_hex_bytes(id, 32) {
            return Err(IdentityError::Invalid);
        }
    }
    if !crate::entity_tag_equal(facts.deployment, facts.expected_deployment) {
        return Err(IdentityError::Mismatch);
    }
    Ok(IdentityFields {
        owner,
        deployment: facts.deployment,
        operation,
        key: facts.key,
        algorithm,
        wire_digest: facts.wire_digest,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct KeyPeriod<'a> {
    pub epoch: &'a str,
    pub day: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CoveredKey<'a> {
    pub epoch: &'a str,
    pub day: &'a str,
    pub day_number: u32,
    pub nonce: &'a str,
    pub binding: &'a str,
}

/// An ordinary key has no period. A covered key must bind this exact request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_period_rule(
    covered, nyxid_wire, expected, result
)))]
pub fn creation_period<'a>(
    covered: Option<CoveredKey<'a>>,
    nyxid_wire: bool,
    expected: &str,
) -> Result<Option<KeyPeriod<'a>>, IdentityError> {
    let Some(key) = covered else {
        return Ok(None);
    };
    if !crate::creation_binding_valid(nyxid_wire, key.binding, expected) {
        return Err(IdentityError::Mismatch);
    }
    Ok(Some(KeyPeriod {
        epoch: key.epoch,
        day: i64::from(key.day_number),
    }))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootstrapProofAction {
    Continue,
    CheckAdmittedPayload,
    RejectInvalid,
}

/// Only a binding mismatch can ask whether the caller previously admitted a different payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bootstrap_proof_action_rule(period, result)))]
pub fn bootstrap_proof_action(
    period: Result<Option<KeyPeriod<'_>>, IdentityError>,
) -> BootstrapProofAction {
    match period {
        Ok(_) => BootstrapProofAction::Continue,
        Err(IdentityError::Mismatch) => BootstrapProofAction::CheckAdmittedPayload,
        Err(IdentityError::Invalid) => BootstrapProofAction::RejectInvalid,
    }
}

/// A known different payload is unprocessable. A missing match is a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bootstrap_proof_status_rule(admitted_mismatch, result)))]
pub fn bootstrap_proof_status(admitted_mismatch: bool) -> u16 {
    if admitted_mismatch {
        // RFC 9110 §15.5.21: 422 Unprocessable Content.
        422
    } else {
        // RFC 9110 §15.5.10: 409 Conflict.
        409
    }
}

/// HTTP status of a rejected creation identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_identity_http_status_rule(error, result)))]
pub fn creation_identity_http_status(error: IdentityError) -> u16 {
    match error {
        IdentityError::Invalid => 400,
        IdentityError::Mismatch => 409,
    }
}

/// Stable code and detail for the original HTTP refusal status.
/// The status values follow RFC 9110 §15.5.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_problem_metadata_rule(status, result)))]
pub fn creation_problem_metadata(status: u16) -> (&'static str, &'static str) {
    match status {
        400 => (
            "invalid_creation_identity",
            "The creation identity is invalid.",
        ),
        401 => (
            "not_authenticated",
            "A verified owner identity is required.",
        ),
        403 => (
            "permission_denied",
            "This caller cannot inspect creation evidence.",
        ),
        409 => (
            "creation_identity_conflict",
            "This creation identity cannot be used.",
        ),
        422 => (
            "idempotency_key_reused",
            "The idempotency key was already used for a different creation request.",
        ),
        _ => (
            "creation_outcome_unavailable",
            "Creation evidence is temporarily unavailable.",
        ),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreationLookupRefusal {
    Unauthenticated,
    Malformed,
}

/// Authenticate before disclosing a decoder refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_lookup_intake_rule(authority, decoded, result)))]
pub fn creation_lookup_intake<A, Q, E>(
    authority: Option<A>,
    decoded: Result<Q, E>,
) -> Result<(A, Q), CreationLookupRefusal> {
    match (authority, decoded) {
        (None, _) => Err(CreationLookupRefusal::Unauthenticated),
        (Some(_), Err(_)) => Err(CreationLookupRefusal::Malformed),
        (Some(authority), Ok(query)) => Ok((authority, query)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_LOOKUP_BYTES: usize = 2048;

/// The encoded reply has the same size cap as the request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_lookup_body_rule(body@, result)))]
pub fn creation_lookup_body_fits(body: &[u8]) -> bool {
    body.len() <= MAX_LOOKUP_BYTES
}

/// A completed lookup retains its exact value or refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_lookup_deadline_rule(timed, unavailable, result)))]
pub fn creation_lookup_deadline<T, E, X>(
    timed: Result<Result<T, E>, X>,
    unavailable: E,
) -> Result<T, E> {
    match timed {
        Ok(completed) => completed,
        Err(_) => Err(unavailable),
    }
}

/// The backend's original acquired, existing, or closed creation receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreationBegin<F> {
    Acquired(F),
    Existing {
        operation_id: Option<String>,
        cached_response: Option<Vec<u8>>,
    },
    Closed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreationSubmissionReceipt<F> {
    Acquired(F),
    LinkedAgent(String),
    CachedSandbox(Vec<u8>),
    Conflict,
}

/// Keep the inputs for an enabled submission, with the original absence precedence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_submission_inputs_rule(backend, key, digest, result)))]
pub fn creation_submission_inputs<B, K, D>(
    backend: Option<B>,
    key: Option<K>,
    digest: Option<D>,
) -> Result<Option<(B, K, D)>, ()> {
    let (Some(backend), Some(key)) = (backend, key) else {
        return Ok(None);
    };
    let Some(digest) = digest else {
        return Err(());
    };
    Ok(Some((backend, key, digest)))
}

/// Replay only the receipt field that matches the caller's creation operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_submission_receipt_rule(operation_path, receipt, result)))]
pub fn creation_submission_receipt<F>(
    operation_path: &str,
    receipt: CreationBegin<F>,
) -> CreationSubmissionReceipt<F> {
    use CreationBegin::{Acquired, Closed, Existing};
    match receipt {
        Acquired(fence) => CreationSubmissionReceipt::Acquired(fence),
        Existing { operation_id: Some(id), .. } if operation_path == "/api/v1/agents" => {
            CreationSubmissionReceipt::LinkedAgent(id)
        }
        Existing { cached_response: Some(bytes), .. } if operation_path == "/api/v1/sandboxes" => {
            CreationSubmissionReceipt::CachedSandbox(bytes)
        }
        Existing { .. } | Closed => CreationSubmissionReceipt::Conflict,
    }
}

/// Accept an exact byte length of lowercase hexadecimal text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_lower_hex_rule(value, length, result)))]
pub fn lower_hex(value: &str, length: usize) -> bool {
    lower_hex_bytes(value.as_bytes(), length)
}

/// Ordered wire fields that bind a creation lookup to its original request identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_identity_fields_rule(owner, deployment, path, key, algorithm, wire_digest, result@)))]
pub fn creation_identity_fields<'a>(
    owner: &'a str,
    deployment: &'a str,
    path: &'a str,
    key: &'a str,
    algorithm: &'a str,
    wire_digest: &'a str,
) -> [&'a str; 8] {
    [
        "cma-creation-identity-v1",
        owner,
        deployment,
        "POST",
        path,
        key,
        algorithm,
        wire_digest,
    ]
}

/// The receipt and request data handed back to the creation caller.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone)]
pub struct CreationSubmission<F> {
    pub deployment: String,
    pub wire_digest: String,
    pub fence: Option<F>,
    pub replay_operation_id: Option<String>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_submission_fields_rule(
    deployment, digest, fence, operation_id, result
)))]
pub fn creation_submission_fields<F>(
    deployment: String,
    digest: String,
    fence: Option<F>,
    operation_id: Option<String>,
) -> CreationSubmission<F> {
    CreationSubmission {
        deployment,
        wire_digest: digest,
        fence,
        replay_operation_id: operation_id,
    }
}
