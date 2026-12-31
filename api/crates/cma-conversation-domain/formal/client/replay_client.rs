use cma_conversation_domain::certified_approvals::{approval_wait, refutes_open_approval, ApprovalWait, LastApproval};
use cma_conversation_domain::log_replay::{log_origin, queued_row_agrees, turn_start, LogOrigin, TurnStart};
use cma_conversation_domain::output_commit::{
    prompt_is_finished, proves_prompt_origin, publishes_head, restart_effect, retires_queued_message, RestartEffect,
    RestartUpdate,
};

verus! {

pub fn check_log_origin() {
    let own = log_origin(Some(true));
    let foreign = log_origin(Some(false));
    let missing = log_origin(None);
    assert(own is Accept && foreign is Foreign && missing is Missing); // checks log_origin_rule with check_log_origin in log_replay::a_log_begins_with_its_agent
}

pub fn check_turn_start() {
    let accepted = turn_start(true, 4, 4, false, true);
    let unopened = turn_start(false, 5, 4, true, false);
    let moved = turn_start(true, 5, 4, true, false);
    let nested = turn_start(true, 4, 4, true, false);
    let model = turn_start(true, 4, 4, false, false);
    assert(accepted is Accept && unopened is NoConversation && moved is Misplaced && nested is Nested && model is InvalidModel); // checks turn_start_rule with check_turn_start in log_replay::a_turn_start_names_its_first_problem
}

pub fn check_queued_row() {
    let queued = queued_row_agrees(Some(false), Some(true));
    let consumed = queued_row_agrees(Some(true), None);
    let changed = queued_row_agrees(Some(true), Some(false));
    let lost = queued_row_agrees(Some(false), None);
    let unknown = queued_row_agrees(None, Some(true));
    assert(queued && consumed && !changed && !lost && !unknown); // checks queued_row_rule with check_queued_row in log_replay::the_log_and_the_queue_hold_the_same_messages
}

pub fn check_refuted_approval() {
    let row = LastApproval { sequence: 5, requested: true, same_approval: true };
    let same = refutes_open_approval(5, Some(row));
    let none = refutes_open_approval(4, None);
    let other = refutes_open_approval(4, Some(LastApproval { same_approval: false, ..row }));
    let again = refutes_open_approval(4, Some(row));
    let resolved = refutes_open_approval(5, Some(LastApproval { requested: false, ..row }));
    assert(!same && !none && !other && again && resolved); // checks refuted_approval_rule with check_refuted_approval in certified_approvals::a_resolved_approval_is_not_open
}

pub fn check_approval_wait() {
    let waits = approval_wait(true, false, true);
    let refused = approval_wait(false, false, true);
    let closed = approval_wait(false, true, true);
    let clear = approval_wait(false, false, false);
    assert(waits is Waits && refused is Refuse && closed is Clear && clear is Clear); // checks approval_wait_rule with check_approval_wait in certified_approvals::a_request_without_an_open_approval_is_refused
}

pub fn check_restart_effect() {
    let bookkeeping = restart_effect(RestartUpdate::Bookkeeping);
    let history = restart_effect(RestartUpdate::History);
    let unprompted = restart_effect(RestartUpdate::UnpromptedOutput);
    let live = restart_effect(RestartUpdate::LiveOutput);
    assert(bookkeeping is Keep && history is ReceiptOnly && unprompted is ReceiptOnly && live is Refuse); // checks restart_effect_rule with check_restart_effect in output_commit::a_restart_replays_no_history
}

pub fn check_published_head() {
    let rows = publishes_head(1, false);
    let closed = publishes_head(0, true);
    let nothing = publishes_head(0, false);
    assert(rows && closed && !nothing); // checks published_head_rule with check_published_head in output_commit::an_empty_commit_is_silent
}

pub fn check_finished_prompt() {
    let finished = prompt_is_finished(4, 4, DeliveryStage::Observed, true, true);
    let other = prompt_is_finished(4, 5, DeliveryStage::Observed, true, true);
    let written = prompt_is_finished(4, 4, DeliveryStage::Written, true, true);
    let open = prompt_is_finished(4, 4, DeliveryStage::Observed, false, true);
    let none = prompt_is_finished(4, 4, DeliveryStage::Observed, true, false);
    assert(finished && !other && !written && !open && !none); // checks finished_prompt_rule with check_finished_prompt in output_commit::only_an_observed_prompt_is_finished
}

pub fn check_prompt_origin() {
    let proved = proves_prompt_origin(true, 4, 4, 4, true);
    let foreign = proves_prompt_origin(false, 4, 4, 4, true);
    let row = proves_prompt_origin(true, 5, 4, 4, true);
    let named = proves_prompt_origin(true, 4, 5, 4, true);
    let time = proves_prompt_origin(true, 4, 4, 4, false);
    assert(proved && !foreign && !row && !named && !time); // checks prompt_origin_rule with check_prompt_origin in output_commit::the_start_row_names_its_prompt
}

pub fn check_retired_message() {
    let retired = retires_queued_message(4, 4, true, true, true);
    let other = retires_queued_message(5, 4, true, true, true);
    let queued = retires_queued_message(4, 4, false, true, true);
    let payload = retires_queued_message(4, 4, true, false, true);
    let dispatch = retires_queued_message(4, 4, true, true, false);
    assert(retired && !other && !queued && !payload && !dispatch); // checks retired_message_rule with check_retired_message in output_commit::only_the_named_message_leaves_the_queue
}

}
