use cma_operation_runner::fenced_timeout::{create_workspace_publication::WorkspaceTerminalSelection,create_workspace_write_frame::*};
use cma_sandbox_domain::lease::{ActiveOpLease, lease_facts};
use vstd::prelude::*;

verus! {

pub fn check_workspace_publication_guard(executing: &ActiveOpLease, rollback: &ActiveOpLease)
    requires lease_facts(executing).7 is Executing, lease_facts(rollback).7 is FencingRollback,
{
    let ready = workspace_publication_guard("workspace", 7, executing, &WorkspaceTerminalSelection::<u64>::Ready, 19u64, 23u64);
    let discard = workspace_publication_guard("workspace", 7, executing, &WorkspaceTerminalSelection::Failed(11u64), 19u64, 23u64);
    let remove = workspace_publication_guard("workspace", 7, executing, &WorkspaceTerminalSelection::<u64>::Removed, 19u64, 23u64);
    let rollback_remove = workspace_publication_guard("workspace", 7, rollback, &WorkspaceTerminalSelection::<u64>::Removed, 19u64, 23u64);
    let ghost facts = lease_facts(executing);
    assert(ready.workspace@ == "workspace"@ && ready.revision == 7 && ready.from@ == "preparing"@ && ready.kind@ == "create_workspace"@ && (ready.operation@,ready.member@,ready.fence,ready.deadline_at_ms,ready.phase) == (facts.0,facts.4,facts.2,facts.6,facts.7) && ready.work == 19 && ready.target == 23 && ready.clock_comparison@ == "$lt"@ && ready.clock_conversion@ == "$toLong"@ && ready.server_clock@ == "$$NOW"@ && ready.lease_clock_field@ == "$op_lease.lease_until_ms"@ && (ready.deadline_clock_field matches Some(field) && field@ == "$op_lease.deadline_at_ms"@) && ready.cleanup_execution_field@ == "channel_reuse_cleanup_execution"@ && ready.cleanup_admission_field@ == "owned_workspace_cleanup_admission_v1"@ && !ready.cleanup_exists && discard.deadline_clock_field is None && remove.from@ == "removing"@ && remove.kind@ == "remove_workspace"@ && remove.deadline_clock_field is Some && rollback_remove.deadline_clock_field is None); // checks workspace_publication_guard_result with create_workspace_write_frame_client::check_workspace_publication_guard in create_workspace_write_frame::publication_guard_keeps_exact_coordinates_and_clock
}

pub fn check_workspace_terminal_write() {
    let ready = workspace_terminal_write::<u64,u64,u64>(&WorkspaceTerminalSelection::Ready,19,WorkspaceDiscardWitness::Unread);
    let removed = workspace_terminal_write::<u64,u64,u64>(&WorkspaceTerminalSelection::Removed,19,WorkspaceDiscardWitness::Read(Err(29)));
    let read = workspace_terminal_write::<u64,u64,u64>(&WorkspaceTerminalSelection::Failed(7),19,WorkspaceDiscardWitness::Unread);
    let discard = workspace_terminal_write::<u64,u64,u64>(&WorkspaceTerminalSelection::Failed(7),19,WorkspaceDiscardWitness::Read(Ok(23)));
    let corrupt = workspace_terminal_write::<u64,u64,u64>(&WorkspaceTerminalSelection::Failed(7),19,WorkspaceDiscardWitness::Read(Err(29)));
    assert((ready matches WorkspaceTerminalWrite::Fenced { fields:19, unset_pod } && unset_pod@ == "workspace_effect_predecessor_pod_v1"@) && removed is Fenced && (read matches WorkspaceTerminalWrite::ReadDiscarded { fields:19, field } && field@ == "op_lease"@) && (discard matches WorkspaceTerminalWrite::Discard { fields:19, retained:23, retained_field, unset_lease, unset_claim, unset_target, unset_pod } && retained_field@ == "discarded_initialization_lease"@ && unset_lease@ == "op_lease"@ && unset_claim@ == "workspace_operation_claim"@ && unset_target@ == "workspace_effect_target"@ && unset_pod@ == "workspace_effect_predecessor_pod_v1"@) && (corrupt matches WorkspaceTerminalWrite::Corrupt(29))); // checks workspace_terminal_write_result with create_workspace_write_frame_client::check_workspace_terminal_write in create_workspace_write_frame::terminal_write_keeps_discarded_witness_and_clears_custody
}

pub fn check_workspace_terminal_ack() {
    let applied = workspace_terminal_ack::<u64,u64>(WorkspaceWriteObservation::Fenced(Ok(WorkspaceFencedWrite::Applied)));
    let discarded = workspace_terminal_ack::<u64,u64>(WorkspaceWriteObservation::Discard(Ok(1)));
    let stale = workspace_terminal_ack::<u64,u64>(WorkspaceWriteObservation::Fenced(Ok(WorkspaceFencedWrite::Stale)));
    let superseded = workspace_terminal_ack::<u64,u64>(WorkspaceWriteObservation::Fenced(Ok(WorkspaceFencedWrite::Superseded)));
    let zero = workspace_terminal_ack::<u64,u64>(WorkspaceWriteObservation::Discard(Ok(0)));
    let two = workspace_terminal_ack::<u64,u64>(WorkspaceWriteObservation::Discard(Ok(2)));
    let driver = workspace_terminal_ack::<u64,u64>(WorkspaceWriteObservation::Discard(Err(31)));
    let guard = workspace_terminal_ack::<u64,u64>(WorkspaceWriteObservation::Fenced(Err(37)));
    assert(applied == Ok(()) && discarded == Ok(()) && stale == Err(WorkspaceWriteFailure::Conflict) && superseded == Err(WorkspaceWriteFailure::Conflict) && zero == Err(WorkspaceWriteFailure::Conflict) && two == Err(WorkspaceWriteFailure::Conflict) && driver == Err(WorkspaceWriteFailure::Driver(31)) && guard == Err(WorkspaceWriteFailure::Guard(37))); // checks workspace_terminal_ack_result with create_workspace_write_frame_client::check_workspace_terminal_ack in create_workspace_write_frame::terminal_ack_requires_applied_write_before_event
}

pub fn check_workspace_commit_readback() {
    let absent = workspace_commit_readback::<u64,u64,u64>(Ok(None),17);
    let decoded = workspace_commit_readback::<u64,u64,u64>(Ok(Some(7)),17);
    let corrupt = workspace_commit_readback::<u64,u64,u64>(Err(29),17);
    assert((absent matches WorkspaceCommitReadback::Absent(17)) && (decoded matches WorkspaceCommitReadback::Compare { observed:7, commit_error:17 }) && (corrupt matches WorkspaceCommitReadback::ReadFailed(29))); // checks workspace_commit_readback_result with create_workspace_write_frame_client::check_workspace_commit_readback in create_workspace_write_frame::commit_readback_preserves_decode_and_original_commit_error
}

}
