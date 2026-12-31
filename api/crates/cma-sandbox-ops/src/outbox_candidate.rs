//! Assemble the stored debt evidence required by outbox dispatch and settlement.

use cma_types::{CompensationDebtKind, SubjectId};

use crate::outbox_candidate_rules::{
    candidate_authority, candidate_effect_fields, candidate_origin, candidate_parked,
    candidate_payload, candidate_shard, CandidateLastError,
};
use crate::outbox_claim_metadata::ClaimMetadata;
use crate::outbox_debt_rules::outbox_mint_anchor;
use crate::outbox_rules::AttemptError;

pub const CREDENTIAL_ISSUANCE_AUTHORITY: &str = "credential_issuance_authority";
pub const RETIREMENT_CREDENTIAL_SUPPLEMENT: &str = "retirement_credential_supplement";
pub const CANDIDATE_LINEAGE_FIELDS: [&str; 2] = [
    CREDENTIAL_ISSUANCE_AUTHORITY,
    RETIREMENT_CREDENTIAL_SUPPLEMENT,
];

pub const CANDIDATE_EFFECT_FIELDS: &[&str] = &[
    "debt_key",
    "kind",
    "sandbox_id",
    "owner_id",
    "shard_id",
    "resource_kind",
    "resource_id",
    "op_id",
    "op_fence",
    "payload",
    "guard_resolution",
    "prepared",
    "source_guard",
    "retirement_successor",
    "settlement",
    "attempts",
    CANDIDATE_LINEAGE_FIELDS[0],
    CANDIDATE_LINEAGE_FIELDS[1],
];

pub trait StoredCandidatePort {
    type Error;
    type Raw: Clone;
    type Origin;
    type Payload;
    type Admission;
    type Authority;
    type Grant;

    fn kind(&self) -> Result<CompensationDebtKind, Self::Error>;
    fn raw(&self, field: &'static str) -> Option<&Self::Raw>;
    fn claim(&self) -> ClaimMetadata;
    fn origin(&self) -> Result<Option<Self::Origin>, Self::Error>;
    fn decode_payload(
        &self,
        kind: CompensationDebtKind,
        origin: Option<&Self::Origin>,
    ) -> Result<Self::Payload, Self::Error>;
    fn last_error(&self) -> CandidateLastError<'_>;
    fn admission(&self) -> Result<Option<Self::Admission>, Self::Error>;
    fn authority(&self) -> Result<Option<Self::Authority>, Self::Error>;
    fn debt_key(&self) -> Result<&str, Self::Error>;
    fn sandbox_id(&self) -> Result<&str, Self::Error>;
    fn owner_id(&self) -> Result<&str, Self::Error>;
    fn sealed_grant(&self, authority: &Self::Authority) -> Option<Self::Grant>;
    fn fence(&self) -> Result<u64, Self::Error>;
    fn shard(&self) -> Result<i64, Self::Error>;
    fn invalid_shard(&self) -> Self::Error;
    fn attempts(&self) -> Result<u64, Self::Error>;
    fn optional_integer(&self, field: &'static str) -> Result<Option<i64>, Self::Error>;
    fn next_attempt_at_ms(&self) -> Result<i64, Self::Error>;
}

pub struct StoredCandidate<P: StoredCandidatePort> {
    pub debt_key: String,
    pub sandbox_id: String,
    pub owner_id: SubjectId,
    pub kind: CompensationDebtKind,
    pub origin: Option<P::Origin>,
    pub payload: Result<P::Payload, AttemptError>,
    pub reauthorization_parked: bool,
    pub admission: Option<P::Admission>,
    pub authority: Option<P::Authority>,
    pub sealed_grant: Option<P::Grant>,
    pub origin_fence: Option<u64>,
    pub stored_fence: Option<P::Raw>,
    pub stored_claim: Option<P::Raw>,
    pub stored_claim_revision: Option<P::Raw>,
    pub effect: Vec<(&'static str, P::Raw)>,
    pub shard_id: u16,
    pub attempts: u64,
    pub claim_revision: Option<u64>,
    pub mint_quiescence_anchor_ms: Option<i64>,
    pub next_attempt_at_ms: i64,
}

// formal: blocked — The BSON port provides each original observation and decoding result. The candidate rules select payload admission, authority, parked state, shard and the exact retained effect fields. | outbox_candidate::candidate_preserves_debt_evidence_and_refusal_order
pub fn read_candidate<P: StoredCandidatePort>(port: &P) -> Result<StoredCandidate<P>, P::Error> {
    let kind = port.kind()?;
    let stored_claim = port.raw("claim").cloned();
    let stored_claim_revision = port.raw("claim_revision").cloned();
    let claim = port.claim();
    let (payload, origin) = match candidate_origin(claim, port.origin()) {
        Ok(origin) => (
            candidate_payload(port.decode_payload(kind, origin.as_ref())),
            origin,
        ),
        Err(refusal) => (Err(refusal), None),
    };
    let parked = candidate_parked(kind, port.last_error());
    let (payload, admission, authority, reauthorization_parked) =
        match candidate_authority(port.admission(), port.authority(), parked) {
            Ok((admission, authority, parked)) => (payload, admission, authority, parked),
            Err(refusal) => (Err(refusal), None, None, false),
        };
    let debt_key = port.debt_key()?.to_owned();
    let sandbox_id = port.sandbox_id()?.to_owned();
    let owner_id = SubjectId::new(port.owner_id()?);
    let sealed_grant = authority
        .as_ref()
        .and_then(|authority| port.sealed_grant(authority));
    let origin_fence = port.fence().ok();
    let stored_fence = port.raw("op_fence").cloned();
    let observed: Vec<_> = CANDIDATE_EFFECT_FIELDS
        .iter()
        .map(|&field| (field, port.raw(field)))
        .collect();
    let effect = candidate_effect_fields(&observed)
        .into_iter()
        .map(|(field, value)| (field, value.clone()))
        .collect();
    let shard_id = candidate_shard(port.shard()?).ok_or_else(|| port.invalid_shard())?;
    let attempts = port.attempts()?;
    let mint_quiescence_anchor_ms = outbox_mint_anchor(
        port.optional_integer("pending_activated_at_ms")
            .ok()
            .flatten(),
        port.optional_integer("mint_dispatched_at_ms")
            .ok()
            .flatten(),
    );
    let next_attempt_at_ms = port.next_attempt_at_ms()?;
    Ok(StoredCandidate {
        debt_key,
        sandbox_id,
        owner_id,
        kind,
        origin,
        payload,
        reauthorization_parked,
        admission,
        authority,
        sealed_grant,
        origin_fence,
        stored_fence,
        stored_claim,
        stored_claim_revision,
        effect,
        shard_id,
        attempts,
        claim_revision: claim.revision,
        mint_quiescence_anchor_ms,
        next_attempt_at_ms,
    })
}
