use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus, WorktreeStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("skill_publication_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SkillParents {
    pub sandbox_revision: u64,
    pub workspace_revision: u64,
    pub next_worktree: u64,
    pub worktree_revision: u64,
}

// Rule — CLAUDE.md §5, The database is the only authority. An installation result may follow bookkeeping revisions on the same parents, without using an older parent observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_parents_rule(original, current, lineage_matches, result)))]
pub fn allows_skill_parent_progress(
    original: SkillParents,
    current: SkillParents,
    lineage_matches: bool,
) -> bool {
    lineage_matches
        && current.sandbox_revision >= original.sandbox_revision
        && current.workspace_revision >= original.workspace_revision
        && current.next_worktree >= original.next_worktree
        && current.worktree_revision >= original.worktree_revision
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SkillProgress<'a> {
    pub revision: u64,
    pub sequence: u64,
    pub preference_revision: u64,
    pub preference_title: Option<&'a str>,
}

// Rule — CLAUDE.md §5, The database is the only authority. Current publication may follow durable progress. A preference title needs its own new revision, and an unchanged Agent revision permits no record changes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_progress_rule(original, current, record_equal, preferences_valid, result)))]
pub fn allows_skill_agent_progress(
    original: SkillProgress<'_>,
    current: SkillProgress<'_>,
    record_equal: bool,
    preferences_valid: bool,
) -> bool {
    current.revision >= original.revision
        && (current.revision != original.revision || record_equal)
        && current.sequence >= original.sequence
        && current.preference_revision >= original.preference_revision
        && (current.preference_title == original.preference_title
            || current.preference_revision != original.preference_revision)
        && preferences_valid
}

// Rule — CLAUDE.md §5, The database is the only authority. No live installation may dispatch or publish while stopping, deleted or under a numbered Agent operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_agent_ready_rule(ready, stopping, deleted, operating, result)))]
pub fn admits_skill_agent(ready: bool, stopping: bool, deleted: bool, operating: bool) -> bool {
    ready && !stopping && !deleted && !operating
}

// Rule — CLAUDE.md §5, The database is the only authority. Use the nonzero fence of an unexpired claim held by this worker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_lease_rule(holder, claimant, fence, unexpired, result)))]
pub fn skill_lease_fence(holder: &str, claimant: &str, fence: u64, unexpired: bool) -> Option<u64> {
    if holder == claimant && fence != 0 && unexpired {
        Some(fence)
    } else {
        None
    }
}

// Rule — CLAUDE.md §5, The database is the only authority. A publication requires pinned material and the original admitted operation at a positive fence covered by the current work claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_publication_origin_fence_rule(material, origin, current_fence, result)))]
pub fn admits_skill_origin(
    material: bool,
    origin: Option<(&str, u64)>,
    current_fence: Option<u64>,
) -> bool {
    let (Some((operation, original_fence)), Some(fence)) = (origin, current_fence) else {
        return false;
    };
    material && live_skill_origin_is_current(operation, original_fence, fence)
}

// Rule — CLAUDE.md §5, The database is the only authority. A deployment that enforces ownership needs the original execution authority before reading the claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_authority_presence_rule(configured, captured, result)))]
pub fn has_required_skill_authority(configured: bool, captured: bool) -> bool {
    !configured || captured
}

// Rule — CLAUDE.md §5, The database is the only authority. Check the captured Agent identity before observing its current execution authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_authority_identity_rule(original, authorized, result)))]
pub fn matches_skill_authority(original: &str, authorized: &str) -> bool {
    original == authorized
}

// Rule — CLAUDE.md §5, The database is the only authority. A known publication abort may resubmit the same evidence through attempt seven. The native installation is never allocated another attempt here.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_publication_retry_rule(attempt, attempts, result)))]
pub fn retries_skill_publication(attempt: usize, attempts: usize) -> bool {
    match attempt.checked_add(1) {
        Some(next) => next < attempts,
        None => false,
    }
}

// Rule — Dispatch uses a recorded operation at a positive original fence covered by the current claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_skill_origin_rule(operation, original, claim, result)))]
pub fn live_skill_origin_is_current(operation: &str, original: u64, claim: u64) -> bool {
    !operation.is_empty() && original != 0 && original <= claim
}

// Rule — A live install requires the requested literal release on the first selected material.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_skill_release_rule(requested, selected, result)))]
pub fn live_skill_release_matches(requested: Option<&str>, selected: Option<&str>) -> bool {
    let (Some(requested), Some(selected)) = (requested, selected) else {
        return false;
    };
    requested == selected
}

// Rule — Only a non-Active Sandbox needs a restored readiness observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_skill_needs_restored_rule(sandbox, result)))]
pub fn live_skill_needs_restored(sandbox: SandboxStatus) -> bool {
    !matches!(sandbox, SandboxStatus::Active)
}

// Rule — Require a serving Sandbox, delivered credentials and Ready Workspace and Worktree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_skill_parents_rule(sandbox, restored_ready, delivered, workspace, worktree, result)))]
pub fn live_skill_parents_ready(
    sandbox: SandboxStatus,
    restored_ready: Option<bool>,
    delivered: bool,
    workspace: WorkspaceStatus,
    worktree: WorktreeStatus,
) -> bool {
    (!live_skill_needs_restored(sandbox) || restored_ready == Some(true))
        && delivered
        && matches!(workspace, WorkspaceStatus::Ready)
        && matches!(worktree, WorktreeStatus::Ready)
}

// Rule — Send the Skill request only to the exact stored runtime with its positive generation and present boot identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_skill_runtime_rule(binding, expected, result)))]
pub fn live_skill_runtime<'a>(
    binding: Option<(&str, Option<u64>, Option<&'a str>)>,
    expected: &str,
) -> Option<(u64, &'a str)> {
    let Some((runtime, Some(generation), Some(boot))) = binding else {
        return None;
    };
    if runtime == expected && generation > 0 {
        Some((generation, boot))
    } else {
        None
    }
}

// Rule — Only the exact authority fence and outer runtime operation may reach the installed Skill receipt check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_skill_reply_rule(fence, reported_fence, operation, reported_operation, result)))]
pub fn live_skill_reply_matches(
    fence: u64,
    reported_fence: u64,
    operation: &str,
    reported_operation: &str,
) -> bool {
    fence == reported_fence && operation == reported_operation
}

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LiveSkillRetry {
    Retry,
    CountPreparation(u32),
    PreparationExhausted,
}

// Rule — Only an upgrade without pinned material spends the durable preparation budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_skill_preparation_rule(latest, max_attempts, result)))]
pub fn live_skill_preparation_retry(
    latest: Option<(bool, bool, u32)>,
    max_attempts: u32,
) -> LiveSkillRetry {
    let Some((true, false, used)) = latest else {
        return LiveSkillRetry::Retry;
    };
    if used >= max_attempts.saturating_sub(1) {
        LiveSkillRetry::PreparationExhausted
    } else {
        LiveSkillRetry::CountPreparation(used + 1)
    }
}

// Rule — Advance exactly one Agent revision and one sequence per log. Either overflow refuses the write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_skill_mutation_counters_rule(previous_revision, last_sequence, log_count, result)))]
pub fn live_skill_mutation_counters(
    previous_revision: u64,
    last_sequence: u64,
    log_count: u64,
) -> Option<(u64, u64)> {
    match (previous_revision.checked_add(1), last_sequence.checked_add(log_count)) {
        (Some(revision), Some(sequence)) => Some((revision, sequence)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LiveSkillReply {
    Receipt { envelope_matches: bool, installed_matches: Option<bool> },
    Conflict,
    Unsupported,
    UpgradeRefused,
    Rejected,
    IdentityConflict,
    RuntimeHold,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LiveSkillRoute {
    Installed,
    Conflict,
    Failed(&'static str),
    UpgradeRefused,
    RuntimeHold,
    Retry,
}

// Rule — Only a matching receipt installs; preserve authority refusal, exact terminal diagnostics, and runtime holds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_skill_route_rule(reply, upgrade, result)))]
pub fn live_skill_route(reply: LiveSkillReply, upgrade: bool) -> LiveSkillRoute {
    use LiveSkillReply as Reply;
    use LiveSkillRoute as Route;
    match (reply, upgrade) {
        (Reply::Receipt { envelope_matches: true, installed_matches: Some(true) }, _) => Route::Installed,
        (Reply::Receipt { .. } | Reply::Conflict, _) => Route::Conflict,
        (Reply::Unsupported, true) => Route::Failed("runtime_skill_version_upgrade_unsupported"),
        (Reply::Unsupported, false) => Route::Failed("runtime_skill_install_unsupported"),
        (Reply::UpgradeRefused, _) => Route::UpgradeRefused,
        (Reply::Rejected, true) => Route::Failed("runtime_skill_upgrade_rejected"),
        (Reply::Rejected, false) => Route::Failed("runtime_skill_install_rejected"),
        (Reply::IdentityConflict, true) => Route::Failed("runtime_skill_upgrade_conflict"),
        (Reply::RuntimeHold, _) => Route::RuntimeHold,
        (Reply::IdentityConflict, false) | (Reply::Other, _) => Route::Retry,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveSkillTerminal<'a> {
    Installed,
    Failed(&'a str),
}

// Rule — A supplied error always fails the Skill and preserves that exact text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_skill_terminal_rule(error, result)))]
pub fn live_skill_terminal(error: Option<&str>) -> LiveSkillTerminal<'_> {
    match error {
        None => LiveSkillTerminal::Installed,
        Some(reason) => LiveSkillTerminal::Failed(reason),
    }
}
