verus! {

pub open spec fn child_known_fence_result(
    observed: ChildFenceObservation,
    result: Option<Option<u64>>,
) -> bool {
    match observed {
        ChildFenceObservation::LeaseMissing | ChildFenceObservation::LeaseNull => result == Some(None),
        ChildFenceObservation::FenceInt32(fence) if fence >= 0 => exists|number: u64|
            result == Some(Some(number)) && number as int == fence as int,
        ChildFenceObservation::FenceInt64(fence) if fence >= 0 => exists|number: u64|
            result == Some(Some(number)) && number as int == fence as int,
        _ => result.is_none(),
    }
}

pub open spec fn child_owner_and_sandbox<Value, E>(
    row: &ChildStatusObservation<'_, Value, E>, owner: &str, sandbox: &str,
) -> bool {
    &&& (row.outer_owner matches Ok(value) && value@ == owner@)
    &&& (row.record_owner matches Ok(value) && value@ == owner@)
    &&& (row.record_sandbox matches Ok(value) && value@ == sandbox@)
}

#[verifier::prophetic]
pub open spec fn child_lineage_answers<'a, Value, E, F: Fn(Option<&'a Value>, Option<&'a Value>) -> bool>(
    observed: &Result<ChildStatusObservation<'a, Value, E>, E>, owner: &str, sandbox: &str, equal: F,
) -> bool {
    (observed matches Ok(row) && child_owner_and_sandbox(row, owner, sandbox)) ==> {
        let row = observed->Ok_0;
        &&& crate::rules::answers_one_result_for(equal, row.id.0, row.id.1)
        &&& crate::rules::answers_one_result_for(equal, row.status.0, row.status.1)
        &&& crate::rules::answers_one_result_for(equal, row.mirror_revision.0, row.mirror_revision.1)
    }
}

#[verifier::prophetic]
pub open spec fn child_lineage_matches<'a, Value, E, F: Fn(Option<&'a Value>, Option<&'a Value>) -> bool>(
    row: &ChildStatusObservation<'a, Value, E>, owner: &str, sandbox: &str, equal: F,
) -> bool {
    &&& child_owner_and_sandbox(row, owner, sandbox)
    &&& equal.ensures(row.id, true)
    &&& equal.ensures(row.status, true)
    &&& equal.ensures(row.mirror_revision, true)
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

#[verifier::prophetic]
pub open spec fn child_status_fields_result<'a, Value, E, F: Fn(Option<&'a Value>, Option<&'a Value>) -> bool>(
    observed: &Result<ChildStatusObservation<'a, Value, E>, E>,
    owner: &str,
    sandbox: &str,
    status: &str,
    equal: F,
    result: &Result<ChildStatusFields<'_>, ChildStatusRefusal<E>>,
) -> bool {
    match observed {
        Err(error) => *result == Err(ChildStatusRefusal::Decode(*error)),
        Ok(row) if !child_lineage_matches(row, owner, sandbox, equal) => *result == Err(ChildStatusRefusal::Lineage),
        Ok(row) => match row.revision {
            Err(error) => *result == Err(ChildStatusRefusal::Decode(error)),
            Ok(revision) if revision == i64::MAX => *result == Err(ChildStatusRefusal::RevisionOverflow),
            Ok(revision) => result matches Ok(fields) && child_status_postimage(fields, status, revision),
        },
    }
}

}
