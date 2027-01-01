use cma_core_store::retirement_archive::evidence_rules::{gate_fields, receipt_plan, ReceiptPlan};
use vstd::prelude::*;

verus! {

pub fn read_the_retirement_gate() {
    let fields = gate_fields();
    assert(fields.record@ == "record"@ && fields.lifecycle@ == "lifecycle"@ && fields.gate@ == "retirement_archive"@); // checks archive_gate_fields_rule with read_the_retirement_gate in archive_hold_and_commit_observations_refuse_unproved_release
}

pub fn retained_markers_hold_or_select_the_original_receipt(receipt: u64) {
    let missing = receipt_plan::<u64>(None);
    let held = receipt_plan::<u64>(Some(None));
    let retained = receipt_plan(Some(Some(receipt)));
    assert(missing matches ReceiptPlan::InspectMarkers(fields) && fields@[0]@ == "retirement_archive_admitted_sha256"@ && fields@[1]@ == "retirement_archive_original_v1"@ && fields@[2]@ == "retirement_archive_manifest_v1"@ && fields@[3]@ == "retirement_archive_restore_v1"@ && fields@[4]@ == "retirement_archive_restore_evidence_v1"@ && held is Hold && (retained matches ReceiptPlan::Verify { origin, request, receipt: selected } && origin@ == "retirement_archive_original_v1"@ && request@ == "request"@ && selected == receipt)); // checks archive_receipt_selection_rule with retained_markers_hold_or_select_the_original_receipt in archive_hold_and_commit_observations_refuse_unproved_release
    let exact = receipt_plan(Some(Some(23u64)));
    assert(exact matches ReceiptPlan::Verify { receipt, .. } && receipt == 23u64);
}

}
