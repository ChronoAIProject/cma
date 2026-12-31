use cma_conversation_domain::mutation_purpose::{
    deadline_refuses_mutation, held_output_may_settle, keeps_private_output,
    mutation_admits_context, mutation_answers_approval, mutation_needs_admission, mutation_retires_interrupt,
    replayed_message_is_same, settled_status_is_exact, valid_work_change, HeldOutput, LoggedDelivery,
};

verus! {

pub fn check_approval_mutation() {
    let caller = mutation_answers_approval(true, true);
    let runtime = mutation_answers_approval(false, true);
    let other = mutation_answers_approval(true, false);
    assert(caller && !runtime && !other); // checks approval_mutation_rule with check_approval_mutation in mutation_purpose::only_a_caller_answers_an_approval
}

pub fn check_context_mutation() {
    let refresh = mutation_admits_context(true, true, DeliveryStage::Fenced);
    let sent = mutation_admits_context(true, true, DeliveryStage::Written);
    let free = mutation_admits_context(false, true, DeliveryStage::Fenced);
    let other = mutation_admits_context(true, false, DeliveryStage::Fenced);
    assert(refresh && !sent && !free && !other); // checks context_mutation_rule with check_context_mutation in mutation_purpose::a_context_refresh_is_admitted_before_it_is_sent
}

pub fn check_retired_interrupt() {
    let row = LoggedDelivery { operation: 4, interrupt: true, stage: DeliveryStage::RuntimeLost };
    let retired = mutation_retires_interrupt(true, 4, Some(row));
    let open = mutation_retires_interrupt(false, 4, Some(row));
    let other = mutation_retires_interrupt(true, 5, Some(row));
    let message = mutation_retires_interrupt(true, 4, Some(LoggedDelivery { interrupt: false, ..row }));
    let uncertain = mutation_retires_interrupt(true, 4, Some(LoggedDelivery { stage: DeliveryStage::Uncertain, ..row }));
    let silent = mutation_retires_interrupt(true, 4, None);
    assert(retired && !open && !other && !message && !uncertain && !silent); // checks retired_interrupt_rule with check_retired_interrupt in mutation_purpose::one_row_retires_its_own_interrupt
}

pub fn check_deadline_refusal() {
    let input = deadline_refuses_mutation(true, true, false);
    let moved = deadline_refuses_mutation(true, false, true);
    let evidence = deadline_refuses_mutation(true, false, false);
    let open = deadline_refuses_mutation(false, true, true);
    assert(input && moved && !evidence && !open); // checks deadline_refusal_rule with check_deadline_refusal in mutation_purpose::an_expired_deadline_admits_only_evidence
}

pub fn check_work_change() {
    let unchanged = valid_work_change(false, false, false, false);
    let foreign = valid_work_change(true, false, true, true);
    let installed = valid_work_change(true, true, true, true);
    let paused = valid_work_change(true, true, false, true);
    let silent = valid_work_change(true, true, true, false);
    assert(unchanged && !foreign && installed && !paused && !silent); // checks work_change_rule with check_work_change in mutation_purpose::only_an_installation_changes_work
}

pub fn check_admission_need() {
    let installs = mutation_needs_admission(true, false, false);
    let renames = mutation_needs_admission(false, true, false);
    let input = mutation_needs_admission(false, false, true);
    let evidence = mutation_needs_admission(false, false, false);
    assert(installs && renames && input && !evidence); // checks admission_need_rule with check_admission_need in mutation_purpose::evidence_needs_no_admission
}

pub fn check_private_output() {
    let kept = keeps_private_output(CapacitySettlement::Private, true);
    let public = keeps_private_output(CapacitySettlement::Failure, true);
    let empty = keeps_private_output(CapacitySettlement::Private, false);
    assert(kept && !public && !empty); // checks private_output_rule with check_private_output in mutation_purpose::output_without_room_is_kept
}

pub fn check_held_output() {
    let absent = held_output_may_settle(None);
    let current = held_output_may_settle(Some(HeldOutput { current: true, empty: false }));
    let empty = held_output_may_settle(Some(HeldOutput { current: false, empty: true }));
    let stale = held_output_may_settle(Some(HeldOutput { current: false, empty: false }));
    assert(absent && current && empty && !stale); // checks held_output_rule with check_held_output in mutation_purpose::stale_output_ends_no_turn
}

pub fn check_settled_status() {
    let exact = settled_status_is_exact(true, true);
    let moved = settled_status_is_exact(false, true);
    let open = settled_status_is_exact(true, false);
    assert(exact && !moved && !open); // checks settled_status_rule with check_settled_status in mutation_purpose::a_settled_turn_ends_ready
}

pub fn check_replayed_message() {
    let same = replayed_message_is_same(true, true, true);
    let before = replayed_message_is_same(false, true, true);
    let key = replayed_message_is_same(true, false, true);
    let agent = replayed_message_is_same(true, true, false);
    assert(same && !before && !key && !agent); // checks replayed_message_rule with check_replayed_message in mutation_purpose::a_repeat_returns_its_own_message
}

}
