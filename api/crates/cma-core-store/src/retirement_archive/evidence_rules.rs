//! Select the retained evidence that gates archive release.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("evidence_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ORIGINAL: &str = "retirement_archive_original_v1";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ADMITTED: &str = "retirement_archive_admitted_sha256";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MANIFEST: &str = "retirement_archive_manifest_v1";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RESTORE: &str = "retirement_archive_restore_v1";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RESTORE_EVIDENCE: &str = "retirement_archive_restore_evidence_v1";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct GateFields {
    pub record: &'static str,
    pub lifecycle: &'static str,
    pub gate: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiptPlan<T> {
    InspectMarkers([&'static str; 5]),
    Hold,
    Verify {
        origin: &'static str,
        request: &'static str,
        receipt: T,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures archive_gate_fields_rule(fields)))]
pub fn gate_fields() -> GateFields {
    GateFields {
        record: "record",
        lifecycle: "lifecycle",
        gate: "retirement_archive",
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_receipt_selection_rule(observed, result)))]
pub fn receipt_plan<T>(observed: Option<Option<T>>) -> ReceiptPlan<T> {
    match observed {
        None => {
            ReceiptPlan::InspectMarkers([ADMITTED, ORIGINAL, MANIFEST, RESTORE, RESTORE_EVIDENCE])
        }
        Some(None) => ReceiptPlan::Hold,
        Some(Some(receipt)) => ReceiptPlan::Verify {
            origin: ORIGINAL,
            request: "request",
            receipt,
        },
    }
}
