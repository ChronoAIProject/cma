use cma_core_store::operation_rules::{
    control_context_rules::ControlSubject, restart_predecessor_rules::*,
};
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn two_times_must_be_readable() {
    let same = times_ordered(Some(7), Some(7));
    let later = times_ordered(Some(8), Some(7));
    let missing = times_ordered(None, Some(7));
    let unreadable = times_ordered(Some(7), None);
    assert(same && !later && !missing && !unreadable); // checks times_rule with restart_predecessor_rules_client::two_times_must_be_readable in restart_predecessor_rules::retained_owner_stop_must_precede_the_restart
}

fn a_restart_consumes_an_earlier_owner_stop(id: &str, other: &str)
    requires id@ != other@, other@ != "owner"@,
{
    let subject = ControlSubject { agent: id, worktree: id, workspace: id, sandbox: id, owner: id };
    let agent = RestartAgent { subject, status: AgentStatus::Starting, revision: 7, conversation: Some(id) };
    let stop = ConsumedStop { operation: id, reason: Some("owner"), subject, revision: 3 };
    let exact = stop_consumed(&stop, &agent, 4);
    let same = stop_consumed(&stop, &agent, 3);
    let forced = stop_consumed(&ConsumedStop { reason: Some(other), ..stop }, &agent, 4);
    let foreign = stop_consumed(&ConsumedStop { subject: ControlSubject { owner: other, ..subject }, ..stop }, &agent, 4);
    assert(exact && !same && !forced && !foreign); // checks stop_consumed_rule with restart_predecessor_rules_client::a_restart_consumes_an_earlier_owner_stop in restart_predecessor_rules::retained_owner_stop_must_precede_the_restart
}

fn an_operation_has_evidence_or_its_close(id: &str, key: &str, other: &str)
    requires id@.len() > 0, key@ != other@,
{
    let subject = ControlSubject { agent: id, worktree: id, workspace: id, sandbox: id, owner: id };
    let evidence = StopEvidence { agent: id, workspace: id, sandbox: id, generation: 2, home: id, boot: id, operation: id, fence: 3, completed_at: Some(5) };
    let stop = ConsumedStop { operation: other, reason: None, subject, revision: 3 };
    let record = RestartRecord { revision: 7, conversation: id, trimmed: id, generation: 2, closed: 3, restarted: 4, close: (None, None), evidence: Some(evidence), stopped_at: Some(6), stop: None };
    let proved = consumed_operation(&record, &subject, None);
    let unfenced = consumed_operation(&RestartRecord { evidence: Some(StopEvidence { fence: 0, ..evidence }), ..record }, &subject, None);
    let older = RestartRecord { evidence: None, close: (Some(key), Some(id)), stop: Some(stop), ..record };
    let numbered = consumed_operation(&older, &subject, Some((key, id)));
    let foreign = consumed_operation(&older, &subject, Some((other, id)));
    let nameless = consumed_operation(&RestartRecord { stop: None, ..older }, &subject, Some((key, id)));
    assert(proved is Some && proved->0@ == id@ && unfenced is None && numbered is Some && numbered->0@ == other@ && foreign is None && nameless is None); // checks consumed_operation_rule with restart_predecessor_rules_client::an_operation_has_evidence_or_its_close in restart_predecessor_rules::numbered_and_historical_predecessors_use_their_own_witnesses
}

fn a_later_control_is_another_operation(id: &str, other: &str)
    requires id@ != other@,
{
    let none = later_control(None, 7, id);
    let later = later_control(Some((8, other)), 7, id);
    let equal = later_control(Some((7, other)), 7, id);
    let same = later_control(Some((8, id)), 7, id);
    assert(none && later && !equal && !same); // checks later_control_rule with restart_predecessor_rules_client::a_later_control_is_another_operation in restart_predecessor_rules::present_restart_checks_revision_order_and_standing
}

fn a_present_record_must_be_qualified(id: &str)
    requires id@.len() > 0,
{
    let subject = ControlSubject { agent: id, worktree: id, workspace: id, sandbox: id, owner: id };
    let evidence = StopEvidence { agent: id, workspace: id, sandbox: id, generation: 2, home: id, boot: id, operation: id, fence: 3, completed_at: Some(5) };
    let record = RestartRecord { revision: 7, conversation: id, trimmed: id, generation: 2, closed: 3, restarted: 4, close: (None, None), evidence: Some(evidence), stopped_at: Some(6), stop: None };
    let older = RestartRecord { evidence: None, ..record };
    let agent = RestartAgent { subject, status: AgentStatus::Ready, revision: 7, conversation: Some(id) };
    let present = record_standing(&record, &agent, id, None, None);
    let past = record_standing(&record, &RestartAgent { revision: 8, ..agent }, id, None, None);
    let future = record_standing(&record, &RestartAgent { revision: 6, ..agent }, id, None, None);
    let ready = record_standing(&older, &agent, id, None, None);
    let starting = record_standing(&older, &RestartAgent { status: AgentStatus::Starting, ..agent }, id, None, None);
    let repeated = record_standing(&record, &agent, id, Some((9, id)), None);
    assert(present is Present && past is Consistent && future is Refused && ready is Refused && starting is Consistent && repeated is Refused); // checks record_standing_rule with restart_predecessor_rules_client::a_present_record_must_be_qualified in restart_predecessor_rules::present_restart_checks_revision_order_and_standing
}

}
