//! The stored admission of an owner's new authority.

use bson::{doc, Bson, Document};
use cma_core_store::outbox_debt_storage::WriterError;
use layer2_core::sandbox::RetirementAuthorityVersion;

use crate::outbox_candidate_rules::candidate_sealed_grant;
use crate::outbox_claim_metadata::StoredField;
use crate::outbox_debt_claim::SealedCredentialAuthority;
use crate::outbox_reauthorization_admission::{
    admission_decode_hex, admission_encode_hex, admission_field, admission_generation,
    admission_numbers, admission_time, AdmissionNumberRefusal,
};

pub const ADMISSION: &str = "reauthorization_admission";

// formal: no decision — Preserve the original error text selected by the codec.
fn writer_error(error: AdmissionNumberRefusal) -> WriterError {
    match error {
        AdmissionNumberRefusal::Admission => WriterError::Invalid("reauthorization admission"),
        AdmissionNumberRefusal::GenerationRange => WriterError::Invalid("BSON integer range"),
    }
}

// formal: blocked — Preserve BSON field order using admission_numbers and admission_encode_hex. | BSON boundary | The stored document is outside the proof. | outbox_debt_claim::an_admission_keeps_its_fields_and_refusals
pub fn encode_admission(version: &RetirementAuthorityVersion) -> Result<Document, WriterError> {
    let (time, generation) =
        admission_numbers(version.granted_at_ms, version.token_generation).map_err(writer_error)?;
    let mut admission = doc! {
        "grant_id": String::from_utf8(admission_encode_hex(&version.grant))
            .expect("admission grant uses ASCII hexadecimal"),
        "scope_digest": String::from_utf8(admission_encode_hex(&version.scope))
            .expect("admission scope uses ASCII hexadecimal"),
        "granted_at_ms": time,
    };
    if let Some(generation) = generation {
        admission.insert("token_generation", generation);
    }
    Ok(admission)
}

// formal: blocked — Read original BSON fields using admission_field, admission_generation, admission_decode_hex and admission_time. | BSON boundary | The stored document is outside the proof. | outbox_debt_claim::an_admission_keeps_its_fields_and_refusals
pub fn decode_admission(row: &Document) -> Result<Option<RetirementAuthorityVersion>, WriterError> {
    use AdmissionNumberRefusal::Admission;

    let Some(raw) = row.get(ADMISSION) else {
        return Ok(None);
    };
    let admission = raw.as_document().ok_or_else(|| writer_error(Admission))?;
    for field in admission.keys() {
        if !admission_field(field) {
            return Err(writer_error(Admission));
        }
    }

    let generation = match admission.get("token_generation") {
        None => StoredField::Missing,
        Some(Bson::Int64(value)) => StoredField::Value(*value),
        Some(_) => StoredField::Invalid,
    };
    let token_generation =
        admission_generation(generation).map_err(|()| writer_error(Admission))?;
    let grant = admission
        .get_str("grant_id")
        .map_err(|_| writer_error(Admission))?;
    let grant = admission_decode_hex(grant.as_bytes()).ok_or_else(|| writer_error(Admission))?;
    let scope = admission
        .get_str("scope_digest")
        .map_err(|_| writer_error(Admission))?;
    let scope = admission_decode_hex(scope.as_bytes()).ok_or_else(|| writer_error(Admission))?;
    let time = admission
        .get_i64("granted_at_ms")
        .map_err(|_| writer_error(Admission))?;
    let granted_at_ms = admission_time(time).ok_or_else(|| writer_error(Admission))?;
    Ok(Some(RetirementAuthorityVersion {
        grant,
        scope,
        granted_at_ms,
        token_generation,
    }))
}

/// The unanimous original owner grant recorded for every target of this debt.
// formal: core — Pass every original target version to the proved unanimous grant selection. | outbox_candidate_rules::candidate_sealed_grant
pub fn sealed_grant(authority: &SealedCredentialAuthority) -> Option<RetirementAuthorityVersion> {
    let grants: Vec<_> = authority
        .targets
        .iter()
        .map(|entry| entry.original_grant.map(Into::into))
        .collect();
    candidate_sealed_grant(&grants).map(Into::into)
}
