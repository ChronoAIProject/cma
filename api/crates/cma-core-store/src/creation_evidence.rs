//! Pure decisions for retained creation outcome evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("creation_evidence_spec.rs");

use runtime_proofs::*;

mod runtime_proofs {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($step:tt)*) => {};
    }
    pub(super) use proof;
}

/// A persisted Sandbox ID uses the server namespace and a bounded ASCII suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures creation_sandbox_id(id, r)))]
pub fn valid_sandbox_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() < 5
        || bytes.len() > 68
        || bytes[0] != b's'
        || bytes[1] != b'b'
        || bytes[2] != b'x'
        || bytes[3] != b'_'
    {
        return false;
    }
    let mut index = 4;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes.len() >= 5, bytes.len() <= 68, bytes@ == id.spec_bytes(),
            sandbox_namespace(bytes@), 4 <= index <= bytes.len(),
            forall |i: int| 4 <= i < index ==> sandbox_id_character(#[trigger] bytes@[i]),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !((b'a'..=b'z').contains(&byte)
            || (b'A'..=b'Z').contains(&byte)
            || byte.is_ascii_digit()
            || byte == b'_'
            || byte == b'-')
        {
            proof! {
                let position = index as int;
                let input = id.spec_bytes();
                assert(4 <= position < input.len());
                assert(!sandbox_id_character(input[position]));
                assert(creation_sandbox_id(id, false)) by {
                    if !creation_sandbox_id(id, false) {
                        assert(sandbox_id_character(input[position]));
                    }
                }
            }
            return false;
        }
        index += 1;
    }
    true
}

/// A durable created row may publish the Sandbox ID. An Agent bootstrap
/// additionally needs its retained operation linkage.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures creation_publishable(id, sandbox_only, linked, r)))]
pub fn permits_created(id: &str, sandbox_only: bool, linked: bool) -> bool {
    valid_sandbox_id(id) && (sandbox_only || linked)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingEvidence {
    InProgress,
    RecoveryRequired,
    InvalidOperationStatus,
}

/// Interpret the linked Agent lifecycle status of a still-pending creation proof.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures creation_linked_pending(status, r)))]
pub fn linked_pending(status: &str) -> PendingEvidence {
    if status == "queued"
        || status == "running"
        || status == "ready"
        || status == "waiting_for_connection"
    {
        PendingEvidence::InProgress
    } else if status == "failed" {
        PendingEvidence::RecoveryRequired
    } else {
        PendingEvidence::InvalidOperationStatus
    }
}

/// An unlinked proof remains in progress only while its lease strictly covers the read time.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures creation_unlinked_pending(lease_until_ms, now_ms, r)))]
pub fn unlinked_pending(lease_until_ms: i64, now_ms: i64) -> bool {
    lease_until_ms > now_ms
}

/// A durable Creation outcome can only answer its own optional operation ID.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures creation_lookup_matches_record(claim, requested_operation, stored_operation, agrees)))]
pub fn lookup_matches_record(
    claim: Option<&str>,
    requested_operation: Option<&str>,
    stored_operation: Option<&str>,
) -> bool {
    claim.is_none() && requested_identifier_matches(requested_operation, stored_operation)
}

/// An omitted identifier does not restrict a lookup. A supplied identifier must match exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures creation_requested_identifier_matches(requested, stored, agrees)))]
pub fn requested_identifier_matches(requested: Option<&str>, stored: Option<&str>) -> bool {
    match (requested, stored) {
        (None, _) => true,
        (Some(requested), Some(stored)) => requested == stored,
        (Some(_), None) => false,
    }
}

/// A read without a durable record can consult coverage only for an unscoped lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures creation_lookup_allows_coverage(claim, requested_operation, allowed)))]
pub fn lookup_allows_coverage(claim: Option<&str>, requested_operation: Option<&str>) -> bool {
    claim.is_none() && requested_operation.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedCreationOrigin<'a> {
    pub sandbox_id: &'a str,
    pub owner: &'a str,
    pub kind: &'a str,
    pub operation: &'a str,
}

/// Publish only the Sandbox whose retained lifecycle origin belongs to this lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_legacy_origin(owner, operation, origin, saved_sandbox_id, result)))]
pub fn legacy_creation_sandbox<'a>(
    owner: &str,
    operation: &str,
    origin: RetainedCreationOrigin<'a>,
    saved_sandbox_id: Option<&str>,
) -> Option<&'a str> {
    if !valid_sandbox_id(origin.sandbox_id)
        || origin.owner != owner
        || origin.kind != "lifecycle"
        || origin.operation != operation
    {
        return None;
    }
    match saved_sandbox_id {
        Some(saved) if saved != origin.sandbox_id => None,
        _ => Some(origin.sandbox_id),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const SECONDS_PER_DAY: u64 = 86_400;

/// Apply the retained Account watermark before relying on Creation day coverage.
#[cfg_attr(verus_keep_ghost, verus_spec(covered =>
    requires (status matches Some(value) && value@ == "completed"@)
        ==> request_seconds.requires(()),
    ensures creation_owner_day_coverage(day, status, request_seconds, covered)
))]
pub fn retained_owner_day_coverage(
    day: i64,
    status: Option<&str>,
    request_seconds: impl FnOnce() -> Option<u64>,
) -> Option<bool> {
    if status? != "completed" {
        return Some(false);
    }
    let request_day = request_seconds()? / SECONDS_PER_DAY;
    Some(day > request_day as i64)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_LEGACY_RECEIPT_BYTES: i64 = 65_536;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedReceipt<'a> {
    Absent,
    Generic(&'a [u8]),
    Invalid,
}

/// Return the exact retained bytes only when they fit the existing decode limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_legacy_receipt(observed, result)))]
pub fn legacy_receipt_bytes(observed: RetainedReceipt<'_>) -> Option<Option<&[u8]>> {
    match observed {
        RetainedReceipt::Absent => Some(None),
        RetainedReceipt::Generic(bytes) if bytes.len() <= MAX_LEGACY_RECEIPT_BYTES as usize => {
            Some(Some(bytes))
        }
        _ => None,
    }
}

/// Confirm the projected claim may be read after checking its retained expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_legacy_claim_visible(expired, outcome, retained, result)))]
pub fn legacy_claim_visible(
    expired: Option<bool>,
    outcome: Option<&str>,
    retained: Option<bool>,
) -> Option<bool> {
    if expired? {
        return Some(false);
    }
    let outcome = outcome?;
    if outcome == "null" || outcome == "missing" || (outcome == "binData" && retained == Some(true))
    {
        Some(true)
    } else {
        None
    }
}

/// A retained lifecycle operation can prove a new Sandbox only without an existing target.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures creation_has_no_existing_target(sandbox_target, workspace_target, allowed)))]
pub fn has_no_existing_target(sandbox_target: bool, workspace_target: bool) -> bool {
    !sandbox_target && !workspace_target
}

/// A missing origin can be in progress only without a saved Sandbox and with a live status.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires saved_sandbox.is_none() ==> status.requires(()),
    ensures creation_legacy_absence(saved_sandbox, status, result)
))]
pub fn legacy_origin_absence<'a>(
    saved_sandbox: Option<&str>,
    status: impl FnOnce() -> Option<&'a str>,
) -> Option<bool> {
    if saved_sandbox.is_some() {
        return Some(false);
    }
    Some(matches!(
        linked_pending(status()?),
        PendingEvidence::InProgress
    ))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LegacyWireEnvelope<T> {
    Missing,
    Malformed,
    Present(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LegacyWireEvidence {
    Exact,
    Unavailable,
    Malformed,
    Conflict,
}

/// A retained wire envelope proves the original request only when both values match exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires match envelope {
        LegacyWireEnvelope::Present(stored) if uses_wire => read_fields.requires((stored,)),
        _ => true,
    },
    ensures creation_legacy_wire(envelope, uses_wire, deployment, digest, read_fields, result)
))]
pub fn legacy_wire_evidence<'a, T>(
    envelope: LegacyWireEnvelope<T>,
    uses_wire: bool,
    deployment: &str,
    digest: &str,
    read_fields: impl FnOnce(T) -> (Option<&'a str>, Option<&'a str>),
) -> LegacyWireEvidence {
    let stored = match envelope {
        LegacyWireEnvelope::Malformed => return LegacyWireEvidence::Malformed,
        LegacyWireEnvelope::Present(stored) if uses_wire => stored,
        _ => return LegacyWireEvidence::Unavailable,
    };
    let (stored_deployment, stored_digest) = read_fields(stored);
    match stored_deployment {
        None => LegacyWireEvidence::Malformed,
        Some(stored_deployment) if stored_deployment != deployment => LegacyWireEvidence::Conflict,
        Some(_) => match stored_digest {
            None => LegacyWireEvidence::Malformed,
            Some(stored_digest) if stored_digest == digest => LegacyWireEvidence::Exact,
            Some(_) => LegacyWireEvidence::Conflict,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LegacyClaimLookup<'a> {
    pub compound_id: &'static str,
    pub subject: (&'static str, &'a str),
    pub operation: (&'static str, &'static str),
    pub key: (&'static str, &'a str),
}

/// Use the exact historical Sandbox creation namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures creation_legacy_claim_lookup(owner, key, plan)))]
pub fn legacy_claim_lookup<'a>(owner: &'a str, key: &'a str) -> LegacyClaimLookup<'a> {
    LegacyClaimLookup {
        compound_id: "_id",
        subject: ("subject", owner),
        operation: ("operation", "sandbox:create"),
        key: ("key", key),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LegacyBootstrapLookup<'a> {
    pub owner: (&'static str, &'a str),
    pub key: (&'static str, &'a str),
}

/// A legacy bootstrap row is bound to the original owner and request key.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures creation_legacy_bootstrap_lookup(owner, key, plan)))]
pub fn legacy_bootstrap_lookup<'a>(owner: &'a str, key: &'a str) -> LegacyBootstrapLookup<'a> {
    LegacyBootstrapLookup {
        owner: ("owner", owner),
        key: ("key", key),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LegacyOriginLookup<'a> {
    pub owner: (&'static str, &'a str),
    pub kind: (&'static str, &'static str),
    pub operation: (&'static str, &'a str),
    pub projection: [&'static str; 4],
    pub include: i32,
}

/// Read only the exact owner and lifecycle operation with the retained origin evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures creation_legacy_origin_lookup(owner, operation, plan)))]
pub fn legacy_origin_lookup<'a>(owner: &'a str, operation: &'a str) -> LegacyOriginLookup<'a> {
    LegacyOriginLookup {
        owner: ("owner", owner),
        kind: ("origin_type", "lifecycle"),
        operation: ("origin_operation_id", operation),
        projection: [
            "_id",
            "document_schema_version",
            "record.owner",
            "record.origin",
        ],
        include: 1,
    }
}
