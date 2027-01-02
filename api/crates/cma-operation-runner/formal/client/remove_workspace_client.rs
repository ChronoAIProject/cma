use cma_operation_runner::fenced_timeout::remove_workspace_rules::*;
use cma_operation_runner::removal::{ChildDeleteState, RemovalChildScope};
use cma_operation_runner::writer::PublicationTarget;
use cma_runtime_wire::fenced::{FencedReceipt, FencedRequest};
use cma_runtime_wire::wire::v4::{RemoveWorkspacePayloadWithSlots, RemoveWorkspaceReceipt};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{SandboxStatus, WorkspaceStatus},
};
use vstd::prelude::*;
use vstd::seq_lib::to_multiset_contains;

verus! {

pub fn check_removal_reply<S>(
    request: &FencedRequest<RemoveWorkspacePayloadWithSlots<S>, (), ()>,
    reply: &FencedReceipt<RemoveWorkspaceReceipt, ()>,
    error: u64,
) {
    let observed = removal_reply::<S, u64>(request.request_identity(), RemovalReply::Receipt(reply.reply_evidence()));
    let stale = removal_reply::<S, u64>(request.request_identity(), RemovalReply::StaleFence);
    let unavailable = removal_reply(request.request_identity(), RemovalReply::Unavailable(error));
    let ghost exact = (observed is Publish <==> request.authority_fence == reply.authority_fence
        && request.request.rt_op_id@ == reply.receipt.rt_op_id@
        && request.request.workspace_id@ == reply.receipt.workspace_id@)
        && (observed is Conflict <==> !(observed is Publish))
        && stale is Conflict && unavailable == RemovalReplyAction::TryOffline(error);
    assert(exact); // checks removal_reply_result with remove_workspace_client::check_removal_reply in remove_workspace_boundary::reply_rejects_stale_and_changed_evidence
}

pub fn check_removal_offline_eligible(status: SandboxStatus, parent: &str, owner: &str) {
    let selected = removal_offline_eligible(status, parent, owner);
    let paused = removal_offline_eligible(SandboxStatus::Paused, owner, owner);
    let retired = removal_offline_eligible(SandboxStatus::Retired, owner, owner);
    let active = removal_offline_eligible(SandboxStatus::Active, owner, owner);
    let ghost correct = paused && retired && !active
        && (selected <==> (status is Paused || status is Retired) && parent@ == owner@);
    assert(correct); // checks removal_offline_result with remove_workspace_client::check_removal_offline_eligible in remove_workspace_boundary::offline_is_only_for_the_owner_of_a_paused_or_retired_parent
}

pub fn check_removal_parent_action() {
    let parent = RemovalParent {
        status: SandboxStatus::Paused, owner: "owner", capturing: false, archive_pending: false,
    };
    let paused = removal_parent_action(RemovalAuthority::Current, parent, "owner");
    let pausing = removal_parent_action(RemovalAuthority::Current, RemovalParent {
        status: SandboxStatus::Pausing, ..parent
    }, "owner");
    let capturing = removal_parent_action(RemovalAuthority::Current, RemovalParent {
        capturing: true, ..parent
    }, "owner");
    let expired = removal_parent_action(RemovalAuthority::Expired, RemovalParent {
        status: SandboxStatus::Retired, archive_pending: true, ..parent
    }, "owner");
    let changed = removal_parent_action(RemovalAuthority::ParentChanged, parent, "owner");
    let archive = removal_parent_action(RemovalAuthority::Current, RemovalParent {
        archive_pending: true, ..parent
    }, "owner");
    let retired = removal_parent_action(RemovalAuthority::Current, RemovalParent {
        status: SandboxStatus::Retired, ..parent
    }, "owner");
    let ghost correct = paused is OfflineChildrenPending && pausing is RuntimeUnavailable
        && capturing is ReadOperation && expired is AuthorityExpired && changed is ParentChanged
        && archive is Conflict && retired is Conflict;
    assert(correct); // checks removal_parent_result with remove_workspace_client::check_removal_parent_action in remove_workspace_boundary::authority_refusals_precede_status_refusals
}

pub fn check_removal_children_action() {
    let expired = removal_children_action::<u64>(OpExecPhase::Executing, None, SandboxStatus::Active);
    let zero = removal_children_action(OpExecPhase::Executing, Some(0u64), SandboxStatus::Active);
    let rollback = removal_children_action::<u64>(OpExecPhase::FencingRollback, None, SandboxStatus::Active);
    let inactive = removal_children_action::<u64>(OpExecPhase::FencingRollback, None, SandboxStatus::Retiring);
    assert(expired is Fence && zero is Advance && rollback is Advance && inactive is Wait); // checks removal_children_result with remove_workspace_client::check_removal_children_action in remove_workspace_boundary::failed_early_budget_fences_before_any_child_work
}

pub fn check_removal_send_action(remaining: u64) {
    let forward = removal_send_action(OpExecPhase::Executing, Some(remaining));
    let zero = removal_send_action(OpExecPhase::Executing, Some(0u64));
    let elapsed = removal_send_action::<u64>(OpExecPhase::Executing, None);
    let fencing = removal_send_action::<u64>(OpExecPhase::FencingRollback, None);
    let ghost correct = forward == RemovalSend::Forward(remaining) && zero == RemovalSend::Forward(0)
        && elapsed is Fence && fencing == RemovalSend::Probe(5);
    assert(correct); // checks removal_send_result with remove_workspace_client::check_removal_send_action in remove_workspace_boundary::send_budget_is_reobserved_only_for_forward_work
}

pub fn check_removal_request_eligible() {
    let exact = removal_request_eligible(WorkspaceStatus::Removing, MajorOpKind::RemoveWorkspace);
    let wrong = removal_request_eligible(WorkspaceStatus::Removing, MajorOpKind::CreateWorkspace);
    let ready = removal_request_eligible(WorkspaceStatus::Ready, MajorOpKind::RemoveWorkspace);
    assert(exact && !wrong && !ready); // checks removal_request_result with remove_workspace_client::check_removal_request_eligible in remove_workspace_boundary::request_requires_the_exact_status_and_kind
}

pub fn check_removal_inventory(
    children: &mut [(&str, RemovalChildScope<'_>)],
    workspace: RemovalChildScope<'_>,
) {
    let ghost original = children@;
    let valid = order_removal_children(workspace, children);
    let ghost ordered = children@;
    let mut empty = Vec::new();
    let empty_is_valid = order_removal_children(workspace, empty.as_mut_slice());
    let member = ("agent", workspace);
    let mut repeated = Vec::new();
    repeated.push(member);
    repeated.push(member);
    let ghost incoming = repeated@;
    let repeated_is_valid = order_removal_children(workspace, repeated.as_mut_slice());
    if repeated_is_valid {
        proof {
            assert(incoming.len() == 2 && incoming[0] == member && incoming[1] == member);
            assert(incoming == seq![member, member]);
            assert(repeated@.len() == 2);
            assert forall |i: int| 0 <= i < repeated@.len() implies #[trigger] repeated@[i] == member by {
                let observed = repeated@[i];
                assert(repeated@.contains(observed));
                to_multiset_contains(repeated@, observed);
                to_multiset_contains(incoming, observed);
                let j = choose |j: int| 0 <= j < incoming.len() && incoming[j] == observed;
                assert(j == 0 || j == 1);
            }
            assert(cma_operation_runner::fenced_timeout::remove_workspace_rules::inventory_child_matches(workspace, repeated@, 1));
        }
    }
    let ghost correct = empty_is_valid && !repeated_is_valid
        && original.len() == ordered.len() && original.to_multiset() == ordered.to_multiset();
    assert(correct); // checks removal_inventory_result with remove_workspace_client::check_removal_inventory in remove_workspace_boundary::inventory_checks_exact_scope_and_preserves_original_ids_in_byte_order
    if valid {
        assert forall |index: int| 0 <= index < ordered.len() implies
            (#[trigger] ordered[index]).1.workspace_id@ == workspace.workspace_id@
            && ordered[index].1.sandbox_id@ == workspace.sandbox_id@
            && ordered[index].1.owner@ == workspace.owner@ by {
            assert(cma_operation_runner::fenced_timeout::remove_workspace_rules::inventory_child_matches(workspace, ordered, index));
        }
    }
}

pub fn check_removal_pin_children(
    admitted: &[&str],
    observed: &[&str],
    terminal: bool,
) {
    let selected = removal_pin_children(admitted, observed, terminal);
    let terminal_empty = removal_pin_children(&[], &[], true);
    let live_empty = removal_pin_children(&[], &[], false);
    let missing = removal_pin_children(&["agent"], &[], true);
    let ghost exact = admitted@.len() == observed@.len()
        && forall |i: int| 0 <= i < admitted@.len() ==> #[trigger] admitted@[i]@ == observed@[i]@;
    assert(terminal_empty && !live_empty && !missing && (selected <==> terminal && exact)); // checks removal_pin_children_result with remove_workspace_client::check_removal_pin_children in remove_workspace_boundary::pin_requires_the_exact_terminal_agent_set
}

pub fn check_removal_pin_target() {
    let pin = PublicationTarget { runtime: "runtime", generation: 7, boot: "boot", home: "home" };
    let before = removal_pin_target(OpExecPhase::Executing, 99, 100, None, PublicationTarget { ..pin });
    let equal = removal_pin_target(OpExecPhase::Executing, 100, 100, None, PublicationTarget { ..pin });
    let missing = removal_pin_target(OpExecPhase::FencingRollback, 101, 100, None, PublicationTarget { ..pin });
    let replay = removal_pin_target(OpExecPhase::FencingRollback, 101, 100, Some(PublicationTarget { ..pin }), PublicationTarget { ..pin });
    let moved = removal_pin_target(OpExecPhase::Executing, 99, 100, Some(PublicationTarget { ..pin }), PublicationTarget { generation: 8, ..pin });
    let ghost correct = before && !equal && !missing && replay && !moved;
    assert(correct); // checks removal_pin_target_result with remove_workspace_client::check_removal_pin_target in remove_workspace_boundary::pin_replays_only_the_exact_target_and_first_pin_excludes_equality
}

pub fn check_removal_publication_allowed() {
    let kind = MajorOpKind::RemoveWorkspace;
    let before = removal_publication_allowed(kind, OpExecPhase::Executing, 99, 100, true);
    let equal = removal_publication_allowed(kind, OpExecPhase::Executing, 100, 100, true);
    let replay = removal_publication_allowed(kind, OpExecPhase::FencingRollback, 101, 100, true);
    let live = removal_publication_allowed(kind, OpExecPhase::FencingRollback, 101, 100, false);
    let foreign = removal_publication_allowed(MajorOpKind::CreateWorkspace, OpExecPhase::Executing, 99, 100, true);
    assert(before && !equal && replay && !live && !foreign); // checks removal_publication_result with remove_workspace_client::check_removal_publication_allowed in remove_workspace_boundary::publication_requires_terminal_children_and_the_applicable_deadline
}

pub fn check_removal_fence_expired() {
    let before = removal_fence_expired(OpExecPhase::Executing, 99, 100);
    let equal = removal_fence_expired(OpExecPhase::Executing, 100, 100);
    let fenced = removal_fence_expired(OpExecPhase::FencingRollback, 101, 100);
    assert(!before && equal && !fenced); // checks removal_fence_result with remove_workspace_client::check_removal_fence_expired in remove_workspace_boundary::fence_is_due_at_equality_only_for_executing
}

pub fn check_removal_samples_forward_budget(phase: OpExecPhase) {
    let result = removal_samples_forward_budget(phase);
    let forward = removal_samples_forward_budget(OpExecPhase::Executing);
    let rollback = removal_samples_forward_budget(OpExecPhase::FencingRollback);
    assert(forward && !rollback && (result <==> phase is Executing)); // checks removal_sample_result with remove_workspace_client::check_removal_samples_forward_budget in remove_workspace_boundary::samples_are_only_for_executing
}

pub fn check_removal_pre_pin(value: u64) {
    let children = removal_pre_pin(RemovalPrePin::Children(Some(value)));
    let owner = removal_pre_pin(RemovalPrePin::Owner(Some(value)));
    let missing_children = removal_pre_pin(RemovalPrePin::<u64>::Children(None));
    let missing_owner = removal_pre_pin(RemovalPrePin::<u64>::Owner(None));
    let ghost exact = children == RemovalPrePinAction::Proceed(value)
        && owner == RemovalPrePinAction::Proceed(value) && missing_children is RescheduleChildren
        && missing_owner is RetryOwner;
    assert(exact); // checks removal_pre_pin_result with remove_workspace_client::check_removal_pre_pin in remove_workspace_boundary::missing_children_and_owner_have_distinct_waits
}

pub fn check_removal_offline_offer() {
    let owned = RemovalParent {
        status: SandboxStatus::Paused, owner: "owner", capturing: false, archive_pending: false,
    };
    let paused = removal_offline_offer(Some(owned), "owner");
    let retiring = removal_offline_offer(Some(RemovalParent {
        status: SandboxStatus::Retiring, ..owned
    }), "owner");
    let absent = removal_offline_offer(None, "owner");
    assert(paused && !retiring && !absent); // checks removal_offline_offer_result with remove_workspace_client::check_removal_offline_offer in remove_workspace_boundary::offline_offer_requires_a_present_eligible_parent
}

pub fn check_removal_offline_completion() {
    let removed = removal_offline_completion(Some(true));
    let pending = removal_offline_completion(Some(false));
    let skipped = removal_offline_completion(None);
    assert(removed && !pending && !skipped); // checks removal_offline_completion_result with remove_workspace_client::check_removal_offline_completion in remove_workspace_boundary::offline_completion_requires_terminal_store_answer
}

pub fn check_removal_after_unavailable(error: u64) {
    let removed = removal_after_unavailable(Some(true), error);
    let pending = removal_after_unavailable(Some(false), error);
    let skipped = removal_after_unavailable(None, error);
    assert(removed is Settled && pending == RemovalUnavailability::Retry(error) && skipped == RemovalUnavailability::Retry(error)); // checks removal_unavailable_result with remove_workspace_client::check_removal_after_unavailable in remove_workspace_boundary::unavailable_preserves_the_original_error_until_offline_completion
}

pub fn check_memory_removal_child_terminal() {
    let scope = RemovalChildScope { workspace_id: "workspace", sandbox_id: "sandbox", owner: "owner" };
    let agent = MemoryRemovalAgent {
        id: "agent", scope, revision: 9, fence: 0, terminal_seq: 11, deleted_at: Some("now"),
        settled: ChildDeleteState {
            deleted: true, has_operation: false, has_requested_stop: false,
            has_active_turn: false, work_settled: true,
        },
    };
    let tree = MemoryRemovalWorktree { id: "tree", scope, agent: Some("agent"), revision: 8, removed: true };
    let log = MemoryRemovalLog { agent: "agent", seq: 11, appended_at: "now", deleted: true };
    let parsed = memory_removal_child_terminal(MemoryRemovalAgent { ..agent }, Some(MemoryRemovalWorktree { ..tree }),
        Some(MemoryRemovalLog { ..log }), MemoryRemovalWitness::Historical { parsed_deleted_at: Some(7) });
    let missing = memory_removal_child_terminal(MemoryRemovalAgent { ..agent }, Some(MemoryRemovalWorktree { ..tree }),
        Some(MemoryRemovalLog { ..log }), MemoryRemovalWitness::Historical { parsed_deleted_at: None });
    let changed = memory_removal_child_terminal(MemoryRemovalAgent { ..agent }, Some(tree),
        Some(MemoryRemovalLog { seq: 17, ..log }), MemoryRemovalWitness::Historical { parsed_deleted_at: Some(7) });
    assert(parsed && !missing && !changed); // checks memory_removal_child_result with remove_workspace_client::check_memory_removal_child_terminal in remove_workspace_boundary::memory_terminal_child_keeps_the_worktree_log_and_numbered_witness_bound
}

}
