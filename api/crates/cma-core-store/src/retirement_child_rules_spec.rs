verus! {

pub open spec fn child_known_fence_result(
    observed: Option<Option<i64>>,
    result: Option<Option<u64>>,
) -> bool {
    match observed {
        Some(None) => result == Some(None),
        Some(Some(fence)) if fence >= 0 => exists|number: u64|
            result == Some(Some(number)) && number as int == fence as int,
        _ => result.is_none(),
    }
}

pub open spec fn child_lineage_matches<E>(
    row: &ChildStatusObservation<'_, E>, owner: &str, sandbox: &str,
) -> bool {
    &&& (row.outer_owner matches Ok(value) && value@ == owner@)
    &&& (row.record_owner matches Ok(value) && value@ == owner@)
    &&& (row.record_sandbox matches Ok(value) && value@ == sandbox@)
    &&& row.same_id
    &&& row.same_status
    &&& row.same_revision
}

pub open spec fn child_status_postimage(
    fields: &ChildStatusFields<'_>, status: &str, revision: i64,
) -> bool {
    &&& fields.status.0@ == "status"@
    &&& fields.record_status.0@ == "record.status"@
    &&& fields.revision.0@ == "revision"@
    &&& fields.record_revision.0@ == "record.revision"@
    &&& fields.status.1@ == status@
    &&& fields.record_status.1@ == status@
    &&& fields.revision.1 as int == revision as int + 1
    &&& fields.record_revision.1 == fields.revision.1
}

pub open spec fn child_status_fields_result<E>(
    observed: &Result<ChildStatusObservation<'_, E>, E>,
    owner: &str,
    sandbox: &str,
    status: &str,
    result: &Result<ChildStatusFields<'_>, ChildStatusRefusal<E>>,
) -> bool {
    match observed {
        Err(error) => *result == Err(ChildStatusRefusal::Decode(*error)),
        Ok(row) if !child_lineage_matches(row, owner, sandbox) => *result == Err(ChildStatusRefusal::Lineage),
        Ok(row) => match row.revision {
            Err(error) => *result == Err(ChildStatusRefusal::Decode(error)),
            Ok(revision) if revision == i64::MAX => *result == Err(ChildStatusRefusal::RevisionOverflow),
            Ok(revision) => result matches Ok(fields) && child_status_postimage(fields, status, revision),
        },
    }
}

}
