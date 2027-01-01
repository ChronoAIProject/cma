//! Select the evidence a stored outbox row may carry into dispatch.

use cma_types::CompensationDebtKind;

use crate::credential_material_rules::{retirement_authority_matches, RetirementVersion};
use crate::outbox_claim_metadata::ClaimMetadata;
use crate::outbox_rules::AttemptError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_candidate_rules_spec.rs");

// Rule — Decode a payload only after the original claim and stored identity qualify, retaining the exact optional origin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures candidate_origin_rule(claim, identity, result)))]
pub fn candidate_origin<O, E>(
    claim: ClaimMetadata,
    identity: Result<Option<O>, E>,
) -> Result<Option<O>, AttemptError> {
    match identity {
        Ok(origin) if claim.valid => Ok(origin),
        _ => Err(AttemptError::InvalidEnvelope),
    }
}

// Rule — Preserve the exact decoded payload or classify its decoding failure as an invalid payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures candidate_payload_rule(decoded, result)))]
pub fn candidate_payload<P, E>(decoded: Result<P, E>) -> Result<P, AttemptError> {
    match decoded {
        Ok(value) => Ok(value),
        Err(_) => Err(AttemptError::InvalidPayload),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateLastError<'a> {
    Missing,
    String(&'a str),
    Other,
}

// Rule — Only the reauthorization tag parks a debt. Credential debts reject malformed values and unknown tags.
#[cfg_attr(verus_keep_ghost, verus_spec(parked => ensures candidate_parked_rule(kind, observed, parked)))]
pub fn candidate_parked(
    kind: CompensationDebtKind,
    observed: CandidateLastError<'_>,
) -> Option<bool> {
    use AttemptError::*;

    let credential = matches!(kind, CompensationDebtKind::CredentialRevoke);
    match observed {
        CandidateLastError::Missing => Some(false),
        CandidateLastError::Other => {
            if credential {
                None
            } else {
                Some(false)
            }
        }
        CandidateLastError::String(value) => {
            if value == ReauthorizationRequired.as_str() {
                Some(true)
            } else if !credential
                || value == Unavailable.as_str()
                || value == AuthorityMismatch.as_str()
                || value == ProofUnavailable.as_str()
                || value == InvalidPayload.as_str()
                || value == InvalidEnvelope.as_str()
                || value == CounterExhausted.as_str()
            {
                Some(false)
            } else {
                None
            }
        }
    }
}

// Rule — Retain both exact decoded custody components and the parked flag only when every input qualifies.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures candidate_authority_rule(admission, authority, parked, result)))]
pub fn candidate_authority<A, C, EA, EC>(
    admission: Result<Option<A>, EA>,
    authority: Result<Option<C>, EC>,
    parked: Option<bool>,
) -> Result<(Option<A>, Option<C>, bool), AttemptError> {
    match (admission, authority, parked) {
        (Ok(admission), Ok(authority), Some(parked)) => Ok((admission, authority, parked)),
        _ => Err(AttemptError::InvalidEnvelope),
    }
}

// Rule — A stored candidate's signed shard must be exactly representable as a u16.
#[cfg_attr(verus_keep_ghost, verus_spec(shard => ensures candidate_shard_rule(stored, shard)))]
pub fn candidate_shard(stored: i64) -> Option<u16> {
    if stored >= 0 && stored <= i64::from(u16::MAX) {
        Some(stored as u16)
    } else {
        None
    }
}

// Rule — Keep every present effect field, in schema order, with its actual stored value.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures candidate_effect_fields_rule(observed, selected)))]
pub fn candidate_effect_fields<'a, T>(
    observed: &[(&'static str, Option<&'a T>)],
) -> Vec<(&'static str, &'a T)> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= observed.len(), selected@ == candidate_effect_prefix(observed@, index as int),
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        let (field, value) = observed[index];
        if let Some(value) = value {
            selected.push((field, value));
        }
        index += 1;
    }
    selected
}

// Rule — Return the original first sealed version only when every target carries that exact version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures candidate_sealed_grant_rule(grants, result)))]
pub fn candidate_sealed_grant(grants: &[Option<RetirementVersion>]) -> Option<RetirementVersion> {
    let Some(Some(first)) = grants.first() else {
        return None;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        grants.len() > 0, grants@[0] == Some(*first), index <= grants.len(),
        forall|i: int| 0 <= i < index ==> candidate_grant_agrees(#[trigger] grants@[i], *first),
        decreases grants.len() - index,
    ))]
    while index < grants.len() {
        let Some(version) = grants[index] else {
            return None;
        };
        if !retirement_authority_matches(*first, version, None) {
            return None;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(candidate_grant_agrees(grants@[index as int], *first));
        }
        index += 1;
    }
    Some(*first)
}
