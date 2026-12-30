use std::sync::Arc;
use std::time::{Duration, SystemTime};

use cma_sandbox_ops::agent_worker::{
    skill_publication::{same_skill_claim, SkillPublicationParents},
    skill_publication_rules::{
        has_required_skill_authority, matches_skill_authority, retries_skill_publication,
    },
};
use layer2_core::agent_ownership::{execution_authority, Authority};
use layer2_core::sandbox::store::{AgentSkillResultGuard, SandboxStoreError};
use layer2_core::sandbox::Agent;
use layer2_core::seconds_from_rfc3339;
use layer3_adapter::owner_protocol::TransportAuthority;

use super::super::support::{validate_lineage, AgentContext};
use super::AgentWorker;

const MAX_ATTEMPTS: usize = 8;

// Captured before installation; a late result cannot borrow a successor's intent
// or execution authority. The entire Agent pins material and request history.
pub(super) struct SkillPublication {
    original: Agent,
    parents: SkillPublicationParents,
    authority: Option<Arc<Authority>>,
    guard: AgentSkillResultGuard,
}

impl SkillPublication {
    pub(super) fn capture(
        agent: &Agent,
        context: &AgentContext,
    ) -> Result<Self, SandboxStoreError> {
        Ok(Self {
            original: agent.clone(),
            parents: SkillPublicationParents {
                sandbox: context.sandbox.clone(),
                workspace: context.workspace.clone(),
                worktree: context.worktree.clone(),
            },
            authority: execution_authority(),
            guard: AgentSkillResultGuard::capture(
                agent,
                &context.sandbox,
                &context.workspace,
                &context.worktree,
            )?,
        })
    }
}

impl AgentWorker {
    pub(super) async fn confirm_skill_dispatch(
        &self,
        observed: &SkillPublication,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        self.current_skill_claim(observed, now).await.map(drop)
    }

    pub(super) async fn publish_skill_result(
        &self,
        observed: SkillPublication,
        error: Option<&str>,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let started = tokio::time::Instant::now();
        for attempt in 0..MAX_ATTEMPTS {
            let (current, at) = self
                .current_skill_claim(&observed, now + started.elapsed())
                .await?;
            // This loop owns only the fixed native result. Conflict denotes a
            // known abort; unknown commit/Unavailable stays with store receipt
            // reconciliation and never authorizes a fresh publication proposal.
            match self.finish_skill(current, error, &observed.guard, at).await {
                Err(SandboxStoreError::Conflict)
                    if retries_skill_publication(attempt, MAX_ATTEMPTS) =>
                {
                    tokio::task::yield_now().await;
                }
                result => return result,
            }
        }
        Err(SandboxStoreError::Conflict)
    }

    async fn current_skill_claim(
        &self,
        observed: &SkillPublication,
        now: SystemTime,
    ) -> Result<(Agent, SystemTime), SandboxStoreError> {
        let started = tokio::time::Instant::now();
        if !has_required_skill_authority(
            self.config.ownership.is_some(),
            observed.authority.is_some(),
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        let store = &self.dependencies.store;
        let original = &observed.original;
        let (current, sandbox, workspace, worktree) = tokio::join!(
            store.get_agent(&original.id),
            store.get_sandbox(&original.sandbox_id),
            store.get_workspace(&original.workspace_id),
            store.get_worktree(&original.worktree_id),
        );
        let current = current?.ok_or(SandboxStoreError::NotFound)?;
        let parents = SkillPublicationParents {
            sandbox: sandbox?.ok_or(SandboxStoreError::NotFound)?,
            workspace: workspace?.ok_or(SandboxStoreError::NotFound)?,
            worktree: worktree?.ok_or(SandboxStoreError::NotFound)?,
        };
        let lineage_matches = validate_lineage(
            &current,
            &parents.sandbox,
            &parents.workspace,
            &parents.worktree,
        )
        .is_ok();
        if !observed.parents.compatible(&parents, lineage_matches) {
            return Err(SandboxStoreError::Conflict);
        }
        if let Some(authority) = &observed.authority {
            if !matches_skill_authority(original.id.as_str(), authority.token.agent_id.as_str())
                || !authority.is_current()
            {
                return Err(SandboxStoreError::Conflict);
            }
            if self.config.ownership.is_some() {
                authority
                    .check()
                    .await
                    .map_err(|_| SandboxStoreError::Conflict)?;
            }
        }
        let durable_at = seconds_from_rfc3339(&current.updated_at)
            .map(|seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
            .ok_or_else(|| SandboxStoreError::Corrupt("invalid agent update time".into()))?;
        let at = (now + started.elapsed()).max(durable_at);
        if !same_skill_claim(original, &current, &self.config.holder, at) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok((current, at))
    }
}
