use crate::usage_outbox_rules::text_value;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn inventory_page_limit_rule(requested: usize, result: Option<usize>) -> bool {
    &&& result.is_some() == (1 <= requested <= 32)
    &&& (result matches Some(limit) ==> limit == requested)
}

pub open spec fn inventory_row_identity(fields: &InventoryFields<'_>, expected_issuer: &str) -> bool {
    &&& fields.version == Some(1)
    &&& text_value(fields.issuer) == Some(expected_issuer@)
    &&& (fields.registered matches Some(registered)
        && 0 <= registered && fields.unresolved == Some(registered))
}

pub open spec fn inventory_admission_rule(
    fields: &InventoryFields<'_>, expected_issuer: &str, result: InventoryAdmission<'_>,
) -> bool {
    let identity = inventory_row_identity(fields, expected_issuer);
    match result {
        InventoryAdmission::Finished => identity && fields.complete == Some(true),
        InventoryAdmission::Resume(position) => identity && fields.complete == Some(false)
            && text_value(fields.after) == Some(position.after@)
            && fields.registered == Some(position.registered),
        InventoryAdmission::Corrupt => !identity || fields.complete.is_none()
            || (fields.complete == Some(false) && fields.after.is_none()),
    }
}

pub open spec fn inventory_advance_rule(
    registered: i64, scanned: &str, retained: bool, result: Option<InventoryPosition<'_>>,
) -> bool {
    match result {
        Some(position) => retained && position.after@ == scanned@
            && position.registered as int == registered as int + 1,
        None => !retained || registered as int + 1 > i64::MAX,
    }
}

pub open spec fn inventory_write_rule(
    existing: bool, position: &InventoryPosition<'_>, completed_at: Option<&str>,
    result: &InventoryWrite<'_>,
) -> bool {
    &&& (result.kind is Replace) == existing
    &&& result.after@ == position.after@
    &&& result.registered == position.registered
    &&& result.unresolved == position.registered
    &&& text_value(result.completed_at) == text_value(completed_at)
}

pub open spec fn inventory_candidate_rule<T>(
    row: Option<T>, at: &str, result: InventoryCandidate<'_, T>,
) -> bool {
    match result {
        InventoryCandidate::Checkpoint(found) => row == Some(found),
        InventoryCandidate::Complete(finished) => row.is_none() && finished@ == at@,
    }
}

}
