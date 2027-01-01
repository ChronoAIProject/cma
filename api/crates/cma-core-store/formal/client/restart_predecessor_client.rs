use cma_core_store::{agent_control_receipt::rules::ControlSubject, agent_restart_predecessor::rules::*};
use cma_sandbox_domain::{lease::{LeaseObservation, MajorOpKind}, status::AgentStatus, OpExecPhase};
use vstd::prelude::*;

verus! {

fn two_times_must_be_readable() {
    let same = times_ordered(Some(7), Some(7));
    let later = times_ordered(Some(8), Some(7));
    let missing = times_ordered(None, Some(7));
    let unreadable = times_ordered(Some(7), None);
    assert(same && !later && !missing && !unreadable); // checks times_rule with restart_predecessor_client::two_times_must_be_readable in restart_predecessor::a_record_keeps_only_the_owner_stop_it_consumed
}

fn proofs_of_two_boots_differ(id: &str, other: &str)
    requires id@ != other@,
{
    let evidence = StopEvidence { agent: id, workspace: id, sandbox: id, generation: 2, home: id, boot: id, operation: id, fence: 3, completed: id, completed_at: Some(5) };
    let same = same_evidence(&evidence, &evidence);
    let rebooted = same_evidence(&evidence, &StopEvidence { boot: other, ..evidence });
    let retold = same_evidence(&evidence, &StopEvidence { completed: other, ..evidence });
    let refenced = same_evidence(&evidence, &StopEvidence { fence: 4, ..evidence });
    assert(same && !rebooted && !retold && !refenced); // checks evidence_rule with restart_predecessor_client::proofs_of_two_boots_differ in restart_predecessor::restart_predecessor_matches_the_exact_typed_stop
}

fn a_restart_records_the_stop_it_names(id: &str, other: &str)
    requires id@ != other@, other@ != "owner"@,
{
    let evidence = StopEvidence { agent: id, workspace: id, sandbox: id, generation: 2, home: id, boot: id, operation: id, fence: 3, completed: id, completed_at: Some(5) };
    let origin = RestartOrigin { conversation: id, trimmed: id, evidence, runtime: None };
    let accepted = AcceptedRestart { operation: id, agent: id, worktree: id, revision: 7, incarnation: 4, stop_operation: id, accepted_at: Some(9), origin: Some(origin) };
    let subject = ControlSubject { agent: id, worktree: id, workspace: id, sandbox: id, owner: id };
    let stop = ConsumedStop { operation: id, reason: Some("owner"), subject, requested_at: Some(4), revision: 3 };
    let exact = record_admitted(&accepted, Some(&stop), None, Some(6));
    let bare = record_admitted(&accepted, None, None, Some(6));
    let deleted = record_admitted(&accepted, None, Some(&stop), Some(6));
    let early = record_admitted(&accepted, None, None, Some(4));
    let late = record_admitted(&accepted, None, None, Some(10));
    let first = record_admitted(&AcceptedRestart { incarnation: 1, ..accepted }, None, None, Some(6));
    let forced = record_admitted(&accepted, Some(&ConsumedStop { reason: Some(other), ..stop }), None, Some(6));
    let asked = record_admitted(&accepted, Some(&ConsumedStop { requested_at: Some(6), ..stop }), None, Some(6));
    assert(exact == Some((7i64, 3u64)) && bare == exact && deleted is None && early is None && late is None && first is None && forced is None && asked is None); // checks record_admitted_rule with restart_predecessor_client::a_restart_records_the_stop_it_names in restart_predecessor::a_record_keeps_only_the_owner_stop_it_consumed
}

fn a_record_belongs_to_one_restart(id: &str, other: &str)
    requires id@ != other@,
{
    let evidence = StopEvidence { agent: id, workspace: id, sandbox: id, generation: 2, home: id, boot: id, operation: id, fence: 3, completed: id, completed_at: Some(5) };
    let origin = RestartOrigin { conversation: id, trimmed: id, evidence, runtime: None };
    let accepted = AcceptedRestart { operation: id, agent: id, worktree: id, revision: 7, incarnation: 4, stop_operation: id, accepted_at: Some(9), origin: Some(origin) };
    let record = RestartRecord { revision: 7, conversation: id, trimmed: id, generation: 2, closed: 3, restarted: 4, close: (None, None), evidence: Some(evidence), stopped_at: Some(6), stop: None };
    let exact = record_matches(&record, &accepted);
    let moved = record_matches(&RestartRecord { conversation: other, ..record }, &accepted);
    let earlier = record_matches(&RestartRecord { closed: 2, ..record }, &accepted);
    let numbered = record_matches(&RestartRecord { close: (Some(id), None), ..record }, &accepted);
    let undated = record_matches(&RestartRecord { stopped_at: None, ..record }, &accepted);
    let sourceless = record_matches(&record, &AcceptedRestart { origin: None, ..accepted });
    assert(exact && !moved && !earlier && !numbered && !undated && !sourceless); // checks record_matches_rule with restart_predecessor_client::a_record_belongs_to_one_restart in restart_predecessor::restart_predecessor_matches_the_exact_typed_stop
}

fn a_restart_consumes_an_earlier_owner_stop(id: &str, other: &str)
    requires id@ != other@, other@ != "owner"@,
{
    let subject = ControlSubject { agent: id, worktree: id, workspace: id, sandbox: id, owner: id };
    let agent = RestartAgent { subject, status: AgentStatus::Starting, revision: 7, conversation: Some(id), incarnation: Some(4) };
    let stop = ConsumedStop { operation: id, reason: Some("owner"), subject, requested_at: None, revision: 3 };
    let exact = stop_consumed(&stop, &agent, 4);
    let same = stop_consumed(&stop, &agent, 3);
    let forced = stop_consumed(&ConsumedStop { reason: Some(other), ..stop }, &agent, 4);
    let foreign = stop_consumed(&ConsumedStop { subject: ControlSubject { owner: other, ..subject }, ..stop }, &agent, 4);
    assert(exact && !same && !forced && !foreign); // checks stop_consumed_rule with restart_predecessor_client::a_restart_consumes_an_earlier_owner_stop in restart_predecessor::a_record_keeps_only_the_owner_stop_it_consumed
}

fn an_operation_has_evidence_or_its_close(id: &str, key: &str, other: &str)
    requires id@.len() > 0, key@ != other@,
{
    let subject = ControlSubject { agent: id, worktree: id, workspace: id, sandbox: id, owner: id };
    let evidence = StopEvidence { agent: id, workspace: id, sandbox: id, generation: 2, home: id, boot: id, operation: id, fence: 3, completed: id, completed_at: Some(5) };
    let stop = ConsumedStop { operation: other, reason: None, subject, requested_at: None, revision: 3 };
    let record = RestartRecord { revision: 7, conversation: id, trimmed: id, generation: 2, closed: 3, restarted: 4, close: (None, None), evidence: Some(evidence), stopped_at: Some(6), stop: None };
    let proved = consumed_operation(&record, &subject, (other, other));
    let unfenced = consumed_operation(&RestartRecord { evidence: Some(StopEvidence { fence: 0, ..evidence }), ..record }, &subject, (other, other));
    let older = RestartRecord { evidence: None, close: (Some(key), Some(id)), stop: Some(stop), ..record };
    let numbered = consumed_operation(&older, &subject, (key, id));
    let foreign = consumed_operation(&older, &subject, (other, id));
    let nameless = consumed_operation(&RestartRecord { stop: None, ..older }, &subject, (key, id));
    assert(proved is Some && proved->0@ == id@ && unfenced is None && numbered is Some && numbered->0@ == other@ && foreign is None && nameless is None); // checks consumed_operation_rule with restart_predecessor_client::an_operation_has_evidence_or_its_close in restart_predecessor::an_older_record_names_its_exact_close
}

fn a_later_control_is_another_operation(id: &str, other: &str)
    requires id@ != other@,
{
    let none = later_control(None, 7, id);
    let later = later_control(Some((8, other)), 7, id);
    let equal = later_control(Some((7, other)), 7, id);
    let same = later_control(Some((8, id)), 7, id);
    assert(none && later && !equal && !same); // checks later_control_rule with restart_predecessor_client::a_later_control_is_another_operation in restart_predecessor::a_later_control_comes_after_the_record
}

fn a_present_record_must_be_qualified(id: &str)
    requires id@.len() > 0,
{
    let subject = ControlSubject { agent: id, worktree: id, workspace: id, sandbox: id, owner: id };
    let evidence = StopEvidence { agent: id, workspace: id, sandbox: id, generation: 2, home: id, boot: id, operation: id, fence: 3, completed: id, completed_at: Some(5) };
    let record = RestartRecord { revision: 7, conversation: id, trimmed: id, generation: 2, closed: 3, restarted: 4, close: (None, None), evidence: Some(evidence), stopped_at: Some(6), stop: None };
    let older = RestartRecord { evidence: None, ..record };
    let agent = RestartAgent { subject, status: AgentStatus::Ready, revision: 7, conversation: Some(id), incarnation: Some(4) };
    let present = record_standing(&record, &agent, id, None, None);
    let past = record_standing(&record, &RestartAgent { revision: 8, ..agent }, id, None, None);
    let future = record_standing(&record, &RestartAgent { revision: 6, ..agent }, id, None, None);
    let ready = record_standing(&older, &agent, id, None, None);
    let starting = record_standing(&older, &RestartAgent { status: AgentStatus::Starting, ..agent }, id, None, None);
    let repeated = record_standing(&record, &agent, id, Some((9, id)), None);
    assert(present is Present && past is Consistent && future is Refused && ready is Refused && starting is Consistent && repeated is Refused); // checks record_standing_rule with restart_predecessor_client::a_present_record_must_be_qualified in restart_predecessor::a_later_control_comes_after_the_record
}

fn a_later_runtime_has_another_boot(id: &str, other: &str)
    requires id@ != other@, other@.len() > 0,
{
    let evidence = StopEvidence { agent: id, workspace: id, sandbox: id, generation: 2, home: id, boot: id, operation: id, fence: 3, completed: id, completed_at: Some(5) };
    let runtime = LaterRuntime { sandbox: id, generation: 3, home: id, boot: other };
    let none = later_runtime(&None, &evidence);
    let exact = later_runtime(&Some(runtime), &evidence);
    let same_boot = later_runtime(&Some(LaterRuntime { boot: id, ..runtime }), &evidence);
    let equal = later_runtime(&Some(LaterRuntime { generation: 2, ..runtime }), &evidence);
    let moved = later_runtime(&Some(LaterRuntime { home: other, ..runtime }), &evidence);
    assert(none && exact && !same_boot && !equal && !moved); // checks later_runtime_rule with restart_predecessor_client::a_later_runtime_has_another_boot in restart_predecessor::a_later_runtime_keeps_the_home_of_the_stop
}

fn a_running_restart_keeps_its_source(id: &str)
    requires id@.len() > 0,
{
    let subject = ControlSubject { agent: id, worktree: id, workspace: id, sandbox: id, owner: id };
    let evidence = StopEvidence { agent: id, workspace: id, sandbox: id, generation: 2, home: id, boot: id, operation: id, fence: 3, completed: id, completed_at: Some(5) };
    let origin = RestartOrigin { conversation: id, trimmed: id, evidence, runtime: None };
    let accepted = AcceptedRestart { operation: id, agent: id, worktree: id, revision: 7, incarnation: 4, stop_operation: id, accepted_at: Some(9), origin: Some(origin) };
    let agent = RestartAgent { subject, status: AgentStatus::Restarting, revision: 7, conversation: Some(id), incarnation: Some(3) };
    let lease = LeaseObservation { id, kind: MajorOpKind::RestartAgent, fence: 6, owner: id, until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 5 };
    let kept = restart_source(&agent, &lease, &accepted, 1u64, || -> (r: bool) ensures r { true });
    let unrecorded = restart_source(&agent, &lease, &accepted, 1u64, || -> (r: bool) ensures !r { false });
    let stopped = restart_source(&RestartAgent { status: AgentStatus::Stopped, ..agent }, &lease, &accepted, 1u64, || -> (r: bool) ensures r { true });
    let before = restart_source(&agent, &LeaseObservation { origin: 3, ..lease }, &accepted, 1u64, || -> (r: bool) ensures r { true });
    let skipped = restart_source(&RestartAgent { incarnation: Some(2), ..agent }, &lease, &accepted, 1u64, || -> (r: bool) ensures r { true });
    assert(kept == Some(1u64) && unrecorded is None && stopped is None && before is None && skipped is None); // checks restart_source_rule with restart_predecessor_client::a_running_restart_keeps_its_source in restart_predecessor::scoped_restart_source_requires_the_admitted_stop_and_restart_authority
}

/// The same inputs have one answer.
proof fn restart_source_has_one_answer<S, F: FnOnce() -> bool>(
    agent: &RestartAgent<'_>, lease: &LeaseObservation<'_>, accepted: &AcceptedRestart<'_>, source: S, recorded: F, one: Option<S>, other: Option<S>,
)
    requires
        recorded.requires(()),
        forall |yes: bool| !(#[trigger] recorded.ensures((), yes) && recorded.ensures((), !yes)),
        restart_source_rule(agent, lease, accepted, source, recorded, one),
        restart_source_rule(agent, lease, accepted, source, recorded, other),
    ensures
        one == other,
{
}

}
