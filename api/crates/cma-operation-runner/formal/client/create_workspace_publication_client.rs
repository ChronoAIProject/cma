use cma_operation_runner::fenced_timeout::create_workspace_publication::*;
use cma_sandbox_domain::{lease::{ActiveOpLease, OpExecPhase, lease_facts}, status::WorkspaceStatus};
use vstd::prelude::*;

verus! {

pub fn check_create_workspace_publication(lease: &ActiveOpLease, rollback: &ActiveOpLease, other: &ActiveOpLease)
    requires lease_facts(lease).1 is CreateWorkspace, lease_facts(lease).7 is Executing, lease_facts(lease).6 > i64::MIN,
        lease_facts(rollback).1 is CreateWorkspace, lease_facts(rollback).7 is FencingRollback,
        !(lease_facts(other).1 is CreateWorkspace),
{
    let deadline = lease.observe().deadline_ms;
    let fields = WorkspacePublicationFields { id: "workspace", sandbox: "sandbox", owner: "owner", name: "project", path: "path", revision: 7 };
    let ready = create_workspace_publication(WorkspaceStatus::Preparing, lease, deadline - 1, fields, "sandbox", "owner", CreateWorkspaceEffect::Ready(fields));
    let equal = create_workspace_publication(WorkspaceStatus::Preparing, lease, deadline, fields, "sandbox", "owner", CreateWorkspaceEffect::Ready(fields));
    let discard = create_workspace_publication(WorkspaceStatus::Preparing, lease, deadline, fields, "sandbox", "owner", CreateWorkspaceEffect::Discard);
    let rollback_ready = create_workspace_publication(WorkspaceStatus::Preparing, rollback, 0, fields, "sandbox", "owner", CreateWorkspaceEffect::Ready(fields));
    let rollback_discard = create_workspace_publication(WorkspaceStatus::Preparing, rollback, 0, fields, "sandbox", "owner", CreateWorkspaceEffect::Discard);
    let wrong_kind = create_workspace_publication(WorkspaceStatus::Preparing, other, 0, fields, "sandbox", "owner", CreateWorkspaceEffect::Discard);
    let wrong_status = create_workspace_publication(WorkspaceStatus::Ready, lease, deadline, fields, "sandbox", "owner", CreateWorkspaceEffect::Discard);
    let wrong_revision = create_workspace_publication(WorkspaceStatus::Preparing, lease, deadline - 1, fields, "sandbox", "owner", CreateWorkspaceEffect::Ready(WorkspacePublicationFields { revision: 8, ..fields }));
    let wrong_id = create_workspace_publication(WorkspaceStatus::Preparing, lease, deadline - 1, fields, "sandbox", "owner", CreateWorkspaceEffect::Ready(WorkspacePublicationFields { id: "other", ..fields }));
    let wrong_sandbox = create_workspace_publication(WorkspaceStatus::Preparing, lease, deadline - 1, fields, "sandbox", "owner", CreateWorkspaceEffect::Ready(WorkspacePublicationFields { sandbox: "other", ..fields }));
    let wrong_owner = create_workspace_publication(WorkspaceStatus::Preparing, lease, deadline - 1, fields, "sandbox", "owner", CreateWorkspaceEffect::Ready(WorkspacePublicationFields { owner: "other", ..fields }));
    let wrong_name = create_workspace_publication(WorkspaceStatus::Preparing, lease, deadline - 1, fields, "sandbox", "owner", CreateWorkspaceEffect::Ready(WorkspacePublicationFields { name: "other", ..fields }));
    let wrong_path = create_workspace_publication(WorkspaceStatus::Preparing, lease, deadline - 1, fields, "sandbox", "owner", CreateWorkspaceEffect::Ready(WorkspacePublicationFields { path: "other", ..fields }));
    let wrong_parent = create_workspace_publication(WorkspaceStatus::Preparing, lease, deadline, fields, "foreign", "owner", CreateWorkspaceEffect::Discard);
    let wrong_parent_owner = create_workspace_publication(WorkspaceStatus::Preparing, lease, deadline, fields, "sandbox", "foreign", CreateWorkspaceEffect::Discard);
    proof { reveal_strlit("sandbox"); reveal_strlit("foreign"); reveal_strlit("workspace"); reveal_strlit("owner"); reveal_strlit("project"); reveal_strlit("path"); reveal_strlit("other"); }
    assert(ready is Ready && equal is Conflict && discard is Discard && rollback_ready is Conflict && rollback_discard is Discard && wrong_kind is Conflict && wrong_status is Conflict && wrong_revision is Conflict && wrong_id is Conflict && wrong_sandbox is Conflict && wrong_owner is Conflict && wrong_name is Conflict && wrong_path is Conflict && wrong_parent is Conflict && wrong_parent_owner is Conflict); // checks create_workspace_publication_result with create_workspace_publication_client::check_create_workspace_publication in create_workspace_publication::ready_deadline_and_discard_keep_distinct_authority
}

pub fn check_workspace_terminal_fields() {
    let ready: WorkspaceTerminalSelection<u64> = WorkspaceTerminalSelection::Ready;
    let failed = WorkspaceTerminalSelection::Failed(8u64);
    let removed: WorkspaceTerminalSelection<u64> = WorkspaceTerminalSelection::Removed;
    let ready_fields = workspace_terminal_fields(&ready, OpExecPhase::Executing);
    let failed_fields = workspace_terminal_fields(&failed, OpExecPhase::FencingRollback);
    let removing_fields = workspace_terminal_fields(&removed, OpExecPhase::Executing);
    let rollback_fields = workspace_terminal_fields(&removed, OpExecPhase::FencingRollback);
    assert(ready_fields.status is Ready && ready_fields.failure is None && ready_fields.requires_live_execution && !ready_fields.retain_discarded_lease && ready_fields.settle_creation_recovery && failed_fields.status is Failed && (failed_fields.failure matches Some(failure) && *failure == 8) && !failed_fields.requires_live_execution && failed_fields.retain_discarded_lease && failed_fields.settle_creation_recovery && removing_fields.status is Removed && removing_fields.failure is None && removing_fields.requires_live_execution && !removing_fields.retain_discarded_lease && !removing_fields.settle_creation_recovery && !rollback_fields.requires_live_execution); // checks workspace_terminal_fields_result with create_workspace_publication_client::check_workspace_terminal_fields in create_workspace_publication::terminal_selection_binds_failure_and_write_frame
}

pub fn check_workspace_terminal_event() {
    let ready = workspace_terminal_event::<u64,u64>(WorkspaceTerminalSelection::Ready, Some(9));
    let missing = workspace_terminal_event::<u64,u64>(WorkspaceTerminalSelection::Ready, None);
    let failed = workspace_terminal_event(WorkspaceTerminalSelection::Failed(8u64), Some(9u64));
    let removed = workspace_terminal_event::<u64,u64>(WorkspaceTerminalSelection::Removed, None);
    assert((ready matches WorkspaceTerminalEvent::Ready(9)) && missing is MissingCommit && (failed matches WorkspaceTerminalEvent::Failed(8)) && removed is Removed); // checks workspace_terminal_event_result with create_workspace_publication_client::check_workspace_terminal_event in create_workspace_publication::terminal_event_preserves_one_exact_payload
}

pub fn check_workspace_commit_action(lease: &ActiveOpLease) {
    let committed = workspace_commit_action::<u64>("workspace", WorkspaceStatus::Ready, lease, WorkspaceCommitObservation::Committed);
    let unknown = workspace_commit_action::<u64>("workspace", WorkspaceStatus::Ready, lease, WorkspaceCommitObservation::Unknown(7));
    let discarded = workspace_commit_action::<u64>("workspace", WorkspaceStatus::Failed, lease, WorkspaceCommitObservation::Unknown(9));
    let retry = workspace_commit_action::<u64>("workspace", WorkspaceStatus::Ready, lease, WorkspaceCommitObservation::Retry(11));
    let failure = workspace_commit_action::<u64>("workspace", WorkspaceStatus::Failed, lease, WorkspaceCommitObservation::Failed(13));
    let ghost facts = lease_facts(lease);
    assert(committed is Committed && (unknown matches WorkspaceCommitAction::ReadBack(key, 7) && key.field is Numbered && key.workspace@ == "workspace"@ && key.status is Ready && (key.operation@, key.fence, key.member@) == (facts.0, facts.2, facts.4)) && (discarded matches WorkspaceCommitAction::ReadBack(key, 9) && key.field is Discarded && key.status is Failed && (key.operation@, key.fence, key.member@) == (facts.0, facts.2, facts.4)) && (retry matches WorkspaceCommitAction::Unavailable(11)) && (failure matches WorkspaceCommitAction::Unavailable(13))); // checks workspace_commit_action_result with create_workspace_publication_client::check_workspace_commit_action in create_workspace_publication::unknown_commit_reads_exact_terminal_lease_witness
}

pub fn check_workspace_commit_confirmation() {
    let exact = workspace_commit_confirmation(7u64, Some(7), |expected: u64, observed: u64| -> (equal: bool) ensures equal == (expected == observed), { expected == observed }, 17u64);
    let different = workspace_commit_confirmation(7u64, Some(8), |expected: u64, observed: u64| -> (equal: bool) ensures equal == (expected == observed), { expected == observed }, 17u64);
    let absent = workspace_commit_confirmation(7u64, None, |expected: u64, observed: u64| -> (equal: bool) ensures equal == (expected == observed), { expected == observed }, 17u64);
    assert(exact == Ok(())); // checks workspace_commit_confirmation_result with create_workspace_publication_client::check_workspace_commit_confirmation in create_workspace_publication::unknown_commit_confirms_exact_readback_only
    assert(different == Err(17));
    assert(absent == Err(17));
}

proof fn workspace_commit_confirmation_has_one_answer<T, E, F: FnOnce(T, T) -> bool>(
    intended: T, observed: Option<T>, same: F, error: E,
    first: Result<(), E>, second: Result<(), E>,
)
    requires
        workspace_commit_comparison_bound(intended, observed, same),
        workspace_commit_confirmation_result(intended, observed, same, error, first),
        workspace_commit_confirmation_result(intended, observed, same, error, second),
    ensures first == second,
{}

}
