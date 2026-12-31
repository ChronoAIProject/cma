//! Compare installation results against the original Agent and its durable parents.
use std::time::{Duration, SystemTime};

use layer2_core::sandbox::{Agent, AgentStatus, Sandbox, Workspace, Worktree};
use layer2_core::seconds_from_rfc3339;

use super::skill_publication_rules::{
    admits_skill_agent, admits_skill_origin, allows_skill_agent_progress,
    allows_skill_parent_progress, skill_lease_fence, SkillParents, SkillProgress,
};

#[derive(Clone, PartialEq, Eq)]
pub struct SkillPublicationParents {
    pub sandbox: Sandbox,
    pub workspace: Workspace,
    pub worktree: Worktree,
}

impl SkillPublicationParents {
    // formal: blocked — Accept only version and timestamp progress on the same retained parents. | Sandbox, Workspace and Worktree structural equality | allows_skill_parent_progress proves lineage and the four monotone fields. Equality of the normalized records covers their remaining fields. | skill_publication::skill_parents_allow_bookkeeping_and_refuse_displacement
    pub fn compatible(&self, current: &Self, lineage_matches: bool) -> bool {
        if !allows_skill_parent_progress(self.progress(), current.progress(), lineage_matches) {
            return false;
        }
        let mut normalized = current.clone();
        normalized.sandbox.revision = self.sandbox.revision;
        normalized.sandbox.updated_at = self.sandbox.updated_at.clone();
        normalized.sandbox.last_activity_at = self.sandbox.last_activity_at.clone();
        normalized.workspace.revision = self.workspace.revision;
        normalized.workspace.next_worktree_number = self.workspace.next_worktree_number;
        normalized.worktree.revision = self.worktree.revision;
        normalized == *self
    }

    // formal: no decision — Borrow the recorded revisions and next worktree number unchanged.
    fn progress(&self) -> SkillParents {
        SkillParents {
            sandbox_revision: self.sandbox.revision,
            workspace_revision: self.workspace.revision,
            next_worktree: self.workspace.next_worktree_number,
            worktree_revision: self.worktree.revision,
        }
    }
}

// formal: blocked — Return the current Agent skill fence only while its holder owns a live claim. | Agent and its operation lease, RFC3339 conversion and SystemTime | admits_skill_agent and skill_lease_fence prove state, holder, positivity and expiry conditions. | skill_publication::skill_claim_requires_the_current_holder_and_live_lease
pub fn current_skill_fence(agent: &Agent, holder: &str, now: SystemTime) -> Option<u64> {
    if !admits_skill_agent(
        agent.status == AgentStatus::Ready,
        agent.requested_stop_reason.is_some(),
        agent.deleted_at.is_some(),
        agent.operation_lease().is_some(),
    ) {
        return None;
    }
    let lease = agent.work.lease.as_ref()?;
    let unexpired = seconds_from_rfc3339(&lease.expires_at)
        .is_some_and(|expires| now < SystemTime::UNIX_EPOCH + Duration::from_secs(expires));
    skill_lease_fence(&lease.holder, holder, lease.fence, unexpired)
}

// formal: blocked — Bind the result to the captured Agent, pending immutable skill and original lease. | Agent and its nested installation and preference records, SystemTime and aggregate equality | The proved rules protect the current lease, pinned origin, and admissible progress. Normalization enumerates the permitted differences before the legacy aggregate comparison. | skill_publication::skill_result_requires_captured_intent_and_versioned_progress
pub fn same_skill_claim(original: &Agent, current: &Agent, holder: &str, now: SystemTime) -> bool {
    let Some(fence) = current_skill_fence(current, holder, now) else {
        return false;
    };
    let Some(skill) = current.work.pending_skill() else {
        return false;
    };
    let previous_preferences = &original.conversation.preferences;
    let current_preferences = &current.conversation.preferences;
    if !admits_skill_origin(
        skill.material.is_some(),
        skill
            .origin
            .as_ref()
            .map(|origin| (origin.operation_id.as_str(), origin.originating_fence)),
        Some(fence),
    ) || !allows_skill_agent_progress(
        SkillProgress {
            revision: original.revision,
            sequence: original.conversation.last_seq,
            preference_revision: previous_preferences.revision,
            preference_title: previous_preferences.title.as_deref(),
        },
        SkillProgress {
            revision: current.revision,
            sequence: current.conversation.last_seq,
            preference_revision: current_preferences.revision,
            preference_title: current_preferences.title.as_deref(),
        },
        current.revision == original.revision && current == original,
        current_preferences.validate().is_ok(),
    ) {
        return false;
    }
    let mut normalized = current.clone();
    normalized.revision = original.revision;
    normalized.updated_at = original.updated_at.clone();
    normalized.title = original.title.clone();
    normalized.conversation.last_seq = original.conversation.last_seq;
    normalized.conversation.preferences.title = original.conversation.preferences.title.clone();
    normalized.conversation.preferences.revision = original.conversation.preferences.revision;
    normalized == *original
}
