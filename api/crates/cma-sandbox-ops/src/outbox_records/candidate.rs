//! Read a stored debt row as the candidate that a worker may claim.

use bson::{Bson, Document};
use cma_core_store::outbox_debt_storage::WriterError;
use cma_types::CompensationDebtKind;
use layer2_core::sandbox::RetirementAuthorityVersion;

use super::admission::{decode_admission, sealed_grant};
use super::credential_seal::decode_sealed_credential_authority;
use super::fields::{integer, optional_integer, read_claim_metadata, stored_attempts};
use super::row_state::decode_payload;
use super::stored_identity::{verify_stored_identity, RowChecks};
use super::{fence, kind, native_origin, DebtPayload};
use crate::outbox_candidate::{read_candidate, StoredCandidatePort};
use crate::outbox_candidate_rules::CandidateLastError;
use crate::outbox_claim_metadata::ClaimMetadata;
use crate::outbox_debt_claim::{DebtCandidate, SealedCredentialAuthority};
use crate::outbox_shared_values::Origin;

// formal: blocked — Read the row in the order of outbox_candidate::read_candidate. | BSON boundary | The stored document is outside the proof. | outbox_debt_row::a_found_debt_keeps_every_stored_value
pub fn candidate(row: &Document, checks: RowChecks) -> Result<DebtCandidate, WriterError> {
    let stored = read_candidate(&CandidateReader { row, checks })?;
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

struct CandidateReader<'a> {
    row: &'a Document,
    checks: RowChecks,
}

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
        kind(self.row)
    }

    // formal: no decision — Borrow the exact requested field without coercion.
    fn raw(&self, field: &'static str) -> Option<&Bson> {
        self.row.get(field)
    }

    // formal: no decision — Invoke the existing BSON claim metadata projection.
    fn claim(&self) -> ClaimMetadata {
        read_claim_metadata(self.row)
    }

    // formal: no decision — Bind the verified identity and original origin decoders.
    fn origin(&self) -> Result<Option<Origin>, WriterError> {
        verify_stored_identity(self.row, self.checks).and_then(|()| native_origin(self.row))
    }

    // formal: no decision — Invoke the same payload decoder for the admitted kind and origin.
    fn decode_payload(
        &self,
        kind: CompensationDebtKind,
        origin: Option<&Origin>,
    ) -> Result<DebtPayload, WriterError> {
        decode_payload(self.row, kind, origin)
    }

    // formal: no decision — Preserve the stored error's BSON tag and original string evidence.
    fn last_error(&self) -> CandidateLastError<'_> {
        match self.row.get("last_error") {
            None => CandidateLastError::Missing,
            Some(Bson::String(error)) => CandidateLastError::String(error),
            Some(_) => CandidateLastError::Other,
        }
    }

    // formal: no decision — Call the existing admission decoder.
    fn admission(&self) -> Result<Option<RetirementAuthorityVersion>, WriterError> {
        decode_admission(self.row)
    }

    // formal: no decision — Call the existing authority decoder.
    fn authority(&self) -> Result<Option<SealedCredentialAuthority>, WriterError> {
        decode_sealed_credential_authority(self.row, self.checks)
    }

    // formal: no decision — Read the same stored debt key.
    fn debt_key(&self) -> Result<&str, WriterError> {
        self.row
            .get_str("_id")
            .map_err(|_| WriterError::Invalid("stored debt key"))
    }

    // formal: no decision — Read the same stored Sandbox identity.
    fn sandbox_id(&self) -> Result<&str, WriterError> {
        self.row
            .get_str("sandbox_id")
            .map_err(|_| WriterError::Invalid("stored Sandbox id"))
    }

    // formal: no decision — Read the same stored owner identity.
    fn owner_id(&self) -> Result<&str, WriterError> {
        self.row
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
        fence(self.row)
    }

    // formal: no decision — Read the raw signed shard value.
    fn shard(&self) -> Result<i64, WriterError> {
        integer(self.row, "shard_id")
    }

    // formal: no decision — Preserve the existing error for an out-of-range shard.
    fn invalid_shard(&self) -> WriterError {
        WriterError::Invalid("stored shard")
    }

    // formal: no decision — Invoke the existing stored attempt decoder.
    fn attempts(&self) -> Result<u64, WriterError> {
        stored_attempts(self.row)
    }

    // formal: no decision — Invoke the existing optional clock-field decoder.
    fn optional_integer(&self, field: &'static str) -> Result<Option<i64>, WriterError> {
        optional_integer(self.row, field)
    }

    // formal: no decision — Read the original earliest attempt time.
    fn next_attempt_at_ms(&self) -> Result<i64, WriterError> {
        integer(self.row, "next_attempt_at_ms")
    }
}
