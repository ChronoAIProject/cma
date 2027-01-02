use cma_operation_runner::fenced_timeout::delete_agent_rules::{
    delete_claim_custody, delete_claim_path, delete_purge_action, delete_receiver_action, delete_receiver_budget_ms,
    DeleteClaimPath, DeleteClaimStore, DeleteCustodyAction, DeletePurgeAction, DeletePurgeReply, DeleteReceiverObservation,
    DeleteReceiverTarget, DeleteRuntimeObservation,
};
use cma_sandbox_domain::lease::{LeaseObservation, MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_delete_claim_path(parent: SandboxStatus, runtime_present: bool, undispatched: bool) {
    let plan = delete_claim_path(parent, runtime_present, undispatched);
    let both = delete_claim_path(SandboxStatus::Paused, false, true);
    let running = delete_claim_path(SandboxStatus::Active, true, false);
    assert((plan is Offline ==> parent is Paused && !runtime_present) && (plan is Receiver ==> !undispatched) && both is Offline && running is Receiver); // checks delete_claim_path_result with delete_agent_client::check_delete_claim_path in delete_agent::paused_delete_takes_precedence_over_undispatched_delete
}

pub fn check_delete_receiver_budget(now: i64, cutoff: i64) {
    let span = delete_receiver_budget_ms(now, cutoff);
    let last = delete_receiver_budget_ms(45_999, 46_000);
    let equal = delete_receiver_budget_ms(46_000, 46_000);
    assert((span is Some ==> now < cutoff) && last == Some(1u64) && equal is None); // checks delete_receiver_budget_result with delete_agent_client::check_delete_receiver_budget in delete_agent::delete_receiver_budget_closes_at_custody_equality
}

pub fn check_delete_receiver_action() {
    proof {
        reveal_strlit("boot");
        reveal_strlit("old");
    }
    let target = DeleteReceiverTarget {
        workspace: "workspace", checkout: "checkout", slot: "agent",
        runtime: "runtime", boot: "boot", generation: 2, home: "home",
    };
    let matching = DeleteReceiverObservation {
        workspace: "workspace", checkout: "checkout", slot: Some("agent"),
        runtime: Some(DeleteRuntimeObservation { id: "runtime", boot: Some("boot"), generation: Some(2) }),
        home: Some("home"), parent: SandboxStatus::Active,
    };
    let paused = DeleteReceiverObservation { parent: SandboxStatus::Paused, ..matching };
    let changed = DeleteReceiverObservation {
        runtime: Some(DeleteRuntimeObservation { id: "runtime", boot: Some("old"), generation: Some(2) }),
        ..paused
    };
    let active = delete_receiver_action(target, matching);
    let waiting = delete_receiver_action(target, paused);
    let stale = delete_receiver_action(target, changed);
    assert(active is CheckCustody && waiting is AwaitingQuiescence && stale is Superseded); // checks delete_receiver_action_result with delete_agent_client::check_delete_receiver_action in delete_agent::changed_receiver_wins_over_a_paused_parent
}

pub fn check_delete_claim_custody() {
    proof {
        reveal_strlit("older");
        reveal_strlit("newer");
        reveal_strlit("unclaimed");
    }
    let lease = LeaseObservation {
        id: "delete", kind: MajorOpKind::DeleteAgent, fence: 3, owner: "older",
        until_ms: 5000, deadline_ms: 45000, phase: OpExecPhase::FencingRollback, origin: 2,
    };
    let wait = delete_claim_custody(DeleteClaimStore::Mongo, &lease, "newer", 4999, 5000);
    let take = delete_claim_custody(DeleteClaimStore::Mongo, &lease, "newer", 5000, 5000);
    let renew = delete_claim_custody(DeleteClaimStore::Mongo, &lease, "older", 4999, 5000);
    let memory = delete_claim_custody(DeleteClaimStore::Memory, &lease, "older", 4999, 5000);
    let reacquire = delete_claim_custody(DeleteClaimStore::Memory, &lease, "older", 5000, 5000);
    assert(wait is Hold && take is TakeOver && renew is Renew && memory is Hold && reacquire is Reacquire); // checks delete_claim_custody_result with delete_agent_client::check_delete_claim_custody in delete_agent::delete_custody_does_not_renew_at_expiry_and_keeps_the_origin
}

pub fn check_delete_purge_action() {
    let ack = delete_purge_action::<u32, u32>(DeletePurgeReply::Acknowledged(5));
    let unavailable = delete_purge_action::<u32, u32>(DeletePurgeReply::Failed(8));
    let timeout = delete_purge_action::<u32, u32>(DeletePurgeReply::AttemptExpired);
    let revoked = delete_purge_action::<u32, u32>(DeletePurgeReply::AccessRevoked);
    let stale = delete_purge_action::<u32, u32>(DeletePurgeReply::StaleFence);
    assert(ack == DeletePurgeAction::Settle(5u32) && unavailable == DeletePurgeAction::Retry(8u32) && timeout is AwaitingQuiescence && revoked is Superseded && stale is StaleFence); // checks delete_purge_action_result with delete_agent_client::check_delete_purge_action in delete_agent::purge_requires_an_acknowledgement_to_settle
}

use cma_operation_runner::fenced_timeout::delete_agent_rules::terminal::{
    delete_worktree_publication, DeleteWorktreePublication,
};
use cma_sandbox_domain::status::WorktreeStatus;

pub fn check_delete_worktree_publication() {
    let already_removed = delete_worktree_publication(WorktreeStatus::Removed, u64::MAX);
    let overflow = delete_worktree_publication(WorktreeStatus::Ready, u64::MAX);
    let changed = delete_worktree_publication(WorktreeStatus::Ready, 7);
    assert(already_removed is AlreadyRemoved && overflow is RevisionExhausted && (changed matches DeleteWorktreePublication::Remove { revision } && revision == 8)); // checks delete_worktree_publication_result with delete_agent_client::check_delete_worktree_publication in delete_agent::terminal_worktree_publication_changes_the_tree_once
}

use cma_operation_runner::fenced_timeout::delete_agent_rules::entry::{
    delete_worker_entry, DeleteWorkerAgent, DeleteWorkerEntry, DeleteWorkerScope, DeleteWorkerSlot,
};
use cma_sandbox_domain::status::AgentStatus;

pub fn check_delete_worker_entry() {
    proof { reveal_strlit("agent"); reveal_strlit("foreign"); }
    let scope = DeleteWorkerScope {
        owner: "owner", sandbox: "sandbox", workspace: "workspace", worktree: "worktree", status: AgentStatus::Deleting,
    };
    let agent = 7u64;
    let row = Some(DeleteWorkerAgent { agent: &agent, scope });
    let slot = DeleteWorkerSlot { agent: "agent", fence: 12, runtime: "runtime", boot: "boot" };
    let missing = delete_worker_entry::<u64>(scope, None, "agent", 12, OpExecPhase::FencingRollback, None);
    let wrong = delete_worker_entry(scope, row, "foreign", 12, OpExecPhase::Executing, Some(slot));
    let stale = delete_worker_entry(scope, row, "agent", 13, OpExecPhase::Executing, Some(slot));
    let rollback = delete_worker_entry(scope, row, "agent", 12, OpExecPhase::FencingRollback, Some(slot));
    let inspect = delete_worker_entry(scope, row, "agent", 12, OpExecPhase::Executing, Some(slot));
    assert(missing is Superseded && wrong is MismatchedProof && stale is MismatchedProof && rollback is MismatchedProof && (inspect matches DeleteWorkerEntry::Inspect { agent: accepted, slot: target } && accepted == &agent && target.fence == 12 && target.runtime@ == "runtime"@ && target.boot@ == "boot"@)); // checks delete_worker_entry_result with delete_agent_client::check_delete_worker_entry in delete_agent::delete_worker_checks_agent_before_exact_slot_and_phase
}

}
