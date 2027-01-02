use cma_core_store::retirement_slot_rules::*;
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {

pub fn selects_exact_slot_origin() {
    use SlotField::*;
    let fresh = retirement_slot_source::<u8, u8, u8>(Missing, Missing, false, Err(1), Null);
    let refused = retirement_slot_source::<u8, u8, u8>(Value(false), Missing, true, Ok("failed"), Missing);
    let stored = retirement_slot_source(Value(true), Value(4u8), true, Err::<&str, _>(1u8), Value(5u8));
    let legacy = retirement_slot_source(Value(true), Missing::<u8>, false, Ok::<_, u8>("failed"), Value(5u8));
    let counter = retirement_slot_source::<u8, u8, u8>(Value(true), Missing, false, Ok("failed"), WrongType);
    let foreign = retirement_slot_source::<u8, u8, u8>(Value(true), Missing, false, Ok("retiring"), Missing);
    let ghost exact = fresh is Fresh && refused is Refused && (stored matches SlotOriginSource::Stored(4))
        && (legacy matches SlotOriginSource::LegacyLease(5)) && counter is LegacyCounter && foreign is Refused;
    assert(exact); // checks retirement_slot_source_result with retirement_slot_client::selects_exact_slot_origin in retirement_slot::release_origin_selects_fresh_retained_legacy_and_refused_sources
}

pub fn old_positive_origin(next: u64) {
    let zero = retirement_slot_previous(0);
    let one = retirement_slot_previous(1);
    let two = retirement_slot_previous(2);
    let observed = retirement_slot_previous(next);
    let ghost exact = zero.is_none() && one.is_none() && two == Some(1)
        && (if next > 1 { observed == Some((next - 1) as u64) } else { observed.is_none() });
    assert(exact); // checks retirement_slot_previous_result with retirement_slot_client::old_positive_origin in retirement_slot::legacy_slot_counter_and_kind_require_original_authority
}

pub fn only_failed_create_kinds_can_supply_slot_release(kind: MajorOpKind) {
    let allowed = retirement_slot_lease_allowed(kind);
    let provision = retirement_slot_lease_allowed(MajorOpKind::ProvisionSandbox);
    let prepared = retirement_slot_lease_allowed(MajorOpKind::ClaimPreparedSandbox);
    let other = retirement_slot_lease_allowed(MajorOpKind::RetireSandbox);
    let ghost exact = provision && prepared && !other && (allowed <==> (kind is ProvisionSandbox || kind is ClaimPreparedSandbox));
    assert(exact); // checks retirement_slot_lease_result with retirement_slot_client::only_failed_create_kinds_can_supply_slot_release in retirement_slot::legacy_slot_counter_and_kind_require_original_authority
}

pub fn release_text_has_existing_boundaries() {
    proof { reveal_strlit(""); }
    let empty = retirement_slot_operation_allowed(SlotOperation::Text(""));
    let missing = retirement_slot_operation_allowed(SlotOperation::Missing);
    let wrong_type = retirement_slot_operation_allowed(SlotOperation::WrongType);
    let unset = retirement_slot_operation_allowed(SlotOperation::Null);
    let ghost exact = !empty && !missing && !wrong_type && unset;
    assert(exact); // checks retirement_slot_operation_result with retirement_slot_client::release_text_has_existing_boundaries in retirement_slot::slot_acknowledgement_preserves_exact_null_text_and_first_refusal
}

pub fn ack_keeps_exact_first_refusal(op: &str, foreign: &str)
    requires
        retirement_slot_operation_result(SlotOperation::Text(op), true),
        op@ != foreign@,
{
    use SlotField::*;
    use SlotOperation as Operation;
    let missing = retirement_slot_ack::<u8>(Operation::Text(op), 2, Missing);
    let bad = retirement_slot_ack::<u8>(Operation::Text(op), 2, Value((Operation::Text(foreign), Err(7))));
    let reached = retirement_slot_ack::<u8>(Operation::Text(op), 2, Value((Operation::Text(op), Err(7))));
    let exact_null = retirement_slot_ack::<u8>(Operation::Null, 2, Value((Operation::Null, Ok(2))));
    let no_null = retirement_slot_ack::<u8>(Operation::Null, 2, Value((Operation::Missing, Ok(2))));
    let zero = retirement_slot_ack::<u8>(Operation::Null, 0, Value((Operation::Null, Err(8))));
    let wrong = retirement_slot_ack::<u8>(Operation::Null, 2, Value((Operation::Null, Ok(3))));
    let ghost exact = missing == Ok(true) && bad == Ok(false) && reached == Err(7)
        && exact_null == Ok(true) && no_null == Ok(false) && zero == Ok(false) && wrong == Ok(false);
    assert(exact); // checks retirement_slot_ack_result with retirement_slot_client::ack_keeps_exact_first_refusal in retirement_slot::slot_acknowledgement_preserves_exact_null_text_and_first_refusal
}

}
