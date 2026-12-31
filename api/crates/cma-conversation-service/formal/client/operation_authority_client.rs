use cma_conversation_service::operation_authority::rules::{
    issued_interrupt_scope, operation_agent_identity, operation_agent_stop, operation_authority,
    operation_caller, OperationAuthority, OperationCaller,
};
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn check_operation_agent_identity(requested: &str, observed: &str) {
    proof { reveal_strlit("agent"); reveal_strlit("other"); }
    let exact = operation_agent_identity("agent", "agent");
    assert(exact); // checks operation_agent_identity_rule with operation_authority_client::check_operation_agent_identity in operation_authority::authorized_read_requires_the_exact_agent_and_retains_the_stop_status
    let changed = operation_agent_identity("agent", "other");
    assert(!changed);
    let actual = operation_agent_identity(requested, observed);
    assert(actual <==> requested@ == observed@);
}

pub fn check_operation_agent_stop<R>(status: AgentStatus, stop_reason: Option<&R>) {
    let stopped = operation_agent_stop(AgentStatus::Working, Some(&23u64));
    assert(stopped == Err(AgentStatus::Working)); // checks operation_agent_stop_rule with operation_authority_client::check_operation_agent_stop in operation_authority::authorized_read_requires_the_exact_agent_and_retains_the_stop_status
    let active = operation_agent_stop(AgentStatus::Ready, None::<&u64>);
    assert(active is Ok);
    let actual = operation_agent_stop(status, stop_reason);
    assert(match actual { Ok(()) => stop_reason is None, Err(original) => stop_reason is Some && original == status });
}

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

pub fn check_authorized_operation_read(
    requested: &str,
    observed: &str,
    access: cma_conversation_service::operation_authority::rules::AgentReadAccess,
    status: AgentStatus,
    stop_reason: Option<&u64>,
) {
    use cma_conversation_service::operation_authority::rules::{
        authorized_operation_read, AgentReadAccess, AgentReadRefusal,
    };

    let denied = AgentReadAccess::Personal { interact: false };
    let denied_read = authorized_operation_read("agent", "agent", denied, AgentStatus::Working, Some(&2u64));
    assert(denied_read == Err(AgentReadRefusal::NotFound)); // checks authorized_operation_read_rule with operation_authority_client::check_authorized_operation_read in operation_authority::owned_agent_refusals_preserve_visibility_order
    let scoped = authorized_operation_read("agent", "agent", AgentReadAccess::Scoped, AgentStatus::Working, Some(&2u64));
    assert(scoped == Err(AgentReadRefusal::Stopped(AgentStatus::Working)));
    let accepted = authorized_operation_read("agent", "agent", AgentReadAccess::Scoped, AgentStatus::Ready, None::<&u64>);
    assert(accepted is Ok);
    let checked = authorized_operation_read(requested, observed, access, status, stop_reason);
    assert(requested@ != observed@ ==> checked == Err(AgentReadRefusal::NotFound));
    assert(checked == Err(AgentReadRefusal::Stopped(status)) ==> requested@ == observed@ && stop_reason is Some);
}

}
