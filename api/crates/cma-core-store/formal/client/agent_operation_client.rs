use cma_core_store::sandbox_storage::agent_operation::rules::*;
use cma_core_store::stored_value::rules::StoredValue;
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus, OpExecPhase};
use vstd::prelude::*;

verus! {

pub fn check_child_admission(operation: &str, former: &str, foreign: &str)
    requires operation@ != former@, operation@ != foreign@, former@ != foreign@,
{
    let revive = ObservedLease { operation, kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::Executing, fence: 9 };
    let own = ObservedLease { fence: 4, ..revive };
    let old = ObservedLease { operation: former, fence: 4, ..revive };
    let first = child_admission(revive, None, 0, None);
    let rollback = child_admission(ObservedLease { phase: OpExecPhase::FencingRollback, ..revive }, Some(own), 4, None);
    let paused = child_admission(ObservedLease { kind: MajorOpKind::PauseSandbox, ..revive }, Some(own), 4, None);
    let ghost waiting = rollback is Refuse && paused is Refuse;
    let reused = child_admission(revive, Some(own), 4, None);
    let refused = child_admission(revive, Some(old), 4, Some(ObservedLease { operation: foreign, ..old }));
    let replaced = child_admission(revive, Some(old), 4, Some(old));
    let stale = child_admission(revive, Some(own), 5, None);
    let pausing = child_admission(revive, Some(ObservedLease { kind: MajorOpKind::PauseSandbox, ..own }), 4, None);
    let ghost conflicting = stale is Refuse && pausing is Refuse;
    assert(first is Admit && waiting && reused is Reuse && refused is Refuse && replaced is Admit && conflicting); // checks child_admission_rule with agent_operation_client::check_child_admission in agent_operation::only_the_own_or_abandoned_child_lease_passes
}

pub fn check_revive_admission_time() {
    let exact = revive_admission_time(900, 600);
    let below = revive_admission_time(i64::MIN, 1);
    let wide = revive_admission_time(0, 9_223_372_036_854_775_808);
    assert(exact == Some(300i64) && below is None && wide is None); // checks revive_admission_time_rule with agent_operation_client::check_revive_admission_time in agent_operation::the_admission_time_keeps_the_whole_limit
}

pub fn check_first_child_fence() {
    let first = first_child_fence(0);
    let last = first_child_fence(9_223_372_036_854_775_806);
    let outside = first_child_fence(9_223_372_036_854_775_807);
    assert(first == Some(1u64) && last == Some(9_223_372_036_854_775_807u64) && outside is None); // checks first_child_fence_rule with agent_operation_client::check_first_child_fence in agent_operation::the_first_fence_stays_inside_the_stored_width
}

pub fn check_stored_operation_fence() {
    let valid = stored_operation_fence(Some(4));
    let zero = stored_operation_fence(Some(0));
    let negative = stored_operation_fence(Some(-3));
    let missing = stored_operation_fence(None);
    assert(valid == Some(4u64) && zero is None && negative is None && missing is None); // checks stored_operation_fence_rule with agent_operation_client::check_stored_operation_fence in agent_operation::only_a_positive_stored_fence_counts
}

pub fn check_known_fence() {
    let known = known_fence(StoredValue::Present(4));
    let zero = known_fence(StoredValue::Present(0));
    let missing = known_fence(StoredValue::Absent);
    let unread = known_fence(StoredValue::Malformed);
    assert(known == StoredValue::Present(4u64) && zero is Malformed && missing is Absent && unread is Malformed); // checks known_fence_rule with agent_operation_client::check_known_fence in agent_operation::a_settled_operation_that_cannot_be_read_restores_nothing
}

pub fn check_fence_only_envelope() {
    let empty = fence_only_envelope(0);
    let alone = fence_only_envelope(1);
    let lease = fence_only_envelope(7);
    assert(!empty && alone && !lease); // checks fence_only_envelope_rule with agent_operation_client::check_fence_only_envelope in agent_operation::a_lease_settles_only_at_its_own_operation_and_fence
}

pub fn check_settled_child_lease(operation: &str, foreign: &str)
    requires operation@ != foreign@,
{
    let settled = settled_child_lease(Some(operation), Some(5), operation, 5);
    let newer = settled_child_lease(Some(operation), Some(5), operation, 6);
    let other = settled_child_lease(Some(foreign), Some(5), operation, 5);
    let unnamed = settled_child_lease(None, Some(5), operation, 5);
    let missing = settled_child_lease(Some(operation), None, operation, 5);
    assert(settled && !newer && !other && !unnamed && !missing); // checks settled_child_lease_rule with agent_operation_client::check_settled_child_lease in agent_operation::a_lease_settles_only_at_its_own_operation_and_fence
}

pub fn check_agent_work_pending(origin: bool) {
    let starting = agent_work_pending(AgentStatus::Starting, origin);
    let stopping = agent_work_pending(AgentStatus::Stopping, origin);
    let restarting = agent_work_pending(AgentStatus::Restarting, origin);
    let deleting = agent_work_pending(AgentStatus::Deleting, origin);
    let ready = agent_work_pending(AgentStatus::Ready, origin);
    let working = agent_work_pending(AgentStatus::Working, origin);
    let deleted = agent_work_pending(AgentStatus::Deleted, origin);
    assert(starting && stopping && restarting && deleting && ready == origin && !working && !deleted); // checks agent_work_pending_rule with agent_operation_client::check_agent_work_pending in agent_operation::changing_agents_and_skills_with_an_origin_have_work
}

}
