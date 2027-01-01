//! Decide which stored retirement debt may pay an exact Mint.

use cma_types::{CompensationDebtKind, OutboxStatus};

use crate::outbox_finality_rules::debt_reference_retirement;
use crate::outbox_settlement_rules::migrated_mint_payable;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_payable_mint_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ReferenceResource<'a> {
    Sandbox(&'a str),
    Workspace(&'a str),
    Agent(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReferenceOrigin<'a> {
    pub resource: ReferenceResource<'a>,
    pub op_id: &'a str,
    pub op_fence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PayablePhase {
    Pending,
    Settled,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub struct MintCoordinates<T> {
    pub operation: T,
    pub provider: T,
    pub digest: T,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum PayablePayload {
    Targets(Vec<Option<MintCoordinates<String>>>),
    Historical {
        mint: Option<MintCoordinates<String>>,
        keys: usize,
        unobserved: bool,
    },
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum PayableRequest<'a> {
    Mint(MintCoordinates<&'a str>),
    Key,
}

// Rule — Only an actual Mint request may proceed, with all original coordinates.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures payable_request_rule(request, result)))]
pub fn payable_request(request: PayableRequest<'_>) -> Option<MintCoordinates<&str>> {
    match request {
        PayableRequest::Mint(mint) => Some(mint),
        PayableRequest::Key => None,
    }
}

// Rule — Only a credential debt may pay a Mint.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures payable_kind_rule(kind, allowed)))]
pub fn payable_kind(kind: CompensationDebtKind) -> bool {
    matches!(kind, CompensationDebtKind::CredentialRevoke)
}

// Rule — The stored owner and Sandbox each match their corresponding retirement field.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures payable_scope_field_rule(stored, expected, matches)))]
pub fn payable_scope_field(stored: &str, expected: &str) -> bool {
    stored == expected
}

// Rule — Same-resource references must come from an earlier admission or the exact retirement admission.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures payable_reference_origin_rule(stored, retirement, matches)))]
pub fn payable_reference_origin(
    stored: Option<ReferenceOrigin<'_>>,
    retirement: ReferenceOrigin<'_>,
) -> bool {
    let Some(stored) = stored else {
        return true;
    };
    let same_resource = match (stored.resource, retirement.resource) {
        (ReferenceResource::Sandbox(a), ReferenceResource::Sandbox(b))
        | (ReferenceResource::Workspace(a), ReferenceResource::Workspace(b))
        | (ReferenceResource::Agent(a), ReferenceResource::Agent(b)) => a == b,
        _ => false,
    };
    !same_resource
        || debt_reference_retirement(
            stored.op_fence,
            retirement.op_fence,
            stored.op_id == retirement.op_id,
        )
}

// Rule — Only settled and pending debts may enter their original phase validators.
#[cfg_attr(verus_keep_ghost, verus_spec(phase => ensures payable_phase_rule(status, phase)))]
pub fn payable_phase(status: OutboxStatus) -> PayablePhase {
    match status {
        OutboxStatus::Pending => PayablePhase::Pending,
        OutboxStatus::Settled => PayablePhase::Settled,
        OutboxStatus::GuardPending | OutboxStatus::DeadLetter => PayablePhase::Refused,
    }
}

// Rule — A decoded payload pays only an exact canonical Mint or an exact dispatchable historical Mint.
#[cfg_attr(verus_keep_ghost, verus_spec(payable => ensures payable_payload_rule(payload, requested, payable)))]
pub fn payable_payload(payload: PayablePayload, requested: &MintCoordinates<&str>) -> bool {
    let historical;
    let canonical;
    let targets: &[Option<MintCoordinates<String>>] = match payload {
        PayablePayload::Targets(targets) => {
            canonical = targets;
            canonical.as_slice()
        }
        PayablePayload::Historical {
            mint,
            keys,
            unobserved,
        } => {
            if !migrated_mint_payable(true, keys, unobserved) {
                return false;
            }
            historical = [mint];
            &historical
        }
        PayablePayload::Other => return false,
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= targets.len(),
        targets@ == payable_target_roster(payload),
        payable_roster_allowed(payload),
        forall|i: int| 0 <= i < index ==> !payable_target_matches(#[trigger] targets@[i], *requested),
        decreases targets.len() - index,
    ))]
    while index < targets.len() {
        if let Some(stored) = &targets[index] {
            if stored.operation.as_str() == requested.operation
                && stored.provider.as_str() == requested.provider
                && stored.digest.as_str() == requested.digest
            {
                return true;
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(!payable_target_matches(targets@[index as int], *requested));
        }
        index += 1;
    }
    false
}
