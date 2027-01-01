verus! {

pub open spec fn archive_gate_fields_rule(fields: GateFields) -> bool {
    &&& fields.record@ == "record"@
    &&& fields.lifecycle@ == "lifecycle"@
    &&& fields.gate@ == "retirement_archive"@
}

pub open spec fn archive_receipt_selection_rule<T>(
    observed: Option<Option<T>>, result: ReceiptPlan<T>,
) -> bool {
    match observed {
        None => result matches ReceiptPlan::InspectMarkers(markers)
            && markers@[0]@ == "retirement_archive_admitted_sha256"@
            && markers@[1]@ == "retirement_archive_original_v1"@
            && markers@[2]@ == "retirement_archive_manifest_v1"@
            && markers@[3]@ == "retirement_archive_restore_v1"@
            && markers@[4]@ == "retirement_archive_restore_evidence_v1"@,
        Some(None) => result is Hold,
        Some(Some(retained)) => result matches ReceiptPlan::Verify { origin, request, receipt }
            && origin@ == "retirement_archive_original_v1"@
            && request@ == "request"@
            && receipt == retained,
    }
}

}
