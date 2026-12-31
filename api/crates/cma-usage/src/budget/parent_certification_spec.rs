verus! {

spec fn parent_identity_matches(left: &ParentExecution, right: &ParentExecution) -> bool {
    left.owner.0@ == right.owner.0@
        && left.agent.0@ == right.agent.0@
        && left.turn_sequence@ == right.turn_sequence@
        && left.runtime_generation@ == right.runtime_generation@
        && left.execution_id@ == right.execution_id@
        && left.producer@ == right.producer@
        && left.protocol_version@ == right.protocol_version@
}

spec fn binding_matches(left: &ReceiptBinding, right: &ReceiptBinding) -> bool {
    parent_identity_matches(&left.execution, &right.execution)
        && left.id@ == right.id@
        && left.digest@ == right.digest@
}

spec fn parent_identity_rule(left: &ParentExecution, right: &ParentExecution, result: bool) -> bool {
    result <==> parent_identity_matches(left, right)
}

spec fn receipt_binding_rule(left: &ReceiptBinding, right: &ReceiptBinding, result: bool) -> bool {
    result <==> binding_matches(left, right)
}

spec fn receipt_action_rule(
    binding: &ReceiptBinding, execution: &ParentExecution, slots: &ReceiptSlots<'_>,
    result: Result<ReceiptAction, BudgetError>,
) -> bool {
    let (vacant, identical) = match (slots.parent, slots.producer) {
        (None, None) => (true, false),
        (Some(parent), Some(producer)) => (false,
            binding_matches(parent, binding) && binding_matches(producer, binding)),
        _ => (false, false),
    };
    let same_execution = parent_identity_matches(&binding.execution, execution);
    match result {
        Ok(ReceiptAction::Apply) => same_execution && vacant,
        Ok(ReceiptAction::ReadExisting) => same_execution && identical,
        Err(error) => error == BudgetError::Unavailable && !(same_execution && (vacant || identical)),
    }
}

pub open spec fn pending_liability_rule(
    reservation: &TurnReservation, final_units: u64, result: Result<u64, BudgetError>,
) -> bool {
    let allowed = reservation.observed <= final_units
        && final_units <= i64::MAX as u64 && reservation.reserved_units <= i64::MAX as u64;
    match result {
        Ok(retained) => {
            &&& allowed
            &&& reservation.reserved_units <= retained
            &&& final_units <= retained
            &&& (retained == reservation.reserved_units || retained == final_units)
        },
        Err(err) => err == BudgetError::Unavailable && !allowed,
    }
}

pub open spec fn debit_correction_rule(
    final_units: u64, original_debit: u64, result: Result<i64, BudgetError>,
) -> bool {
    let signed = final_units <= i64::MAX as u64 && original_debit <= i64::MAX as u64;
    match result {
        Ok(delta) => signed && delta as int + original_debit as int == final_units as int,
        Err(err) => err == BudgetError::Unavailable && !signed,
    }
}

}

#[path = "parent_certification_review_client.rs"]
mod parent_certification_review_client;
