//! Exercise the retained prompt permission rule compiled into the adapter.

use cma_sandbox_contract::prompt_permission::{
    attach_permission, delivery_seconds, permission_step, prompt_attempt, settled_prompt_attempt,
    AttachPermission, PermissionStep, PermissionWrite,
};
use vstd::prelude::*;

verus! {

fn only_a_settled_or_confirmed_permission_begins_a_prompt() {
    let silent = prompt_attempt(AttachPermission::Unconfirmed);
    assert(silent is NotWritten); // checks prompt_attempt_rule with prompt_permission_client::only_a_settled_or_confirmed_permission_begins_a_prompt in prompt_permission::only_an_acknowledged_write_lets_a_prompt_begin
    let settled = prompt_attempt(AttachPermission::Settled);
    assert(settled is Begin);
    let confirmed = prompt_attempt(AttachPermission::Confirmed);
    assert(confirmed is Begin);
}

fn only_a_reported_open_permission_is_confirmed() {
    let open = permission_step(true, Some(true));
    assert(open is Confirm); // checks permission_step_rule with prompt_permission_client::only_a_reported_open_permission_is_confirmed in prompt_permission::a_permission_is_confirmed_only_where_one_is_open
    let closed = permission_step(true, Some(false));
    assert(closed is Settled);
    let absent = permission_step(false, None);
    assert(absent is Settled);
    let late = permission_step(true, None);
    assert(late is Unknown);
}

fn only_an_acknowledged_write_confirms() {
    let refused = attach_permission(PermissionStep::Confirm, PermissionWrite::Refused);
    assert(refused is Unconfirmed); // checks attach_permission_rule with prompt_permission_client::only_an_acknowledged_write_confirms in prompt_permission::only_an_acknowledged_write_lets_a_prompt_begin
    let silent = attach_permission(PermissionStep::Confirm, PermissionWrite::Unanswered);
    assert(silent is Unconfirmed);
    let written = attach_permission(PermissionStep::Confirm, PermissionWrite::Acknowledged);
    assert(written is Confirmed);
    let unknown = attach_permission(PermissionStep::Unknown, PermissionWrite::Acknowledged);
    assert(unknown is Unconfirmed);
    let settled = attach_permission(PermissionStep::Settled, PermissionWrite::NotTried);
    assert(settled is Settled);
}

fn confirmation_and_prompt_have_separate_exact_deadlines() {
    let extended = delivery_seconds(true);
    assert(extended == 15); // checks permission_delivery_seconds_rule with prompt_permission_client::confirmation_and_prompt_have_separate_exact_deadlines in prompt_permission::ordinary_and_extended_frames_use_the_original_deadlines
    let ordinary = delivery_seconds(false);
    assert(ordinary == 2);
}

fn prompt_gate_uses_the_actual_confirmation_result() {
    let refused = settled_prompt_attempt(PermissionStep::Confirm, PermissionWrite::Refused);
    assert(refused is NotWritten); // checks settled_prompt_attempt_rule with prompt_permission_client::prompt_gate_uses_the_actual_confirmation_result in prompt_permission::only_an_acknowledged_write_lets_a_prompt_begin
    let confirmed = settled_prompt_attempt(PermissionStep::Confirm, PermissionWrite::Acknowledged);
    assert(confirmed is Begin);
    let unknown = settled_prompt_attempt(PermissionStep::Unknown, PermissionWrite::Acknowledged);
    assert(unknown is NotWritten);
}

} // verus!
