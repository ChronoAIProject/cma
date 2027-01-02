use cma_operation_runner::fenced_timeout::create_workspace_publication::*;
use cma_sandbox_domain::{lease::{ActiveOpLease, lease_facts}, status::WorkspaceStatus};
use vstd::prelude::*;

verus! {

pub fn check_create_workspace_publication(lease: &ActiveOpLease)
    requires lease_facts(lease).1 is CreateWorkspace, lease_facts(lease).7 is Executing, lease_facts(lease).6 > i64::MIN,
{
    let deadline = lease.observe().deadline_ms;
    let fields = WorkspacePublicationFields { id: "workspace", sandbox: "sandbox", owner: "owner", name: "project", path: "path", revision: 7 };
    let ready = create_workspace_publication(WorkspaceStatus::Preparing, lease, deadline - 1, fields, "sandbox", "owner", CreateWorkspaceEffect::Ready(fields));
    let equal = create_workspace_publication(WorkspaceStatus::Preparing, lease, deadline, fields, "sandbox", "owner", CreateWorkspaceEffect::Ready(fields));
    let discard = create_workspace_publication(WorkspaceStatus::Preparing, lease, deadline, fields, "sandbox", "owner", CreateWorkspaceEffect::Discard);
    let wrong_revision = create_workspace_publication(WorkspaceStatus::Preparing, lease, deadline - 1, fields, "sandbox", "owner", CreateWorkspaceEffect::Ready(WorkspacePublicationFields { revision: 8, ..fields }));
    let wrong_parent = create_workspace_publication(WorkspaceStatus::Preparing, lease, deadline, fields, "foreign", "owner", CreateWorkspaceEffect::Discard);
    proof { reveal_strlit("sandbox"); reveal_strlit("foreign"); }
    assert(ready is Ready && equal is Conflict && discard is Discard && wrong_revision is Conflict && wrong_parent is Conflict); // checks create_workspace_publication_result with create_workspace_publication_client::check_create_workspace_publication in create_workspace_publication::ready_deadline_and_discard_keep_distinct_authority
}

pub fn check_workspace_terminal_event() {
    let ready = workspace_terminal_event::<u64,u64>(WorkspaceStatus::Ready, Some(9), Some(8));
    let missing = workspace_terminal_event::<u64,u64>(WorkspaceStatus::Ready, None, Some(8));
    let failed = workspace_terminal_event::<u64,u64>(WorkspaceStatus::Failed, Some(9), Some(8));
    let removed = workspace_terminal_event::<u64,u64>(WorkspaceStatus::Removed, None, None);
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
    let exact = workspace_commit_confirmation(true, 17u64);
    let different = workspace_commit_confirmation(false, 17u64);
    assert(exact == Ok(()) && different == Err(17)); // checks workspace_commit_confirmation_result with create_workspace_publication_client::check_workspace_commit_confirmation in create_workspace_publication::unknown_commit_confirms_exact_readback_only
}

}
