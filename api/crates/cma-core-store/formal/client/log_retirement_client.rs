use cma_core_store::agent_log_codec::turn::LogEvent;
use cma_core_store::agent_log_segments::conversation::retirement::rules::*;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn a_retired_status_is_one_of_three(open: &str)
    requires open@ != "retired"@ && open@ != "deleted"@ && open@ != "removed"@,
{
    let retired = retired_status("retired");
    let deleted = retired_status("deleted");
    let removed = retired_status("removed");
    let other = retired_status(open);
    assert(retired && deleted && removed && !other); // checks retired_status_rule as log-retirement-status with log_retirement_client::a_retired_status_is_one_of_three in agent_log_retirement::a_retired_status_is_one_of_three
}

pub fn an_agent_is_closed_once_by_its_own_deletion(operation: &[u8], empty: &[u8], open: &str, agent: &str, stranger: &str)
    requires operation@.len() > 0, empty@.len() == 0, agent@ != stranger@,
        open@ != "retired"@ && open@ != "deleted"@ && open@ != "removed"@,
{
    let entry = ClosingEntry { agent, sequence: 9, event: LogEvent::Deleted };
    let facts = RetirementFacts { agent, entry: Some(entry), head: 9, status: AgentStatus::Deleted, active_turn: false, operation: Some(operation), stored_status: Some(open) };
    let closes = retirement_closes(facts);
    let unread = retirement_closes(RetirementFacts { stored_status: None, ..facts });
    let again = retirement_closes(RetirementFacts { stored_status: Some("deleted"), ..facts });
    let working = retirement_closes(RetirementFacts { active_turn: true, ..facts });
    let living = retirement_closes(RetirementFacts { status: AgentStatus::Deleting, ..facts });
    let unnamed = retirement_closes(RetirementFacts { operation: Some(empty), ..facts });
    let silent = retirement_closes(RetirementFacts { entry: None, ..facts });
    let foreign = retirement_closes(RetirementFacts { entry: Some(ClosingEntry { agent: stranger, ..entry }), ..facts });
    let early = retirement_closes(RetirementFacts { entry: Some(ClosingEntry { sequence: 8, ..entry }), ..facts });
    let other = retirement_closes(RetirementFacts { entry: Some(ClosingEntry { event: LogEvent::Stopped, ..entry }), ..facts });
    assert(closes && unread && !again && !working && !living && !unnamed && !silent && !foreign && !early && !other); // checks retirement_closes_rule as log-retirement-closes with log_retirement_client::an_agent_is_closed_once_by_its_own_deletion in agent_log_retirement::an_agent_is_closed_once_by_its_own_deletion
}

pub fn a_retirement_takes_the_next_fence() {
    let first = retirement_fence(StoredLease::Absent);
    let zero = retirement_fence(StoredLease::Fence(0));
    let next = retirement_fence(StoredLease::Fence(7));
    let last = retirement_fence(StoredLease::Fence(i64::MAX));
    let negative = retirement_fence(StoredLease::Fence(-1));
    let unfenced = retirement_fence(StoredLease::Unfenced);
    let other = retirement_fence(StoredLease::Other);
    assert(first == Ok::<_, FenceRefusal>(RetirementFence { current: None, next: 1 }) && zero == Ok::<_, FenceRefusal>(RetirementFence { current: Some(0), next: 1 }) && next == Ok::<_, FenceRefusal>(RetirementFence { current: Some(7), next: 8 }) && last == Err::<RetirementFence, _>(FenceRefusal::Exhausted) && negative == Err::<RetirementFence, _>(FenceRefusal::InvalidFence) && unfenced == Err::<RetirementFence, _>(FenceRefusal::InvalidFence) && other == Err::<RetirementFence, _>(FenceRefusal::InvalidLease)); // checks retirement_fence_rule as log-retirement-fence with log_retirement_client::a_retirement_takes_the_next_fence in agent_log_retirement::a_retirement_takes_the_next_fence
}

pub fn a_retirement_writes_only_the_row_it_read() {
    let held = retirement_condition(Some(7));
    let free = retirement_condition(None);
    assert(held.fence.0@ == "op_lease.op_fence"@ && held.fence.1 == Some(7i64) && free.fence.1 is None && held.closed.0@ == "status"@ && held.closed.1[0]@ == "retired"@ && held.closed.1[1]@ == "deleted"@ && held.closed.1[2]@ == "removed"@); // checks retirement_condition_rule as log-retirement-condition with log_retirement_client::a_retirement_writes_only_the_row_it_read in agent_log_retirement::a_retirement_writes_only_the_row_it_read
}

pub fn a_settlement_records_the_retired_revision() {
    let unasked = retirement_settlement(false, u64::MAX);
    let observed = retirement_settlement(true, 7);
    let overflow = retirement_settlement(true, u64::MAX);
    assert(unasked is Unasked && observed == RetirementSettlement::Observed(7) && overflow is Overflow); // checks retirement_settlement_rule as log-retirement-settlement with log_retirement_client::a_settlement_records_the_retired_revision in agent_log_retirement::a_settlement_records_the_retired_revision
}

}
