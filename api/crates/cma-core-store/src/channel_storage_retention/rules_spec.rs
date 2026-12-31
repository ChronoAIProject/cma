verus! {

pub open spec fn channel_root_fields_rule(fields: RootFields) -> bool {
    &&& fields.alternatives@ == "$or"@
    &&& (fields.creates_sandbox.0@, fields.creates_sandbox.1) == ("creates_sandbox"@, true)
    &&& fields.placement_kind@ == "record.placement.kind"@
    &&& fields.excluded@ == "$nin"@
    &&& fields.reuse_parent@ == "reuse_parent"@
    &&& fields.existing_agent@ == "existing_agent"@
    &&& fields.sandbox_admission@ == "sandbox_admission"@
    &&& (fields.present.0@, fields.present.1) == ("$exists"@, true)
}

pub open spec fn channel_retained_allocation_rule(
    marked: bool,
    sandbox_id: &str,
    result: Option<AllocationLookup>,
) -> bool {
    &&& (result is None) == marked
    &&& match result {
        None => true,
        Some(query) => {
            &&& query.alternatives@ == "$or"@
            &&& query.admission_id@ == "sandbox_admission.sandbox_id"@
            &&& query.placement_id@ == "record.placement.target.sandbox_id"@
            &&& query.sandbox_id@ == sandbox_id@
        },
    }
}

}
