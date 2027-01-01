//! Bind the original authority and Sandbox reader to the stored grant codec.

use super::*;
use cma_sandbox_ops::{
    outbox_candidate_rules::candidate_sealed_grant,
    outbox_claim_metadata::StoredField,
    outbox_reauthorization_admission::{
        admission_decode_hex, admission_encode_hex, admission_field, admission_generation,
        admission_numbers, admission_time, AdmissionNumberRefusal,
    },
};
use layer2_core::sandbox::{RetirementAuthorityVersion, Sandbox};

pub(super) const ADMISSION: &str = "reauthorization_admission";

// formal: no decision — Preserve the original error text selected by the codec.
fn writer_error(error: AdmissionNumberRefusal) -> WriterError {
    match error {
        AdmissionNumberRefusal::Admission => WriterError::Invalid("reauthorization admission"),
        AdmissionNumberRefusal::GenerationRange => WriterError::Invalid("BSON integer range"),
    }
}

// formal: blocked — Preserve BSON field order using admission_numbers and admission_encode_hex. | sandbox::worker_tests::retirement_reauthorization_replacement_tests::retirement_reauthorization_replaces_an_admission_after_the_owner_callback
pub(super) fn encode_admission(
    version: &RetirementAuthorityVersion,
) -> Result<Document, WriterError> {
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

// formal: blocked — Read original BSON fields using admission_field, admission_generation, admission_decode_hex and admission_time. | sandbox::worker_tests::retirement_reauthorization_replacement_tests::retirement_reauthorization_replaces_an_admission_after_the_owner_callback
pub(super) fn decode_admission(
    row: &Document,
) -> Result<Option<RetirementAuthorityVersion>, WriterError> {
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
// formal: core — Pass every original target version to the proved unanimous grant selection. | cma_sandbox_ops::outbox_candidate_rules::candidate_sealed_grant
pub(super) fn sealed_grant(
    authority: &SealedCredentialAuthority,
) -> Option<RetirementAuthorityVersion> {
    let grants: Vec<_> = authority
        .targets
        .iter()
        .map(|entry| entry.original_grant.map(Into::into))
        .collect();
    candidate_sealed_grant(&grants).map(Into::into)
}

impl OutboxDebtStore {
    /// The debt owner's Sandbox, whose current service scope the owner token
    /// source observes. Its latest scope never replaces the sealed baseline.
    // formal: no decision — Keep the exact owner and Sandbox Mongo lookup and original decoder.
    pub(crate) async fn owner_sandbox(
        &self,
        debt: &DebtCandidate,
    ) -> Result<Option<Sandbox>, WriterError> {
        let row = self
            .rows
            .client()
            .database(&self.rows.namespace().db)
            .collection::<Document>("sandboxes")
            .find_one(doc! {"_id": &debt.sandbox_id, "owner": debt.owner_id.as_str()})
            .await?;
        row.map(|row| crate::store::sandboxes::read_sandbox(&row))
            .transpose()
            .map_err(|_| WriterError::Invalid("credential debt owner sandbox"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admission_codec_preserves_bson_and_errors() {
        let original = RetirementAuthorityVersion {
            grant: [0xab; 16],
            scope: [0x17; 32],
            granted_at_ms: 41,
            token_generation: Some(4),
        };
        let admission = encode_admission(&original).unwrap();
        assert_eq!(
            admission.keys().map(String::as_str).collect::<Vec<_>>(),
            [
                "grant_id",
                "scope_digest",
                "granted_at_ms",
                "token_generation"
            ]
        );
        assert_eq!(
            admission,
            doc! {
                "grant_id": "ab".repeat(16), "scope_digest": "17".repeat(32),
                "granted_at_ms": 41_i64, "token_generation": 4_i64
            }
        );
        assert_eq!(
            decode_admission(&doc! {ADMISSION: admission.clone()}).unwrap(),
            Some(original)
        );
        assert_eq!(decode_admission(&Document::new()).unwrap(), None);
        let mut omitted = admission.clone();
        omitted.remove("token_generation");
        let absent = decode_admission(&doc! {ADMISSION: omitted})
            .unwrap()
            .unwrap();
        assert_eq!(absent.token_generation, None);

        for (field, value) in [
            ("unknown", Bson::Null),
            ("token_generation", Bson::Int32(4)),
            ("token_generation", Bson::Int64(0)),
            ("granted_at_ms", Bson::Int32(41)),
            ("granted_at_ms", Bson::Int64(-1)),
            ("grant_id", Bson::String("AB".repeat(16))),
        ] {
            let mut modified = admission.clone();
            modified.insert(field, value);
            assert!(
                matches!(
                    decode_admission(&doc! {ADMISSION: modified}),
                    Err(WriterError::Invalid("reauthorization admission"))
                ),
                "field {field}"
            );
        }
        assert!(matches!(
            decode_admission(&doc! {ADMISSION: Bson::Null}),
            Err(WriterError::Invalid("reauthorization admission"))
        ));

        let overflow = i64::MAX as u64 + 1;
        let invalid_time = RetirementAuthorityVersion {
            granted_at_ms: overflow,
            token_generation: Some(overflow),
            ..original
        };
        let invalid_generation = RetirementAuthorityVersion {
            token_generation: Some(overflow),
            ..original
        };
        assert!(matches!(
            encode_admission(&invalid_time),
            Err(WriterError::Invalid("reauthorization admission"))
        ));
        assert!(matches!(
            encode_admission(&invalid_generation),
            Err(WriterError::Invalid("BSON integer range"))
        ));
    }
}
