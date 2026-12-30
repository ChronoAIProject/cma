//! Readback of the original retirement archive and its release receipt.
use super::{Request, Result, Verification, REFUSED};
use crate::rules::{
    archive_receipt_matches, archive_without_gate, finish_archive, matches_archive_verification,
    ArchiveObjectIdentity, ArchiveVerification, CommitReceipt, ReceiptFields,
};
use layer2_core::sandbox::retirement_archive::{
    RetirementArchiveReceipt, RetirementArchiveRequirement,
};
use layer3_adapter::permanent_custody::{digest, ObjectReceipt};
use mongodb::bson::{Bson, Document};

pub const ORIGINAL: &str = "retirement_archive_original_v1";
pub const ADMITTED: &str = "retirement_archive_admitted_sha256";
pub const MANIFEST: &str = "retirement_archive_manifest_v1";
pub const RESTORE: &str = "retirement_archive_restore_v1";
pub const RESTORE_EVIDENCE: &str = "retirement_archive_restore_evidence_v1";

impl<'a> From<&'a RetirementArchiveReceipt> for CommitReceipt<'a> {
    fn from(receipt: &'a RetirementArchiveReceipt) -> Self {
        Self {
            manifest: &receipt.manifest_sha256,
            custody: &receipt.custody_sha256,
            verification: &receipt.verification_sha256,
        }
    }
}

pub fn pending(
    row: &Document,
    verify_source: impl FnOnce(&Document, &Request, &[u8]) -> Result<()>,
) -> Result<bool> {
    let lifecycle = row
        .get_document("record")
        .and_then(|record| record.get_document("lifecycle"))
        .map_err(|_| REFUSED)?;
    let Some(value) = lifecycle
        .get("retirement_archive")
        .filter(|value| **value != Bson::Null)
    else {
        let has_markers = [ADMITTED, ORIGINAL, MANIFEST, RESTORE, RESTORE_EVIDENCE]
            .iter()
            .any(|field| row.contains_key(*field));
        return archive_without_gate(has_markers).ok_or(REFUSED);
    };
    let gate: RetirementArchiveRequirement =
        mongodb::bson::deserialize_from_bson(value.clone()).map_err(|_| REFUSED)?;
    gate.validate().map_err(|_| REFUSED)?;
    let Some(receipt) = &gate.verified else {
        return Ok(true);
    };
    let bytes = row
        .get_document(ORIGINAL)
        .and_then(|original| original.get_binary_generic("request"))
        .map_err(|_| REFUSED)?;
    let request: Request = serde_json::from_slice(bytes).map_err(|_| REFUSED)?;
    finish_archive(verify_source(row, &request, bytes), || {
        verify_receipt(row, &request, receipt)
    })
}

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
