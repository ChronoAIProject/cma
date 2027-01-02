verus! {

pub open spec fn retirement_slot_source_result<T, L, E>(
    released: &SlotField<bool>, retained: &SlotField<T>, acknowledged: bool,
    status: &Result<&str, E>, lease: &SlotField<L>, source: &SlotOriginSource<T, L>,
) -> bool {
    match source {
        SlotOriginSource::Fresh =>
            (released is Missing || (released matches SlotField::Value(value) && !*value))
                && retained is Missing && !acknowledged,
        SlotOriginSource::Stored(origin) =>
            (released matches SlotField::Value(value) && *value) && *retained == SlotField::Value(*origin),
        SlotOriginSource::LegacyLease(original) =>
            (released matches SlotField::Value(value) && *value) && retained is Missing
                && (status matches Ok(label) && label@ == "failed"@) && *lease == SlotField::Value(*original),
        SlotOriginSource::LegacyCounter =>
            (released matches SlotField::Value(value) && *value) && retained is Missing
                && (status matches Ok(label) && label@ == "failed"@) && !(lease is Value),
        SlotOriginSource::Refused =>
            !((released is Missing || (released matches SlotField::Value(value) && !*value))
                && retained is Missing && !acknowledged)
                && !((released matches SlotField::Value(value) && *value) && (retained is Value
                    || (retained is Missing && (status matches Ok(label) && label@ == "failed"@)))),
    }
}

pub open spec fn retirement_slot_previous_result(next: u64, fence: Option<u64>) -> bool {
    match fence {
        Some(previous) => previous > 0 && previous as int + 1 == next as int,
        None => next <= 1,
    }
}

pub open spec fn retirement_slot_lease_result(kind: MajorOpKind, allowed: bool) -> bool {
    allowed <==> (kind is ProvisionSandbox || kind is ClaimPreparedSandbox)
}

pub open spec fn retirement_slot_operation_result(operation: SlotOperation<'_>, allowed: bool) -> bool {
    allowed <==> retirement_slot_operation_valid(operation)
}

pub open spec fn retirement_slot_operation_valid(operation: SlotOperation<'_>) -> bool {
    (operation is Null || (operation matches SlotOperation::Text(text)
        && (exists|i: int| 0 <= i < text@.len() && !(#[trigger] text@[i]).is_whitespace())
        && crate::agent_access_requests::owner_authority::control_free_text(text.spec_bytes(), true)))
}

pub open spec fn retirement_same_slot_operation(
    wanted: SlotOperation<'_>, recorded: SlotOperation<'_>,
) -> bool {
    (wanted is Null && recorded is Null)
        || (wanted matches SlotOperation::Text(first) && recorded matches SlotOperation::Text(second) && first@ == second@)
}

pub open spec fn retirement_slot_ack_result<E>(
    operation: SlotOperation<'_>, fence: u64,
    ack: &SlotField<(SlotOperation<'_>, Result<u64, E>)>, answer: &Result<bool, E>,
) -> bool {
    if fence == 0 || !retirement_slot_operation_valid(operation) {
        *answer == Ok(false)
    } else {
        match ack {
            SlotField::Missing => *answer == Ok(true),
            SlotField::Value((stored, witness)) if retirement_same_slot_operation(operation, *stored) =>
                match witness {
                    Ok(retained) => *answer == Ok(*retained == fence),
                    Err(error) => *answer == Err(*error),
                },
            _ => *answer == Ok(false),
        }
    }
}

}
