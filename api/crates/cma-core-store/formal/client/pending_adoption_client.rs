use cma_core_store::agent_capacity_recovery::observations::rules::ReportedDisposition;
use cma_core_store::agent_worker_transaction::adoption_witness::rules::{ReplacementFence, StepFacts};
use cma_core_store::agent_worker_transaction::pending_adoption::rules::*;
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus, OpExecPhase};
use vstd::prelude::*;

verus! {

fn lease<'a>(kind: MajorOpKind, owner: &'a str, until_ms: i64, deadline_ms: i64) -> (result: WorkerLease<'a>)
    ensures result == (WorkerLease { kind, phase: OpExecPhase::Executing, owner, fence: 3, until_ms, deadline_ms }),
{
    WorkerLease { kind, phase: OpExecPhase::Executing, owner, fence: 3, until_ms, deadline_ms }
}

fn change<'a>(status: (AgentStatus, AgentStatus), name: &'a str, events: PublishedEvents) -> (result: Change<'a>)
    ensures result == (Change {
        status, conversation: (Some(name), Some(name)), generation: (Some(4), Some(4)), last_seq: (9, 9),
        same_receipts: true, next_leased: false, events, worktree_changed: false, sandbox_event: false,
    }),
{
    Change {
        status, conversation: (Some(name), Some(name)), generation: (Some(4), Some(4)), last_seq: (9, 9),
        same_receipts: true, next_leased: false, events, worktree_changed: false, sandbox_event: false,
    }
}

fn step<'a>(status: AgentStatus, kind: MajorOpKind, name: &'a str) -> (result: StepFacts<'a>)
    ensures result == (StepFacts {
        status, operation: Some((kind, OpExecPhase::Executing)), original_open: Some(name),
        conversation: Some(name), stopping: None, deleted_at: None,
    }),
{
    StepFacts {
        status, operation: Some((kind, OpExecPhase::Executing)), original_open: Some(name),
        conversation: Some(name), stopping: None, deleted_at: None,
    }
}

fn a_missing_name_agrees_only_with_a_missing_name(name: &str, other: &str)
    requires name@ != other@,
{
    let same = same_name(Some(name), Some(name));
    let none = same_name(None, None);
    let differs = same_name(Some(name), Some(other));
    let lost = same_name(Some(name), None);
    let new = same_name(None, Some(name));
    assert(same && none && !differs && !lost && !new); // checks pending_adoption_name_rule with pending_adoption_client::a_missing_name_agrees_only_with_a_missing_name in pending_adoption::a_missing_name_agrees_only_with_a_missing_name
}

fn a_lease_ends_at_its_first_millisecond(name: &str, other: &str)
    requires name@ != other@,
{
    let worker = Publisher { holder: name, fence: 3 };
    let held = lease_held(Some(lease(MajorOpKind::StartAgent, name, 5_001, 5_001)), &worker, Some(5));
    let ended = lease_held(Some(lease(MajorOpKind::StartAgent, name, 5_000, 9_000)), &worker, Some(5));
    let late = lease_held(Some(lease(MajorOpKind::StartAgent, name, 9_000, 5_000)), &worker, Some(5));
    let foreign = lease_held(Some(lease(MajorOpKind::StartAgent, other, 9_000, 9_000)), &worker, Some(5));
    let stale = lease_held(Some(lease(MajorOpKind::StartAgent, name, 9_000, 9_000)), &Publisher { holder: name, fence: 2 }, Some(5));
    let undated = lease_held(Some(lease(MajorOpKind::StartAgent, name, 9_000, 9_000)), &worker, None);
    let none = lease_held(None, &worker, Some(5));
    assert(held && !ended && !late && !foreign && !stale && !undated && !none); // checks adoption_lease_rule with pending_adoption_client::a_lease_ends_at_its_first_millisecond in pending_adoption::a_lease_ends_at_its_first_millisecond
}

fn a_restart_completes_only_its_connection(name: &str, other: &str)
    requires name@ != other@,
{
    let worker = Publisher { holder: name, fence: 3 };
    let ready = (AgentStatus::Restarting, AgentStatus::Ready);
    let quiet = change(ready, name, PublishedEvents::Nothing);
    let done = connection_completes(Some(lease(MajorOpKind::RestartAgent, name, 9, 9)), &worker, &quiet);
    let start = connection_completes(Some(lease(MajorOpKind::StartAgent, name, 9, 9)), &worker, &quiet);
    let foreign = connection_completes(Some(lease(MajorOpKind::RestartAgent, other, 9, 9)), &worker, &quiet);
    let loud = connection_completes(Some(lease(MajorOpKind::RestartAgent, name, 9, 9)), &worker, &change(ready, name, PublishedEvents::Other));
    let paused = connection_completes(Some(lease(MajorOpKind::RestartAgent, name, 9, 9)), &worker, &change((AgentStatus::Paused, AgentStatus::Ready), name, PublishedEvents::Nothing));
    let leased = connection_completes(Some(lease(MajorOpKind::RestartAgent, name, 9, 9)), &worker, &Change { next_leased: true, ..quiet });
    let moved = connection_completes(Some(lease(MajorOpKind::RestartAgent, name, 9, 9)), &worker, &Change { last_seq: (9, 10), ..quiet });
    let tree = connection_completes(Some(lease(MajorOpKind::RestartAgent, name, 9, 9)), &worker, &Change { worktree_changed: true, ..quiet });
    let event = connection_completes(Some(lease(MajorOpKind::RestartAgent, name, 9, 9)), &worker, &Change { sandbox_event: true, ..quiet });
    let renamed = connection_completes(Some(lease(MajorOpKind::RestartAgent, name, 9, 9)), &worker, &Change { conversation: (Some(name), Some(other)), ..quiet });
    let unnamed = connection_completes(Some(lease(MajorOpKind::RestartAgent, name, 9, 9)), &worker, &Change { conversation: (None, None), ..quiet });
    assert(done && !start && !foreign && !loud && !paused && !leased && !moved && !tree && !event && !renamed && !unnamed); // checks adoption_connection_rule with pending_adoption_client::a_restart_completes_only_its_connection in pending_adoption::a_restart_completes_only_its_connection
}

fn only_a_start_or_a_restart_is_adopted(name: &str) {
    let worker = Publisher { holder: name, fence: 3 };
    let ready = (AgentStatus::Restarting, AgentStatus::Ready);
    let opened = adoptable(None, &worker, &change(ready, name, PublishedEvents::Opened(AgentStatus::Starting, AgentStatus::Ready)));
    let failed = adoptable(None, &worker, &change(ready, name, PublishedEvents::Opened(AgentStatus::Starting, AgentStatus::Failed)));
    let again = adoptable(None, &worker, &change(ready, name, PublishedEvents::Opened(AgentStatus::Paused, AgentStatus::Ready)));
    let connected = adoptable(Some(lease(MajorOpKind::RestartAgent, name, 9, 9)), &worker, &change(ready, name, PublishedEvents::Nothing));
    let other = adoptable(Some(lease(MajorOpKind::RestartAgent, name, 9, 9)), &worker, &change(ready, name, PublishedEvents::Other));
    assert(opened && !failed && !again && connected && !other); // checks adoption_publication_rule with pending_adoption_client::only_a_start_or_a_restart_is_adopted in pending_adoption::only_a_start_or_a_restart_is_adopted
}

fn a_worker_continues_only_what_it_has_read(name: &str, other: &str)
    requires name@ != other@,
{
    let worker = Publisher { holder: name, fence: 3 };
    let start = step(AgentStatus::Starting, MajorOpKind::StartAgent, name);
    let held = Some(lease(MajorOpKind::StartAgent, name, 9_000, 9_000));
    let opened = change((AgentStatus::Starting, AgentStatus::Ready), name, PublishedEvents::Opened(AgentStatus::Starting, AgentStatus::Ready));
    let good = source_continues(&start, (7, 7), held, &worker, Some(5), &opened);
    let restart = source_continues(&step(AgentStatus::Restarting, MajorOpKind::RestartAgent, name), (7, 7), Some(lease(MajorOpKind::RestartAgent, name, 9_000, 9_000)), &worker, Some(5), &change((AgentStatus::Restarting, AgentStatus::Ready), name, PublishedEvents::Nothing));
    let stale = source_continues(&start, (8, 7), held, &worker, Some(5), &opened);
    let ended = source_continues(&start, (7, 7), held, &worker, Some(9), &opened);
    let stopping = source_continues(&StepFacts { stopping: Some(name), ..start }, (7, 7), held, &worker, Some(5), &opened);
    let quiet = source_continues(&start, (7, 7), held, &worker, Some(5), &Change { events: PublishedEvents::Nothing, ..opened });
    let receipts = source_continues(&start, (7, 7), held, &worker, Some(5), &Change { same_receipts: false, ..opened });
    let generation = source_continues(&start, (7, 7), held, &worker, Some(5), &Change { generation: (Some(4), Some(5)), ..opened });
    let renamed = source_continues(&start, (7, 7), held, &worker, Some(5), &Change { conversation: (Some(name), Some(other)), ..opened });
    assert(good && restart && !stale && !ended && !stopping && !quiet && !receipts && !generation && !renamed); // checks adoption_source_rule with pending_adoption_client::a_worker_continues_only_what_it_has_read in pending_adoption::a_worker_continues_only_what_it_has_read
}

fn only_a_startup_is_judged_with_its_own_worktree() {
    let startup = judged_worktree(true, 1u64, Some(2u64));
    let unchanged = judged_worktree(true, 1u64, None);
    let restart = judged_worktree(false, 1u64, Some(2u64));
    assert(startup == 2 && unchanged == 1 && restart == 1); // checks adoption_worktree_rule with pending_adoption_client::only_a_startup_is_judged_with_its_own_worktree in pending_adoption::only_a_startup_is_judged_with_its_own_worktree
}

fn only_original_work_continues() {
    let continues = original_work_continues(ReportedDisposition::ContinueOriginalWork);
    let evidence = original_work_continues(ReportedDisposition::EvidenceRequired);
    let other = original_work_continues(ReportedDisposition::NotCapacityFailure);
    assert(continues && !evidence && !other); // checks adoption_disposition_rule with pending_adoption_client::only_original_work_continues in pending_adoption::only_original_work_continues
}

fn a_retired_witness_needs_its_lineage() {
    let none = replacement_answer::<u64>(None);
    let allowed = replacement_answer(Some((ReplacementFence::Allow, 7u64)));
    let refused = replacement_answer(Some((ReplacementFence::Refuse, 7u64)));
    let unreadable = replacement_answer(Some((ReplacementFence::Unreadable, 7u64)));
    let lineage = replacement_answer(Some((ReplacementFence::CheckLineage, 7u64)));
    assert(none == Replacement::<u64>::Answer(true) && allowed == Replacement::<u64>::Answer(true) && refused == Replacement::<u64>::Answer(false) && unreadable == Replacement::<u64>::Answer(false) && lineage == Replacement::Compare(7u64)); // checks adoption_replacement_rule with pending_adoption_client::a_retired_witness_needs_its_lineage in pending_adoption::a_retired_witness_needs_its_lineage
}

fn both_rows_are_needed() {
    let both = stored_rows(Some(1u64), Some(2u64));
    let workspace = stored_rows::<u64, u64>(Some(1u64), None);
    let worktree = stored_rows::<u64, u64>(None, Some(2u64));
    assert(both == Some((1u64, 2u64)) && workspace is None && worktree is None); // checks adoption_rows_rule with pending_adoption_client::both_rows_are_needed in pending_adoption::a_lineage_is_retained_only_with_every_parent_unchanged
}

fn an_opening_is_two_entries_in_one_order(from: AgentStatus, to: AgentStatus) {
    use EventName::{ConversationOpened, Other, StatusChanged};
    let nothing = published_events(&[]);
    let opened = published_events(&[ConversationOpened, StatusChanged(from, to)]);
    let reversed = published_events(&[StatusChanged(from, to), ConversationOpened]);
    let alone = published_events(&[ConversationOpened]);
    let longer = published_events(&[ConversationOpened, StatusChanged(from, to), Other]);
    let foreign = published_events(&[ConversationOpened, Other]);
    assert(nothing is Nothing && opened == PublishedEvents::Opened(from, to) && reversed is Other && alone is Other && longer is Other && foreign is Other); // checks adoption_events_rule with pending_adoption_client::an_opening_is_two_entries_in_one_order in pending_adoption::every_list_of_events_has_its_name
}

}
