use cma_core_store::workspace_removal_preparation::rules::*;
use cma_core_store::workspaces::rules::StoredCell;
use cma_sandbox_domain::lease::OpExecPhase;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
use vstd::prelude::*;

verus! {
    pub fn a_stale_claim_does_not_go_on(owner: &str, other: &str)
        requires other@ != owner@,
    {
        let foreign = removal_request(owner, other, WorkspaceStatus::Ready, None);
        let stale = removal_request(owner, owner, WorkspaceStatus::Removing, Some(false));
        let early = removal_request(owner, owner, WorkspaceStatus::Ready, Some(true));
        let done = removal_request(owner, owner, WorkspaceStatus::Removed, None);
        let held = removal_request(owner, owner, WorkspaceStatus::Removing, Some(true));
        let new = removal_request(owner, owner, WorkspaceStatus::Failed, None);
        assert(foreign is Unknown && stale is Superseded && early is Superseded && done is Removed && held is Continues && new is Starts); // checks removal_request_rule as removal-preparation-request with workspace_removal_preparation_client::a_stale_claim_does_not_go_on in workspace_removal_preparation::removal_rules_follow_the_claim_and_the_sandbox
    }

    pub fn a_running_sandbox_removes_its_own_directory() {
        proof {
            reveal_strlit("active");
            reveal_strlit("paused");
            reveal_strlit("retired");
            assert("active"@.len() == 6 && "retired"@.len() == 7);
            assert("active"@[0] == 'a' && "paused"@[0] == 'p');
        }
        let running = removal_is_left_to_the_runtime(RemovalRequest::Continues, Some("active"));
        let missing = removal_is_left_to_the_runtime(RemovalRequest::Continues, None);
        let paused = removal_is_left_to_the_runtime(RemovalRequest::Continues, Some("paused"));
        let retired = removal_is_left_to_the_runtime(RemovalRequest::Continues, Some("retired"));
        let new = removal_is_left_to_the_runtime(RemovalRequest::Starts, Some("active"));
        assert(running && missing && !paused && !retired && !new); // checks removal_runtime_rule as removal-preparation-runtime with workspace_removal_preparation_client::a_running_sandbox_removes_its_own_directory in workspace_removal_preparation::removal_rules_follow_the_claim_and_the_sandbox
    }

    pub fn a_moving_sandbox_is_refused(owner: &str, other: &str, capture: &str)
        requires other@ != owner@,
    {
        let settled = RemovalParent { owner, status: SandboxStatus::Active, capture: None };
        let accepted = parent_accepts_removal(settled, owner);
        let foreign = parent_accepts_removal(settled, other);
        let capturing = parent_accepts_removal(RemovalParent { capture: Some(capture), ..settled }, owner);
        let pausing = parent_accepts_removal(RemovalParent { status: SandboxStatus::Pausing, ..settled }, owner);
        let rotating = parent_accepts_removal(RemovalParent { status: SandboxStatus::Rotating, ..settled }, owner);
        assert(accepted && !foreign && !capturing && !pausing && !rotating); // checks removal_parent_rule as removal-preparation-parent with workspace_removal_preparation_client::a_moving_sandbox_is_refused in workspace_removal_preparation::removal_rules_follow_the_claim_and_the_sandbox
    }

    pub fn an_admitted_removal_takes_no_new_child() {
        let kept = removal_keeps_its_children(RemovalRequest::Continues, true);
        let changed = removal_keeps_its_children(RemovalRequest::Continues, false);
        let new = removal_keeps_its_children(RemovalRequest::Starts, false);
        assert(kept && !changed && new); // checks removal_children_rule as removal-preparation-children with workspace_removal_preparation_client::an_admitted_removal_takes_no_new_child in workspace_removal_preparation::removal_rules_follow_the_claim_and_the_sandbox
    }

    pub fn a_retired_sandbox_holds_nothing(at: &str, runtime: &str, fence: u64) {
        let empty = RetiredParent { retired_at: Some(at), runtime: None, operation: None, reserved: None, archive_pending: false, valid: true };
        let closed = retired_parent_is_closed(SandboxStatus::Retired, true, empty);
        let child = retired_parent_is_closed(SandboxStatus::Retired, false, empty);
        let undated = retired_parent_is_closed(SandboxStatus::Retired, true, RetiredParent { retired_at: None, ..empty });
        let running = retired_parent_is_closed(SandboxStatus::Retired, true, RetiredParent { runtime: Some(runtime), ..empty });
        let working = retired_parent_is_closed(SandboxStatus::Retired, true, RetiredParent { operation: Some(fence), ..empty });
        let reserved = retired_parent_is_closed(SandboxStatus::Retired, true, RetiredParent { reserved: Some(fence), ..empty });
        let archiving = retired_parent_is_closed(SandboxStatus::Retired, true, RetiredParent { archive_pending: true, ..empty });
        let corrupt = retired_parent_is_closed(SandboxStatus::Retired, true, RetiredParent { valid: false, ..empty });
        let active = retired_parent_is_closed(SandboxStatus::Active, false, RetiredParent { retired_at: None, ..empty });
        assert(closed && !child && !undated && !running && !working && !reserved && !archiving && !corrupt && active); // checks removal_retired_rule as removal-preparation-retired with workspace_removal_preparation_client::a_retired_sandbox_holds_nothing in workspace_removal_preparation::removal_rules_follow_the_claim_and_the_sandbox
    }

    pub fn a_paused_sandbox_settles_under_its_fence(fence: u64) {
        let offline = removal_route(RemovalRequest::Starts, SandboxStatus::Paused, Some(fence), true);
        let live = removal_route(RemovalRequest::Starts, SandboxStatus::Paused, Some(fence), false);
        let unfenced = removal_route(RemovalRequest::Continues, SandboxStatus::Paused, None, true);
        let retired = removal_route(RemovalRequest::Starts, SandboxStatus::Retired, Some(fence), true);
        let active = removal_route(RemovalRequest::Continues, SandboxStatus::Active, Some(fence), true);
        assert(offline == RemovalRoute::Offline(fence) && live is Paused && unfenced is Waits && retired is Retired && active is Runtime); // checks removal_route_rule as removal-preparation-route with workspace_removal_preparation_client::a_paused_sandbox_settles_under_its_fence in workspace_removal_preparation::removal_rules_follow_the_claim_and_the_sandbox
    }

    pub fn a_removal_without_its_lease_waits(fence: u64) {
        let offline = RemovalRoute::Offline(fence);
        let missing = admitted_removal_waits(RemovalRequest::Continues, RemovalRoute::Retired, true, None);
        let executing = admitted_removal_waits(RemovalRequest::Continues, offline, false, Some(OpExecPhase::Executing));
        let fencing = admitted_removal_waits(RemovalRequest::Continues, offline, false, Some(OpExecPhase::FencingRollback));
        let childless = admitted_removal_waits(RemovalRequest::Continues, offline, true, Some(OpExecPhase::FencingRollback));
        let retired = admitted_removal_waits(RemovalRequest::Continues, RemovalRoute::Retired, false, Some(OpExecPhase::FencingRollback));
        let new = admitted_removal_waits(RemovalRequest::Starts, offline, false, None);
        assert(missing && !executing && fencing && !childless && !retired && !new); // checks removal_lease_rule as removal-preparation-lease with workspace_removal_preparation_client::a_removal_without_its_lease_waits in workspace_removal_preparation::removal_rules_follow_the_claim_and_the_sandbox
    }

    pub fn only_an_offline_removal_adds_the_two_gates(fence: u64) {
        let offline = parent_has_offline_gates(RemovalRoute::Offline(fence));
        let retired = parent_has_offline_gates(RemovalRoute::Retired);
        let runtime = parent_has_offline_gates(RemovalRoute::Runtime);
        assert(offline && !retired && !runtime); // checks offline_gates_rule as removal-preparation-gates with workspace_removal_preparation_client::only_an_offline_removal_adds_the_two_gates in workspace_removal_preparation::removal_rules_follow_the_claim_and_the_sandbox
    }

    pub fn a_changed_or_cleaned_workspace_is_not_locked(observed: Ghost<spec_fn(RemovalLockTerm) -> int>, other: Ghost<int>)
        requires other@ != observed@(RemovalLockTerm::Revision), other@ != observed@(RemovalLockTerm::Owner),
    {
        proof { reveal_strlit("status"); reveal_strlit("channel_reuse_cleanup_execution"); reveal_strlit("owned_workspace_cleanup_admission_v1"); }
        let terms = removal_lock_terms();
        let ghost cell = |term: RemovalLockTerm| StoredCell::One(observed@(term));
        // Every other field may be there.
        let ghost exact = StoredRemoval { cell, fields: Set::empty().insert("status"@) };
        assert("status"@.len() == 6 && "channel_reuse_cleanup_execution"@.len() == 31 && "owned_workspace_cleanup_admission_v1"@.len() == 36);
        let ghost later = StoredRemoval { cell: |term: RemovalLockTerm| if term is Revision { StoredCell::One(other@) } else { cell(term) }, ..exact };
        let ghost foreign = StoredRemoval { cell: |term: RemovalLockTerm| if term is Owner { StoredCell::One(other@) } else { cell(term) }, ..exact };
        let ghost reused = StoredRemoval { fields: Set::empty().insert("channel_reuse_cleanup_execution"@), ..exact };
        let ghost cleaned = StoredRemoval { fields: Set::empty().insert("owned_workspace_cleanup_admission_v1"@), ..exact };
        assert(removal_selected(terms, exact, observed@) && !removal_selected(terms, later, observed@) && !removal_selected(terms, foreign, observed@) && !removal_selected(terms, reused, observed@) && !removal_selected(terms, cleaned, observed@)); // checks removal_lock_rule as removal-preparation-lock with workspace_removal_preparation_client::a_changed_or_cleaned_workspace_is_not_locked in workspace_removal_preparation::a_removal_locks_the_observed_workspace_without_a_cleanup
    }
}

verus! {
pub fn claimed_removal_reader_follows_caller_custody() {
    let worker = use_claimed_removal_reader(&Some(47u64));
    let admission = use_claimed_removal_reader(&Option::<u64>::None);
    assert(worker && !admission); // checks claimed_removal_reader_result with workspace_removal_preparation_client::claimed_removal_reader_follows_caller_custody in workspace_removal_preparation::claimed_removal_reader_follows_caller_custody
}
}
