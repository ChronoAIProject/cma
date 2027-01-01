//! Publish a fixed skill result under the originally captured Agent custody.
use std::{
    future::Future,
    sync::Arc,
    time::{Duration, SystemTime},
};

use layer2_core::{
    agent_ownership::{execution_authority, Authority},
    sandbox::{
        store::{AgentLifecycleStore, AgentSkillResultGuard, SandboxStoreError},
        Agent,
    },
    seconds_from_rfc3339,
};

use layer3_adapter::owner_protocol::TransportAuthority;

use super::{
    live_skill_publication_rules::{live_skill_retry, live_skill_use_durable_clock},
    skill_publication::{same_skill_claim, SkillPublicationParents},
    skill_publication_rules::{has_required_skill_authority, matches_skill_authority},
    support::{
        context_rules::{combine_agent_context_parents, AgentContextParentError},
        validate_lineage, AgentContext,
    },
};

const MAX_ATTEMPTS: usize = 8;

pub struct SkillPublication {
    original: Agent,
    parents: SkillPublicationParents,
    authority: Option<Arc<Authority>>,
    guard: AgentSkillResultGuard,
}

impl SkillPublication {
    // formal: blocked — Capture the original Store guard, parent records and task-local authority. | Layer 2 Store guard and task-local execution authority | AgentSkillResultGuard::capture | skill_publication::live_skill_result_checks_original_claim_and_parent
    pub fn capture(agent: &Agent, context: &AgentContext) -> Result<Self, SandboxStoreError> {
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

    // formal: blocked — Re-read and confirm the captured skill claim before dispatch. | Agent Store and task-local authority | current_skill_claim | skill_publication::live_skill_result_checks_original_claim_and_parent
    pub async fn confirm(
        &self,
        store: &dyn AgentLifecycleStore,
        ownership_required: bool,
        holder: &str,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        self.current_skill_claim(store, ownership_required, holder, now)
            .await
            .map(drop)
    }

    // formal: blocked — Retry the same fixed result and captured guard only on a known abort. | Store futures and Tokio clock | live_skill_retry and same_skill_claim | skill_publication::live_skill_result_checks_original_claim_and_parent
    pub async fn publish<'a, Finish, Write>(
        &'a self,
        store: &dyn AgentLifecycleStore,
        ownership_required: bool,
        holder: &str,
        now: SystemTime,
        finish: Finish,
    ) -> Result<(), SandboxStoreError>
    where
        Finish: Fn(Agent, &'a AgentSkillResultGuard, SystemTime) -> Write,
        Write: Future<Output = Result<(), SandboxStoreError>>,
    {
        let started = tokio::time::Instant::now();
        for attempt in 0..MAX_ATTEMPTS {
            let (current, at) = self
                .current_skill_claim(store, ownership_required, holder, now + started.elapsed())
                .await?;
            let result = finish(current, &self.guard, at).await;
            if !retry_skill_publication(&result, attempt) {
                return result;
            }
            tokio::task::yield_now().await;
        }
        Err(SandboxStoreError::Conflict)
    }

    // formal: blocked — Read the actual Agent and parents, then check the captured execution authority and claim. | parallel Store reads, authority transport and clock conversion | combine_agent_context_parents, has_required_skill_authority, matches_skill_authority, same_skill_claim and live_skill_use_durable_clock | skill_publication::live_skill_result_checks_original_claim_and_parent
    async fn current_skill_claim(
        &self,
        store: &dyn AgentLifecycleStore,
        ownership_required: bool,
        holder: &str,
        now: SystemTime,
    ) -> Result<(Agent, SystemTime), SandboxStoreError> {
        let started = tokio::time::Instant::now();
        if !has_required_skill_authority(ownership_required, self.authority.is_some()) {
            return Err(SandboxStoreError::Conflict);
        }
        let original = &self.original;
        let (current, sandbox, workspace, worktree) = tokio::join!(
            store.get_agent(&original.id),
            store.get_sandbox(&original.sandbox_id),
            store.get_workspace(&original.workspace_id),
            store.get_worktree(&original.worktree_id),
        );
        let current = current?.ok_or(SandboxStoreError::NotFound)?;
        let (sandbox, workspace, worktree) = combine_agent_context_parents(
            sandbox, workspace, worktree,
        )
        .map_err(|error| match error {
            AgentContextParentError::Missing => SandboxStoreError::NotFound,
            AgentContextParentError::Store(error) => error,
        })?;
        let parents = SkillPublicationParents {
            sandbox,
            workspace,
            worktree,
        };
        let lineage_matches = validate_lineage(
            &current,
            &parents.sandbox,
            &parents.workspace,
            &parents.worktree,
        )
        .is_ok();
        if !self.parents.compatible(&parents, lineage_matches) {
            return Err(SandboxStoreError::Conflict);
        }
        if let Some(authority) = &self.authority {
            if !matches_skill_authority(original.id.as_str(), authority.token.agent_id.as_str())
                || !authority.is_current()
            {
                return Err(SandboxStoreError::Conflict);
            }
            if ownership_required {
                authority
                    .check()
                    .await
                    .map_err(|_| SandboxStoreError::Conflict)?;
            }
        }
        let at = publication_time(now, started, &current.updated_at)?;
        if !same_skill_claim(original, &current, holder, at) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok((current, at))
    }
}

// formal: blocked — Qualify the actual Store result before selecting another publication attempt. | opaque SandboxStoreError | live_skill_retry | skill_publication::live_skill_result_defers_only_a_known_conflict
pub fn retry_skill_publication(result: &Result<(), SandboxStoreError>, attempt: usize) -> bool {
    live_skill_retry(
        matches!(result, Err(SandboxStoreError::Conflict)),
        attempt,
        MAX_ATTEMPTS,
    )
}

// formal: blocked — Parse the persisted time and return the later actual sample. | RFC3339 and SystemTime | live_skill_use_durable_clock | skill_publication::live_skill_result_keeps_the_later_timestamp
pub fn publication_time(
    now: SystemTime,
    started: tokio::time::Instant,
    updated_at: &str,
) -> Result<SystemTime, SandboxStoreError> {
    let durable_at = seconds_from_rfc3339(updated_at)
        .map(|seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
        .ok_or_else(|| SandboxStoreError::Corrupt("invalid agent update time".into()))?;
    let sampled = now + started.elapsed();
    Ok(if live_skill_use_durable_clock(sampled.cmp(&durable_at)) {
        durable_at
    } else {
        sampled
    })
}
