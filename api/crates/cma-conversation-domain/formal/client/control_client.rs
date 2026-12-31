use cma_conversation_domain::cancellation_record::{
    valid_cancellation_identity, valid_cancellation_record, valid_cancellation_revision, valid_cancelled_response,
    CancellationRecord,
};
use cma_conversation_domain::output_binding::{row_proves_dispatch, row_proves_turn};
use cma_conversation_domain::read_authority::{
    held_stream_serves, held_target_is_current, read_is_personal, response_audience, HeldTarget, ResponseAudience,
};
use cma_conversation_domain::response_control::{
    control_target_is_active, shows_send_now, supports_control, valid_review_page, waits_for_review, ControlKind,
    SendNowState,
};

verus! {

pub fn check_cancellation_identity() {
    let plain = valid_cancellation_identity("x");
    let empty = valid_cancellation_identity("");
    let control = valid_cancellation_identity("x\n");
    proof {
        one_letter();
        reveal_strlit("x\n");
        assert("x\n"@[1] == '\n');
    }
    assert(plain && !empty && !control); // checks cancellation_identity_rule with check_cancellation_identity in cancellation_record::an_identity_is_visible_and_bounded
}

pub fn check_cancellation_revision() {
    let first = valid_cancellation_revision(1);
    let last = valid_cancellation_revision(0x7fff_ffff_ffff_ffff);
    let zero = valid_cancellation_revision(0);
    let unsigned = valid_cancellation_revision(0x8000_0000_0000_0000);
    assert(first && last && !zero && !unsigned); // checks cancellation_revision_rule with check_cancellation_revision in cancellation_record::a_revision_is_positive_and_signed
}

pub fn check_cancellation_record() {
    let record = CancellationRecord {
        version: 1, own_command: true, other_target: true, same_request: true, dated: true, interrupt: true,
        has_output: false, completed_unstarted: true,
    };
    let valid = valid_cancellation_record(record);
    let version = valid_cancellation_record(CancellationRecord { version: 0, ..record });
    let foreign = valid_cancellation_record(CancellationRecord { own_command: false, ..record });
    let itself = valid_cancellation_record(CancellationRecord { other_target: false, ..record });
    let changed = valid_cancellation_record(CancellationRecord { same_request: false, ..record });
    let undated = valid_cancellation_record(CancellationRecord { dated: false, ..record });
    let message = valid_cancellation_record(CancellationRecord { interrupt: false, ..record });
    let output = valid_cancellation_record(CancellationRecord { has_output: true, ..record });
    let started = valid_cancellation_record(CancellationRecord { completed_unstarted: false, ..record });
    assert(valid && !version && !foreign && !itself && !changed && !undated && !message && !output && !started); // checks cancellation_record_rule with check_cancellation_record in cancellation_record::a_cancellation_is_a_completed_interrupt
}

pub fn check_cancelled_response() {
    let valid = valid_cancelled_response(true, true, true, true);
    let command = valid_cancelled_response(false, true, true, true);
    let response = valid_cancelled_response(true, false, true, true);
    let foreign = valid_cancelled_response(true, true, false, true);
    let control = valid_cancelled_response(true, true, true, false);
    assert(valid && !command && !response && !foreign && !control); // checks cancelled_response_rule with check_cancelled_response in cancellation_record::a_cancelled_response_is_the_named_message
}

pub fn check_output_fence() {
    let proves = row_proves_dispatch(true, 4, 4, true, true);
    let foreign = row_proves_dispatch(false, 4, 4, true, true);
    let later = row_proves_dispatch(true, 5, 4, true, true);
    let moved = row_proves_dispatch(true, 4, 4, false, true);
    let other = row_proves_dispatch(true, 4, 4, true, false);
    assert(proves && !foreign && !later && !moved && !other); // checks output_fence_rule with check_output_fence in output_binding::the_dispatch_row_names_its_operation
}

pub fn check_output_turn() {
    let proves = row_proves_turn(true, 3, Some(3), 3, true);
    let foreign = row_proves_turn(false, 3, Some(3), 3, true);
    let moved = row_proves_turn(true, 4, Some(3), 3, true);
    let other = row_proves_turn(true, 3, Some(4), 3, true);
    let none = row_proves_turn(true, 3, None, 3, true);
    let origin = row_proves_turn(true, 3, Some(3), 3, false);
    assert(proves && !foreign && !moved && !other && !none && !origin); // checks output_turn_rule with check_output_turn in output_binding::the_turn_row_names_its_command
}

pub fn check_personal_read() {
    let policy = read_is_personal(false, Some(true), false);
    let sandbox = read_is_personal(false, None, true);
    let other = read_is_personal(false, Some(false), true);
    let stranger = read_is_personal(false, None, false);
    let binding = read_is_personal(true, Some(true), true);
    assert(policy && sandbox && !other && !stranger && !binding); // checks personal_read_rule with check_personal_read in read_authority::only_the_owner_reads_personally
}

pub fn check_response_audience() {
    let owner = response_audience(true, true);
    let binding = response_audience(false, true);
    let shared = response_audience(false, false);
    assert(owner is Personal && binding is Binding && shared is Shared); // checks response_audience_rule with check_response_audience in read_authority::each_reader_gets_one_view
}

pub fn check_held_stream() {
    let serves = held_stream_serves(true, true, None);
    let agent = held_stream_serves(false, true, None);
    let caller = held_stream_serves(true, false, None);
    let observing = held_stream_serves(true, true, Some(1));
    assert(serves && !agent && !caller && !observing); // checks held_stream_rule with check_held_stream in read_authority::a_held_stream_serves_its_own_caller
}

pub fn check_held_target() {
    let target = HeldTarget { agent: true, conversation: true, worktree: true, workspace: true, sandbox: true };
    let same = held_target_is_current(target);
    let agent = held_target_is_current(HeldTarget { agent: false, ..target });
    let conversation = held_target_is_current(HeldTarget { conversation: false, ..target });
    let worktree = held_target_is_current(HeldTarget { worktree: false, ..target });
    let workspace = held_target_is_current(HeldTarget { workspace: false, ..target });
    let sandbox = held_target_is_current(HeldTarget { sandbox: false, ..target });
    assert(same && !agent && !conversation && !worktree && !workspace && !sandbox); // checks held_target_rule with check_held_target in read_authority::any_changed_record_ends_a_held_read
}

pub fn check_supported_control() {
    let interrupt = supports_control(ControlKind::Interrupt, true, false, false);
    let steer = supports_control(ControlKind::Steer, true, false, true);
    let approval = supports_control(ControlKind::Approval, false, false, true);
    let message = supports_control(ControlKind::Message, true, true, true);
    assert(interrupt && !steer && approval && !message); // checks supported_control_rule with check_supported_control in response_control::each_control_needs_its_own_support
}

pub fn check_control_target() {
    let active = control_target_is_active(false, Some(4), Some(4));
    let ended = control_target_is_active(true, Some(4), Some(4));
    let other = control_target_is_active(false, Some(4), Some(5));
    let queued = control_target_is_active(false, None, None);
    assert(active && !ended && !other && !queued); // checks control_target_rule with check_control_target in response_control::a_control_needs_the_active_turn
}

pub fn check_send_now() {
    let state = SendNowState {
        cancel: true, own_session: true, interruptible: true, stored: true, unfunded: true, permitted: true,
    };
    let shown = shows_send_now(true, state);
    let inactive = shows_send_now(false, state);
    let runtime = shows_send_now(true, SendNowState { cancel: false, ..state });
    let binding = shows_send_now(true, SendNowState { own_session: false, ..state });
    let stopping = shows_send_now(true, SendNowState { interruptible: false, ..state });
    let store = shows_send_now(true, SendNowState { stored: false, ..state });
    let credit = shows_send_now(true, SendNowState { unfunded: false, ..state });
    let reader = shows_send_now(true, SendNowState { permitted: false, ..state });
    assert(shown && !inactive && !runtime && !binding && !stopping && !store && !credit && !reader); // checks send_now_rule with check_send_now in response_control::send_now_needs_every_condition
}

pub fn check_review_page() {
    let first = valid_review_page(1, 0);
    let last = valid_review_page(4, 0x7fff_ffff_ffff_ffff);
    let empty = valid_review_page(0, 0);
    let long = valid_review_page(5, 0);
    let unsigned = valid_review_page(4, 0x8000_0000_0000_0000);
    assert(first && last && !empty && !long && !unsigned); // checks review_page_rule with check_review_page in response_control::a_review_page_has_four_rows_at_most
}

pub fn check_review_row() {
    let waits = waits_for_review(true, false, true);
    let foreign = waits_for_review(false, false, true);
    let ended = waits_for_review(true, true, true);
    let queued = waits_for_review(true, false, false);
    assert(waits && !foreign && !ended && !queued); // checks review_row_rule with check_review_row in response_control::only_an_open_dispatch_waits_for_review
}

}
