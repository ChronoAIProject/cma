use cma_conversation_service::operation_authority::rules::{
    issued_interrupt_scope, operation_authority, operation_caller, OperationAuthority, OperationCaller,
};
use vstd::prelude::*;

verus! {

pub fn check_issued_interrupt_scope(
    requested: &str, observed: &str, stopping: bool, selected: Option<u64>, active: Option<u64>,
) {
    let stale = issued_interrupt_scope("agent", "agent", false, Some(3), Some(4));
    assert(!stale); // checks issued_interrupt_scope_rule with operation_authority_client::check_issued_interrupt_scope in operation_authority::issued_interrupt_requires_original_agent_and_turn
    let exact = issued_interrupt_scope("agent", "agent", false, Some(3), Some(3));
    assert(exact);
    let absent = issued_interrupt_scope("agent", "agent", false, None, None);
    assert(!absent);
    let refused = issued_interrupt_scope("agent", "agent", true, Some(3), Some(3));
    assert(!refused);
    let result = issued_interrupt_scope(requested, observed, stopping, selected, active);
    assert(result ==> requested@ == observed@ && !stopping && selected is Some && selected == active);
}

pub fn check_operation_caller(expected: OperationCaller<'_>, current: OperationCaller<'_>) {
    proof { reveal_strlit("origin"); reveal_strlit("other"); }
    let scoped = OperationCaller { subject: "origin", grants: &[1isize, 3] };
    let exact = operation_caller(scoped, scoped);
    assert(exact); // checks operation_caller_rule with operation_authority_client::check_operation_caller in operation_authority::operation_authority_preserves_caller_and_scope
    let wrong_grant = operation_caller(scoped, OperationCaller { subject: "origin", grants: &[1isize, 4] });
    assert(!wrong_grant);
    let wrong_subject = operation_caller(scoped, OperationCaller { subject: "other", ..scoped });
    assert(!wrong_subject);
    let result = operation_caller(expected, current);
    assert(result ==> expected.subject@ == current.subject@);
    assert(result ==> expected.grants@ =~= current.grants@);
}

pub fn check_operation_authority(settings: Option<u8>, command: Option<u16>) {
    let configured = operation_authority(Some(7u8), Some(9u16));
    assert(configured == OperationAuthority::Settings(7u8)); // checks operation_authority_rule with operation_authority_client::check_operation_authority in operation_authority::operation_authority_preserves_caller_and_scope
    let execution = operation_authority(None::<u8>, Some(9u16));
    assert(execution == OperationAuthority::Command(9u16));
    let unauthored = operation_authority(None::<u8>, None::<u16>);
    assert(unauthored is Personal);
    let result = operation_authority(settings, command);
    assert(result is Personal <==> settings is None && command is None);
}

}
