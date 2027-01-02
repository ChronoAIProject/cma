#![feature(proc_macro_hygiene)]

use cma_core_store::credit_standing::CreditAdmission;
use credit_admission_producer::credit_admission_rules::*;
use layer2_core::sandbox::AgentOperationKind;
use vstd::prelude::*;

verus! {

fn check_command_credit_preflight(kind: AgentOperationKind, receipt: Option<Result<Option<u32>, u32>>) {
    let actual = command_credit_preflight(kind, receipt);
    assert(actual ==> !(kind is Interrupt) && !(receipt matches Some(Ok(Some(_)))));
    let known = command_credit_preflight(AgentOperationKind::SendMessage, Some(Ok::<_, u32>(Some(13u32))));
    let interrupt = command_credit_preflight::<u32, u32>(AgentOperationKind::Interrupt, None);
    let absent = command_credit_preflight::<u32, u32>(AgentOperationKind::SendMessage, Some(Ok(None)));
    let failed = command_credit_preflight::<u32, u32>(AgentOperationKind::AnswerApproval, Some(Err(8)));
    assert(!known && !interrupt && absent && failed); // checks command_credit_preflight_rule with check_command_credit_preflight in command_preflight_skips_interrupts_and_known_receipts
}

fn check_command_credit_dispatch() {
    let approval = command_credit_dispatch(AgentOperationKind::AnswerApproval, true);
    let message = command_credit_dispatch(AgentOperationKind::SendMessage, true);
    let interrupt = command_credit_dispatch(AgentOperationKind::Interrupt, true);
    let disabled = command_credit_dispatch(AgentOperationKind::AnswerApproval, false);
    assert(approval && message && !interrupt && !disabled); // checks command_credit_dispatch_rule with check_command_credit_dispatch in command_credit_dispatch_only_exempts_interrupt_or_disabled_standing
}

fn check_command_credit_reservation() {
    let mixed = command_credit_reservation(
        AgentOperationKind::Interrupt, Some(AgentOperationKind::SendMessage), false, true,
    );
    let approval = command_credit_reservation(AgentOperationKind::AnswerApproval, None, false, true);
    let interrupt = command_credit_reservation(AgentOperationKind::Interrupt, None, false, true);
    let startup = command_credit_reservation(AgentOperationKind::SendMessage, None, true, true);
    let disabled = command_credit_reservation(AgentOperationKind::SendMessage, None, false, false);
    assert(mixed && approval && !interrupt && !startup && !disabled); // checks command_credit_reservation_rule with check_command_credit_reservation in command_credit_reservation_checks_the_replacement_before_exempting_interrupt
}

fn check_lifecycle_credit_payer(parent: Option<u32>, owner: u32) {
    let actual = lifecycle_credit_payer(parent, owner);
    assert(actual matches LifecycleCreditPayer::Parent(id) ==> parent == Some(id));
    assert(actual matches LifecycleCreditPayer::Owner(id) ==> parent is None && id == owner);
    let existing = lifecycle_credit_payer(Some(7u32), 19u32);
    let new = lifecycle_credit_payer(None::<u32>, 19u32);
    assert(existing == LifecycleCreditPayer::Parent(7u32) && new == LifecycleCreditPayer::Owner(19u32)); // checks lifecycle_credit_payer_rule with check_lifecycle_credit_payer in preflight_keeps_the_exact_parent_or_creation_owner
}

fn check_lifecycle_credit_session(port: Option<u32>, parent: Option<u32>, owner: u32) {
    let actual = lifecycle_credit_session(port, parent, owner);
    assert(actual matches Some((selected, LifecycleCreditPayer::Parent(id))) ==>
        port == Some(selected) && parent == Some(id));
    assert(actual matches Some((selected, LifecycleCreditPayer::Owner(id))) ==>
        port == Some(selected) && parent is None && id == owner);
    let disabled = lifecycle_credit_session(None::<u32>, Some(7u32), 19u32);
    let existing = lifecycle_credit_session(Some(23u32), Some(7u32), 19u32);
    let new = lifecycle_credit_session(Some(23u32), None::<u32>, 19u32);
    assert(disabled is None && existing == Some((23u32, LifecycleCreditPayer::Parent(7u32))) && new == Some((23u32, LifecycleCreditPayer::Owner(19u32)))); // checks lifecycle_credit_session_rule with check_lifecycle_credit_session in lifecycle_session_preserves_disabled_parent_and_owner_routes
}

fn check_lifecycle_credit_parent_row(read: Result<Option<u32>, u32>) {
    let actual = lifecycle_credit_parent_row(read);
    assert(actual matches Ok(Ok(row)) ==> read == Ok(Some(row)));
    assert(actual == Ok(Err(())) ==> read == Ok(None));
    let missing = lifecycle_credit_parent_row::<u32, u32>(Ok(None));
    let exact = lifecycle_credit_parent_row::<u32, u32>(Ok(Some(7)));
    let failed = lifecycle_credit_parent_row::<u32, u32>(Err(19));
    assert(missing == Ok(Err(())) && exact == Ok(Ok(7u32)) && failed == Err(19u32)); // checks lifecycle_credit_parent_row_rule with check_lifecycle_credit_parent_row in lifecycle_session_rejects_missing_parent_and_keeps_driver_error
}

fn check_first_effect_credit(installed: bool, parent: Option<(u32, &str)>, owner: &str) {
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    let actual = first_effect_credit(installed, parent, owner);
    assert(actual matches FirstEffectCredit::Check(row) ==>
        installed && (parent matches Some((read, payer)) && read == row && payer@ == owner@));
    let disabled = first_effect_credit(false, Some((7u32, "other")), "owner");
    let missing = first_effect_credit::<u32>(true, None, "owner");
    let foreign = first_effect_credit(true, Some((7u32, "other")), "owner");
    let own = first_effect_credit(true, Some((7u32, "owner")), "owner");
    assert(disabled is Unasked && missing is MissingParent && foreign is ForeignParent && own == FirstEffectCredit::Check(7u32)); // checks first_effect_credit_rule with check_first_effect_credit in a_first_effect_is_judged_for_the_owner_of_its_sandbox
}

fn check_canary_credit_preflight(fresh: Option<u32>, redemption: Option<Result<Option<u32>, u32>>) {
    let actual = canary_credit_preflight(fresh, redemption);
    assert(actual ==> fresh is Some && !(redemption matches Some(Ok(Some(_)))));
    let replay = canary_credit_preflight(Some(13u32), Some(Ok::<_, u32>(Some(34u32))));
    let no_fresh = canary_credit_preflight::<u32, u32, u32>(None, None);
    let absent = canary_credit_preflight::<u32, u32, u32>(Some(13), Some(Ok(None)));
    let failed = canary_credit_preflight::<u32, u32, u32>(Some(13), Some(Err(34)));
    assert(!replay && !no_fresh && absent && failed); // checks canary_credit_preflight_rule with check_canary_credit_preflight in canary_preflight_needs_fresh_material_and_skips_known_redemption
}

fn check_new_credit_verdict(observed: Option<Result<CreditAdmission, u32>>) {
    let actual = new_credit_verdict(observed);
    assert(actual == Ok(Ok(())) ==> observed is None || observed == Some(Ok(CreditAdmission::Allowed)));
    assert(actual matches Err(code) ==> observed == Some(Err(code)));
    let disabled = new_credit_verdict::<u32>(None);
    let allowed = new_credit_verdict::<u32>(Some(Ok(CreditAdmission::Allowed)));
    let restricted = new_credit_verdict::<u32>(Some(Ok(CreditAdmission::Restricted)));
    let unavailable = new_credit_verdict::<u32>(Some(Ok(CreditAdmission::Unavailable)));
    let failed = new_credit_verdict::<u32>(Some(Err(19)));
    assert(disabled == Ok(Ok(())) && allowed == Ok(Ok(())) && restricted == Ok(Err(NewCreditRefusal::Restricted)) && unavailable == Ok(Err(NewCreditRefusal::Unavailable)) && failed == Err(19u32)); // checks new_credit_verdict_rule with check_new_credit_verdict in new_credit_verdict_distinguishes_disabled_denial_unavailable_and_driver_failure
}

}
