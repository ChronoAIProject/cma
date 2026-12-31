//! Readback of the original retirement archive and its release receipt.
use super::{
    evidence_rules::{gate_fields, receipt_plan, ReceiptPlan},
    Request, Result, Verification, REFUSED,
};
use crate::rules::{
    archive_receipt_matches, archive_without_gate, finish_archive, matches_archive_verification,
    ArchiveObjectIdentity, ArchiveVerification, CommitReceipt, ReceiptFields,
};
use layer2_core::sandbox::retirement_archive::{
    RetirementArchiveReceipt, RetirementArchiveRequirement,
};
use layer3_adapter::permanent_custody::{digest, ObjectReceipt};
use mongodb::bson::{Bson, Document};

pub use super::evidence_rules::{ADMITTED, MANIFEST, ORIGINAL, RESTORE, RESTORE_EVIDENCE};

impl<'a> From<&'a RetirementArchiveReceipt> for CommitReceipt<'a> {
    // formal: no decision — Borrow the three original retained receipt digests.
    fn from(receipt: &'a RetirementArchiveReceipt) -> Self {
        Self {
            manifest: &receipt.manifest_sha256,
            custody: &receipt.custody_sha256,
            verification: &receipt.verification_sha256,
        }
    }
}

// formal: core — Hold, refuse or verify the original retirement receipt before release. | BSON and Serde | Decode the exact stored gate and apply its plan. Verify the source before looking up the retained verification. Also decided by retirement_archive::evidence_rules::gate_fields, rules::archive_without_gate, rules::finish_archive. | retirement_archive::evidence_rules::receipt_plan
pub fn pending(
    row: &Document,
    verify_source: impl FnOnce(&Document, &Request, &[u8]) -> Result<()>,
) -> Result<bool> {
    let fields = gate_fields();
    let lifecycle = row
        .get_document(fields.record)
        .and_then(|record| record.get_document(fields.lifecycle))
        .map_err(|_| REFUSED)?;
    let observed = lifecycle
        .get(fields.gate)
        .filter(|value| **value != Bson::Null)
        .map(|value| -> Result<_> {
            let gate: RetirementArchiveRequirement =
                mongodb::bson::deserialize_from_bson(value.clone()).map_err(|_| REFUSED)?;
            gate.validate().map_err(|_| REFUSED)?;
            Ok(gate.verified)
        })
        .transpose()?;
    match receipt_plan(observed) {
        ReceiptPlan::InspectMarkers(markers) => {
            archive_without_gate(markers.iter().any(|field| row.contains_key(*field)))
                .ok_or(REFUSED)
        }
        ReceiptPlan::Hold => Ok(true),
        ReceiptPlan::Verify {
            origin,
            request,
            receipt,
        } => {
            let bytes = row
                .get_document(origin)
                .and_then(|original| original.get_binary_generic(request))
                .map_err(|_| REFUSED)?;
            let request = serde_json::from_slice(bytes).map_err(|_| REFUSED)?;
            finish_archive(verify_source(row, &request, bytes), || {
                verify_receipt(row, &request, &receipt)
            })
        }
    }
}

// formal: core — Read the exact verification receipt bytes and verify the associated archive. | BSON and Serde | Decode the stored descriptor and compare the same bytes to the retained receipt. Also decided by rules::matches_archive_verification. | rules::archive_receipt_matches
pub fn verify_receipt(
    row: &Document,
    request: &Request,
    receipt: &RetirementArchiveReceipt,
) -> Result<()> {
    let bytes = row
        .get_binary_generic(RESTORE_EVIDENCE)
        .map_err(|_| REFUSED)?;
    let verification = read_verification(row, request, bytes)?;
    check_receipt(&verification, bytes, receipt)
}

// formal: core — Require the original manifest and custody receipt before reading its verification digest. | Storage custody digest | Compare the established digest of the original bytes only after exact manifest and custody match. | rules::archive_receipt_matches
pub fn check_receipt(
    verification: &Verification,
    bytes: &[u8],
    receipt: &RetirementArchiveReceipt,
) -> Result<()> {
    let expected = ReceiptFields {
        manifest: &receipt.manifest_sha256,
        custody: &receipt.custody_sha256,
    };
    let observed = ReceiptFields {
        manifest: &verification.manifest.sha256,
        custody: &verification.custody_sha256,
    };
    if !archive_receipt_matches(expected, observed, || {
        digest(bytes) == receipt.verification_sha256
    }) {
        return Err(REFUSED);
    }
    Ok(())
}

impl<'a> From<&'a ObjectReceipt> for ArchiveObjectIdentity<'a> {
    // formal: no decision — Borrow the four exact fields from the original object receipt.
    fn from(receipt: &'a ObjectReceipt) -> Self {
        let ObjectReceipt {
            key,
            generation,
            sha256,
            bytes,
        } = receipt;
        Self {
            key,
            generation,
            digest: sha256,
            bytes: *bytes,
        }
    }
}

// formal: core — Bind the decoded verification to the original operation and full manifest descriptor. | BSON and Serde boundary | Read the stored receipt descriptors and decode the verification payload before calculating its digest. | rules::matches_archive_verification
pub fn read_verification(row: &Document, request: &Request, bytes: &[u8]) -> Result<Verification> {
    let reference = |field| -> Result<ObjectReceipt> {
        mongodb::bson::deserialize_from_bson(row.get(field).ok_or(REFUSED)?.clone())
            .map_err(|_| REFUSED)
    };
    let manifest = reference(MANIFEST)?;
    let restore = reference(RESTORE)?;
    let verification: Verification = serde_json::from_slice(bytes).map_err(|_| REFUSED)?;
    let payload_digest = digest(bytes);
    let observed = ArchiveVerification {
        format: verification.format,
        payload_digest: &payload_digest,
        operation: &verification.operation_id,
        manifest: (&verification.manifest).into(),
        custody_digest: verification.custody_sha256.as_bytes(),
        restore_digest: verification.restore_sha256.as_bytes(),
    };
    if !matches_archive_verification(
        &request.operation_id,
        (&manifest).into(),
        &restore.sha256,
        observed,
    ) {
        return Err(REFUSED);
    }
    Ok(verification)
}
