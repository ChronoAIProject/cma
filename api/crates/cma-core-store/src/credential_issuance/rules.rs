//! Which stored issuance may be trusted, and when an old mint may have been sent.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use super::IssuanceState;
use crate::DOCUMENT_SCHEMA_VERSION;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What identifies the request of a stored issuance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssuanceEvidence {
    /// Whether the provider identity and the request digest are well formed.
    Prepared {
        provider: bool,
        request: bool,
    },
    LegacyUnobserved,
}

/// The checked fields of a stored issuance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct IssuanceRecord {
    pub operation_valid: bool,
    pub generation: u64,
    pub holder_named: bool,
    pub fence: u64,
    pub evidence: IssuanceEvidence,
    pub state: IssuanceState,
    pub granted_at_ms: Option<u64>,
    pub created_valid: bool,
    pub next_check_valid: bool,
}

// Rule — A usable issuance names its request, its holder and its times. An unobserved one stays unknown and carries no owner authority.
#[cfg_attr(verus_keep_ghost, verus_spec(usable =>
    ensures credential_issuance_record_rule(record, usable)
))]
pub fn credential_issuance_usable(record: IssuanceRecord) -> bool {
    let identified = match record.evidence {
        IssuanceEvidence::Prepared { provider, request } => provider && request,
        IssuanceEvidence::LegacyUnobserved => {
            matches!(record.state, IssuanceState::Unknown) && record.granted_at_ms.is_none()
        }
    };
    let granted = match record.granted_at_ms {
        Some(granted_at_ms) => granted_at_ms != 0,
        None => true,
    };
    record.operation_valid
        && record.generation != 0
        && record.holder_named
        && record.fence != 0
        && identified
        && granted
        && record.created_valid
        && record.next_check_valid
}

// Rule — A stored row has the known schema and is kept under its own Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures credential_issuance_row_rule(schema, id, sandbox, matches)
))]
pub fn credential_issuance_row_matches(
    schema: Option<i64>,
    id: Option<&str>,
    sandbox: &str,
) -> bool {
    let known = match schema {
        Some(schema) => schema == DOCUMENT_SCHEMA_VERSION,
        None => false,
    };
    let own = match id {
        Some(id) => id == sandbox,
        None => false,
    };
    known && own
}

/// What a read of the issuance of one Sandbox means.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssuancePresence {
    Stored,
    /// Read whether the Sandbox was ever marked for an issuance.
    CheckMarker,
    NeverIssued,
    /// The Sandbox was marked, but its issuance is gone.
    Lost,
}

// Rule — A missing issuance means that none was made only while its Sandbox has no marker.
#[cfg_attr(verus_keep_ghost, verus_spec(presence =>
    ensures credential_issuance_presence_rule(stored, marked, presence)
))]
pub fn credential_issuance_presence(stored: bool, marked: Option<bool>) -> IssuancePresence {
    if stored {
        return IssuancePresence::Stored;
    }
    match marked {
        None => IssuancePresence::CheckMarker,
        Some(false) => IssuancePresence::NeverIssued,
        Some(true) => IssuancePresence::Lost,
    }
}

// Rule — A retirement receipt belongs to an unresolved issuance with a recorded request that it matches.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures credential_issuance_receipt_rule(state, request_matches, accepted)
))]
pub fn credential_issuance_receipt_accepted(
    state: IssuanceState,
    request_matches: Option<bool>,
) -> bool {
    let matched = match request_matches {
        Some(matched) => matched,
        None => false,
    };
    matches!(state, IssuanceState::Unknown) && matched
}

/// The work of a Sandbox before and after it got the authority protocol.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct LegacyIssuancePromotion {
    pub had_protocol: bool,
    pub has_protocol: bool,
    pub leased: bool,
    pub attempts: u32,
    pub managed: bool,
}

// Rule — Only the promotion of old, started work with a managed credential can hide a sent mint.
#[cfg_attr(verus_keep_ghost, verus_spec(promoted =>
    ensures legacy_issuance_promotion_rule(work, promoted)
))]
pub fn legacy_issuance_promoted(work: LegacyIssuancePromotion) -> bool {
    !work.had_protocol && work.has_protocol && (work.leased || work.attempts != 0) && work.managed
}

// Rule — Two records belong together only with the same Sandbox and the same owner.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures legacy_issuance_lineage_rule(sandbox, owner, other_sandbox, other_owner, same)
))]
pub fn legacy_issuance_same_lineage(
    sandbox: &str,
    owner: &str,
    other_sandbox: &str,
    other_owner: &str,
) -> bool {
    sandbox == other_sandbox && owner == other_owner
}

// Rule — An old mint step may have been sent. A lifecycle step may have sent one only while it delivered a credential the Sandbox needs.
#[cfg_attr(verus_keep_ghost, verus_spec(possible =>
    ensures legacy_issuance_mint_rule(step, purpose, phase, needs_credential, possible)
))]
pub fn legacy_issuance_may_have_minted(
    step: Option<&str>,
    purpose: Option<&str>,
    phase: Option<&str>,
    needs_credential: bool,
) -> bool {
    let Some(step) = step else {
        return false;
    };
    if step == "mint_initial_credential" || step == "mint_rotated_credential" {
        return true;
    }
    let renews = match purpose {
        Some(purpose) => purpose == "revive" || purpose == "image_rotation",
        None => false,
    };
    let delivers = match phase {
        Some(phase) => phase == "credential_delivery",
        None => false,
    };
    step == "run_lifecycle_operation" && needs_credential && renews && delivers
}

// Rule — The marker must be set on exactly one Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(marked =>
    ensures legacy_issuance_marker_rule(matched, marked)
))]
pub fn legacy_issuance_marked(matched: u64) -> bool {
    matched == 1
}
