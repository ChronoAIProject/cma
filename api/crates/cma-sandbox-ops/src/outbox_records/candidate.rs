//! Bind the original BSON debt row and decoders to Sandbox Ops.

use super::*;
use cma_sandbox_ops::{
    outbox_candidate::{read_candidate, StoredCandidatePort},
    outbox_candidate_rules::CandidateLastError,
    outbox_claim_metadata::ClaimMetadata,
    outbox_records::admission::{decode_admission, sealed_grant},
};
use layer2_core::sandbox::RetirementAuthorityVersion;

// formal: no decision — Bind the original BSON source and convert the decoded fields to the worker's candidate type.
pub(super) fn candidate(row: &Document) -> Result<DebtCandidate, WriterError> {
    let stored = read_candidate(&CandidateReader(row))?;
    Ok(DebtCandidate {
        debt_key: stored.debt_key,
        sandbox_id: stored.sandbox_id,
        kind: stored.kind,
        owner_id: stored.owner_id,
        origin: stored.origin,
        payload: stored.payload.unwrap_or_else(DebtPayload::Invalid),
        reauthorization_parked: stored.reauthorization_parked,
        reauthorization_admission: stored.admission,
        sealed_grant: stored.sealed_grant,
        credential_issuance_authority: stored.authority,
        origin_fence: stored.origin_fence,
        stored_origin_fence: stored.stored_fence,
        stored_claim: stored.stored_claim,
        stored_claim_revision: stored.stored_claim_revision,
        stored_effect: stored
            .effect
            .into_iter()
            .map(|(field, value)| (field.to_owned(), value))
            .collect(),
        shard_id: stored.shard_id,
        attempts: stored.attempts,
        claim_revision: stored.claim_revision,
        mint_quiescence_anchor_ms: stored.mint_quiescence_anchor_ms,
        next_attempt_at_ms: stored.next_attempt_at_ms,
    })
}

struct CandidateReader<'a>(&'a Document);

impl StoredCandidatePort for CandidateReader<'_> {
    type Error = WriterError;
    type Raw = Bson;
    type Origin = Origin;
    type Payload = DebtPayload;
    type Admission = RetirementAuthorityVersion;
    type Authority = SealedCredentialAuthority;
    type Grant = RetirementAuthorityVersion;

    // formal: no decision — Decode the same stored kind.
    fn kind(&self) -> Result<CompensationDebtKind, WriterError> {
        kind(self.0)
    }

    // formal: no decision — Borrow the exact requested field without coercion.
    fn raw(&self, field: &'static str) -> Option<&Bson> {
        self.0.get(field)
    }

    // formal: no decision — Invoke the existing BSON claim metadata projection.
    fn claim(&self) -> ClaimMetadata {
        read_claim_metadata(self.0)
    }

    // formal: no decision — Bind the verified identity and original origin decoders.
    fn origin(&self) -> Result<Option<Origin>, WriterError> {
        verify_stored_identity(self.0).and_then(|()| native_origin(self.0))
    }

    // formal: no decision — Invoke the same payload decoder for the admitted kind and origin.
    fn decode_payload(
        &self,
        kind: CompensationDebtKind,
        origin: Option<&Origin>,
    ) -> Result<DebtPayload, WriterError> {
        decode_payload(self.0, kind, origin)
    }

    // formal: no decision — Preserve the stored error's BSON tag and original string evidence.
    fn last_error(&self) -> CandidateLastError<'_> {
        match self.0.get("last_error") {
            None => CandidateLastError::Missing,
            Some(Bson::String(error)) => CandidateLastError::String(error),
            Some(_) => CandidateLastError::Other,
        }
    }

    // formal: no decision — Call the existing admission decoder.
    fn admission(&self) -> Result<Option<RetirementAuthorityVersion>, WriterError> {
        decode_admission(self.0)
    }

    // formal: no decision — Call the existing authority decoder.
    fn authority(&self) -> Result<Option<SealedCredentialAuthority>, WriterError> {
        decode_sealed_credential_authority(self.0)
    }

    // formal: no decision — Read the same stored debt key.
    fn debt_key(&self) -> Result<&str, WriterError> {
        self.0
            .get_str("_id")
            .map_err(|_| WriterError::Invalid("stored debt key"))
    }

    // formal: no decision — Read the same stored Sandbox identity.
    fn sandbox_id(&self) -> Result<&str, WriterError> {
        self.0
            .get_str("sandbox_id")
            .map_err(|_| WriterError::Invalid("stored Sandbox id"))
    }

    // formal: no decision — Read the same stored owner identity.
    fn owner_id(&self) -> Result<&str, WriterError> {
        self.0
            .get_str("owner_id")
            .map_err(|_| WriterError::Invalid("stored owner id"))
    }

    // formal: no decision — Return the exact sealed grant selected by the existing authority adapter.
    fn sealed_grant(
        &self,
        authority: &SealedCredentialAuthority,
    ) -> Option<RetirementAuthorityVersion> {
        sealed_grant(authority)
    }

    // formal: no decision — Read the same stored origin fence.
    fn fence(&self) -> Result<u64, WriterError> {
        fence(self.0)
    }

    // formal: no decision — Read the raw signed shard value.
    fn shard(&self) -> Result<i64, WriterError> {
        integer(self.0, "shard_id")
    }

    // formal: no decision — Preserve the existing error for an out-of-range shard.
    fn invalid_shard(&self) -> WriterError {
        WriterError::Invalid("stored shard")
    }

    // formal: no decision — Invoke the existing stored attempt decoder.
    fn attempts(&self) -> Result<u64, WriterError> {
        stored_attempts(self.0)
    }

    // formal: no decision — Invoke the existing optional clock-field decoder.
    fn optional_integer(&self, field: &'static str) -> Result<Option<i64>, WriterError> {
        optional_integer(self.0, field)
    }

    // formal: no decision — Read the original earliest attempt time.
    fn next_attempt_at_ms(&self) -> Result<i64, WriterError> {
        integer(self.0, "next_attempt_at_ms")
    }
}
