use cma_operation_runner::fenced_timeout::remove_workspace_rules::*;
use cma_operation_runner::fenced_timeout::remove_workspace::RemovalRetry;
use cma_operation_runner::removal::{ChildDeleteState, RemovalChildScope};
use cma_operation_runner::writer::PublicationTarget;
use cma_runtime_wire::fenced::{FencedReceipt, FencedRequest};
use cma_types::content_digest::order::{
    first_difference, key_order, ordered_entries, ordered_permutation, symbol,
};
use cma_runtime_wire::wire::v4::{RemoveWorkspacePayloadWithSlots, RemoveWorkspaceReceipt};
use cma_sandbox_domain::{
    lease::{lease_facts, ActiveOpLease, MajorOpKind, OpExecPhase},
    status::{AgentStatus, SandboxStatus, WorkspaceStatus, WorktreeStatus},
};
use vstd::prelude::*;
use vstd::seq_lib::{to_multiset_contains, to_multiset_remove};
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8_decode_utf8;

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

pub fn check_removal_offline_eligible(input: Option<RemovalParent<'_>>, owner: &str) {
    let selected = removal_offline_eligible(input, owner);
    let parent = RemovalParent {
        status: SandboxStatus::Paused, owner, capturing: false, archive_pending: false,
    };
    let paused = removal_offline_eligible(Some(parent), owner);
    let retired = removal_offline_eligible(Some(RemovalParent { status: SandboxStatus::Retired, ..parent }), owner);
    let active = removal_offline_eligible(Some(RemovalParent { status: SandboxStatus::Active, ..parent }), owner);
    let absent = removal_offline_eligible(None, owner);
    let ghost expected = input matches Some(value) && value.owner@ == owner@
        && (value.status is Paused || value.status is Retired);
    assert(paused && retired && !active && !absent && selected == expected); // checks removal_offline_result with remove_workspace_client::check_removal_offline_eligible in remove_workspace_boundary::offline_is_only_for_the_owner_of_a_paused_or_retired_parent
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

pub fn check_removal_request_plan() {
    let scope = RemovalChildScope { workspace_id: "workspace", sandbox_id: "sandbox", owner: "owner" };
    let provenance_refused = || -> (answer: Result<u64, u64>)
        ensures answer == Err::<u64, u64>(67)
    { Err(67) };
    let no_children = || -> (answer: Vec<(&str, RemovalChildScope<'_>)>)
        ensures answer@ == Seq::<(&str, RemovalChildScope<'_>)>::empty()
    { Vec::new() };
    let provenance_ready = || -> (answer: Result<u64, u64>)
        ensures answer == Ok::<u64, u64>(91)
    { Ok(91) };
    let child_id = "child";
    let duplicate = || -> (answer: Vec<(&str, RemovalChildScope<'_>)>)
        ensures answer@ == seq![(child_id, scope), (child_id, scope)]
    {
        let mut rows = Vec::new();
        rows.push((child_id, scope));
        rows.push((child_id, scope));
        assert(rows@ =~= seq![(child_id, scope), (child_id, scope)]);
        rows
    };
    let ineligible = plan_removal_request(WorkspaceStatus::Ready, MajorOpKind::RemoveWorkspace,
        scope, provenance_refused, no_children);
    let wrong_kind = plan_removal_request(WorkspaceStatus::Removing, MajorOpKind::CreateWorkspace,
        scope, provenance_ready, duplicate);
    let provenance_refusal = plan_removal_request(WorkspaceStatus::Removing, MajorOpKind::RemoveWorkspace,
        scope, provenance_refused, duplicate);
    let child_refusal = plan_removal_request(WorkspaceStatus::Removing, MajorOpKind::RemoveWorkspace,
        scope, provenance_ready, duplicate);
    let ready = plan_removal_request(WorkspaceStatus::Removing, MajorOpKind::RemoveWorkspace,
        scope, provenance_ready, no_children);
    if let Ok((_, ordered)) = child_refusal {
        let ghost raw = choose |raw: Vec<(&str, RemovalChildScope<'_>)>| #[trigger] duplicate.ensures((), raw)
            && removal_inventory_result(scope, raw@, ordered@, true);
        assert(raw@ == seq![(child_id, scope), (child_id, scope)]);
        assert(ordered@.len() == 2);
        assert(ordered@.to_multiset() == raw@.to_multiset());
        assert(ordered@[0] == (child_id, scope)) by {
            to_multiset_contains(ordered@, ordered@[0]);
            to_multiset_contains(raw@, ordered@[0]);
        }
        assert(ordered@[1] == (child_id, scope)) by {
            to_multiset_contains(ordered@, ordered@[1]);
            to_multiset_contains(raw@, ordered@[1]);
        }
        assert(inventory_child_matches(scope, ordered@, 1));
    }
    if let Err(RemovalRequestError::ChildInventory) = ready {
        let ghost (raw, ordered) = choose |raw: Vec<(&str, RemovalChildScope<'_>)>, ordered: Seq<(&str, RemovalChildScope<'_>)>|
            #[trigger] no_children.ensures((), raw) && #[trigger] removal_inventory_result(scope, raw@, ordered, false);
        assert(raw@.len() == 0 && ordered.len() == 0);
        assert(removal_inventory_prefix(scope, ordered, ordered.len() as int));
    }
    if let Ok((_, ordered)) = ready {
        let ghost raw = choose |raw: Vec<(&str, RemovalChildScope<'_>)>| #[trigger] no_children.ensures((), raw)
            && removal_inventory_result(scope, raw@, ordered@, true);
        assert(raw@.len() == 0 && ordered@.len() == 0);
    }
    let ghost expected = ineligible is Err && ineligible->Err_0 is Ineligible
        && wrong_kind is Err && wrong_kind->Err_0 is Ineligible
        && provenance_refusal is Err && provenance_refusal->Err_0 == RemovalRequestError::Provenance(67)
        && child_refusal is Err && child_refusal->Err_0 is ChildInventory
        && ready is Ok && ready->Ok_0.0 == 91 && ready->Ok_0.1@.len() == 0;
    assert(expected); // checks removal_request_plan_result with remove_workspace_client::check_removal_request_plan in remove_workspace_boundary::request_checks_provenance_before_collecting_children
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

pub fn check_memory_removal_child_terminal(lease: &ActiveOpLease)
    requires ({
        let admitted = lease_facts(lease);
        admitted.0.len() > 0 && admitted.1 is DeleteAgent && admitted.2 == 9
            && admitted.3 == Some(7) && admitted.7 is Executing
    })
{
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
    let changed = memory_removal_child_terminal(MemoryRemovalAgent { ..agent }, Some(MemoryRemovalWorktree { ..tree }),
        Some(MemoryRemovalLog { seq: 17, ..log }), MemoryRemovalWitness::Historical { parsed_deleted_at: Some(7) });
    let numbered = memory_removal_child_terminal(MemoryRemovalAgent { fence: 9, ..agent },
        Some(MemoryRemovalWorktree { ..tree }), Some(MemoryRemovalLog { ..log }),
        MemoryRemovalWitness::Numbered { lease, agent_revision: 9, worktree: "tree", worktree_revision: 8, terminal_seq: 11 });
    let wrong_revision = memory_removal_child_terminal(MemoryRemovalAgent { fence: 9, ..agent },
        Some(MemoryRemovalWorktree { ..tree }), Some(MemoryRemovalLog { ..log }),
        MemoryRemovalWitness::Numbered { lease, agent_revision: 9, worktree: "tree", worktree_revision: 10, terminal_seq: 11 });
    let wrong_sequence = memory_removal_child_terminal(MemoryRemovalAgent { fence: 9, ..agent },
        Some(MemoryRemovalWorktree { ..tree }), Some(MemoryRemovalLog { ..log }),
        MemoryRemovalWitness::Numbered { lease, agent_revision: 9, worktree: "tree", worktree_revision: 8, terminal_seq: 12 });
    let wrong_log = memory_removal_child_terminal(MemoryRemovalAgent { fence: 9, ..agent },
        Some(tree), Some(MemoryRemovalLog { seq: 12, ..log }),
        MemoryRemovalWitness::Numbered { lease, agent_revision: 9, worktree: "tree", worktree_revision: 8, terminal_seq: 11 });
    let ghost exact = parsed && !missing && !changed && numbered && !wrong_revision && !wrong_sequence && !wrong_log;
    assert(exact); // checks memory_removal_child_result with remove_workspace_client::check_memory_removal_child_terminal in remove_workspace_boundary::memory_terminal_child_keeps_the_worktree_log_and_numbered_witness_bound
}

pub fn check_removal_inspection(runtime: u64, error: u64) {
    let observed = removal_inspection::<_, u64, ()>(Ok(runtime));
    let refused = removal_inspection::<u64, _, ()>(Err(error));
    let ghost exact = observed == Ok(runtime) && refused == Err(RemovalRetry::Inspection(error));
    assert(exact); // checks removal_inspection_result with remove_workspace_client::check_removal_inspection in remove_workspace_boundary::recording::inspection_failure_retries_before_request
}

pub fn check_memory_removal_parent_stopped(lease: &ActiveOpLease)
    requires lease_facts(lease).1 is PauseSandbox, lease_facts(lease).0.len() > 0,
        lease_facts(lease).4.len() > 0, lease_facts(lease).3 is None, lease_facts(lease).2 == 7,
{
    let parent = MemoryRemovalOfflineParent {
        status: SandboxStatus::Paused,
        has_runtime: false,
        has_in_flight_operation: false,
        has_reserved_runtime: false,
        has_capture: false,
        archive_pending: false,
        has_home_attachment: true,
        lease: Some(lease),
        retired_at: None,
    };
    let valid_row = || -> (answer: bool) ensures answer { true };
    let invalid_row = || -> (answer: bool) ensures !answer { false };
    let paused = memory_removal_parent_stopped(MemoryRemovalOfflineParent { ..parent }, invalid_row);
    let paused_without_fence = memory_removal_parent_stopped(MemoryRemovalOfflineParent { lease: None, ..parent }, valid_row);
    let paused_without_attachment = memory_removal_parent_stopped(MemoryRemovalOfflineParent { has_home_attachment: false, ..parent }, valid_row);
    let retired = memory_removal_parent_stopped(MemoryRemovalOfflineParent { status: SandboxStatus::Retired, retired_at: Some("time"), ..parent }, valid_row);
    let retired_without_time = memory_removal_parent_stopped(MemoryRemovalOfflineParent { status: SandboxStatus::Retired, ..parent }, valid_row);
    let retired_unverified = memory_removal_parent_stopped(MemoryRemovalOfflineParent { status: SandboxStatus::Retired, retired_at: Some("time"), ..parent }, invalid_row);
    let capturing = memory_removal_parent_stopped(MemoryRemovalOfflineParent { has_capture: true, ..parent }, valid_row);
    let ghost exact = paused && !paused_without_fence && !paused_without_attachment && retired
        && !retired_without_time && !retired_unverified && !capturing;
    assert(exact); // checks memory_removal_parent_stopped_result with remove_workspace_client::check_memory_removal_parent_stopped in remove_workspace_boundary::memory_physical_stop_requires_retained_pause_or_verified_retirement
}

pub fn check_removal_publication_entry(executing: &ActiveOpLease, rollback: &ActiveOpLease)
    requires lease_facts(executing).1 is RemoveWorkspace, lease_facts(executing).7 is Executing,
        lease_facts(executing).6 == 100, lease_facts(rollback).1 is RemoveWorkspace,
        lease_facts(rollback).7 is FencingRollback, lease_facts(rollback).6 == 100,
{
    let before = removal_publication_entry(WorkspaceStatus::Removing, executing, 99, "parent", "owner", "parent", "owner");
    let equal = removal_publication_entry(WorkspaceStatus::Removing, executing, 100, "parent", "owner", "parent", "owner");
    let reconciles = removal_publication_entry(WorkspaceStatus::Removing, rollback, 101, "parent", "owner", "parent", "owner");
    let foreign_parent = removal_publication_entry(WorkspaceStatus::Removing, rollback, 101, "parent", "owner", "other", "owner");
    let foreign_owner = removal_publication_entry(WorkspaceStatus::Removing, rollback, 101, "parent", "owner", "parent", "other");
    let ready = removal_publication_entry(WorkspaceStatus::Ready, rollback, 101, "parent", "owner", "parent", "owner");
    let ghost exact = before && !equal && reconciles && !foreign_parent && !foreign_owner && !ready;
    assert(exact); // checks removal_publication_entry_result with remove_workspace_client::check_removal_publication_entry in remove_workspace_boundary::mongo_publication_entry_keeps_cutoff_and_identity
}

pub fn check_removal_publication_victims() {
    let agent = "agent";
    let tree = "tree";
    let admitted = || -> (answer: Option<(Vec<&str>, Vec<&str>)>)
        ensures answer is Some && answer->Some_0.0@ == seq![agent] && answer->Some_0.1@ == seq![tree]
    {
        let mut agents = Vec::new();
        agents.push(agent);
        let mut trees = Vec::new();
        trees.push(tree);
        assert(agents@ =~= seq![agent] && trees@ =~= seq![tree]);
        Some((agents, trees))
    };
    let valid = removal_publication_victims(&[(agent, AgentStatus::Deleted)], &[(tree, WorktreeStatus::Removed)], admitted);
    let wrong_tree = removal_publication_victims(&[(agent, AgentStatus::Deleted)], &[("different", WorktreeStatus::Removed)], admitted);
    let live_agent = removal_publication_victims(&[(agent, AgentStatus::Deleting)], &[(tree, WorktreeStatus::Removed)], admitted);
    let live_tree = removal_publication_victims(&[(agent, AgentStatus::Deleted)], &[(tree, WorktreeStatus::Removing)], admitted);
    let ghost observed_agents = seq![(agent, AgentStatus::Deleted)];
    let ghost observed_trees = seq![(tree, WorktreeStatus::Removed)];
    let ghost changed_trees = seq![("different", WorktreeStatus::Removed)];
    let ghost exact_read = choose |record: Option<(Vec<&str>, Vec<&str>)>| #[trigger] admitted.ensures((), record)
        && valid == (record matches Some((a, w))
            && cma_operation_runner::removal::same_victim_ids(a@, observed_agents.map_values(|row: (&str, AgentStatus)| row.0))
            && cma_operation_runner::removal::same_victim_ids(w@, observed_trees.map_values(|row: (&str, WorktreeStatus)| row.0)));
    let ghost changed_read = choose |record: Option<(Vec<&str>, Vec<&str>)>| #[trigger] admitted.ensures((), record)
        && wrong_tree == (record matches Some((a, w))
            && cma_operation_runner::removal::same_victim_ids(a@, observed_agents.map_values(|row: (&str, AgentStatus)| row.0))
            && cma_operation_runner::removal::same_victim_ids(w@, changed_trees.map_values(|row: (&str, WorktreeStatus)| row.0)));
    assert(exact_read is Some && changed_read is Some);
    assert(exact_read->Some_0.0@ =~= seq![agent] && changed_read->Some_0.0@ =~= seq![agent]);
    assert(exact_read->Some_0.1@ =~= seq![tree] && changed_read->Some_0.1@ =~= seq![tree]);
    assert(observed_agents.map_values(|row: (&str, AgentStatus)| row.0) =~= seq![agent]);
    assert(observed_trees.map_values(|row: (&str, WorktreeStatus)| row.0) =~= seq![tree]);
    assert(changed_trees.map_values(|row: (&str, WorktreeStatus)| row.0) =~= seq!["different"]);
    assert(valid);
    assert(!wrong_tree) by {
        use cma_operation_runner::removal::same_victim_ids;
        reveal_strlit("tree");
        reveal_strlit("different");
        assert(tree@.len() == 4 && "different"@.len() == 9);
        let changed_ids = changed_trees.map_values(|row: (&str, WorktreeStatus)| row.0);
        let admitted_ids = changed_read->Some_0.1@;
        assert(changed_ids[0] == "different" && admitted_ids[0] == tree);
        if same_victim_ids(admitted_ids, changed_ids) {
            assert(admitted_ids[0]@ == changed_ids[0]@);
        }
    }
    assert(!live_agent && !live_tree);
    let ghost exact = valid && !wrong_tree && !live_agent && !live_tree;
    assert(exact); // checks removal_publication_victims_result with remove_workspace_client::check_removal_publication_victims in remove_workspace_boundary::mongo_publication_victims_require_both_exact_terminal_rosters
}

pub fn check_removal_initial_parent(parent: u64, error: u64) {
    let present = removal_initial_parent::<_, u64>(Ok(Some(parent)));
    let absent = removal_initial_parent::<u64, u64>(Ok(None));
    let failed = removal_initial_parent::<u64, _>(Err(error));
    let ghost exact = present == RemovalParentRead::Present(parent)
        && absent is Missing && failed == RemovalParentRead::Unavailable(error);
    assert(exact); // checks removal_initial_parent_result with remove_workspace_client::check_removal_initial_parent in remove_workspace_boundary::recording::initial_missing_and_failed_reads_end_before_offline_or_authority
}

pub fn check_removal_authority_observation() {
    let missing = removal_authority_observation(Err(37u64));
    let changed = removal_authority_observation::<u64>(Ok(true));
    let current = removal_authority_observation::<u64>(Ok(false));
    assert(missing is Expired && changed is ParentChanged && current is Current); // checks removal_authority_observation_result with remove_workspace_client::check_removal_authority_observation in remove_workspace_boundary::failed_authority_read_is_distinct_from_changed_and_current_parent
}

pub fn check_memory_removal_may_advance() {
    let observed = MemoryRemovalCascade {
        status: SandboxStatus::Active, sandbox: "sandbox", owner: "owner", workspace_sandbox: "sandbox",
        workspace_owner: "owner", capturing: false, parent_unchanged: true,
        phase: OpExecPhase::Executing, kind: MajorOpKind::RemoveWorkspace,
        now_ms: 99, deadline_ms: 100, target_present: false,
    };
    let eligible = memory_removal_may_advance(MemoryRemovalCascade { ..observed });
    let equal = memory_removal_may_advance(MemoryRemovalCascade { now_ms: 100, ..observed });
    let unpinned = memory_removal_may_advance(MemoryRemovalCascade { phase: OpExecPhase::FencingRollback, ..observed });
    let pinned = memory_removal_may_advance(MemoryRemovalCascade { phase: OpExecPhase::FencingRollback, now_ms: 100, target_present: true, ..observed });
    let changed = memory_removal_may_advance(MemoryRemovalCascade { parent_unchanged: false, ..observed });
    let ghost exact = eligible && !equal && !unpinned && pinned && !changed;
    assert(exact); // checks memory_removal_cascade_result with remove_workspace_client::check_memory_removal_may_advance in remove_workspace_boundary::memory_cascade_requires_current_parent_and_applicable_phase
}

pub fn check_memory_removal_offline() {
    let retired = memory_removal_offline(SandboxStatus::Retired, OpExecPhase::FencingRollback, true, true, false);
    let unqualified = memory_removal_offline(SandboxStatus::Retired, OpExecPhase::Executing, true, false, true);
    let paused = memory_removal_offline(SandboxStatus::Paused, OpExecPhase::Executing, true, false, true);
    let rollback = memory_removal_offline(SandboxStatus::Paused, OpExecPhase::FencingRollback, true, false, true);
    let ghost exact = retired is FinishRetired && unqualified is Refuse && paused is SettleRetained && rollback is Wait;
    assert(exact); // checks memory_removal_offline_result with remove_workspace_client::check_memory_removal_offline in remove_workspace_boundary::memory_offline_retirement_and_pause_keep_distinct_finality
}


proof fn mutually_ordered_keys_agree<'a>(a: (&'a str, RemovalChildScope<'a>), b: (&'a str, RemovalChildScope<'a>))
    requires key_order(a, b), key_order(b, a),
    ensures a.0.spec_bytes() == b.0.spec_bytes(), a.0@ == b.0@,
{
    let left = a.0.spec_bytes();
    let right = b.0.spec_bytes();
    if left != right {
        let i = choose |i: int| #[trigger] first_difference(left, right, i);
        let j = choose |j: int| #[trigger] first_difference(right, left, j);
        if i < j {
            assert(symbol(left, i) == symbol(right, i));
        } else if j < i {
            assert(symbol(left, j) == symbol(right, j));
        }
    }
    encode_utf8_decode_utf8(a.0@);
    encode_utf8_decode_utf8(b.0@);
}

proof fn same_valid_inventory_keeps_its_order<'a>(
    scope: RemovalChildScope<'a>,
    valid: Seq<(&'a str, RemovalChildScope<'a>)>,
    other: Seq<(&'a str, RemovalChildScope<'a>)>,
)
    requires ordered_entries(valid), ordered_permutation(valid, other),
        removal_inventory_prefix(scope, valid, valid.len() as int),
    ensures valid == other,
    decreases valid.len(),
{
    if valid.len() == 0 {
        assert(valid =~= other);
        return;
    }
    to_multiset_contains(other, other[0]);
    to_multiset_contains(valid, other[0]);
    to_multiset_contains(valid, valid[0]);
    to_multiset_contains(other, valid[0]);
    let i = choose |i: int| 0 <= i < valid.len() && #[trigger] valid[i] == other[0];
    let j = choose |j: int| 0 <= j < other.len() && #[trigger] other[j] == valid[0];
    if i > 0 {
        assert(key_order(valid[0], valid[i]));
    }
    if j > 0 {
        assert(key_order(other[0], other[j]));
    }
    mutually_ordered_keys_agree(valid[0], other[0]);
    if i > 0 {
        if i > 1 {
            assert(key_order(valid[1], valid[i]));
        }
        assert(key_order(valid[1], valid[0]));
        assert(key_order(valid[0], valid[1]));
        mutually_ordered_keys_agree(valid[0], valid[1]);
        assert(inventory_child_matches(scope, valid, 1));
    }
    assert(valid[0] == other[0]);
    let valid_tail = valid.drop_first();
    let other_tail = other.drop_first();
    assert(valid_tail =~= valid.remove(0) && other_tail =~= other.remove(0));
    to_multiset_remove(valid, 0);
    to_multiset_remove(other, 0);
    assert forall |a: int, b: int| 0 <= a < b < valid_tail.len()
        implies #[trigger] key_order(valid_tail[a], valid_tail[b]) by {
        assert(key_order(valid[a + 1], valid[b + 1]));
    }
    assert forall |a: int, b: int| 0 <= a < b < other_tail.len()
        implies #[trigger] key_order(other_tail[a], other_tail[b]) by {
        assert(key_order(other[a + 1], other[b + 1]));
    }
    assert forall |k: int| 0 <= k < valid_tail.len()
        implies #[trigger] inventory_child_matches(scope, valid_tail, k) by {
        assert(inventory_child_matches(scope, valid, k + 1));
    }
    same_valid_inventory_keeps_its_order(scope, valid_tail, other_tail);
    assert(valid[0] == other[0]);
    assert forall |k: int| 0 <= k < valid.len() implies valid[k] == other[k] by {
        if k > 0 {
            assert(valid[k] == valid_tail[k - 1]);
            assert(other[k] == other_tail[k - 1]);
        }
    }
    assert(valid =~= other);
}

proof fn valid_request_cannot_have_invalid_inventory<'a, P, E, A: FnOnce() -> Result<P, E>, C: FnOnce() -> Vec<(&'a str, RemovalChildScope<'a>)>>(
    status: WorkspaceStatus, kind: MajorOpKind, scope: RemovalChildScope<'a>,
    provenance: A, children: C, value: P, rows: Vec<(&'a str, RemovalChildScope<'a>)>,
)
    requires removal_request_reads_ready(status, kind, provenance, children),
        removal_request_plan_result(status, kind, scope, provenance, children, Ok((value, rows))),
        removal_request_plan_result(status, kind, scope, provenance, children, Err(RemovalRequestError::ChildInventory)),
    ensures !removal_request_plan_result(status, kind, scope, provenance, children, Err(RemovalRequestError::ChildInventory)),
{
    assert(provenance.ensures((), Ok(value)));
    let good_original = choose |raw: Vec<(&'a str, RemovalChildScope<'a>)>|
        #[trigger] children.ensures((), raw) && ordered_permutation(raw@, rows@)
        && removal_inventory_prefix(scope, rows@, rows@.len() as int);
    let (bad_original, bad_rows) = choose |raw: Vec<(&'a str, RemovalChildScope<'a>)>, ordered: Seq<(&'a str, RemovalChildScope<'a>)>|
        #[trigger] children.ensures((), raw) && #[trigger] ordered_permutation(raw@, ordered)
        && !removal_inventory_prefix(scope, ordered, ordered.len() as int);
    assert(good_original@ == bad_original@);
    assert(ordered_permutation(rows@, bad_rows));
    same_valid_inventory_keeps_its_order(scope, rows@, bad_rows);
}

proof fn plan_removal_request_has_one_answer<'a, P, E, A: FnOnce() -> Result<P, E>, C: FnOnce() -> Vec<(&'a str, RemovalChildScope<'a>)>>(
    status: WorkspaceStatus, kind: MajorOpKind, scope: RemovalChildScope<'a>,
    provenance: A, children: C,
    first: Result<(P, Vec<(&'a str, RemovalChildScope<'a>)>), RemovalRequestError<E>>,
    second: Result<(P, Vec<(&'a str, RemovalChildScope<'a>)>), RemovalRequestError<E>>,
)
    requires
        removal_request_reads_ready(status, kind, provenance, children),
        removal_request_plan_result(status, kind, scope, provenance, children, first),
        removal_request_plan_result(status, kind, scope, provenance, children, second),
    ensures match (first, second) {
        (Ok((left, left_rows)), Ok((right, right_rows))) => left == right && left_rows@ == right_rows@,
        _ => first == second,
    },
{
    if status is Removing && kind is RemoveWorkspace {
        match (first, second) {
            (Ok((left, left_rows)), Ok((right, right_rows))) => {
                assert(provenance.ensures((), Ok(left)));
                assert(provenance.ensures((), Ok(right)));
                let left_original = choose |raw: Vec<(&'a str, RemovalChildScope<'a>)>|
                    #[trigger] children.ensures((), raw) && ordered_permutation(raw@, left_rows@)
                    && removal_inventory_prefix(scope, left_rows@, left_rows@.len() as int);
                let right_original = choose |raw: Vec<(&'a str, RemovalChildScope<'a>)>|
                    #[trigger] children.ensures((), raw) && ordered_permutation(raw@, right_rows@)
                    && removal_inventory_prefix(scope, right_rows@, right_rows@.len() as int);
                assert(left_original@ == right_original@);
                assert(ordered_permutation(left_rows@, right_rows@));
                same_valid_inventory_keeps_its_order(scope, left_rows@, right_rows@);
            },
            (Ok((value, rows)), Err(RemovalRequestError::ChildInventory)) => {
                assert(false) by { valid_request_cannot_have_invalid_inventory(status, kind, scope, provenance, children, value, rows); }
            },
            (Err(RemovalRequestError::ChildInventory), Ok((value, rows))) => {
                assert(false) by { valid_request_cannot_have_invalid_inventory(status, kind, scope, provenance, children, value, rows); }
            },
            (Err(RemovalRequestError::Provenance(error)), Err(RemovalRequestError::ChildInventory))
            | (Err(RemovalRequestError::ChildInventory), Err(RemovalRequestError::Provenance(error))) => {
                let value = choose |value: P| #[trigger] provenance.ensures((), Ok(value));
                assert(provenance.ensures((), Ok(value)));
                assert(provenance.ensures((), Err(error)));
            },
            _ => {},
        }
    }
}

proof fn removal_publication_victims_has_one_answer<'a, Reader: FnOnce() -> Option<(Vec<&'a str>, Vec<&'a str>)>>(
    agents: Seq<(&'a str, AgentStatus)>, worktrees: Seq<(&'a str, WorktreeStatus)>,
    read_admitted: Reader, first: bool, second: bool,
)
    requires
        removal_publication_victim_reader_ready(agents, worktrees, read_admitted),
        removal_publication_victims_result(agents, worktrees, read_admitted, first),
        removal_publication_victims_result(agents, worktrees, read_admitted, second),
    ensures first == second,
{
    if removal_victim_rows_terminal(agents, worktrees) {
        let a = agents.map_values(|row: (&str, AgentStatus)| row.0);
        let w = worktrees.map_values(|row: (&str, WorktreeStatus)| row.0);
        let left = choose |record: Option<(Vec<&'a str>, Vec<&'a str>)>| #[trigger] read_admitted.ensures((), record)
            && first == (record matches Some((aa, ww))
                && cma_operation_runner::removal::same_victim_ids(aa@, a)
                && cma_operation_runner::removal::same_victim_ids(ww@, w));
        let right = choose |record: Option<(Vec<&'a str>, Vec<&'a str>)>| #[trigger] read_admitted.ensures((), record)
            && second == (record matches Some((aa, ww))
                && cma_operation_runner::removal::same_victim_ids(aa@, a)
                && cma_operation_runner::removal::same_victim_ids(ww@, w));
        assert(removal_admitted_rosters(left) == removal_admitted_rosters(right));
    }
}

proof fn memory_removal_parent_stopped_has_one_answer<F: FnOnce() -> bool>(
    parent: &MemoryRemovalOfflineParent<'_>, validate_retired: F, first: bool, second: bool,
)
    requires
        memory_removal_retirement_check_ready(parent, validate_retired),
        memory_removal_parent_stopped_result(parent, validate_retired, first),
        memory_removal_parent_stopped_result(parent, validate_retired, second),
    ensures first == second,
{}

}
