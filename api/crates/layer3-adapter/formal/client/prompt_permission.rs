//! Exercise the retained prompt permission rule compiled into the adapter.

use layer3_adapter::prompt_permission::{
    attach_permission, permission_read_step, permission_step, prompt_attempt, prompt_reply_action,
    AttachPermission, PermissionStep, PermissionWrite, ReadObservation,
};
use vstd::prelude::*;

verus! {

fn only_a_settled_or_confirmed_permission_begins_a_prompt() {
    let silent = prompt_attempt(AttachPermission::Unconfirmed);
    assert(silent is NotWritten); // checks prompt_attempt_rule with only_a_settled_or_confirmed_permission_begins_a_prompt in a_silent_permission_ends_as_not_written_and_retires_the_writer
    let settled = prompt_attempt(AttachPermission::Settled);
    assert(settled is Begin);
    let confirmed = prompt_attempt(AttachPermission::Confirmed);
    assert(confirmed is Begin);
}

fn only_a_reported_open_permission_is_confirmed() {
    let open = permission_step(true, Some(true));
    assert(open is Confirm); // checks permission_step_rule with only_a_reported_open_permission_is_confirmed in prompt_permission::a_permission_is_confirmed_only_where_one_is_open
    let closed = permission_step(true, Some(false));
    assert(closed is Settled);
    let absent = permission_step(false, None);
    assert(absent is Settled);
    let late = permission_step(true, None);
    assert(late is Unknown);
}

fn only_an_acknowledged_write_confirms() {
    let refused = attach_permission(PermissionStep::Confirm, PermissionWrite::Refused);
    assert(refused is Unconfirmed); // checks attach_permission_rule with only_an_acknowledged_write_confirms in prompt_permission::only_an_acknowledged_write_lets_a_prompt_begin
    let silent = attach_permission(PermissionStep::Confirm, PermissionWrite::Unanswered);
    assert(silent is Unconfirmed);
    let written = attach_permission(PermissionStep::Confirm, PermissionWrite::Acknowledged);
    assert(written is Confirmed);
    let unknown = attach_permission(PermissionStep::Unknown, PermissionWrite::Acknowledged);
    assert(unknown is Unconfirmed);
    let settled = attach_permission(PermissionStep::Settled, PermissionWrite::NotTried);
    assert(settled is Settled);
}

fn permission_reader_checks_all_observations(read: ReadObservation<bool, u8>) {
    let ghost open = read matches ReadObservation::Present(value) && value;
    let ghost settled = read is Absent || (read matches ReadObservation::Present(value) && !value);
    let ghost failed = read is Malformed;
    let result = permission_read_step(read);
    assert(((result is Confirm) == open) && ((result is Settled) == settled) && ((result is Unknown) == failed)); // checks permission_read_step_result with permission_reader_checks_all_observations in conversation_channel::guard_tests::permission_report_timeout_refuses_without_sending
}

fn prompt_waiter_checks_all_observations(read: ReadObservation<u8, u8>, recoverable: bool) {
    let ghost failed = read is Malformed;
    let action = prompt_reply_action(read, recoverable);
    assert(((action is NoFailure) == !failed) && ((action is RetainForRecovery) == (failed && recoverable)) && ((action is PublishFailure) == (failed && !recoverable))); // checks prompt_reply_action_result with prompt_waiter_checks_all_observations in hosted::acp::tests::provider_recovery_tests::failed_prompt_waiter_publishes_only_for_untracked_prompt
}

} // verus!
