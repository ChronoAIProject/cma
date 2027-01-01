use cma_core_store::{agent_control_receipt::rules::ControlKind, agent_workspace_control::rules::*};
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind}, status::{AgentStatus, SandboxStatus, WorkspaceStatus}, OpExecPhase,
};
use vstd::prelude::*;

verus! {

fn an_operation_has_an_id_and_a_holder(id: &str, owner: &str, none: &str)
    requires id@.len() > 0, owner@.len() > 0, none@.len() == 0,
{
    let lease = LeaseObservation { id, kind: MajorOpKind::StopAgent, fence: 5, owner, until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 5 };
    let named = custody_named(&lease);
    let unnamed = custody_named(&LeaseObservation { id: none, ..lease });
    let lease = LeaseObservation { id, kind: MajorOpKind::StopAgent, fence: 5, owner: none, until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 5 };
    let unheld = custody_named(&lease);
    let lease = LeaseObservation { id, kind: MajorOpKind::StopAgent, fence: 5, owner, until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 6 };
    let newer = custody_named(&lease);
    let lease = LeaseObservation { id, kind: MajorOpKind::StopAgent, fence: 5, owner, until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 0 };
    let zero = custody_named(&lease);
    assert(named && !unnamed && !unheld && !newer && !zero); // checks child_custody_rule with workspace_control_client::an_operation_has_an_id_and_a_holder in workspace_control::a_child_control_needs_the_exact_child_and_the_running_removal
}

fn only_the_expected_child_is_admitted(id: &str, owner: &str)
    requires id@.len() > 0, owner@.len() > 0,
{
    let removal = LeaseObservation { id, kind: MajorOpKind::RemoveWorkspace, fence: 5, owner, until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 2 };
    let child = ChildPosition { expected: (AgentStatus::Ready, 7), current: (AgentStatus::Ready, 7), workspace: WorkspaceStatus::Removing };
    let exact = child_admitted(&child, &removal);
    let later = child_admitted(&ChildPosition { current: (AgentStatus::Ready, 8), ..child }, &removal);
    let moved = child_admitted(&ChildPosition { current: (AgentStatus::Stopping, 7), ..child }, &removal);
    let ready = child_admitted(&ChildPosition { workspace: WorkspaceStatus::Ready, ..child }, &removal);
    let foreign = child_admitted(&child, &LeaseObservation { kind: MajorOpKind::StopAgent, ..removal });
    assert(exact && !later && !moved && !ready && !foreign); // checks removal_child_rule with workspace_control_client::only_the_expected_child_is_admitted in workspace_control::a_child_control_needs_the_exact_child_and_the_running_removal
}

fn a_missing_operation_is_not_current() {
    let same = operation_current(Some(&5u64), &5u64, |a: &u64, b: &u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let other = operation_current(Some(&6u64), &5u64, |a: &u64, b: &u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let missing = operation_current(None, &5u64, |a: &u64, b: &u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    assert(same && !other && !missing); // checks stored_operation_rule with workspace_control_client::a_missing_operation_is_not_current in workspace_control::a_child_control_needs_the_exact_child_and_the_running_removal
}

fn a_removal_stops_only_for_the_owner(other: &str)
    requires other@ != "owner"@,
{
    let owner = child_action(ControlKind::Stop, Some("owner"));
    let foreign = child_action(ControlKind::Stop, Some(other));
    let unnamed = child_action(ControlKind::Stop, None);
    let delete = child_action(ControlKind::Delete, None);
    assert(owner == Some(ControlKind::Stop) && foreign is None && unnamed is None && delete == Some(ControlKind::Delete)); // checks child_action_rule with workspace_control_client::a_removal_stops_only_for_the_owner in workspace_control::every_pair_of_statuses_has_one_child_step
}

fn a_child_has_one_next_step() {
    let stop = child_step(SandboxStatus::Active, AgentStatus::Ready, Some(ControlKind::Stop));
    let ended = child_step(SandboxStatus::Active, AgentStatus::Stopped, Some(ControlKind::Stop));
    let live = child_step(SandboxStatus::Active, AgentStatus::Ready, Some(ControlKind::Delete));
    let running = child_step(SandboxStatus::Active, AgentStatus::Deleting, Some(ControlKind::Stop));
    let settle = child_step(SandboxStatus::Paused, AgentStatus::Deleting, Some(ControlKind::Delete));
    let done = child_step(SandboxStatus::Paused, AgentStatus::Deleted, Some(ControlKind::Delete));
    let over = child_step(SandboxStatus::Paused, AgentStatus::Stopping, Some(ControlKind::Delete));
    let paused = child_step(SandboxStatus::Paused, AgentStatus::Ready, Some(ControlKind::Stop));
    let none = child_step(SandboxStatus::Active, AgentStatus::Deleting, None);
    assert(stop is Admit && ended is Refuse && live is Refuse && running is Pending && settle is Settle && done is Settled && over is Supersede && paused is Refuse && none is Refuse); // checks child_step_rule with workspace_control_client::a_child_has_one_next_step in workspace_control::every_pair_of_statuses_has_one_child_step
}

fn a_running_stop_has_its_reason() {
    let stop = pending_control(AgentStatus::Stopping, Some("owner"));
    let bare = pending_control(AgentStatus::Stopping, None);
    let delete = pending_control(AgentStatus::Deleting, None);
    let mixed = pending_control(AgentStatus::Deleting, Some("owner"));
    assert(stop == Some(ControlKind::Stop) && bare is None && delete == Some(ControlKind::Delete) && mixed is None); // checks pending_control_rule with workspace_control_client::a_running_stop_has_its_reason in workspace_control::a_running_control_belongs_to_its_agent
}

fn a_running_control_executes_its_kind(id: &str, owner: &str)
    requires id@.len() > 0, owner@.len() > 0,
{
    let lease = LeaseObservation { id, kind: MajorOpKind::DeleteAgent, fence: 5, owner, until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 5 };
    let exact = pending_custody(&lease, ControlKind::Delete);
    let foreign = pending_custody(&lease, ControlKind::Stop);
    let waiting = pending_custody(&LeaseObservation { phase: OpExecPhase::FencingRollback, ..lease }, ControlKind::Delete);
    assert(exact && !foreign && !waiting); // checks pending_custody_rule with workspace_control_client::a_running_control_executes_its_kind in workspace_control::a_running_control_belongs_to_its_agent
}

fn a_pending_control_needs_its_kind_and_its_agent(id: &str, owner: &str)
    requires id@.len() > 0, owner@.len() > 0,
{
    let lease = LeaseObservation { id, kind: MajorOpKind::DeleteAgent, fence: 5, owner, until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 5 };
    let held = pending_held(&lease, ControlKind::Delete, Some(&5u64), &5u64, |a: &u64, b: &u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let renewed = pending_held(&lease, ControlKind::Delete, Some(&6u64), &5u64, |a: &u64, b: &u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let unheld = pending_held(&lease, ControlKind::Delete, None, &5u64, |a: &u64, b: &u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let foreign = pending_held(&lease, ControlKind::Stop, Some(&5u64), &5u64, |a: &u64, b: &u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    assert(held && !renewed && !unheld && !foreign); // checks child_pending_rule with workspace_control_client::a_pending_control_needs_its_kind_and_its_agent in workspace_control::a_running_control_belongs_to_its_agent
}

fn an_offline_delete_has_a_home_and_no_runtime() {
    let ready = offline_delete_allowed::<u64, u64>(true, None, Some(&1));
    let bare = offline_delete_allowed::<u64, u64>(true, None, None);
    let runs = offline_delete_allowed::<u64, u64>(true, Some(&1), Some(&1));
    let alone = offline_delete_allowed::<u64, u64>(false, Some(&1), None);
    assert(ready && !bare && !runs && alone); // checks offline_delete_rule with workspace_control_client::an_offline_delete_has_a_home_and_no_runtime in workspace_control::an_offline_delete_needs_an_attached_home_without_a_runtime
}

fn a_removal_names_two_failures() {
    let conflict = offline_failure(StorageFailure::Conflict, true);
    let unready = offline_failure(StorageFailure::SandboxNotReady, true);
    let away = offline_failure(StorageFailure::Unavailable, true);
    let other = offline_failure(StorageFailure::Other, true);
    let alone = offline_failure(StorageFailure::Unavailable, false);
    assert(conflict is Conflict && unready is Conflict && away is Unavailable && other is Storage && alone is Storage); // checks offline_failure_rule with workspace_control_client::a_removal_names_two_failures in workspace_control::a_removal_names_only_a_conflict_or_an_unavailable_store
}

fn each_control_has_its_effect() {
    let stop = child_effect(ControlKind::Stop);
    let delete = child_effect(ControlKind::Delete);
    assert(stop@ == "workspace_child_stop"@ && delete@ == "workspace_child_delete"@); // checks child_effect_rule with workspace_control_client::each_control_has_its_effect in workspace_control::child_controls_keep_their_identity_across_workspace_takeover
}

/// The same inputs have one answer.
proof fn operation_current_has_one_answer<L, F: FnOnce(&L, &L) -> bool>(
    stored: Option<&L>, given: &L, same: F, one: bool, other: bool,
)
    requires
        forall |stored: &L| same.requires((stored, given)),
        forall |stored: &L, yes: bool| !(#[trigger] same.ensures((stored, given), yes) && same.ensures((stored, given), !yes)),
        stored_operation_rule(stored, given, same, one),
        stored_operation_rule(stored, given, same, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn pending_held_has_one_answer<L, F: FnOnce(&L, &L) -> bool>(
    lease: &LeaseObservation<'_>, kind: ControlKind, held: Option<&L>, stored: &L, same: F, one: bool, other: bool,
)
    requires
        forall |held: &L| same.requires((held, stored)),
        forall |held: &L, yes: bool| !(#[trigger] same.ensures((held, stored), yes) && same.ensures((held, stored), !yes)),
        child_pending_rule(lease, kind, held, stored, same, one),
        child_pending_rule(lease, kind, held, stored, same, other),
    ensures
        one == other,
{
}

}
