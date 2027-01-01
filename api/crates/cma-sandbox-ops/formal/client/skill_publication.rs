use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus, WorktreeStatus};
use cma_sandbox_ops::agent_worker::skill_publication_rules::*;

verus! {

pub fn check_skill_parents_rule(original: SkillParents, current: SkillParents, lineage: bool) {
    let ghost before = original.next_worktree;
    let ghost after = current.next_worktree;
    let accepted = allows_skill_parent_progress(original, current, lineage);
    assert(accepted ==> lineage && before <= after); // checks skill_parents_rule with check_skill_parents_rule in skill_publication::skill_parents_allow_bookkeeping_and_refuse_displacement
    let progressed = allows_skill_parent_progress(
        SkillParents { sandbox_revision: 1, workspace_revision: 2, next_worktree: 3, worktree_revision: 4 },
        SkillParents { sandbox_revision: 2, workspace_revision: 2, next_worktree: 4, worktree_revision: 5 },
        true,
    );
    assert(progressed);
    let regressed = allows_skill_parent_progress(
        SkillParents { sandbox_revision: 1, workspace_revision: 2, next_worktree: 3, worktree_revision: 4 },
        SkillParents { sandbox_revision: 2, workspace_revision: 2, next_worktree: 2, worktree_revision: 5 },
        true,
    );
    assert(!regressed);
}

pub fn check_skill_progress_rule(original: SkillProgress<'_>, current: SkillProgress<'_>, equal: bool, valid: bool) {
    let ghost before = (original.revision, original.sequence);
    let ghost after = (current.revision, current.sequence);
    let result = allows_skill_agent_progress(original, current, equal, valid);
    assert(result ==> before.1 <= after.1 && (before.0 < after.0 || equal)); // checks skill_progress_rule with check_skill_progress_rule in skill_publication::skill_result_requires_captured_intent_and_versioned_progress
    let changed = allows_skill_agent_progress(
        SkillProgress { revision: 1, sequence: 10, preference_revision: 2, preference_title: Some("Old") },
        SkillProgress { revision: 2, sequence: 11, preference_revision: 3, preference_title: Some("New") },
        false, true,
    );
    assert(changed);
    let unversioned = allows_skill_agent_progress(
        SkillProgress { revision: 1, sequence: 10, preference_revision: 2, preference_title: Some("Old") },
        SkillProgress { revision: 2, sequence: 11, preference_revision: 2, preference_title: Some("New") },
        false, true,
    );
    assert(!unversioned);
}

pub fn check_skill_agent_ready_rule(stopping: bool, deleted: bool, operating: bool) {
    let admitted = admits_skill_agent(true, stopping, deleted, operating);
    assert(admitted ==> !stopping && !deleted && !operating); // checks skill_agent_ready_rule with check_skill_agent_ready_rule in skill_publication::skill_claim_requires_the_current_holder_and_live_lease
    let ready = admits_skill_agent(true, false, false, false);
    assert(ready);
    let stopping = admits_skill_agent(true, true, false, false);
    assert(!stopping);
}

pub fn check_skill_lease_rule(holder: &str, claimant: &str, fence: u64, unexpired: bool) {
    let result = skill_lease_fence(holder, claimant, fence, unexpired);
    assert(result.is_some() ==> holder@ == claimant@ && result == Some(fence) && unexpired); // checks skill_lease_rule with check_skill_lease_rule in skill_publication::skill_claim_requires_the_current_holder_and_live_lease
    let current = skill_lease_fence("worker", "worker", 7, true);
    assert(current == Some(7));
    let elapsed = skill_lease_fence("worker", "worker", 7, false);
    assert(elapsed.is_none());
}

pub fn check_skill_publication_origin_fence_rule(origin: Option<(&str, u64)>, current: u64) {
    let allowed = admits_skill_origin(true, origin, Some(current));
    assert(allowed ==> origin.is_some() && origin.unwrap().1 <= current); // checks skill_publication_origin_fence_rule with check_skill_publication_origin_fence_rule in skill_publication::skill_result_requires_captured_intent_and_versioned_progress
    proof { reveal_strlit("install-skill:1"); }
    let reserved = admits_skill_origin(true, Some(("install-skill:1", 4)), Some(7));
    assert(reserved);
    let later = admits_skill_origin(true, Some(("install-skill:1", 8)), Some(7));
    assert(!later);
}

pub fn check_skill_authority_presence_rule(configured: bool, captured: bool) {
    let allowed = has_required_skill_authority(configured, captured);
    assert(allowed && configured ==> captured); // checks skill_authority_presence_rule with check_skill_authority_presence_rule in skill_publication::skill_dispatch_requires_the_original_live_authority
    let optional = has_required_skill_authority(false, false);
    assert(optional);
    let missing = has_required_skill_authority(true, false);
    assert(!missing);
}

pub fn check_skill_authority_identity_rule(original: &str, authorized: &str) {
    let allowed = matches_skill_authority(original, authorized);
    assert(allowed ==> original@ == authorized@); // checks skill_authority_identity_rule with check_skill_authority_identity_rule in skill_publication::skill_dispatch_requires_the_original_live_authority
    let own = matches_skill_authority("agent", "agent");
    assert(own);
    let stale = matches_skill_authority("agent", "foreign");
    assert(!stale);
}

pub fn check_skill_publication_retry_rule(attempt: usize, attempts: usize) {
    let retry = retries_skill_publication(attempt, attempts);
    assert(retry ==> attempt as int + 1 < attempts as int); // checks skill_publication_retry_rule with check_skill_publication_retry_rule in skill_publication::only_the_bounded_skill_publication_attempts_are_retried
    let last_retry = retries_skill_publication(6, 8);
    assert(last_retry);
    let exhausted = retries_skill_publication(7, 8);
    assert(!exhausted);
}

pub fn check_live_skill_origin_rule(operation: &str, original: u64, claim: u64) {
    let result = live_skill_origin_is_current(operation, original, claim);
    assert(result == (operation@.len() > 0 && 1 <= original <= claim)); // checks live_skill_origin_rule with check_live_skill_origin_rule in skill_publication::live_install_requires_a_covered_original_fence
}

pub fn check_live_skill_release_rule(requested: Option<&str>, selected: Option<&str>) {
    let result = live_skill_release_matches(requested, selected);
    assert(result == (requested.is_some() && selected.is_some() && requested.unwrap()@ == selected.unwrap()@)); // checks live_skill_release_rule with check_live_skill_release_rule in skill_publication::live_install_requires_the_exact_requested_release
}

pub fn check_live_skill_needs_restored_rule(sandbox: SandboxStatus) {
    let result = live_skill_needs_restored(sandbox);
    assert(result == (sandbox != SandboxStatus::Active)); // checks live_skill_needs_restored_rule with check_live_skill_needs_restored_rule in skill_publication::live_install_parents_preserve_restored_readiness
}

pub fn check_live_skill_parents_rule(
    sandbox: SandboxStatus, restored: Option<bool>, delivered: bool,
    workspace: WorkspaceStatus, worktree: WorktreeStatus,
) {
    let ready = live_skill_parents_ready(sandbox, restored, delivered, workspace, worktree);
    assert(ready == ((sandbox is Active || restored == Some(true)) && delivered && workspace is Ready && worktree is Ready)); // checks live_skill_parents_rule with check_live_skill_parents_rule in skill_publication::live_install_parents_preserve_restored_readiness
}

pub fn check_live_skill_runtime_rule(
    current: &str, expected: &str, generation: u64, boot: &str,
) {
    let result = live_skill_runtime(Some((current, Some(generation), Some(boot))), expected);
    let ghost exact = if current@ == expected@ && generation > 0 { Some((generation, boot)) } else { None };
    assert(result == exact); // checks live_skill_runtime_rule with check_live_skill_runtime_rule in skill_publication::live_install_requires_the_exact_runtime_binding
    let missing = live_skill_runtime(Some((current, Some(generation), None)), expected);
    assert(missing.is_none());
}

pub fn check_live_skill_reply_rule(fence: u64, reported_fence: u64, expected: &str, reported: &str) {
    let matches = live_skill_reply_matches(fence, reported_fence, expected, reported);
    assert(matches == (fence == reported_fence && expected@ == reported@)); // checks live_skill_reply_rule with check_live_skill_reply_rule in skill_publication::live_install_requires_the_exact_reply_envelope
}

pub fn check_live_skill_preparation_rule(used: u32, has_material: bool) {
    let unpinned = live_skill_preparation_retry(Some((true, false, used)), 5);
    assert(unpinned == if used >= 4 { LiveSkillRetry::PreparationExhausted } else { LiveSkillRetry::CountPreparation(used + 1) }); // checks live_skill_preparation_rule with check_live_skill_preparation_rule in skill_publication::live_installation_spends_only_unpinned_upgrade_preparation
    let pinned = live_skill_preparation_retry(Some((true, has_material, used)), 5);
    assert(has_material ==> pinned == LiveSkillRetry::Retry);
    let legacy = live_skill_preparation_retry(Some((false, false, used)), 5);
    assert(legacy == LiveSkillRetry::Retry);
}

pub fn check_live_skill_mutation_counters_rule(previous_revision: u64, last_sequence: u64, log_count: u64) {
    let counters = live_skill_mutation_counters(previous_revision, last_sequence, log_count);
    assert(counters.is_some() == (previous_revision < u64::MAX && last_sequence as int + log_count as int <= u64::MAX as int)); // checks live_skill_mutation_counters_rule with check_live_skill_mutation_counters_rule in skill_publication::live_install_mutation_refuses_either_counter_overflow
    if let Some((revision, sequence)) = counters {
        assert(revision as int == previous_revision as int + 1);
        assert(sequence as int == last_sequence as int + log_count as int);
    }
}

pub fn check_live_skill_route_rule(reply: LiveSkillReply, upgrade: bool) {
    let outcome = live_skill_route(reply, upgrade);
    let ghost confirmed = reply matches LiveSkillReply::Receipt { envelope_matches, installed_matches }
        && envelope_matches && installed_matches matches Some(true);
    assert((outcome is Installed) == confirmed); // checks live_skill_route_rule with check_live_skill_route_rule in skill_publication::live_skill_routes_every_adapter_reply
    assert((outcome is Conflict) == ((reply is Receipt && !confirmed) || reply is Conflict));
    assert((outcome is RuntimeHold) == (reply is RuntimeHold));
    assert((outcome is UpgradeRefused) == (reply is UpgradeRefused));
    assert((outcome is Retry) == ((reply is IdentityConflict && !upgrade) || reply is Other));
    let unsupported_install = live_skill_route(LiveSkillReply::Unsupported, false);
    assert(unsupported_install matches LiveSkillRoute::Failed(code) && code@ == "runtime_skill_install_unsupported"@);
    let unsupported_upgrade = live_skill_route(LiveSkillReply::Unsupported, true);
    assert(unsupported_upgrade matches LiveSkillRoute::Failed(code) && code@ == "runtime_skill_version_upgrade_unsupported"@);
    let rejected_install = live_skill_route(LiveSkillReply::Rejected, false);
    assert(rejected_install matches LiveSkillRoute::Failed(code) && code@ == "runtime_skill_install_rejected"@);
    let rejected_upgrade = live_skill_route(LiveSkillReply::Rejected, true);
    assert(rejected_upgrade matches LiveSkillRoute::Failed(code) && code@ == "runtime_skill_upgrade_rejected"@);
    let upgrade_conflict = live_skill_route(LiveSkillReply::IdentityConflict, true);
    assert(upgrade_conflict matches LiveSkillRoute::Failed(code) && code@ == "runtime_skill_upgrade_conflict"@);
}

pub fn check_live_skill_terminal(error: Option<&str>) {
    let result = live_skill_terminal(error);
    assert(match error { None => result is Installed, Some(original) => result matches LiveSkillTerminal::Failed(reason) && reason@ == original@ }); // checks live_skill_terminal_rule with check_live_skill_terminal in skill_publication::live_skill_terminal_keeps_error_and_write_identity
    let empty = live_skill_terminal(Some(""));
    assert(empty matches LiveSkillTerminal::Failed(reason) && reason@ == ""@);
}

}
