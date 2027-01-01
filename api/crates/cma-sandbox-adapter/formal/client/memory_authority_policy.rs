use cma_sandbox_adapter::memory_authority_policy::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_memory_mutation_fence(origin: u64, authority: u64) {
    let admitted = memory_mutation_fence_valid(origin, authority);
    assert(admitted ==> 0 < origin <= authority);
    let equal = memory_mutation_fence_valid(7, 7);
    assert(equal); // checks memory_mutation_fence_rule with check_memory_mutation_fence in memory_authority_policy::memory_mutation_fence_and_origin_horizon
    let zero = memory_mutation_fence_valid(0, 7);
    assert(!zero);
    let future = memory_mutation_fence_valid(8, 7);
    assert(!future);
}

pub fn check_memory_origin_horizon(origin: u64, previous: u64) {
    let admitted = memory_origin_after_horizon(origin, Some(previous));
    assert(admitted <==> origin > previous);
    let first = memory_origin_after_horizon(1, None);
    assert(first); // checks memory_origin_horizon_rule with check_memory_origin_horizon in memory_authority_policy::memory_mutation_fence_and_origin_horizon
    let equal = memory_origin_after_horizon(7, Some(7));
    assert(!equal);
    let later = memory_origin_after_horizon(8, Some(7));
    assert(later);
}

pub fn check_memory_replay_parent(
    workspace: bool, action: &str, recorded_barrier: u64, current_barrier: u64,
    recorded_rank: u64, current_rank: u64, descendants_blocked: bool,
) {
    let replay = memory_replay_parent_current(
        workspace, action, recorded_barrier, current_barrier,
        recorded_rank, current_rank, descendants_blocked,
    );
    assert(replay ==> recorded_barrier == current_barrier);
    assert(replay && workspace ==> recorded_rank == current_rank);
    assert(replay && workspace && action@ == "remove_workspace"@ ==> descendants_blocked);
    let unchanged = memory_replay_parent_current(false, "install_skill", 1, 1, 0, 2, false);
    assert(unchanged); // checks memory_replay_parent_rule with check_memory_replay_parent in memory_authority_policy::memory_replay_parent_and_receiver
    let reopened = memory_replay_parent_current(true, "remove_workspace", 1, 1, 5, 5, false);
    assert(!reopened);
    let advanced = memory_replay_parent_current(true, "remove_workspace", 1, 1, 5, 6, true);
    assert(!advanced);
    let replaced = memory_replay_parent_current(false, "install_skill", 1, 2, 0, 2, false);
    assert(!replaced);
}

pub fn check_memory_same_receiver(left: MemoryReceiver<'_>, right: MemoryReceiver<'_>) {
    assert("previous"@ != "next"@) by(compute);
    let matches = memory_same_receiver(Some(left), Some(right));
    assert(matches <==> left.sandbox@ == right.sandbox@ && left.generation == right.generation
        && left.home@ == right.home@ && left.boot@ == right.boot@);
    let unbound = memory_same_receiver(None, None);
    assert(unbound); // checks memory_same_receiver_rule with check_memory_same_receiver in memory_authority_policy::memory_replay_parent_and_receiver
    let changed = memory_same_receiver(
        Some(MemoryReceiver { sandbox: "s", generation: 3, home: "h", boot: "previous" }),
        Some(MemoryReceiver { sandbox: "s", generation: 3, home: "h", boot: "next" }),
    );
    assert(!changed);
}

pub fn check_memory_successor_receiver(
    runtime: bool, action: &str, authority: u64, current_fence: u64,
    prior: MemoryReceiver<'_>, next: MemoryReceiver<'_>,
) {
    let accepted = memory_successor_receiver(runtime, action, authority, current_fence, Some(prior), Some(next));
    assert(accepted ==> runtime && authority > current_fence && prior.sandbox@ == next.sandbox@
        && prior.home@ == next.home@ && prior.boot@ != next.boot@ && prior.generation <= next.generation);
    assert("previous"@ != "next"@) by(compute);
    let restart = memory_successor_receiver(
        true, "bootstrap", 15, 14,
        Some(MemoryReceiver { sandbox: "s", generation: 3, home: "h", boot: "previous" }),
        Some(MemoryReceiver { sandbox: "s", generation: 3, home: "h", boot: "next" }),
    );
    assert(restart); // checks memory_successor_receiver_rule with check_memory_successor_receiver in memory_authority_policy::memory_replay_parent_and_receiver
    let stale = memory_successor_receiver(
        true, "bootstrap", 14, 14,
        Some(MemoryReceiver { sandbox: "s", generation: 3, home: "h", boot: "previous" }),
        Some(MemoryReceiver { sandbox: "s", generation: 3, home: "h", boot: "next" }),
    );
    assert(!stale);
}

pub fn check_prepared_slot_authority(authority: u64, runtime: u64, workspace: u64, slot: u64, superseded: bool) {
    let refusal = prepared_slot_authority_refusal(authority, runtime, workspace, slot, superseded);
    assert(refusal is None ==> 0 < authority && runtime <= authority && workspace <= authority && slot <= authority && !superseded);
    let exact = prepared_slot_authority_refusal(5, 5, 5, 5, false);
    assert(exact is None); // checks prepared_slot_authority_rule with check_prepared_slot_authority in memory_authority_policy::prepared_slot_authority_preserves_all_fences_and_refusal_priority
    let zero = prepared_slot_authority_refusal(0, 5, 5, 5, true);
    assert(zero == Some(PreparedSlotAuthorityRefusal::InvalidFence));
    let stale = prepared_slot_authority_refusal(4, 4, 4, 5, true);
    assert(stale == Some(PreparedSlotAuthorityRefusal::StaleFence));
    let parent = prepared_slot_authority_refusal(5, 5, 5, 5, true);
    assert(parent == Some(PreparedSlotAuthorityRefusal::WorkspaceSuperseded));
}

pub fn check_prepared_slot_receipt(proof: PreparedSlotOpen<'_>) {
    let accepted = prepared_slot_receipt_matches(proof);
    assert(accepted ==> proof.succeeded &&
        proof.retained_barrier == proof.current_barrier &&
        proof.latest_operation is Some && proof.latest_operation->0@ == proof.operation@);
    let receiver = MemoryReceiver { sandbox: "s", generation: 1, home: "h", boot: "b" };
    let receipt = PreparedSlotOpen {
        workspace: "w", slot: "a", retained_binding: Some(("w", "a")),
        action: "open_agent_complete", retained_barrier: 2, current_barrier: 2,
        retained_receiver: Some(receiver), receiver, succeeded: true,
        latest_operation: Some("id"), operation: "id",
    };
    let exact = prepared_slot_receipt_matches(receipt);
    assert(exact); // checks prepared_slot_receipt_rule with check_prepared_slot_receipt in memory_authority_policy::prepared_slot_receipt_requires_exact_latest_open
    let missing = prepared_slot_receipt_matches(PreparedSlotOpen { latest_operation: None, ..receipt });
    assert(!missing);
    let moved_parent = prepared_slot_receipt_matches(PreparedSlotOpen { current_barrier: 3, ..receipt });
    assert(!moved_parent);
}

pub fn check_memory_cached_replay_key(retained: MemoryMutationKey<'_>, incoming: MemoryMutationKey<'_>) {
    let matched = memory_cached_replay_key_matches(retained, incoming);
    assert(matched ==> retained.action@ == incoming.action@
        && retained.originating_fence == incoming.originating_fence
        && retained.fingerprint@ == incoming.fingerprint@);
    let key = MemoryMutationKey {
        scope: MemoryMutationScope::Agent("workspace", "slot"),
        action: "open_agent_complete", originating_fence: 7, fingerprint: "fingerprint",
    };
    let exact = memory_cached_replay_key_matches(key, key);
    assert(exact); // checks memory_cached_replay_key_rule with check_memory_cached_replay_key in memory_authority_policy::memory_replay_key_requires_exact_scope_origin_action_and_payload
    let wrong_origin = memory_cached_replay_key_matches(key, MemoryMutationKey { originating_fence: 8, ..key });
    assert(!wrong_origin);
    let wrong_scope = memory_cached_replay_key_matches(key, MemoryMutationKey { scope: MemoryMutationScope::Runtime, ..key });
    assert(!wrong_scope);
}

pub fn check_memory_mutation_preflight(
    presented: u64, retained: u64, target_superseded: bool, parent_blocked: bool,
) {
    let refusal = memory_mutation_preflight_refusal(presented, retained, target_superseded, parent_blocked);
    assert(refusal is None ==> retained <= presented && !target_superseded && !parent_blocked);
    let exact = memory_mutation_preflight_refusal(4, 4, false, false);
    assert(exact is None); // checks memory_mutation_preflight_rule with check_memory_mutation_preflight in memory_authority_policy::memory_scope_fence_precedes_both_parent_refusals
    let stale = memory_mutation_preflight_refusal(3, 4, true, true);
    assert(stale == Some(MemoryMutationPreflightRefusal::StaleFence(4)));
    let superseded = memory_mutation_preflight_refusal(4, 4, false, true);
    assert(superseded == Some(MemoryMutationPreflightRefusal::Superseded));
}

pub fn check_memory_target_superseded(
    scope: MemoryMutationScope<'_>, action: &str, removed: bool,
    bound: Option<&str>, purged: Option<&str>, planned: Option<&str>,
) {
    let refused = memory_target_superseded(scope, action, removed, bound, purged, planned);
    assert(scope is Agent && removed ==> refused);
    let slot = MemoryMutationScope::Agent("workspace", "agent");
    let exact = memory_target_superseded(slot, "stop_agent", false, None, Some("workspace"), None);
    assert(!exact); // checks memory_target_superseded_rule with check_memory_target_superseded in memory_authority_policy::memory_parent_custody_uses_all_observed_workspace_ids
    let removed = memory_target_superseded(slot, "stop_agent", true, None, None, None);
    assert(removed);
    let wrong = memory_target_superseded(slot, "stop_agent", false, None, None, Some("other"));
    assert("other"@ != "workspace"@) by(compute);
    assert(wrong);
}

pub fn check_memory_receiver_action(action: &str) {
    let bound = memory_action_binds_receiver(action);
    assert(action@ == "stop_agent"@ ==> bound);
    let exact = memory_action_binds_receiver("bootstrap");
    assert(exact); // checks memory_receiver_action_rule with check_memory_receiver_action in memory_authority_policy::memory_parent_custody_uses_all_observed_workspace_ids
    let unbound = memory_action_binds_receiver("purge_agent_slot");
    assert("purge_agent_slot"@ != "bootstrap"@) by(compute);
    assert("purge_agent_slot"@ != "restore_and_reopen_batch"@) by(compute);
    assert("purge_agent_slot"@ != "prepare_agent_resources"@) by(compute);
    assert("purge_agent_slot"@ != "restart_agent"@) by(compute);
    assert("purge_agent_slot"@ != "open_agent_complete"@) by(compute);
    assert("purge_agent_slot"@ != "stop_agent"@) by(compute);
    assert("purge_agent_slot"@ != "rotate_credential"@) by(compute);
    assert(!unbound);
}

pub fn check_memory_mutation_followup(action: &str, executed: bool, succeeded: bool) {
    let followup = memory_mutation_followup(action, executed, succeeded);
    assert(followup is AppliedReopen ==> executed && succeeded && action@ == "restore_and_reopen_batch"@);
    assert(followup is AgentReplay ==> !executed && succeeded);
    let reopened = memory_mutation_followup("restore_and_reopen_batch", true, true);
    assert(reopened is AppliedReopen);
    let replayed = memory_mutation_followup("restart_agent", false, true);
    assert(replayed is AgentReplay); // checks memory_mutation_followup_rule with check_memory_mutation_followup in memory_authority_policy::memory_mutation_followup_separates_effect_replay_and_refusal
    let refused = memory_mutation_followup("restore_and_reopen_batch", true, false);
    assert(refused is Ignore);
}

pub fn check_memory_replayed_agent_fence(
    running: bool, agent_boot: &str, runtime_boot: &str, agent_operation: &str,
    replay_operation: &str, retained_fence: u64, admitted_fence: u64,
) {
    let fence = memory_replayed_agent_fence(
        running, agent_boot, runtime_boot, agent_operation, replay_operation,
        retained_fence, admitted_fence,
    );
    assert(fence is Some ==> fence->0 >= retained_fence && fence->0 >= admitted_fence);
    let exact = memory_replayed_agent_fence(true, "one", "one", "request", "request", 7, 9);
    assert(exact == Some(9)); // checks memory_replayed_agent_fence_rule with check_memory_replayed_agent_fence in memory_authority_policy::memory_replayed_agent_fence_requires_both_live_identities
    assert("other"@ != "one"@) by(compute);
    let foreign = memory_replayed_agent_fence(true, "other", "one", "request", "request", 7, 9);
    assert(foreign is None);
}

pub fn check_memory_workspace_descendant_access(action: &str, completion: Option<bool>) {
    let access = memory_workspace_descendant_access(action, completion);
    assert(access == Some(false) ==> action@ == "remove_workspace"@ && completion is None);
    assert(access == Some(true) ==> action@ == "initialize_workspace"@ && completion == Some(true));
    let admitted_remove = memory_workspace_descendant_access("remove_workspace", None);
    assert(admitted_remove == Some(false)); // checks memory_workspace_descendant_access_rule with check_memory_workspace_descendant_access in memory_authority_policy::memory_workspace_effect_controls_the_descendant_barrier
    assert("initialize_workspace"@ != "remove_workspace"@) by(compute);
    let failed_initialize = memory_workspace_descendant_access("initialize_workspace", Some(false));
    assert(failed_initialize != Some(false) && failed_initialize != Some(true));
    if let Some(access) = failed_initialize {
        assert(access == false || access == true);
        assert(false);
    }
    assert(failed_initialize is None);
    let successful_initialize = memory_workspace_descendant_access("initialize_workspace", Some(true));
    assert(successful_initialize == Some(true));
}

pub fn check_memory_mutation_receipt_limit(count: usize) {
    let should_evict = memory_mutation_receipt_limit_exceeded(count);
    assert(should_evict ==> count > 256);
    let overflow = memory_mutation_receipt_limit_exceeded(257);
    assert(overflow); // checks memory_mutation_receipt_limit_rule with check_memory_mutation_receipt_limit in memory_authority_policy::memory_mutation_receipt_cache_keeps_exactly_256_completions
    let full = memory_mutation_receipt_limit_exceeded(256);
    assert(!full);
}


pub fn check_memory_safe_name(dotdot: &[u8], component: &[u8])
    requires dotdot@.len() == 2, dotdot@[0] == 46, dotdot@[1] == 46,
        component@.len() == 1, component@[0] == 97,
{
    let bad = memory_safe_name(dotdot);
    let good = memory_safe_name(component);
    assert(forall|i:int| 0 <= i < component@.len() ==> memory_name_byte(component@[i]));
    assert(!bad && good); // checks memory_safe_name_rule with check_memory_safe_name in memory_authority_policy::memory_identity_guards_preserve_original_fields
}

pub fn check_memory_safe_identity(hidden: &[u8], component: &[u8])
    requires hidden@.len() == 2, hidden@[0] == 46, hidden@[1] == 97,
        component@.len() == 1, component@[0] == 97,
{
    let bad = memory_safe_identity(hidden);
    let good = memory_safe_identity(component);
    assert(forall|i:int| 0 <= i < component@.len() ==> memory_name_byte(component@[i]));
    assert(!bad && good); // checks memory_safe_identity_rule with check_memory_safe_identity in memory_authority_policy::memory_identity_guards_preserve_original_fields
}

pub fn check_memory_owner_slot() {
    let missing = memory_owner_slot(None, None);
    let different = memory_owner_slot(Some("agent-1"), Some("agent-2"));
    let same = memory_owner_slot(Some("agent-1"), Some("agent-1"));
    assert(!missing && !different && same); // checks memory_owner_slot_rule with check_memory_owner_slot in memory_authority_policy::memory_identity_guards_preserve_original_fields
}

pub fn check_memory_status_identity() {
    let same = memory_status_identity("s", 1, "h", "s", 1, "h");
    let wrong_home = memory_status_identity("s", 1, "h", "s", 1, "other");
    let wrong_generation = memory_status_identity("s", 1, "h", "s", 2, "h");
    assert(same && !wrong_home && !wrong_generation); // checks memory_status_identity_rule with check_memory_status_identity in memory_authority_policy::memory_identity_guards_preserve_original_fields
}

pub fn check_memory_purge_admission(slot: &str, workspace: &str, name: &str)
    requires memory_safe_identity_rule(slot.spec_bytes(), true),
        memory_safe_identity_rule(workspace.spec_bytes(), true),
        memory_safe_identity_rule(name.spec_bytes(), true),
{
    use MemoryPurgeAdmission::*;
    use MemoryPurgeBinding::*;
    let before = memory_purge_admission(slot, Some((workspace, name)), NotObserved, None);
    let exists = memory_purge_admission(slot, Some((workspace, name)), Missing, Some(true));
    let retained = memory_purge_admission(slot, Some((workspace, name)), Found(workspace, name), Some(true));
    assert(before == ReadBinding && exists == Conflict && retained == Purge); // checks memory_purge_admission_rule with check_memory_purge_admission in memory_authority_policy::memory_purge_refuses_foreign_or_occupied_worktree
}

pub fn check_workspace_removal_route(id: &str, name: &str, other: &str)
    requires memory_safe_identity_rule(id.spec_bytes(), true), memory_safe_identity_rule(name.spec_bytes(), true),
        other@ != id@,
{
    use WorkspaceRemovalObservation::*;
    use WorkspaceRemovalRoute::*;
    let same = workspace_removal_route(id, name, Named(id));
    let occupied = workspace_removal_route(id, name, Named(other));
    let elsewhere = workspace_removal_route(id, name, OtherName(Some(id)));
    assert(same == Continue && occupied == ForeignLineage && elsewhere == ForeignName); // checks workspace_removal_route_rule with check_workspace_removal_route in memory_authority_policy::workspace_removal_preserves_named_lineage
}

pub fn check_workspace_removal_lineage() {
    let same = workspace_removal_lineage_matches("id", "id");
    let foreign = workspace_removal_lineage_matches("id", "other");
    assert(same && !foreign); // checks workspace_removal_lineage_rule with check_workspace_removal_lineage in memory_authority_policy::workspace_removal_preserves_named_lineage
}

pub fn check_workspace_removal_binding() {
    let selected = workspace_removal_binding_matches("target", "target", true);
    let missing = workspace_removal_binding_matches("target", "target", false);
    let foreign = workspace_removal_binding_matches("target", "other", true);
    assert(selected && !missing && !foreign); // checks workspace_removal_binding_rule with check_workspace_removal_binding in memory_authority_policy::workspace_child_rows_require_exact_removal_lineage
}

pub fn check_workspace_removal_purged() {
    let same = workspace_removal_purged_matches("target", Some("target"));
    let foreign = workspace_removal_purged_matches("target", Some("other"));
    let missing = workspace_removal_purged_matches("target", None);
    assert(same && !foreign && !missing); // checks workspace_removal_purged_rule with check_workspace_removal_purged in memory_authority_policy::workspace_child_rows_require_exact_removal_lineage
}

pub fn check_memory_attachment_scope() {
    let retained = MemoryAttachmentScope { runtime: "runtime", slot: "slot", fence: 9, boot: "boot", operation: "op", conversation: "session", stream: 17u128 };
    let expected = MemoryAttachmentScope { runtime: "runtime", slot: "slot", fence: 9, boot: "boot", operation: "op", conversation: "session", stream: Some(17u128) };
    let same = memory_attachment_scope_matches(expected, retained);
    let foreign = memory_attachment_scope_matches(MemoryAttachmentScope { stream: Some(18u128), ..expected }, retained);
    let omitted = memory_attachment_scope_matches(MemoryAttachmentScope { stream: None, ..expected }, retained);
    assert(same && !foreign && omitted); // checks memory_attachment_scope_rule with check_memory_attachment_scope in memory_authority_policy::memory_attachment_correlates_exact_receipt_fields
}

pub fn check_memory_attachment_live() {
    let live = memory_attachment_live(true, "boot", "boot", "session", "session");
    let stopped = memory_attachment_live(false, "boot", "boot", "session", "session");
    let wrong_boot = memory_attachment_live(true, "gone", "boot", "session", "session");
    assert(live && !stopped && !wrong_boot); // checks memory_attachment_live_rule with check_memory_attachment_live in memory_authority_policy::memory_attachment_correlates_exact_receipt_fields
}

pub fn check_memory_attachment_fence() {
    let accepted = memory_attachment_stale_fence(8, 9, 2);
    let connection = memory_attachment_stale_fence(8, 2, 10);
    let equal = memory_attachment_stale_fence(10, 2, 10);
    assert(accepted == Some(9) && connection == Some(10) && equal is None); // checks memory_attachment_fence_rule with check_memory_attachment_fence in memory_authority_policy::memory_attachment_correlates_exact_receipt_fields
}

pub fn check_memory_attachment_worktree() {
    let exact = memory_attachment_worktree("slot", "slot", "path", "path");
    let foreign = memory_attachment_worktree("slot", "other", "path", "path");
    let other_path = memory_attachment_worktree("slot", "slot", "path", "other");
    assert(exact && !foreign && !other_path); // checks memory_attachment_worktree_rule with check_memory_attachment_worktree in memory_authority_policy::memory_attachment_correlates_exact_receipt_fields
}

pub fn check_memory_workspace_scope(dot: &str)
    requires dot.spec_bytes().len() == 1, dot.spec_bytes()[0] == 46u8,
{
    let absent = memory_workspace_scope(None);
    let bad = memory_workspace_scope(Some(dot));
    assert(absent is None && bad is None); // checks memory_workspace_scope_rule with check_memory_workspace_scope in memory_authority_policy::workspace_scope_and_prepared_receipt_preserve_first_refusal
}

pub fn check_prepared_slot_verification() {
    let missing = || -> (result: Option<PreparedSlotOpen<'static>>) ensures result is None { None };
    let first = prepared_slot_verification(0, 2, 3, 4, true, missing);
    let absent = prepared_slot_verification(4, 2, 3, 4, false, missing);
    let ghost exact = first == PreparedSlotVerification::Fence(PreparedSlotAuthorityRefusal::InvalidFence)
        && absent == PreparedSlotVerification::MissingReceipt;
    assert(exact); // checks prepared_slot_verification_rule with check_prepared_slot_verification in memory_authority_policy::workspace_scope_and_prepared_receipt_preserve_first_refusal
}

pub fn check_memory_home_authority() {
    let same = memory_home_authority_allows("owner", "owner", 7, 7);
    let stale = memory_home_authority_allows("owner", "owner", 7, 6);
    let foreign = memory_home_authority_allows("owner", "other", 7, 8);
    assert("owner"@ != "other"@) by (compute);
    assert(same && !stale && !foreign); // checks memory_home_authority_rule with check_memory_home_authority in memory_authority_policy::retained_home_uses_exact_owner_and_nondecreasing_generation
}

pub fn check_memory_home_identity(identity: &str, blank: &str)
    requires blank@.len() == 0,
{
    let actual = memory_home_identity(Some(identity));
    let empty = memory_home_identity(Some(blank));
    assert((identity@.len() > 0 ==> actual == Some(identity)) && empty is None); // checks memory_home_identity_rule with check_memory_home_identity in memory_authority_policy::retained_home_uses_exact_owner_and_nondecreasing_generation
}

pub fn check_memory_command_bounds() {
    let admitted = memory_command_bounds_valid(600, 1800, 1);
    let timeout = memory_command_bounds_valid(601, 1800, 1);
    let output = memory_command_bounds_valid(600, 1800, 0);
    assert(admitted && !timeout && !output); // checks memory_command_bounds_rule with check_memory_command_bounds in memory_authority_policy::credential_admission_and_command_bounds_keep_original_order
}

pub fn check_memory_credential_plan(ordinary: &[u8], newline: &[u8])
    requires ordinary@.len() == 1, ordinary@[0] == 97u8, newline@.len() == 1, newline@[0] == 10u8,
{
    use MemoryCredentialPlanAdmission::*;
    assert forall|i: int| 0 <= i < ordinary@.len() implies (#[trigger] ordinary@[i]) != 13u8 && ordinary@[i] != 10u8 by {}
    let invalid = memory_credential_plan_admission(newline, Some(1), true);
    let route = memory_credential_plan_admission(ordinary, Some(1), true);
    let valid = memory_credential_plan_admission(ordinary, None, false);
    assert(invalid == Invalid && route == UnsupportedRoute && valid == Accepted); // checks memory_credential_plan_rule with check_memory_credential_plan in memory_authority_policy::credential_admission_and_command_bounds_keep_original_order
}

pub fn check_memory_credential_replacement() {
    use MemoryCredentialReplacement::*;
    let different = || -> (same: bool) ensures !same { false };
    let reused = memory_credential_replacement(Some(7), Some(7), different);
    let backwards = memory_credential_replacement(Some(7), Some(6), different);
    let missing = memory_credential_replacement(Some(7), None, different);
    let advanced = memory_credential_replacement(Some(7), Some(8), different);
    assert(reused == Reused && backwards == Backwards && missing == MissingGeneration && advanced == Accepted); // checks memory_credential_replacement_rule with check_memory_credential_replacement in memory_authority_policy::credential_admission_and_command_bounds_keep_original_order
}
}
